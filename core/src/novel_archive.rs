//! 汎用ローカル小説アーカイブ（カタログ CSV + 入れ子 ZIP）の取り込みモジュール。
//!
//! 外部通信は一切行わず、以下の pure Rust（native / wasm32 共通）処理のみを提供する:
//! 1. カタログ CSV（`タイトル,URL,フォルダ,ページ数,未読件数`）の厳密パース
//! 2. 入れ子 ZIP（数値エントリ → HTML または入れ子 ZIP 内 HTML）の安全展開と本文抽出
//! 3. `web_novel::build_epub3_bytes` への変換ブリッジ（fail-closed 上限・パス脱出拒否）

use std::collections::HashSet;
use std::io::{Cursor, Read};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use zip::ZipArchive;

use crate::web_novel::{
    NovelChapter, NovelMetadata, WebNovelError, WritingDirection, build_epub3_bytes,
    extract_text_from_local_html,
};

/// カタログ CSV の想定ヘッダ列名。
const EXPECTED_CSV_HEADERS: [&str; 5] = ["タイトル", "URL", "フォルダ", "ページ数", "未読件数"];

/// カタログ CSV 入力の最大バイト数（16 MiB、fail-closed 上限）。
pub const MAX_CATALOG_CSV_BYTES: usize = 16 * 1024 * 1024;

/// 入れ子 ZIP 展開時の fail-closed 上限。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArchiveImportLimits {
    /// 外側 ZIP で許容する最大エントリ数。
    pub max_entries: usize,
    /// 単一エントリの最大展開バイト数。
    pub max_entry_bytes: u64,
    /// 1 作品あたりの合計最大展開バイト数。
    pub max_total_bytes: u64,
}

impl Default for ArchiveImportLimits {
    fn default() -> Self {
        Self {
            max_entries: 5_000,
            max_entry_bytes: 8 * 1024 * 1024,
            max_total_bytes: 64 * 1024 * 1024,
        }
    }
}

/// カタログ CSV 1 行分のメタデータ。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NovelCatalogRow {
    pub title: String,
    pub url: String,
    pub folder: String,
    pub page_count: u32,
    pub unread_count: u32,
}

/// ローカル小説アーカイブ取り込み固有のエラー。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NovelArchiveError {
    #[error("CSV が空です")]
    EmptyCsv,
    #[error("CSV のサイズが上限 ({max} bytes) を超えています")]
    CsvTooLarge { max: usize },
    #[error("ZIP 内で重複するエピソード番号を検出しました: {episode}")]
    DuplicateEpisode { episode: u32 },
    #[error("CSV ヘッダが想定形式（タイトル,URL,フォルダ,ページ数,未読件数）と一致しません: {0}")]
    InvalidHeader(String),
    #[error("CSV {line} 行目の列数が不正です（期待: 5, 実際: {count}）")]
    InvalidColumnCount { line: usize, count: usize },
    #[error("CSV {line} 行目の数値列 `{column}` が不正です: {value}")]
    InvalidNumber {
        line: usize,
        column: &'static str,
        value: String,
    },
    #[error("ZIP の読み取りに失敗しました: {0}")]
    Zip(String),
    #[error("ZIP のエントリ数が上限 ({max}) を超えています: {actual}")]
    TooManyEntries { actual: usize, max: usize },
    #[error("ZIP 内の不正なエントリパスを拒否しました: {0}")]
    UnsafePath(String),
    #[error("ZIP エントリ `{name}` の展開サイズが上限 ({max} bytes) を超えています")]
    EntryTooLarge { name: String, max: u64 },
    #[error("ZIP 全体の展開サイズが上限 ({max} bytes) を超えています")]
    TotalTooLarge { max: u64 },
    #[error("取り込めるエピソード本文がありません")]
    EmptyEpisodes,
    #[error("EPUB3 生成に失敗しました: {0}")]
    EpubBuild(#[from] WebNovelError),
}

/// RFC 4180 互換の簡易 CSV レコードパーサ（BOM 除去・CRLF/LF・引用符・`""` エスケープ対応）。
fn parse_csv_records(input: &str) -> Vec<(usize, Vec<String>)> {
    let text = input.strip_prefix('\u{feff}').unwrap_or(input);
    let mut records = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut line_no: usize = 1;
    let mut row_start_line: usize = 1;
    let mut chars = text.chars().peekable();

    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    field.push('"');
                    let _ = chars.next();
                } else {
                    in_quotes = false;
                }
            } else {
                if ch == '\n' {
                    line_no += 1;
                }
                field.push(ch);
            }
        } else {
            match ch {
                '"' if field.is_empty() => in_quotes = true,
                ',' => {
                    row.push(std::mem::take(&mut field));
                }
                '\r' => {
                    if chars.peek() == Some(&'\n') {
                        let _ = chars.next();
                    }
                    row.push(std::mem::take(&mut field));
                    if !(row.len() == 1 && row[0].is_empty()) {
                        records.push((row_start_line, std::mem::take(&mut row)));
                    } else {
                        row.clear();
                    }
                    line_no += 1;
                    row_start_line = line_no;
                }
                '\n' => {
                    row.push(std::mem::take(&mut field));
                    if !(row.len() == 1 && row[0].is_empty()) {
                        records.push((row_start_line, std::mem::take(&mut row)));
                    } else {
                        row.clear();
                    }
                    line_no += 1;
                    row_start_line = line_no;
                }
                _ => field.push(ch),
            }
        }
    }

    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        if !(row.len() == 1 && row[0].is_empty()) {
            records.push((row_start_line, row));
        }
    }

    records
}

/// カタログ CSV 文字列を解析して `NovelCatalogRow` 一覧を返す。
pub fn parse_novel_catalog_csv(input: &str) -> Result<Vec<NovelCatalogRow>, NovelArchiveError> {
    if input.len() > MAX_CATALOG_CSV_BYTES {
        return Err(NovelArchiveError::CsvTooLarge {
            max: MAX_CATALOG_CSV_BYTES,
        });
    }
    let records = parse_csv_records(input);
    let Some((_header_line, header)) = records.first() else {
        return Err(NovelArchiveError::EmptyCsv);
    };

    let trimmed_headers: Vec<&str> = header.iter().map(|s| s.trim()).collect();
    if trimmed_headers.as_slice() != EXPECTED_CSV_HEADERS {
        return Err(NovelArchiveError::InvalidHeader(trimmed_headers.join(",")));
    }

    let mut rows = Vec::with_capacity(records.len().saturating_sub(1));
    for (line, cols) in records.into_iter().skip(1) {
        if cols.len() != EXPECTED_CSV_HEADERS.len() {
            return Err(NovelArchiveError::InvalidColumnCount {
                line,
                count: cols.len(),
            });
        }
        let title = cols[0].trim().to_string();
        let url = cols[1].trim().to_string();
        let folder = cols[2].trim().to_string();
        let page_str = cols[3].trim();
        let unread_str = cols[4].trim();

        let page_count = page_str
            .parse::<u32>()
            .map_err(|_| NovelArchiveError::InvalidNumber {
                line,
                column: "ページ数",
                value: page_str.to_string(),
            })?;
        let unread_count =
            unread_str
                .parse::<u32>()
                .map_err(|_| NovelArchiveError::InvalidNumber {
                    line,
                    column: "未読件数",
                    value: unread_str.to_string(),
                })?;

        rows.push(NovelCatalogRow {
            title,
            url,
            folder,
            page_count,
            unread_count,
        });
    }

    Ok(rows)
}

fn validate_entry_path(name: &str) -> Result<&str, NovelArchiveError> {
    if name.contains('\\') || name.chars().any(|c| c.is_control()) {
        return Err(NovelArchiveError::UnsafePath(name.to_string()));
    }
    let trimmed = name.trim_start_matches('/');
    if trimmed.is_empty()
        || trimmed
            .split('/')
            .any(|segment| segment == ".." || segment.is_empty())
    {
        return Err(NovelArchiveError::UnsafePath(name.to_string()));
    }
    Ok(trimmed)
}

fn read_bounded_bytes<R: Read>(
    reader: R,
    name: &str,
    max_entry_bytes: u64,
    remaining_total: &mut u64,
    max_total_bytes: u64,
) -> Result<Vec<u8>, NovelArchiveError> {
    let limit = max_entry_bytes.min(*remaining_total);
    let mut buf = Vec::new();
    let mut limited = reader.take(limit.saturating_add(1));
    limited
        .read_to_end(&mut buf)
        .map_err(|e| NovelArchiveError::Zip(format!("{name}: {e}")))?;

    let actual = buf.len() as u64;
    if actual > max_entry_bytes {
        return Err(NovelArchiveError::EntryTooLarge {
            name: name.to_string(),
            max: max_entry_bytes,
        });
    }
    if actual > *remaining_total {
        return Err(NovelArchiveError::TotalTooLarge {
            max: max_total_bytes,
        });
    }
    *remaining_total -= actual;
    Ok(buf)
}

fn decode_basic_html_entities(input: &str) -> String {
    input
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// HTML からエピソード本文を抽出する。
///
/// `metadata_element_id` が指定された場合、該当 ID を持つ要素内の JSON（`"content"` キー）を
/// 優先抽出し、見つからないか解析不能な場合は通常のローカル HTML テキスト抽出へフォールバックする。
pub fn extract_episode_body_from_html(html: &str, metadata_element_id: Option<&str>) -> String {
    if let Some(element_id) = metadata_element_id.map(str::trim).filter(|s| !s.is_empty()) {
        let double_quoted = format!("id=\"{element_id}\"");
        let single_quoted = format!("id='{element_id}'");
        let marker_pos = html
            .find(&double_quoted)
            .or_else(|| html.find(&single_quoted));

        if let Some(pos) = marker_pos
            && let Some(tag_end_rel) = html[pos..].find('>')
        {
            let content_start = pos + tag_end_rel + 1;
            if let Some(close_rel) = html[content_start..].find("</div>") {
                let raw_json = html[content_start..content_start + close_rel].trim();
                let decoded = decode_basic_html_entities(raw_json);
                let parsed = serde_json::from_str::<Value>(raw_json)
                    .or_else(|_| serde_json::from_str::<Value>(&decoded));
                if let Ok(value) = parsed
                    && let Some(body) = value.get("content").and_then(Value::as_str)
                {
                    let normalized = body.replace("\r\n", "\n").replace('\r', "\n");
                    if !normalized.trim().is_empty() {
                        return normalized;
                    }
                }
            }
        }
    }

    extract_text_from_local_html(html)
}

fn extract_nested_html(
    bytes: &[u8],
    outer_name: &str,
    limits: &ArchiveImportLimits,
    remaining_total: &mut u64,
) -> Result<String, NovelArchiveError> {
    let is_zip = bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"PK\x05\x06");
    if !is_zip {
        return Ok(String::from_utf8_lossy(bytes).into_owned());
    }

    let mut inner = ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| NovelArchiveError::Zip(format!("nested {outer_name}: {e}")))?;
    if inner.is_empty() {
        return Err(NovelArchiveError::Zip(format!(
            "nested {outer_name}: empty zip"
        )));
    }
    if inner.len() > limits.max_entries {
        return Err(NovelArchiveError::TooManyEntries {
            actual: inner.len(),
            max: limits.max_entries,
        });
    }

    let mut chosen_index = None;
    for i in 0..inner.len() {
        let entry = inner
            .by_index(i)
            .map_err(|e| NovelArchiveError::Zip(format!("nested {outer_name}[{i}]: {e}")))?;
        if entry.is_dir() {
            continue;
        }
        let raw_name = entry
            .name()
            .map_err(|e| NovelArchiveError::Zip(format!("nested {outer_name}[{i}]: {e}")))?;
        let clean = validate_entry_path(&raw_name)?;
        if clean == outer_name {
            chosen_index = Some(i);
            break;
        }
        if chosen_index.is_none() {
            chosen_index = Some(i);
        }
    }

    let Some(idx) = chosen_index else {
        return Err(NovelArchiveError::Zip(format!(
            "nested {outer_name}: no file entry"
        )));
    };

    let entry = inner
        .by_index(idx)
        .map_err(|e| NovelArchiveError::Zip(format!("nested {outer_name}[{idx}]: {e}")))?;
    let entry_name = entry
        .name()
        .map_err(|e| NovelArchiveError::Zip(format!("nested {outer_name}[{idx}]: {e}")))?
        .into_owned();
    let html_bytes = read_bounded_bytes(
        entry,
        &entry_name,
        limits.max_entry_bytes,
        remaining_total,
        limits.max_total_bytes,
    )?;
    Ok(String::from_utf8_lossy(&html_bytes).into_owned())
}

/// 数値エントリを含むローカル ZIP（入れ子 ZIP 対応）を安全に展開し、`(episode_key, 本文テキスト)` を昇順で返す。
pub fn extract_nested_episode_zip(
    archive_bytes: &[u8],
    limits: &ArchiveImportLimits,
    metadata_element_id: Option<&str>,
) -> Result<Vec<(u32, String)>, NovelArchiveError> {
    let mut archive = ZipArchive::new(Cursor::new(archive_bytes))
        .map_err(|e| NovelArchiveError::Zip(e.to_string()))?;

    if archive.len() > limits.max_entries {
        return Err(NovelArchiveError::TooManyEntries {
            actual: archive.len(),
            max: limits.max_entries,
        });
    }

    let mut remaining_total = limits.max_total_bytes;
    let mut episodes = Vec::new();
    let mut seen_episodes = HashSet::new();

    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| NovelArchiveError::Zip(format!("entry[{i}]: {e}")))?;
        if entry.is_dir() {
            continue;
        }
        let raw_name = entry
            .name()
            .map_err(|e| NovelArchiveError::Zip(format!("entry[{i}]: {e}")))?;
        let clean = validate_entry_path(&raw_name)?.to_string();
        let Ok(ep_no) = clean.parse::<u32>() else {
            continue;
        };
        if !seen_episodes.insert(ep_no) {
            return Err(NovelArchiveError::DuplicateEpisode { episode: ep_no });
        }

        let raw = read_bounded_bytes(
            entry,
            &clean,
            limits.max_entry_bytes,
            &mut remaining_total,
            limits.max_total_bytes,
        )?;
        let html = extract_nested_html(&raw, &clean, limits, &mut remaining_total)?;
        let body = extract_episode_body_from_html(&html, metadata_element_id);
        if !body.trim().is_empty() {
            episodes.push((ep_no, body));
        }
    }

    episodes.sort_by_key(|(no, _)| *no);
    Ok(episodes)
}

/// タイトル・出典 URL（`https://` のみ採用）・話数順本文から EPUB3 バイト列を生成する。
pub fn build_archive_epub3_bytes(
    title: &str,
    author: &str,
    source_url: Option<&str>,
    episodes: &[(u32, String)],
    direction: WritingDirection,
) -> Result<Vec<u8>, NovelArchiveError> {
    if episodes.is_empty() {
        return Err(NovelArchiveError::EmptyEpisodes);
    }

    let chapters: Vec<NovelChapter> = episodes
        .iter()
        .map(|(no, body)| NovelChapter {
            title: format!("第{no}話"),
            body_text: body.clone(),
        })
        .collect();

    build_archive_epub3_from_chapters(title, author, source_url, &chapters, direction)
}

/// 話タイトルを明示指定して EPUB3 バイト列を生成する。
pub fn build_archive_epub3_from_chapters(
    title: &str,
    author: &str,
    source_url: Option<&str>,
    chapters: &[NovelChapter],
    direction: WritingDirection,
) -> Result<Vec<u8>, NovelArchiveError> {
    if chapters.is_empty() {
        return Err(NovelArchiveError::EmptyEpisodes);
    }

    let valid_source = source_url
        .map(str::trim)
        .filter(|u| u.starts_with("https://"))
        .map(ToOwned::to_owned);

    let meta = NovelMetadata {
        title: title.trim().to_string(),
        author: author.trim().to_string(),
        language: "ja".to_string(),
        identifier: String::new(),
        source_url: valid_source,
        direction,
    };

    Ok(build_epub3_bytes(&meta, chapters)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::epub::EpubBook;
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut writer = ZipWriter::new(&mut cursor);
            let options =
                SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            for (name, data) in entries {
                writer.start_file(*name, options).expect("start_file");
                writer.write_all(data).expect("write_all");
            }
            writer.finish().expect("finish");
        }
        cursor.into_inner()
    }

    #[test]
    fn parse_novel_catalog_csv_handles_bom_crlf_and_quotes() {
        let csv = "\u{feff}タイトル,URL,フォルダ,ページ数,未読件数\r\n\"作品, \"\"壱\"\"\",https://example.com/1,お気に入り,12,3\r\n作品弐,https://example.com/2,,5,0\r\n";
        let rows = parse_novel_catalog_csv(csv).expect("valid csv");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].title, "作品, \"壱\"");
        assert_eq!(rows[0].folder, "お気に入り");
        assert_eq!(rows[0].page_count, 12);
        assert_eq!(rows[0].unread_count, 3);
        assert_eq!(rows[1].folder, "");
        assert_eq!(rows[1].page_count, 5);
    }

    #[test]
    fn parse_novel_catalog_csv_rejects_bad_header_and_number() {
        let bad_header = "title,url,folder,pages,unread\n";
        assert!(matches!(
            parse_novel_catalog_csv(bad_header),
            Err(NovelArchiveError::InvalidHeader(_))
        ));

        let bad_num = "タイトル,URL,フォルダ,ページ数,未読件数\nA,https://example.com,F,abc,0\n";
        assert!(matches!(
            parse_novel_catalog_csv(bad_num),
            Err(NovelArchiveError::InvalidNumber {
                line: 2,
                column: "ページ数",
                ..
            })
        ));
    }

    #[test]
    fn extract_episode_body_from_html_uses_configured_metadata_element() {
        let html = r#"<html><body><div id="novel_metadata">{"content":"一行目\n二行目"}</div><p>fallback</p></body></html>"#;
        assert_eq!(
            extract_episode_body_from_html(html, Some("novel_metadata")),
            "一行目\n二行目"
        );
        let fallback = extract_episode_body_from_html(html, None);
        assert!(fallback.contains("fallback"));
    }

    #[test]
    fn extract_episode_body_from_html_falls_back_to_html_text() {
        let html = r#"<html><body><script>alert(1)</script><p>本文テスト</p></body></html>"#;
        let body = extract_episode_body_from_html(html, Some("novel_metadata"));
        assert!(body.contains("本文テスト"));
        assert!(!body.contains("alert"));
    }

    #[test]
    fn extract_nested_episode_zip_unwraps_nested_zip_and_sorts() {
        let inner2 = make_zip(&[(
            "2",
            r#"<html><body><div id="novel_metadata">{"content":"第二話本文"}</div></body></html>"#
                .as_bytes(),
        )]);
        let inner1 = make_zip(&[(
            "1",
            r#"<html><body><p>第一話本文</p></body></html>"#.as_bytes(),
        )]);
        let outer = make_zip(&[("/2", &inner2), ("/1", &inner1)]);

        let episodes = extract_nested_episode_zip(
            &outer,
            &ArchiveImportLimits::default(),
            Some("novel_metadata"),
        )
        .expect("extract");
        assert_eq!(episodes.len(), 2);
        assert_eq!(episodes[0].0, 1);
        assert!(episodes[0].1.contains("第一話本文"));
        assert_eq!(episodes[1].0, 2);
        assert_eq!(episodes[1].1, "第二話本文");
    }

    #[test]
    fn extract_nested_episode_zip_rejects_path_traversal_and_limits() {
        let traversal = make_zip(&[("../evil", b"x")]);
        assert!(matches!(
            extract_nested_episode_zip(&traversal, &ArchiveImportLimits::default(), None),
            Err(NovelArchiveError::UnsafePath(_))
        ));

        let big = make_zip(&[("1", b"0123456789abcdef")]);
        let tiny_limits = ArchiveImportLimits {
            max_entries: 10,
            max_entry_bytes: 4,
            max_total_bytes: 100,
        };
        assert!(matches!(
            extract_nested_episode_zip(&big, &tiny_limits, None),
            Err(NovelArchiveError::EntryTooLarge { .. })
        ));
    }

    #[test]
    fn build_archive_epub3_bytes_roundtrips_with_epub_book() {
        let episodes = vec![
            (1, "｜吾輩《わがはい》は猫である。".to_string()),
            (2, "名前はまだ無い。".to_string()),
        ];
        let epub = build_archive_epub3_bytes(
            "テスト作品",
            "著者",
            Some("https://example.com/novel/1"),
            &episodes,
            WritingDirection::VerticalRtl,
        )
        .expect("build epub3");
        let book = EpubBook::open_owned(epub).expect("reopen epub3");
        assert_eq!(book.metadata().title.as_deref(), Some("テスト作品"));
        assert_eq!(book.chapters().len(), 2);
        let ch0 = book.chapter_html(0).expect("ch0");
        assert!(ch0.contains("<ruby>吾輩<rt>わがはい</rt></ruby>"));
    }

    #[test]
    fn parse_novel_catalog_csv_rejects_oversized_input() {
        let mut oversized = String::from("タイトル,URL,フォルダ,ページ数,未読件数\n");
        oversized.push_str(&"a".repeat(MAX_CATALOG_CSV_BYTES));
        assert!(matches!(
            parse_novel_catalog_csv(&oversized),
            Err(NovelArchiveError::CsvTooLarge {
                max: MAX_CATALOG_CSV_BYTES
            })
        ));
    }

    #[test]
    fn extract_nested_episode_zip_rejects_duplicate_episode_keys() {
        let dup = make_zip(&[
            ("1", b"<html><body><p>first</p></body></html>"),
            ("/1", b"<html><body><p>second</p></body></html>"),
        ]);
        assert!(matches!(
            extract_nested_episode_zip(&dup, &ArchiveImportLimits::default(), None),
            Err(NovelArchiveError::DuplicateEpisode { episode: 1 })
        ));
    }
}
