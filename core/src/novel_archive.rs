//! 汎用ローカル小説アーカイブ（カタログ CSV + 入れ子 ZIP）の取り込みモジュール。
//!
//! 外部通信は一切行わず、以下の pure Rust（native / wasm32 共通）処理のみを提供する:
//! 1. カタログ CSV（`タイトル,URL,フォルダ,ページ数,未読件数`）の厳密パース
//! 2. 入れ子 ZIP（数値エントリ → HTML または入れ子 ZIP 内 HTML）の安全展開と本文抽出
//! 3. `web_novel::build_epub3_bytes` への変換ブリッジ（fail-closed 上限・パス脱出拒否）

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{Cursor, Read};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use zip::ZipArchive;

use crate::sqlite_reader::SqliteDatabase;
use crate::web_novel::{
    NovelChapter, NovelMetadata, WebNovelError, WritingDirection, build_epub3_bytes,
    extract_text_from_local_html,
};

/// カタログ CSV の想定ヘッダ列名。
const EXPECTED_CSV_HEADERS: [&str; 5] = ["タイトル", "URL", "フォルダ", "ページ数", "未読件数"];

/// カタログ CSV 入力の最大バイト数（16 MiB、fail-closed 上限）。
pub const MAX_CATALOG_CSV_BYTES: usize = 16 * 1024 * 1024;

/// WebNovelReader バックアップ JSON 入力の最大バイト数（16 MiB、fail-closed 上限）。
pub const MAX_BACKUP_JSON_BYTES: usize = 16 * 1024 * 1024;

/// WebNovelReader バックアップ ZIP 入力の最大バイト数（64 MiB、fail-closed 上限）。
pub const MAX_BACKUP_ZIP_BYTES: usize = 64 * 1024 * 1024;

/// 1 回のバックアップ取り込みで許容する最大作品数。
pub const MAX_BACKUP_BOOKS: usize = 500;

/// 1 作品あたりの最大章数。
pub const MAX_BACKUP_CHAPTERS_PER_BOOK: usize = 5_000;

/// UI 通知用に保持するエラー要約の最大件数。
const MAX_BACKUP_ERRORS_REPORTED: usize = 20;

/// 安定ソースキーに含めるメタデータ断片の最大文字数。
const MAX_STABLE_KEY_COMPONENT_CHARS: usize = 160;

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
    #[error("JSON のサイズが上限 ({max} bytes) を超えています")]
    JsonTooLarge { max: usize },
    #[error("ZIP のサイズが上限 ({max} bytes) を超えています")]
    ZipTooLarge { max: usize },
    #[error("JSON の解析に失敗しました: {0}")]
    InvalidJson(String),
    #[error("取り込み対象の作品数が上限 ({max}) を超えています: {actual}")]
    TooManyBooks { actual: usize, max: usize },
    #[error("データベースの解析に失敗しました: {0}")]
    InvalidDatabase(String),
    #[error("EPUB3 生成に失敗しました: {0}")]
    EpubBuild(#[from] WebNovelError),
}

/// WebNovelReader バックアップから取り込んだ 1 作品分のデータ。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportedBackupBook {
    pub title: String,
    pub author: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    /// 同じ作品を再取り込みした際に同一性を保つための安定キー。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stable_source_key: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub favorite: bool,
    #[serde(default)]
    pub progress_percent: u8,
    #[serde(default)]
    pub chapter_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub epub_bytes: Option<Vec<u8>>,
}

/// WebNovelReader バックアップ取り込み結果のサマリ。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupImportReport {
    pub books: Vec<ImportedBackupBook>,
    pub failed_count: usize,
    pub errors: Vec<String>,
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

fn extract_episode_metadata_content(
    html: &str,
    metadata_element_id: Option<&str>,
) -> Option<String> {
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
                        return Some(normalized);
                    }
                }
            }
        }
    }
    None
}

fn looks_like_toc_page_html(html: &str) -> bool {
    let lower = html.to_ascii_lowercase();
    if lower.contains("p-eplist") || lower.contains("index_box") {
        return true;
    }
    let text = extract_text_from_local_html(html);
    text.lines().filter(|line| line.contains("改：")).count() >= 2
}

fn looks_like_toc_text(body: &str) -> bool {
    body.lines().filter(|line| line.contains("改：")).count() >= 2
}

fn extract_episode_body_skipping_toc(
    html: &str,
    metadata_element_id: Option<&str>,
) -> Option<String> {
    if let Some(content) = extract_episode_metadata_content(html, metadata_element_id) {
        return Some(content);
    }
    if looks_like_toc_page_html(html) {
        return None;
    }
    let body = extract_text_from_local_html(html);
    (!body.trim().is_empty()).then_some(body)
}

/// HTML からエピソード本文を抽出する。
///
/// `metadata_element_id` が指定された場合、該当 ID を持つ要素内の JSON（`"content"` キー）を
/// 優先抽出し、見つからないか解析不能な場合は通常のローカル HTML テキスト抽出へフォールバックする。
pub fn extract_episode_body_from_html(html: &str, metadata_element_id: Option<&str>) -> String {
    if let Some(content) = extract_episode_metadata_content(html, metadata_element_id) {
        return content;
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
        if let Some(body) = extract_episode_body_skipping_toc(&html, metadata_element_id) {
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

fn push_bounded_error(errors: &mut Vec<String>, message: String) {
    if errors.len() < MAX_BACKUP_ERRORS_REPORTED {
        errors.push(message);
    }
}

fn first_non_empty_str<'a>(
    map: &'a serde_json::Map<String, Value>,
    keys: &[&str],
) -> Option<&'a str> {
    for key in keys {
        if let Some(val) = map.get(*key).and_then(Value::as_str) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Some(trimmed);
            }
        }
    }
    None
}

fn stable_key_component(raw: &str) -> String {
    raw.trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_STABLE_KEY_COMPONENT_CHARS)
        .collect()
}

fn stable_source_key_for_url(url: &str) -> Option<String> {
    let trimmed = url.trim();
    (!trimmed.is_empty()).then(|| format!("url:{trimmed}"))
}

fn json_backup_stable_source_key(
    map: &serde_json::Map<String, Value>,
    title: &str,
    author: &str,
    source_url: Option<&str>,
) -> Option<String> {
    for key in ["id", "_id", "bookId", "novelId"] {
        let Some(value) = map.get(key) else {
            continue;
        };
        let raw_id = match value {
            Value::String(text) => text.trim().to_string(),
            Value::Number(number) if number.is_i64() || number.is_u64() => number.to_string(),
            _ => continue,
        };
        if !raw_id.is_empty() {
            return Some(format!("json:{}", stable_key_component(&raw_id)));
        }
    }
    if let Some(url) = source_url.and_then(stable_source_key_for_url) {
        return Some(url);
    }
    let title_part = stable_key_component(title);
    if title_part.is_empty() {
        return None;
    }
    let author_part = stable_key_component(author);
    Some(format!("json:title:{title_part}|{author_part}"))
}

fn collect_backup_tags(map: &serde_json::Map<String, Value>) -> Vec<String> {
    let mut tags = Vec::new();
    let mut push_unique = |raw: &str| {
        let trimmed = raw.trim();
        if !trimmed.is_empty()
            && trimmed.chars().count() <= 64
            && !tags.iter().any(|t| t == trimmed)
        {
            tags.push(trimmed.to_string());
        }
    };

    if let Some(arr) = map.get("tags").and_then(Value::as_array) {
        for item in arr {
            if let Some(tag) = item.as_str() {
                push_unique(tag);
            }
        }
    }
    for key in ["folder", "category", "folderName"] {
        if let Some(folder) = map.get(key).and_then(Value::as_str) {
            push_unique(folder);
        }
    }
    tags
}

fn extract_backup_progress(map: &serde_json::Map<String, Value>) -> u8 {
    for key in [
        "progressPercent",
        "progress_percent",
        "progress",
        "readProgress",
    ] {
        if let Some(num) = map.get(key).and_then(Value::as_f64)
            && num.is_finite()
        {
            let pct = if (0.0..=1.0).contains(&num) && num > 0.0 && num < 1.0 {
                (num * 100.0).round()
            } else {
                num.round()
            };
            return pct.clamp(0.0, 100.0) as u8;
        }
    }
    let page_count = map
        .get("pageCount")
        .or_else(|| map.get("page_count"))
        .or_else(|| map.get("totalChapters"))
        .and_then(Value::as_u64);
    if let Some(total) = page_count
        && total > 0
    {
        if let Some(unread) = map
            .get("unreadCount")
            .or_else(|| map.get("unread_count"))
            .and_then(Value::as_u64)
        {
            let read = total.saturating_sub(unread.min(total));
            return ((read * 100) / total).min(100) as u8;
        }
        if let Some(current) = map
            .get("currentPage")
            .or_else(|| map.get("currentChapter"))
            .and_then(Value::as_u64)
        {
            return ((current.min(total) * 100) / total).min(100) as u8;
        }
    }
    0
}

fn extract_backup_chapters(
    map: &serde_json::Map<String, Value>,
) -> Result<Vec<NovelChapter>, String> {
    let list_opt = map
        .get("chapters")
        .or_else(|| map.get("episodes"))
        .or_else(|| map.get("pages"))
        .and_then(Value::as_array);

    if let Some(items) = list_opt {
        if items.len() > MAX_BACKUP_CHAPTERS_PER_BOOK {
            return Err(format!(
                "章数が上限 ({MAX_BACKUP_CHAPTERS_PER_BOOK}) を超えています"
            ));
        }
        let mut chapters = Vec::new();
        for (idx, item) in items.iter().enumerate() {
            let fallback_title = format!("第{}話", idx + 1);
            match item {
                Value::String(text) => {
                    let body = text.trim();
                    if !body.is_empty() {
                        chapters.push(NovelChapter {
                            title: fallback_title,
                            body_text: body.to_string(),
                        });
                    }
                }
                Value::Object(ch_map) => {
                    let ch_title =
                        first_non_empty_str(ch_map, &["title", "subtitle", "name", "heading"])
                            .unwrap_or(&fallback_title)
                            .to_string();
                    let raw_body =
                        first_non_empty_str(ch_map, &["body", "content", "text", "html"])
                            .unwrap_or("");
                    if raw_body.is_empty() {
                        continue;
                    }
                    let body_text = if raw_body.contains('<') && raw_body.contains('>') {
                        extract_episode_body_from_html(raw_body, Some("novel_metadata"))
                    } else {
                        raw_body.to_string()
                    };
                    if !body_text.trim().is_empty() {
                        chapters.push(NovelChapter {
                            title: ch_title,
                            body_text,
                        });
                    }
                }
                _ => {}
            }
        }
        return Ok(chapters);
    }

    if let Some(raw_body) = first_non_empty_str(map, &["body", "content", "text"]) {
        let body_text = if raw_body.contains('<') && raw_body.contains('>') {
            extract_episode_body_from_html(raw_body, Some("novel_metadata"))
        } else {
            raw_body.to_string()
        };
        if !body_text.trim().is_empty() {
            return Ok(vec![NovelChapter {
                title: "第1話".to_string(),
                body_text,
            }]);
        }
    }

    Ok(Vec::new())
}

fn parse_single_backup_book(
    value: &Value,
    direction: WritingDirection,
) -> Result<ImportedBackupBook, String> {
    let Some(map) = value.as_object() else {
        return Err("作品エントリがオブジェクトではありません".to_string());
    };
    let Some(title) = first_non_empty_str(map, &["title", "name", "bookTitle"]) else {
        return Err("タイトルが空の作品をスキップしました".to_string());
    };
    let author = first_non_empty_str(map, &["author", "writer", "creator"])
        .unwrap_or("")
        .to_string();
    let source_url = first_non_empty_str(map, &["sourceUrl", "source_url", "url"])
        .filter(|u| u.starts_with("https://"))
        .map(ToOwned::to_owned);
    let stable_source_key =
        json_backup_stable_source_key(map, title, &author, source_url.as_deref());
    let tags = collect_backup_tags(map);
    let favorite = map
        .get("favorite")
        .or_else(|| map.get("isFavorite"))
        .or_else(|| map.get("bookmarked"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let progress_percent = extract_backup_progress(map);
    let chapters = extract_backup_chapters(map)?;
    let chapter_count = if !chapters.is_empty() {
        chapters.len()
    } else {
        map.get("pageCount")
            .or_else(|| map.get("page_count"))
            .or_else(|| map.get("chapterCount"))
            .and_then(Value::as_u64)
            .and_then(|v| usize::try_from(v).ok())
            .unwrap_or(0)
    };
    let epub_bytes = if chapters.is_empty() {
        None
    } else {
        let bytes = build_archive_epub3_from_chapters(
            title,
            &author,
            source_url.as_deref(),
            &chapters,
            direction,
        )
        .map_err(|_| "EPUB3 生成に失敗しました".to_string())?;
        Some(bytes)
    };

    Ok(ImportedBackupBook {
        title: title.to_string(),
        author,
        source_url,
        stable_source_key,
        tags,
        favorite,
        progress_percent,
        chapter_count,
        epub_bytes,
    })
}

/// バックアップ入力の許容サイズ上限に応じて ZIP 展開上限をスケーリングする。
///
/// `max_bytes` が `None`（無制限）の場合でも `max_entries` とパス検証は維持し、
/// 構造的安全性（パストラバーサル拒否・エントリ数制限）を保つ。
fn archive_limits_for_backup_max_bytes(max_bytes: Option<usize>) -> ArchiveImportLimits {
    let default = ArchiveImportLimits::default();
    match max_bytes {
        Some(limit) => {
            let scaled = (limit as u64).saturating_mul(4);
            ArchiveImportLimits {
                max_entries: default.max_entries,
                max_entry_bytes: scaled.max(default.max_entry_bytes),
                max_total_bytes: scaled.max(default.max_total_bytes),
            }
        }
        None => ArchiveImportLimits {
            max_entries: default.max_entries,
            max_entry_bytes: u64::MAX,
            max_total_bytes: u64::MAX,
        },
    }
}

/// WebNovelReader 互換 JSON バックアップを解析し、書籍データと EPUB3 バイト列を返す。
pub fn import_web_novel_backup_json(
    raw: &str,
    vertical: bool,
) -> Result<BackupImportReport, NovelArchiveError> {
    import_web_novel_backup_json_with_limit(raw, vertical, Some(MAX_BACKUP_JSON_BYTES))
}

/// 任意のサイズ上限を指定して WebNovelReader 互換 JSON バックアップを解析する。
///
/// `max_bytes` が `Some(limit)` の場合は `limit` バイト超過を拒否する。
/// `None` の場合はサイズ上限チェックを行わないが、構文・作品数・章数など構造的安全性チェックは維持する。
pub fn import_web_novel_backup_json_with_limit(
    raw: &str,
    vertical: bool,
    max_bytes: Option<usize>,
) -> Result<BackupImportReport, NovelArchiveError> {
    let mut session = BackupImportSession::from_json_str(raw, vertical, max_bytes)?;
    let mut report = BackupImportReport::default();
    while let Some(book) = session.next_book()? {
        report.books.push(book);
    }
    report.failed_count = session.failed_count();
    report.errors = session.errors().to_vec();
    Ok(report)
}

fn is_internal_metadata_json_path(clean_path: &str) -> bool {
    let lower = clean_path.to_ascii_lowercase();
    lower.starts_with("__webnovel__/") || lower.starts_with("__macosx/")
}

fn is_webnovel_db_path(clean_path: &str) -> bool {
    let lower = clean_path.to_ascii_lowercase();
    lower == "webnovel.db" || lower.ends_with("/webnovel.db")
}

fn parse_ep_data_archive_id(clean_path: &str) -> Option<i64> {
    let mut parts = clean_path.split('/');
    let first = parts.next()?;
    let second = parts.next()?;
    let third = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    if !first.eq_ignore_ascii_case("ep_data") || !third.to_ascii_lowercase().ends_with(".zip") {
        return None;
    }
    second.parse::<i64>().ok()
}

#[derive(Clone)]
struct WebNovelDbEpisode {
    id: i64,
    no: Option<i64>,
    order_no: Option<i64>,
    title: String,
    is_read: bool,
    is_visible: bool,
}

fn collect_db_tags(group_name: Option<&str>, raw_tags: Option<&str>) -> Vec<String> {
    let mut tags = Vec::new();
    let mut push_unique = |raw: &str| {
        let trimmed = raw.trim();
        if !trimmed.is_empty()
            && trimmed.chars().count() <= 64
            && !tags.iter().any(|t| t == trimmed)
        {
            tags.push(trimmed.to_string());
        }
    };

    if let Some(group) = group_name {
        push_unique(group);
    }
    if let Some(raw) = raw_tags {
        for part in raw.split(',') {
            push_unique(part);
        }
    }
    tags
}

struct WebNovelDbBookPlan {
    target_id: i64,
    title: String,
    author: String,
    source_url: Option<String>,
    tags: Vec<String>,
    active_episodes: Vec<WebNovelDbEpisode>,
    progress_percent: u8,
}

enum WebNovelDbPlanEntry {
    Book(Box<WebNovelDbBookPlan>),
    Failure(String),
}

fn parse_webnovel_reader_db_entries(
    db_bytes: &[u8],
) -> Result<Vec<WebNovelDbPlanEntry>, NovelArchiveError> {
    let db = SqliteDatabase::open(db_bytes)
        .map_err(|e| NovelArchiveError::InvalidDatabase(e.to_string()))?;
    let tables = db
        .list_tables()
        .map_err(|e| NovelArchiveError::InvalidDatabase(e.to_string()))?;

    let Some(fetch_target_table) = tables.get("fetch_target") else {
        return Err(NovelArchiveError::InvalidDatabase(
            "fetch_target テーブルが見つかりません".to_string(),
        ));
    };

    let target_rows = db
        .scan_table(fetch_target_table)
        .map_err(|e| NovelArchiveError::InvalidDatabase(e.to_string()))?;

    if target_rows.len() > MAX_BACKUP_BOOKS {
        return Err(NovelArchiveError::TooManyBooks {
            actual: target_rows.len(),
            max: MAX_BACKUP_BOOKS,
        });
    }

    let mut episodes_by_target: HashMap<i64, Vec<WebNovelDbEpisode>> = HashMap::new();
    if let Some(episode_table) = tables.get("episode") {
        let ep_rows = db
            .scan_table(episode_table)
            .map_err(|e| NovelArchiveError::InvalidDatabase(e.to_string()))?;
        for row in ep_rows {
            let Some(target_id) = episode_table.get_i64(&row, "fetch_target_id") else {
                continue;
            };
            let ep_id = episode_table.get_i64(&row, "_id").unwrap_or(row.rowid);
            let no = episode_table.get_i64(&row, "no");
            let order_no = episode_table.get_i64(&row, "order_no");
            let edit_title = episode_table
                .get_str(&row, "edit_title")
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let base_title = episode_table
                .get_str(&row, "title")
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let title = edit_title.or(base_title).unwrap_or("").to_string();
            let is_read = episode_table.get_i64(&row, "is_read").unwrap_or(0) != 0;
            let is_visible = episode_table.get_i64(&row, "is_visible").unwrap_or(1) != 0;

            episodes_by_target
                .entry(target_id)
                .or_default()
                .push(WebNovelDbEpisode {
                    id: ep_id,
                    no,
                    order_no,
                    title,
                    is_read,
                    is_visible,
                });
        }
    }

    for eps in episodes_by_target.values_mut() {
        eps.sort_by_key(|ep| {
            (
                ep.order_no.unwrap_or(i64::MAX),
                ep.no.unwrap_or(i64::MAX),
                ep.id,
            )
        });
    }

    let mut entries = Vec::with_capacity(target_rows.len());
    for row in target_rows {
        let target_id = fetch_target_table.get_i64(&row, "_id").unwrap_or(row.rowid);
        let title = fetch_target_table
            .get_str(&row, "title")
            .map(str::trim)
            .unwrap_or("");
        if title.is_empty() {
            entries.push(WebNovelDbPlanEntry::Failure(format!(
                "webnovel.db (id={target_id}): タイトルが空の作品をスキップしました"
            )));
            continue;
        }

        let author = fetch_target_table
            .get_str(&row, "user_name")
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        let source_url = fetch_target_table
            .get_str(&row, "url")
            .map(str::trim)
            .filter(|u| u.starts_with("https://"))
            .map(ToOwned::to_owned);
        let group_name = fetch_target_table.get_str(&row, "group_name");
        let raw_tags = fetch_target_table.get_str(&row, "tags");
        let tags = collect_db_tags(group_name, raw_tags);
        let unread_opt = fetch_target_table
            .get_i64(&row, "unread")
            .and_then(|v| u64::try_from(v).ok());

        let db_episodes = episodes_by_target.remove(&target_id).unwrap_or_default();
        let visible_episodes: Vec<&WebNovelDbEpisode> =
            db_episodes.iter().filter(|ep| ep.is_visible).collect();
        let active_episodes: Vec<&WebNovelDbEpisode> = if visible_episodes.is_empty() {
            db_episodes.iter().collect()
        } else {
            visible_episodes
        };

        let total_for_progress = active_episodes.len();
        let read_count = active_episodes.iter().filter(|ep| ep.is_read).count();
        let progress_percent = if read_count > 0 {
            read_count
                .saturating_mul(100)
                .checked_div(total_for_progress)
                .unwrap_or(0)
                .min(100) as u8
        } else if let Some(unread) = unread_opt {
            let total_u64 = total_for_progress as u64;
            total_u64
                .saturating_sub(unread)
                .saturating_mul(100)
                .checked_div(total_u64)
                .unwrap_or(0)
                .min(100) as u8
        } else {
            0
        };

        let active_episodes: Vec<WebNovelDbEpisode> =
            active_episodes.into_iter().cloned().collect();

        entries.push(WebNovelDbPlanEntry::Book(Box::new(WebNovelDbBookPlan {
            target_id,
            title: title.to_string(),
            author,
            source_url,
            tags,
            active_episodes,
            progress_percent,
        })));
    }

    Ok(entries)
}

fn build_db_book_from_plan(
    plan: WebNovelDbBookPlan,
    ep_zip_bytes: Option<Vec<u8>>,
    limits: &ArchiveImportLimits,
    direction: WritingDirection,
) -> Result<ImportedBackupBook, String> {
    let target_id = plan.target_id;
    let extracted_result = if let Some(ep_zip_bytes) = ep_zip_bytes {
        let result = extract_nested_episode_zip(&ep_zip_bytes, limits, Some("novel_metadata"));
        drop(ep_zip_bytes);
        Some(result)
    } else {
        None
    };

    let mut chapters = Vec::new();
    if let Some(result) = extracted_result {
        match result {
            Ok(extracted) => {
                let mut body_by_id: HashMap<i64, String> = extracted
                    .into_iter()
                    .map(|(k, v)| (i64::from(k), v))
                    .collect();

                if !plan.active_episodes.is_empty() {
                    for (idx, ep) in plan.active_episodes.iter().enumerate() {
                        if let Some(body) = body_by_id.remove(&ep.id) {
                            let ch_title = if ep.title.is_empty() {
                                format!("第{}話", idx + 1)
                            } else {
                                ep.title.clone()
                            };
                            chapters.push(NovelChapter {
                                title: ch_title,
                                body_text: body,
                            });
                        }
                    }
                }

                if !body_by_id.is_empty() {
                    let mut leftover: Vec<(i64, String)> = body_by_id.into_iter().collect();
                    leftover.sort_by_key(|(id, _)| *id);
                    for (_, body) in leftover {
                        if looks_like_toc_text(&body) {
                            continue;
                        }
                        let ch_no = chapters.len() + 1;
                        chapters.push(NovelChapter {
                            title: format!("第{ch_no}話"),
                            body_text: body,
                        });
                    }
                }
            }
            Err(err) => {
                return Err(format!("ep_data/{target_id}/all.zip: {err}"));
            }
        }
    }

    if chapters.len() > MAX_BACKUP_CHAPTERS_PER_BOOK {
        return Err(format!(
            "ep_data/{target_id}/all.zip: 章数が上限 ({MAX_BACKUP_CHAPTERS_PER_BOOK}) を超えています"
        ));
    }

    let chapter_count = if !chapters.is_empty() {
        chapters.len()
    } else {
        plan.active_episodes.len()
    };

    let epub_bytes = if chapters.is_empty() {
        None
    } else {
        match build_archive_epub3_from_chapters(
            &plan.title,
            &plan.author,
            plan.source_url.as_deref(),
            &chapters,
            direction,
        ) {
            Ok(bytes) => Some(bytes),
            Err(_) => {
                return Err(format!(
                    "webnovel.db (id={target_id}): EPUB3 生成に失敗しました"
                ));
            }
        }
    };

    Ok(ImportedBackupBook {
        title: plan.title,
        author: plan.author,
        source_url: plan.source_url,
        stable_source_key: Some(format!("db:{target_id}")),
        tags: plan.tags,
        favorite: false,
        progress_percent: plan.progress_percent,
        chapter_count,
        epub_bytes,
    })
}

fn record_backup_failure(failed_count: &mut usize, errors: &mut Vec<String>, message: String) {
    *failed_count += 1;
    push_bounded_error(errors, message);
}

fn parse_json_backup_items(raw: &str) -> Result<Vec<Value>, NovelArchiveError> {
    let parsed: Value = serde_json::from_str(raw)
        .map_err(|_| NovelArchiveError::InvalidJson("JSON 構文が不正です".to_string()))?;

    let items: Vec<Value> = match parsed {
        Value::Array(arr) => arr,
        Value::Object(mut map) => {
            let list_key = ["novels", "books", "items", "library"]
                .into_iter()
                .find(|key| map.get(*key).is_some_and(|value| value.is_array()));
            if let Some(key) = list_key {
                match map.remove(key) {
                    Some(Value::Array(arr)) => arr,
                    _ => {
                        return Err(NovelArchiveError::InvalidJson(
                            "作品一覧（novels / books / items）が見つかりません".to_string(),
                        ));
                    }
                }
            } else if map.contains_key("title")
                || map.contains_key("name")
                || map.contains_key("bookTitle")
            {
                vec![Value::Object(map)]
            } else {
                return Err(NovelArchiveError::InvalidJson(
                    "作品一覧（novels / books / items）が見つかりません".to_string(),
                ));
            }
        }
        _ => {
            return Err(NovelArchiveError::InvalidJson(
                "JSON のルートは配列またはオブジェクトである必要があります".to_string(),
            ));
        }
    };

    if items.len() > MAX_BACKUP_BOOKS {
        return Err(NovelArchiveError::TooManyBooks {
            actual: items.len(),
            max: MAX_BACKUP_BOOKS,
        });
    }
    Ok(items)
}

enum BackupWork {
    ImmediateFailure(String),
    JsonItem(Value),
    CsvRow { name: String, row: NovelCatalogRow },
    DbBook(Box<WebNovelDbBookPlan>),
    EpDataFallback { target_id: i64, entry_index: usize },
    NumericEntries,
}

enum WorkOutcome {
    Book(ImportedBackupBook),
    Failed(String),
    Skipped,
}

/// バックアップを取り込み単位（1 冊ごと）に分割して返すセッション。
///
/// `next_book` は 1 冊分だけ EPUB3 を生成して返すため、呼び出し側は
/// 1 冊ごとにイベントループへ譲り、IndexedDB へ保存してバイト列を解放できる。
pub struct BackupImportSession {
    archive: Option<ZipArchive<Cursor<Vec<u8>>>>,
    remaining_total: u64,
    ep_data_by_target: HashMap<i64, usize>,
    numeric_entries: Vec<(usize, String)>,
    fallback_title: String,
    direction: WritingDirection,
    limits: ArchiveImportLimits,
    work: VecDeque<BackupWork>,
    total_books: usize,
    processed_books: usize,
    successful_books: usize,
    failed_count: usize,
    errors: Vec<String>,
    reject_empty: bool,
    finished: bool,
}

impl BackupImportSession {
    /// JSON バックアップから 1 冊ずつ取り込むセッションを作る。
    pub fn from_json_str(
        raw: &str,
        vertical: bool,
        max_bytes: Option<usize>,
    ) -> Result<Self, NovelArchiveError> {
        if let Some(limit) = max_bytes
            && raw.len() > limit
        {
            return Err(NovelArchiveError::JsonTooLarge { max: limit });
        }
        let items = parse_json_backup_items(raw)?;
        let total_books = items.len();
        let work = items.into_iter().map(BackupWork::JsonItem).collect();
        Ok(Self {
            archive: None,
            remaining_total: u64::MAX,
            ep_data_by_target: HashMap::new(),
            numeric_entries: Vec::new(),
            fallback_title: String::new(),
            direction: writing_direction(vertical),
            limits: ArchiveImportLimits::default(),
            work,
            total_books,
            processed_books: 0,
            successful_books: 0,
            failed_count: 0,
            errors: Vec::new(),
            reject_empty: false,
            finished: false,
        })
    }

    /// ZIP バックアップから 1 冊ずつ取り込むセッションを作る。
    pub fn from_zip_bytes(
        bytes: Vec<u8>,
        fallback_title: &str,
        vertical: bool,
        max_bytes: Option<usize>,
    ) -> Result<Self, NovelArchiveError> {
        if let Some(limit) = max_bytes
            && bytes.len() > limit
        {
            return Err(NovelArchiveError::ZipTooLarge { max: limit });
        }

        let limits = archive_limits_for_backup_max_bytes(max_bytes);
        let inner_json_limit =
            max_bytes.map(|limit| limit.saturating_mul(4).max(MAX_BACKUP_JSON_BYTES));
        let direction = writing_direction(vertical);

        let mut archive = ZipArchive::new(Cursor::new(bytes))
            .map_err(|e| NovelArchiveError::Zip(e.to_string()))?;
        if archive.len() > limits.max_entries {
            return Err(NovelArchiveError::TooManyEntries {
                actual: archive.len(),
                max: limits.max_entries,
            });
        }

        let mut remaining_total = limits.max_total_bytes;
        let mut declared_total: u64 = 0;
        let mut db_bytes: Option<Vec<u8>> = None;
        let mut ep_data_by_target: HashMap<i64, usize> = HashMap::new();
        let mut json_payloads: Vec<(String, Vec<u8>)> = Vec::new();
        let mut csv_payloads: Vec<(String, Vec<u8>)> = Vec::new();
        let mut numeric_entries: Vec<(usize, String)> = Vec::new();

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
            if clean.parse::<u32>().is_ok() {
                numeric_entries.push((i, clean));
                continue;
            }
            if is_internal_metadata_json_path(&clean) {
                continue;
            }

            let lower = clean.to_ascii_lowercase();
            let is_db = is_webnovel_db_path(&clean);
            let ep_data_id = parse_ep_data_archive_id(&clean);
            let is_json = lower.ends_with(".json");
            let is_csv = lower.ends_with(".csv");
            if is_db || ep_data_id.is_some() || is_json || is_csv {
                let declared = entry.size();
                if declared > limits.max_entry_bytes {
                    return Err(NovelArchiveError::EntryTooLarge {
                        name: clean,
                        max: limits.max_entry_bytes,
                    });
                }
                declared_total = declared_total.saturating_add(declared);
                if declared_total > limits.max_total_bytes {
                    return Err(NovelArchiveError::TotalTooLarge {
                        max: limits.max_total_bytes,
                    });
                }
            }

            if is_db {
                let data = read_bounded_bytes(
                    entry,
                    &clean,
                    limits.max_entry_bytes,
                    &mut remaining_total,
                    limits.max_total_bytes,
                )?;
                db_bytes = Some(data);
                continue;
            }
            if let Some(target_id) = ep_data_id {
                ep_data_by_target.insert(target_id, i);
                continue;
            }
            if is_json {
                let data = read_bounded_bytes(
                    entry,
                    &clean,
                    limits.max_entry_bytes,
                    &mut remaining_total,
                    limits.max_total_bytes,
                )?;
                json_payloads.push((clean, data));
            } else if is_csv {
                let data = read_bounded_bytes(
                    entry,
                    &clean,
                    limits.max_entry_bytes,
                    &mut remaining_total,
                    limits.max_total_bytes,
                )?;
                csv_payloads.push((clean, data));
            }
        }

        let mut work = VecDeque::new();
        if let Some(db_bytes) = db_bytes {
            let entries = parse_webnovel_reader_db_entries(&db_bytes)?;
            for entry in entries {
                match entry {
                    WebNovelDbPlanEntry::Book(plan) => work.push_back(BackupWork::DbBook(plan)),
                    WebNovelDbPlanEntry::Failure(message) => {
                        work.push_back(BackupWork::ImmediateFailure(message));
                    }
                }
            }
        } else if !ep_data_by_target.is_empty() {
            if ep_data_by_target.len() > MAX_BACKUP_BOOKS {
                return Err(NovelArchiveError::TooManyBooks {
                    actual: ep_data_by_target.len(),
                    max: MAX_BACKUP_BOOKS,
                });
            }
            let mut sorted: Vec<(i64, usize)> = ep_data_by_target
                .iter()
                .map(|(target_id, entry_index)| (*target_id, *entry_index))
                .collect();
            sorted.sort_by_key(|(target_id, _)| *target_id);
            for (target_id, entry_index) in sorted {
                work.push_back(BackupWork::EpDataFallback {
                    target_id,
                    entry_index,
                });
            }
        }

        for (name, data) in json_payloads {
            if let Some(limit) = inner_json_limit
                && data.len() > limit
            {
                work.push_back(BackupWork::ImmediateFailure(format!(
                    "{name}: {}",
                    NovelArchiveError::JsonTooLarge { max: limit }
                )));
                continue;
            }
            let Ok(text) = std::str::from_utf8(&data) else {
                work.push_back(BackupWork::ImmediateFailure(format!(
                    "{name}: UTF-8 として読み取れません"
                )));
                continue;
            };
            match parse_json_backup_items(text) {
                Ok(items) => {
                    for item in items {
                        work.push_back(BackupWork::JsonItem(item));
                    }
                }
                Err(err) => {
                    work.push_back(BackupWork::ImmediateFailure(format!("{name}: {err}")));
                }
            }
        }

        for (name, data) in csv_payloads {
            let Ok(text) = std::str::from_utf8(&data) else {
                work.push_back(BackupWork::ImmediateFailure(format!(
                    "{name}: UTF-8 として読み取れません"
                )));
                continue;
            };
            match parse_novel_catalog_csv(text) {
                Ok(rows) => {
                    if rows.len() > MAX_BACKUP_BOOKS {
                        return Err(NovelArchiveError::TooManyBooks {
                            actual: rows.len(),
                            max: MAX_BACKUP_BOOKS,
                        });
                    }
                    for row in rows {
                        work.push_back(BackupWork::CsvRow {
                            name: name.clone(),
                            row,
                        });
                    }
                }
                Err(err) => {
                    work.push_back(BackupWork::ImmediateFailure(format!("{name}: {err}")));
                }
            }
        }

        if !numeric_entries.is_empty() {
            work.push_back(BackupWork::NumericEntries);
        }

        let total_books = work.len();
        let archive_needed = !numeric_entries.is_empty()
            || work.iter().any(|item| match item {
                BackupWork::EpDataFallback { .. } => true,
                BackupWork::DbBook(plan) => ep_data_by_target.contains_key(&plan.target_id),
                _ => false,
            });
        Ok(Self {
            archive: if archive_needed { Some(archive) } else { None },
            remaining_total,
            ep_data_by_target,
            numeric_entries,
            fallback_title: fallback_title.to_string(),
            direction,
            limits,
            work,
            total_books,
            processed_books: 0,
            successful_books: 0,
            failed_count: 0,
            errors: Vec::new(),
            reject_empty: true,
            finished: false,
        })
    }

    /// 取り込み対象として計画された冊数（失敗分を含む）を返す。
    pub fn total_books(&self) -> usize {
        self.total_books
    }

    /// これまでに処理した冊数（成功・失敗を含む）を返す。
    pub fn processed_books(&self) -> usize {
        self.processed_books
    }

    /// 失敗した冊数・ペイロード数を返す。
    pub fn failed_count(&self) -> usize {
        self.failed_count
    }

    /// 失敗理由の要約（上限件数）を返す。
    pub fn errors(&self) -> &[String] {
        &self.errors
    }

    /// 次の 1 冊を取り込む。全件処理済みなら `Ok(None)` を返す。
    pub fn next_book(&mut self) -> Result<Option<ImportedBackupBook>, NovelArchiveError> {
        if self.finished {
            return Ok(None);
        }
        while let Some(work) = self.work.pop_front() {
            self.processed_books = self.processed_books.saturating_add(1);
            match self.process_work(work)? {
                WorkOutcome::Book(book) => {
                    if self.successful_books >= MAX_BACKUP_BOOKS {
                        return Err(NovelArchiveError::TooManyBooks {
                            actual: self.successful_books.saturating_add(1),
                            max: MAX_BACKUP_BOOKS,
                        });
                    }
                    self.successful_books += 1;
                    return Ok(Some(book));
                }
                WorkOutcome::Failed(message) => {
                    record_backup_failure(&mut self.failed_count, &mut self.errors, message);
                }
                WorkOutcome::Skipped => {}
            }
        }
        self.finished = true;
        if self.reject_empty && self.successful_books == 0 && self.failed_count == 0 {
            return Err(NovelArchiveError::EmptyEpisodes);
        }
        Ok(None)
    }

    fn process_work(&mut self, work: BackupWork) -> Result<WorkOutcome, NovelArchiveError> {
        let limits = self.limits;
        let direction = self.direction;
        match work {
            BackupWork::ImmediateFailure(message) => Ok(WorkOutcome::Failed(message)),
            BackupWork::JsonItem(value) => match parse_single_backup_book(&value, direction) {
                Ok(book) => Ok(WorkOutcome::Book(book)),
                Err(reason) => Ok(WorkOutcome::Failed(reason)),
            },
            BackupWork::CsvRow { name, row } => {
                if row.title.trim().is_empty() {
                    return Ok(WorkOutcome::Failed(format!(
                        "{name}: タイトルが空の行をスキップしました"
                    )));
                }
                let tags = if row.folder.trim().is_empty() {
                    Vec::new()
                } else {
                    vec![row.folder.trim().to_string()]
                };
                let progress_percent = if row.page_count > 0 {
                    let read = row
                        .page_count
                        .saturating_sub(row.unread_count.min(row.page_count));
                    ((u64::from(read) * 100) / u64::from(row.page_count)).min(100) as u8
                } else {
                    0
                };
                let source_url = (!row.url.trim().is_empty()
                    && row.url.trim().starts_with("https://"))
                .then(|| row.url.trim().to_string());
                let stable_source_key = source_url
                    .as_deref()
                    .and_then(stable_source_key_for_url)
                    .or_else(|| {
                        let title_part = stable_key_component(&row.title);
                        (!title_part.is_empty()).then(|| {
                            format!(
                                "csv:title:{title_part}|{}",
                                stable_key_component(&row.folder)
                            )
                        })
                    });
                Ok(WorkOutcome::Book(ImportedBackupBook {
                    title: row.title,
                    author: String::new(),
                    source_url,
                    stable_source_key,
                    tags,
                    favorite: false,
                    progress_percent,
                    chapter_count: row.page_count as usize,
                    epub_bytes: None,
                }))
            }
            BackupWork::DbBook(plan) => {
                let ep_index = self.ep_data_by_target.get(&plan.target_id).copied();
                let ep_zip_bytes = match ep_index {
                    Some(index) => {
                        let Some(archive) = self.archive.as_mut() else {
                            return Err(NovelArchiveError::Zip(
                                "archive is unavailable".to_string(),
                            ));
                        };
                        Some(read_archive_entry_bounded(
                            archive,
                            index,
                            &mut self.remaining_total,
                            &limits,
                        )?)
                    }
                    None => None,
                };
                match build_db_book_from_plan(*plan, ep_zip_bytes, &limits, direction) {
                    Ok(book) => Ok(WorkOutcome::Book(book)),
                    Err(message) => Ok(WorkOutcome::Failed(message)),
                }
            }
            BackupWork::EpDataFallback {
                target_id,
                entry_index,
            } => {
                let extracted = {
                    let Some(archive) = self.archive.as_mut() else {
                        return Err(NovelArchiveError::Zip("archive is unavailable".to_string()));
                    };
                    let ep_zip_bytes = read_archive_entry_bounded(
                        archive,
                        entry_index,
                        &mut self.remaining_total,
                        &limits,
                    )?;
                    extract_nested_episode_zip(&ep_zip_bytes, &limits, Some("novel_metadata"))
                };
                match extracted {
                    Ok(episodes) if !episodes.is_empty() => {
                        let base_title = if self.fallback_title.trim().is_empty() {
                            "インポート小説"
                        } else {
                            self.fallback_title.trim()
                        };
                        let title = format!("{base_title} ({target_id})");
                        let epub_bytes =
                            build_archive_epub3_bytes(&title, "", None, &episodes, direction)?;
                        Ok(WorkOutcome::Book(ImportedBackupBook {
                            title,
                            author: String::new(),
                            source_url: None,
                            stable_source_key: Some(format!("ep_data:{target_id}")),
                            tags: vec!["WebNovelReader".to_string()],
                            favorite: false,
                            progress_percent: 0,
                            chapter_count: episodes.len(),
                            epub_bytes: Some(epub_bytes),
                        }))
                    }
                    Ok(_) => Ok(WorkOutcome::Skipped),
                    Err(err) => Ok(WorkOutcome::Failed(format!(
                        "ep_data/{target_id}/all.zip: {err}"
                    ))),
                }
            }
            BackupWork::NumericEntries => {
                let numeric_entries = self.numeric_entries.clone();
                let title = if self.fallback_title.trim().is_empty() {
                    "インポート小説"
                } else {
                    self.fallback_title.trim()
                }
                .to_string();
                let episodes = {
                    let Some(archive) = self.archive.as_mut() else {
                        return Err(NovelArchiveError::Zip("archive is unavailable".to_string()));
                    };
                    extract_numeric_entries_from_archive(archive, &numeric_entries, &limits)?
                };
                if episodes.is_empty() {
                    return Ok(WorkOutcome::Skipped);
                }
                let epub_bytes = build_archive_epub3_bytes(&title, "", None, &episodes, direction)?;
                Ok(WorkOutcome::Book(ImportedBackupBook {
                    title: title.clone(),
                    author: String::new(),
                    source_url: None,
                    stable_source_key: Some(format!("zip:title:{}", stable_key_component(&title))),
                    tags: vec!["WebNovelReader".to_string()],
                    favorite: false,
                    progress_percent: 0,
                    chapter_count: episodes.len(),
                    epub_bytes: Some(epub_bytes),
                }))
            }
        }
    }
}

fn writing_direction(vertical: bool) -> WritingDirection {
    if vertical {
        WritingDirection::VerticalRtl
    } else {
        WritingDirection::HorizontalLtr
    }
}

fn read_archive_entry_bounded(
    archive: &mut ZipArchive<Cursor<Vec<u8>>>,
    index: usize,
    remaining_total: &mut u64,
    limits: &ArchiveImportLimits,
) -> Result<Vec<u8>, NovelArchiveError> {
    let entry = archive
        .by_index(index)
        .map_err(|e| NovelArchiveError::Zip(format!("entry[{index}]: {e}")))?;
    let name = entry
        .name()
        .map_err(|e| NovelArchiveError::Zip(format!("entry[{index}]: {e}")))?
        .to_string();
    read_bounded_bytes(
        entry,
        &name,
        limits.max_entry_bytes,
        remaining_total,
        limits.max_total_bytes,
    )
}

fn extract_numeric_entries_from_archive(
    archive: &mut ZipArchive<Cursor<Vec<u8>>>,
    numeric_entries: &[(usize, String)],
    limits: &ArchiveImportLimits,
) -> Result<Vec<(u32, String)>, NovelArchiveError> {
    let mut remaining_total = limits.max_total_bytes;
    let mut episodes = Vec::new();
    let mut seen_episodes = HashSet::new();
    for (index, clean) in numeric_entries {
        let Ok(ep_no) = clean.parse::<u32>() else {
            continue;
        };
        if !seen_episodes.insert(ep_no) {
            return Err(NovelArchiveError::DuplicateEpisode { episode: ep_no });
        }
        let entry = archive
            .by_index(*index)
            .map_err(|e| NovelArchiveError::Zip(format!("entry[{index}]: {e}")))?;
        let raw = read_bounded_bytes(
            entry,
            clean,
            limits.max_entry_bytes,
            &mut remaining_total,
            limits.max_total_bytes,
        )?;
        let html = extract_nested_html(&raw, clean, limits, &mut remaining_total)?;
        if let Some(body) = extract_episode_body_skipping_toc(&html, Some("novel_metadata")) {
            episodes.push((ep_no, body));
        }
    }
    episodes.sort_by_key(|(no, _)| *no);
    Ok(episodes)
}

/// WebNovelReader 互換 ZIP バックアップを解析し、書籍データと EPUB3 バイト列を返す。
///
/// 以下の ZIP 構造を自動判別して処理する（fail-closed 上限・パス脱出拒否を適用）:
/// 1. WebNovelReader 実バックアップ形式（`webnovel.db` + `ep_data/<id>/all.zip`、`__webnovel__/` メタデータ除外）
/// 2. 入れ子 ZIP / 数値エピソード形式（`1`, `2`, ...）
/// 3. ZIP 内の `.json` バックアップファイル
/// 4. ZIP 内のカタログ `.csv`（`タイトル,URL,フォルダ,ページ数,未読件数`）
pub fn import_web_novel_backup_zip(
    bytes: &[u8],
    fallback_title: &str,
    vertical: bool,
) -> Result<BackupImportReport, NovelArchiveError> {
    import_web_novel_backup_zip_with_limit(
        bytes,
        fallback_title,
        vertical,
        Some(MAX_BACKUP_ZIP_BYTES),
    )
}

/// 任意のサイズ上限を指定して WebNovelReader 互換 ZIP バックアップを解析する。
///
/// `max_bytes` に連動して ZIP 展開上限（`ArchiveImportLimits` の `max_total_bytes` /
/// `max_entry_bytes`）および内包 JSON のサイズ上限をスケーリングする。
/// `None` の場合はサイズ制限を解除するが、パストラバーサル拒否・エントリ数制限など構造的安全性チェックは維持する。
pub fn import_web_novel_backup_zip_with_limit(
    bytes: &[u8],
    fallback_title: &str,
    vertical: bool,
    max_bytes: Option<usize>,
) -> Result<BackupImportReport, NovelArchiveError> {
    let mut session =
        BackupImportSession::from_zip_bytes(bytes.to_vec(), fallback_title, vertical, max_bytes)?;
    let mut report = BackupImportReport::default();
    while let Some(book) = session.next_book()? {
        report.books.push(book);
    }
    report.failed_count = session.failed_count();
    report.errors = session.errors().to_vec();
    Ok(report)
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
    fn extract_episode_body_from_html_prefers_known_body_container() {
        let html = r#"<html><body>
<header><nav>小説検索 ログイン</nav></header>
<div class="p-novel__body"><p>合成本文</p></div>
<footer>共通フッター</footer>
</body></html>"#;
        let via_archive = extract_episode_body_from_html(html, Some("novel_metadata"));
        assert_eq!(via_archive, "合成本文");
        let via_skip_toc = extract_episode_body_skipping_toc(html, Some("novel_metadata"));
        assert_eq!(via_skip_toc.as_deref(), Some("合成本文"));
    }

    #[test]
    fn extract_episode_body_from_html_strips_page_chrome_in_fallback() {
        let html = r#"<html><body>
<header><nav>小説検索 ログイン</nav></header>
<aside>広告</aside>
<main><p>合成エピソード本文</p></main>
<form><button>検索送信</button></form>
<noscript>JavaScript を有効に</noscript>
<footer>共通フッター</footer>
</body></html>"#;
        let via_archive = extract_episode_body_from_html(html, Some("novel_metadata"));
        assert_eq!(via_archive, "合成エピソード本文");
        let via_skip_toc = extract_episode_body_skipping_toc(html, Some("novel_metadata"));
        assert_eq!(via_skip_toc.as_deref(), Some("合成エピソード本文"));
        assert!(!via_archive.contains("小説検索"));
        assert!(!via_archive.contains("共通フッター"));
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
    fn extract_nested_episode_zip_skips_toc_page_entries() {
        let toc_with_markers = r#"<html><body>
            <div class="p-eplist">
                <a href="/work/1/">第1話</a>
                <a href="/work/2/">第2話</a>
            </div>
        </body></html>"#;
        let toc_with_timestamps = r#"<html><body>
            <p>(改：2026/01/01 10:00)</p>
            <p>(改：2026/01/02 11:00)</p>
        </body></html>"#;
        let real_episode = r#"<html><body><div id="novel_metadata">{"content":"合成した本文テキスト"}</div></body></html>"#;
        let inner0 = make_zip(&[("0", toc_with_markers.as_bytes())]);
        let inner1 = make_zip(&[("1", real_episode.as_bytes())]);
        let inner3 = make_zip(&[("3", toc_with_timestamps.as_bytes())]);
        let outer = make_zip(&[("/0", &inner0), ("/1", &inner1), ("/3", &inner3)]);

        let episodes = extract_nested_episode_zip(
            &outer,
            &ArchiveImportLimits::default(),
            Some("novel_metadata"),
        )
        .expect("extract");
        assert_eq!(episodes.len(), 1);
        assert_eq!(episodes[0].0, 1);
        assert_eq!(episodes[0].1, "合成した本文テキスト");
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

    #[test]
    fn import_web_novel_backup_json_parses_novels_and_reports_partial_failures() {
        let raw = r#"{
            "novels": [
                {
                    "title": "星屑の旅路",
                    "author": "山田太郎",
                    "url": "https://example.com/star",
                    "folder": "SF",
                    "tags": ["長編", "SF"],
                    "favorite": true,
                    "progressPercent": 42,
                    "chapters": [
                        { "title": "プロローグ", "body": "｜宇宙《そら》への旅が始まった。" },
                        { "title": "第一章", "body": "船は静かに出航した。" }
                    ]
                },
                {
                    "title": "   ",
                    "author": "無効"
                }
            ]
        }"#;
        let report = import_web_novel_backup_json(raw, true).expect("parse backup json");
        assert_eq!(report.books.len(), 1);
        assert_eq!(report.failed_count, 1);
        let book = &report.books[0];
        assert_eq!(book.title, "星屑の旅路");
        assert_eq!(book.author, "山田太郎");
        assert_eq!(book.tags, vec!["長編".to_string(), "SF".to_string()]);
        assert!(book.favorite);
        assert_eq!(book.progress_percent, 42);
        assert_eq!(book.chapter_count, 2);
        let epub = book.epub_bytes.as_ref().expect("epub generated");
        let reopened = EpubBook::open_owned(epub.clone()).expect("valid epub");
        assert_eq!(reopened.chapters().len(), 2);
    }

    #[test]
    fn import_web_novel_backup_json_rejects_oversized_or_invalid_root() {
        assert!(matches!(
            import_web_novel_backup_json("not json", false),
            Err(NovelArchiveError::InvalidJson(_))
        ));
        assert!(matches!(
            import_web_novel_backup_json("{}", false),
            Err(NovelArchiveError::InvalidJson(_))
        ));
    }

    #[test]
    fn import_web_novel_backup_zip_handles_nested_episodes_and_json_and_csv() {
        let inner1 = make_zip(&[(
            "1",
            r#"<html><body><div id="novel_metadata">{"content":"第一話本文"}</div></body></html>"#
                .as_bytes(),
        )]);
        let ep_zip = make_zip(&[("/1", &inner1)]);
        let report = import_web_novel_backup_zip(&ep_zip, "バックアップ作品", false)
            .expect("zip episode import");
        assert_eq!(report.books.len(), 1);
        assert_eq!(report.books[0].title, "バックアップ作品");
        assert!(report.books[0].epub_bytes.is_some());

        let json_zip = make_zip(&[(
            "backup.json",
            r#"[{"title":"JSON作品","author":"著者A","chapters":[{"title":"1","body":"本文"}]}]"#
                .as_bytes(),
        )]);
        let json_report =
            import_web_novel_backup_zip(&json_zip, "ignored", false).expect("zip json import");
        assert_eq!(json_report.books.len(), 1);
        assert_eq!(json_report.books[0].title, "JSON作品");
        assert!(json_report.books[0].epub_bytes.is_some());

        let csv_zip = make_zip(&[(
            "catalog.csv",
            "タイトル,URL,フォルダ,ページ数,未読件数\nCSV作品,https://example.com/c,異世界,10,2\n"
                .as_bytes(),
        )]);
        let csv_report =
            import_web_novel_backup_zip(&csv_zip, "ignored", false).expect("zip csv import");
        assert_eq!(csv_report.books.len(), 1);
        assert_eq!(csv_report.books[0].title, "CSV作品");
        assert_eq!(csv_report.books[0].tags, vec!["異世界".to_string()]);
        assert_eq!(csv_report.books[0].progress_percent, 80);
    }

    #[test]
    fn import_web_novel_backup_json_with_limit_enforces_custom_and_unlimited_modes() {
        let raw = r#"[{"title":"上限テスト","author":"著者","chapters":[{"title":"1","body":"本文テスト"}]}]"#;
        let exact_len = raw.len();

        let ok = import_web_novel_backup_json_with_limit(raw, false, Some(exact_len))
            .expect("exact limit should succeed");
        assert_eq!(ok.books.len(), 1);
        assert_eq!(ok.books[0].title, "上限テスト");

        assert!(matches!(
            import_web_novel_backup_json_with_limit(raw, false, Some(exact_len - 1)),
            Err(NovelArchiveError::JsonTooLarge { max }) if max == exact_len - 1
        ));

        let unlimited = import_web_novel_backup_json_with_limit(raw, false, None)
            .expect("unlimited mode should succeed");
        assert_eq!(unlimited.books.len(), 1);
    }

    #[test]
    fn import_web_novel_backup_zip_with_limit_enforces_custom_unlimited_and_safety() {
        let zip_bytes = make_zip(&[(
            "backup.json",
            r#"[{"title":"ZIP上限テスト","author":"著者","chapters":[{"title":"1","body":"本文"}]}]"#
                .as_bytes(),
        )]);
        let exact_len = zip_bytes.len();

        let ok =
            import_web_novel_backup_zip_with_limit(&zip_bytes, "fallback", false, Some(exact_len))
                .expect("exact zip limit should succeed");
        assert_eq!(ok.books.len(), 1);
        assert_eq!(ok.books[0].title, "ZIP上限テスト");

        assert!(matches!(
            import_web_novel_backup_zip_with_limit(
                &zip_bytes,
                "fallback",
                false,
                Some(exact_len - 1),
            ),
            Err(NovelArchiveError::ZipTooLarge { max }) if max == exact_len - 1
        ));

        let unlimited = import_web_novel_backup_zip_with_limit(&zip_bytes, "fallback", false, None)
            .expect("unlimited zip should succeed");
        assert_eq!(unlimited.books.len(), 1);

        let traversal = make_zip(&[("../evil.json", b"[]")]);
        assert!(matches!(
            import_web_novel_backup_zip_with_limit(&traversal, "fallback", false, None),
            Err(NovelArchiveError::UnsafePath(_))
        ));
    }

    #[test]
    fn archive_limits_for_backup_max_bytes_scales_expansion_limits() {
        let default = ArchiveImportLimits::default();
        let scaled_256 = archive_limits_for_backup_max_bytes(Some(256 * 1024 * 1024));
        assert_eq!(scaled_256.max_entries, default.max_entries);
        assert_eq!(scaled_256.max_total_bytes, 1024 * 1024 * 1024);
        assert_eq!(scaled_256.max_entry_bytes, 1024 * 1024 * 1024);

        let small = archive_limits_for_backup_max_bytes(Some(1024));
        assert_eq!(small.max_total_bytes, default.max_total_bytes);
        assert_eq!(small.max_entry_bytes, default.max_entry_bytes);

        let unlimited = archive_limits_for_backup_max_bytes(None);
        assert_eq!(unlimited.max_entries, default.max_entries);
        assert_eq!(unlimited.max_total_bytes, u64::MAX);
        assert_eq!(unlimited.max_entry_bytes, u64::MAX);
    }

    fn encode_sqlite_varint(mut v: u64, out: &mut Vec<u8>) {
        if v < 0x80 {
            out.push(v as u8);
            return;
        }
        let mut chunks = Vec::new();
        while v > 0 {
            chunks.push((v & 0x7F) as u8);
            v >>= 7;
        }
        for i in (0..chunks.len()).rev() {
            let mut b = chunks[i];
            if i != 0 {
                b |= 0x80;
            }
            out.push(b);
        }
    }

    enum TestSqlVal<'a> {
        Null,
        Int(i64),
        Text(&'a str),
    }

    fn encode_sqlite_record(vals: &[TestSqlVal<'_>]) -> Vec<u8> {
        let mut header = Vec::new();
        let mut body = Vec::new();
        for val in vals {
            match val {
                TestSqlVal::Null => encode_sqlite_varint(0, &mut header),
                TestSqlVal::Int(0) => encode_sqlite_varint(8, &mut header),
                TestSqlVal::Int(1) => encode_sqlite_varint(9, &mut header),
                TestSqlVal::Int(n) => {
                    encode_sqlite_varint(6, &mut header);
                    body.extend_from_slice(&n.to_be_bytes());
                }
                TestSqlVal::Text(s) => {
                    let b = s.as_bytes();
                    encode_sqlite_varint((b.len() as u64) * 2 + 13, &mut header);
                    body.extend_from_slice(b);
                }
            }
        }
        let mut full_header_len = header.len() + 1;
        let mut len_buf = Vec::new();
        encode_sqlite_varint(full_header_len as u64, &mut len_buf);
        if len_buf.len() > 1 {
            full_header_len = header.len() + len_buf.len();
            len_buf.clear();
            encode_sqlite_varint(full_header_len as u64, &mut len_buf);
        }
        let mut record = len_buf;
        record.extend_from_slice(&header);
        record.extend_from_slice(&body);
        record
    }

    fn build_leaf_table_page(
        page_size: usize,
        header_offset: usize,
        rows: &[(i64, Vec<u8>)],
    ) -> Vec<u8> {
        let mut page = vec![0u8; page_size];
        let mut cell_content_area = page_size;
        let mut cell_ptrs = Vec::with_capacity(rows.len());

        for (rowid, record) in rows {
            let mut cell = Vec::new();
            encode_sqlite_varint(record.len() as u64, &mut cell);
            encode_sqlite_varint(*rowid as u64, &mut cell);
            cell.extend_from_slice(record);
            cell_content_area -= cell.len();
            page[cell_content_area..cell_content_area + cell.len()].copy_from_slice(&cell);
            cell_ptrs.push(cell_content_area as u16);
        }

        page[header_offset] = 0x0D;
        let count_bytes = (rows.len() as u16).to_be_bytes();
        page[header_offset + 3..header_offset + 5].copy_from_slice(&count_bytes);
        let content_bytes = (cell_content_area as u16).to_be_bytes();
        page[header_offset + 5..header_offset + 7].copy_from_slice(&content_bytes);

        let ptr_start = header_offset + 8;
        for (idx, ptr) in cell_ptrs.iter().enumerate() {
            page[ptr_start + idx * 2..ptr_start + idx * 2 + 2].copy_from_slice(&ptr.to_be_bytes());
        }
        page
    }

    fn build_test_webnovel_db(
        targets: &[(i64, Vec<TestSqlVal<'_>>)],
        episodes: &[(i64, Vec<TestSqlVal<'_>>)],
    ) -> Vec<u8> {
        let page_size = 4096usize;
        let fetch_target_sql = "CREATE TABLE fetch_target (_id integer primary key autoincrement not null, url text not null, title text, group_name text, unread int default 0, user_name text, tags text)";
        let episode_sql = "CREATE TABLE episode (_id integer primary key autoincrement not null, fetch_target_id integer not null, no integer, title text, edit_title text, is_read int, is_visible int default 1, order_no integer)";

        let master_rows = vec![
            (
                1,
                encode_sqlite_record(&[
                    TestSqlVal::Text("table"),
                    TestSqlVal::Text("fetch_target"),
                    TestSqlVal::Text("fetch_target"),
                    TestSqlVal::Int(2),
                    TestSqlVal::Text(fetch_target_sql),
                ]),
            ),
            (
                2,
                encode_sqlite_record(&[
                    TestSqlVal::Text("table"),
                    TestSqlVal::Text("episode"),
                    TestSqlVal::Text("episode"),
                    TestSqlVal::Int(3),
                    TestSqlVal::Text(episode_sql),
                ]),
            ),
        ];

        let mut page1 = build_leaf_table_page(page_size, 100, &master_rows);
        page1[0..16].copy_from_slice(b"SQLite format 3\0");
        page1[16..18].copy_from_slice(&(page_size as u16).to_be_bytes());
        page1[18] = 1;
        page1[19] = 1;
        page1[21] = 64;
        page1[22] = 32;
        page1[23] = 32;
        page1[28..32].copy_from_slice(&3u32.to_be_bytes());
        page1[56..60].copy_from_slice(&1u32.to_be_bytes());

        let target_records: Vec<(i64, Vec<u8>)> = targets
            .iter()
            .map(|(id, cols)| (*id, encode_sqlite_record(cols)))
            .collect();
        let page2 = build_leaf_table_page(page_size, 0, &target_records);

        let episode_records: Vec<(i64, Vec<u8>)> = episodes
            .iter()
            .map(|(id, cols)| (*id, encode_sqlite_record(cols)))
            .collect();
        let page3 = build_leaf_table_page(page_size, 0, &episode_records);

        let mut db = Vec::with_capacity(page_size * 3);
        db.extend_from_slice(&page1);
        db.extend_from_slice(&page2);
        db.extend_from_slice(&page3);
        db
    }

    #[test]
    fn import_web_novel_backup_zip_supports_real_webnovelreader_layout_and_skips_completion_marker()
    {
        let db = build_test_webnovel_db(
            &[
                (
                    10,
                    vec![
                        TestSqlVal::Null,
                        TestSqlVal::Text("https://example.invalid/novels/moonlight"),
                        TestSqlVal::Text("架空の月光紀行"),
                        TestSqlVal::Text("ファンタジー"),
                        TestSqlVal::Int(1),
                        TestSqlVal::Text("架空著者"),
                        TestSqlVal::Text("長編, 旅"),
                    ],
                ),
                (
                    20,
                    vec![
                        TestSqlVal::Null,
                        TestSqlVal::Text("http://insecure.example.invalid/novels/draft"),
                        TestSqlVal::Text("未取得テスト作品"),
                        TestSqlVal::Text("メモ"),
                        TestSqlVal::Int(0),
                        TestSqlVal::Null,
                        TestSqlVal::Null,
                    ],
                ),
            ],
            &[
                (
                    101,
                    vec![
                        TestSqlVal::Null,
                        TestSqlVal::Int(10),
                        TestSqlVal::Int(1),
                        TestSqlVal::Text("序章・旅立ち"),
                        TestSqlVal::Null,
                        TestSqlVal::Int(1),
                        TestSqlVal::Int(1),
                        TestSqlVal::Null,
                    ],
                ),
                (
                    102,
                    vec![
                        TestSqlVal::Null,
                        TestSqlVal::Int(10),
                        TestSqlVal::Int(2),
                        TestSqlVal::Text("元のタイトル"),
                        TestSqlVal::Text("改題・銀の街"),
                        TestSqlVal::Int(0),
                        TestSqlVal::Int(1),
                        TestSqlVal::Null,
                    ],
                ),
                (
                    103,
                    vec![
                        TestSqlVal::Null,
                        TestSqlVal::Int(10),
                        TestSqlVal::Int(3),
                        TestSqlVal::Text("非表示エピソード"),
                        TestSqlVal::Null,
                        TestSqlVal::Int(0),
                        TestSqlVal::Int(0),
                        TestSqlVal::Null,
                    ],
                ),
            ],
        );

        let inner_ep1 = make_zip(&[(
            "101",
            "<html><body><p>静かな夜に旅が始まった。</p></body></html>".as_bytes(),
        )]);
        let inner_ep2 = make_zip(&[(
            "102",
            "<html><body><p>銀色の塔が遠くに見えた。</p></body></html>".as_bytes(),
        )]);
        let all_zip_10 = make_zip(&[("/101", &inner_ep1), ("/102", &inner_ep2)]);

        let backup_zip = make_zip(&[
            (
                "__webnovel__/completion-start.json",
                br#"{"proofVersion":1,"runId":"test-run-001"}"#,
            ),
            ("info", b"2"),
            ("webnovel.db", &db),
            ("ep_data/10/all.zip", &all_zip_10),
        ]);

        let report =
            import_web_novel_backup_zip(&backup_zip, "fallback", true).expect("real backup zip");
        assert_eq!(report.failed_count, 0);
        assert!(report.errors.is_empty());
        assert_eq!(report.books.len(), 2);

        let book1 = &report.books[0];
        assert_eq!(book1.title, "架空の月光紀行");
        assert_eq!(book1.author, "架空著者");
        assert_eq!(
            book1.source_url.as_deref(),
            Some("https://example.invalid/novels/moonlight")
        );
        assert_eq!(book1.stable_source_key.as_deref(), Some("db:10"));
        assert_eq!(
            book1.tags,
            vec![
                "ファンタジー".to_string(),
                "長編".to_string(),
                "旅".to_string()
            ]
        );
        assert_eq!(book1.progress_percent, 50);
        assert_eq!(book1.chapter_count, 2);

        let epub = book1.epub_bytes.as_ref().expect("epub generated");
        let reopened = EpubBook::open_owned(epub.clone()).expect("valid epub");
        assert_eq!(reopened.chapters().len(), 2);
        let ch0 = reopened.chapter_html(0).unwrap();
        let ch1 = reopened.chapter_html(1).unwrap();
        assert!(ch0.contains("序章・旅立ち"));
        assert!(ch0.contains("静かな夜に旅が始まった。"));
        assert!(ch1.contains("改題・銀の街"));
        assert!(ch1.contains("銀色の塔が遠くに見えた。"));

        let book2 = &report.books[1];
        assert_eq!(book2.title, "未取得テスト作品");
        assert_eq!(book2.source_url, None);
        assert_eq!(book2.stable_source_key.as_deref(), Some("db:20"));
        assert_eq!(book2.chapter_count, 0);
        assert!(book2.epub_bytes.is_none());
    }

    #[test]
    fn import_web_novel_backup_zip_skips_toc_page_in_ep_data_and_hidden_extra_entries() {
        let db = build_test_webnovel_db(
            &[(
                30,
                vec![
                    TestSqlVal::Null,
                    TestSqlVal::Text("https://example.invalid/novels/synthetic-target"),
                    TestSqlVal::Text("合成バックアップ作品"),
                    TestSqlVal::Null,
                    TestSqlVal::Int(1),
                    TestSqlVal::Text("合成著者"),
                    TestSqlVal::Null,
                ],
            )],
            &[
                (
                    301,
                    vec![
                        TestSqlVal::Null,
                        TestSqlVal::Int(30),
                        TestSqlVal::Int(1),
                        TestSqlVal::Text("第1話 本文"),
                        TestSqlVal::Null,
                        TestSqlVal::Int(1),
                        TestSqlVal::Int(1),
                        TestSqlVal::Null,
                    ],
                ),
                (
                    302,
                    vec![
                        TestSqlVal::Null,
                        TestSqlVal::Int(30),
                        TestSqlVal::Int(2),
                        TestSqlVal::Text("非表示の余剰話"),
                        TestSqlVal::Null,
                        TestSqlVal::Int(0),
                        TestSqlVal::Int(0),
                        TestSqlVal::Null,
                    ],
                ),
            ],
        );

        let toc_html = r#"<html><body><div class="p-eplist">
            <a href="/novels/30/1/">第1話 本文</a>
            <a href="/novels/30/2/">第2話 本文</a>
        </div></body></html>"#;
        let toc_timestamps = r#"<html><body>
            <p>(改：2026/02/01 09:00)</p>
            <p>(改：2026/02/02 09:00)</p>
        </body></html>"#;
        let real_episode = r#"<html><body><div id="novel_metadata">{"content":"第1話の本文だけが入る"}</div></body></html>"#;
        let inner0 = make_zip(&[("0", toc_html.as_bytes())]);
        let inner301 = make_zip(&[("301", real_episode.as_bytes())]);
        let inner302 = make_zip(&[("302", toc_timestamps.as_bytes())]);
        let all_zip = make_zip(&[("/0", &inner0), ("/301", &inner301), ("/302", &inner302)]);
        let backup_zip = make_zip(&[("webnovel.db", &db), ("ep_data/30/all.zip", &all_zip)]);

        let report =
            import_web_novel_backup_zip(&backup_zip, "fallback", false).expect("backup import");
        assert_eq!(report.failed_count, 0);
        assert_eq!(report.books.len(), 1);
        let book = &report.books[0];
        assert_eq!(book.chapter_count, 1);
        let epub = book.epub_bytes.as_ref().expect("epub generated");
        let reopened = EpubBook::open_owned(epub.clone()).expect("valid epub");
        assert_eq!(reopened.chapters().len(), 1);
        let chapter_html = reopened.chapter_html(0).unwrap();
        assert!(chapter_html.contains("第1話の本文だけが入る"));
        assert!(!chapter_html.contains("p-eplist"));
        assert!(!chapter_html.contains("改："));
    }

    #[test]
    fn json_backup_stable_source_keys_prefer_explicit_ids_and_keep_same_url_items_distinct() {
        let raw = r#"[
            {"id":"n-1","title":"架空作品A","url":"https://example.invalid/shared"},
            {"id":"n-2","title":"架空作品B","url":"https://example.invalid/shared"}
        ]"#;
        let report = import_web_novel_backup_json(raw, false).expect("parse backup json");
        assert_eq!(report.books.len(), 2);
        assert_eq!(
            report.books[0].stable_source_key.as_deref(),
            Some("json:n-1")
        );
        assert_eq!(
            report.books[1].stable_source_key.as_deref(),
            Some("json:n-2")
        );

        let url_only = r#"[{"title":"架空作品C","url":"https://example.invalid/shared"}]"#;
        let first = import_web_novel_backup_json(url_only, false).expect("url stable key");
        let second = import_web_novel_backup_json(url_only, false).expect("url stable key repeat");
        assert_eq!(
            first.books[0].stable_source_key.as_deref(),
            Some("url:https://example.invalid/shared")
        );
        assert_eq!(
            first.books[0].stable_source_key,
            second.books[0].stable_source_key
        );

        let url_less = r#"[{"title":"架空作品D","author":"架空著者"}]"#;
        let url_less_report =
            import_web_novel_backup_json(url_less, false).expect("url-less stable key");
        assert_eq!(
            url_less_report.books[0].stable_source_key.as_deref(),
            Some("json:title:架空作品D|架空著者")
        );
    }

    #[test]
    fn import_web_novel_backup_zip_falls_back_to_ep_data_without_db() {
        let inner = make_zip(&[(
            "1",
            "<html><body><p>DBなしフォールバック本文</p></body></html>".as_bytes(),
        )]);
        let all_zip = make_zip(&[("/1", &inner)]);
        let backup_zip = make_zip(&[
            (
                "__webnovel__/completion-start.json",
                br#"{"proofVersion":1}"#,
            ),
            ("ep_data/42/all.zip", &all_zip),
        ]);

        let report = import_web_novel_backup_zip(&backup_zip, "アーカイブ", false)
            .expect("ep_data fallback");
        assert_eq!(report.failed_count, 0);
        assert_eq!(report.books.len(), 1);
        assert_eq!(report.books[0].title, "アーカイブ (42)");
        assert_eq!(
            report.books[0].stable_source_key.as_deref(),
            Some("ep_data:42")
        );
        assert!(report.books[0].epub_bytes.is_some());
    }

    #[test]
    fn import_web_novel_backup_zip_rejects_corrupt_webnovel_db() {
        let backup_zip = make_zip(&[
            (
                "__webnovel__/completion-start.json",
                br#"{"proofVersion":1}"#,
            ),
            ("webnovel.db", b"corrupt database bytes"),
        ]);
        assert!(matches!(
            import_web_novel_backup_zip(&backup_zip, "fallback", false),
            Err(NovelArchiveError::InvalidDatabase(_))
        ));
    }
}
