//! Web 小説のローカル保存・EPUB3 変換およびサーバ負荷配慮フェッチ基盤（ADR-0371）。
//!
//! 外部通信は一切行わず、以下の 2 つを native / wasm32 共通の純粋 Rust で提供する:
//! 1. ローカルテキスト／HTML（青空文庫ルビ記法対応）からクリーンな EPUB3 バイト列を生成するビルダー
//! 2. 外部取得を行う場合の fail-closed レート制限・サーキットブレーカー・差分取得ポリシー

use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Write};

use serde::{Deserialize, Serialize};
use url::Url;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// 1 冊の生成で許容する最大章数（DoS / メモリ枯渇防止）。
pub const MAX_CHAPTERS: usize = 2_000;
/// 1 章あたり許容する最大本文バイト数（4 MiB）。
pub const MAX_CHAPTER_BYTES: usize = 4 * 1024 * 1024;
/// 1 冊の生成で許容する全章合計の最大本文バイト数（64 MiB）。
pub const MAX_TOTAL_CHAPTER_BYTES: usize = 64 * 1024 * 1024;
/// 同一ホストへの最小リクエスト間隔（ms）。ADR-0371 に基づき 3,000ms 未満は禁止。
pub const MIN_HOST_INTERVAL_MS: u64 = 3_000;
/// 1 セッションあたりの既定最大取得話数。
pub const DEFAULT_MAX_EPISODES_PER_SESSION: usize = 50;
/// 429 / 503 / 403 受信時に `Retry-After` が無い場合の既定クールダウン（ms）。
pub const DEFAULT_CIRCUIT_BREAKER_COOLDOWN_MS: u64 = 15 * 60 * 1_000;

/// 自動収集を明示禁止している既定拒否ホスト（fail-closed、バイパス実装なし）。
const DENIED_AUTO_FETCH_HOSTS: &[&str] = &["pixiv.net", "www.pixiv.net", "novel.pixiv.net"];

/// Web 小説モジュール固有のエラー。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WebNovelError {
    #[error("書名が空です")]
    EmptyTitle,
    #[error("章が 1 つもありません")]
    EmptyChapters,
    #[error("章数が上限 ({MAX_CHAPTERS}) を超えています")]
    TooManyChapters,
    #[error("章本文のサイズが上限 ({MAX_CHAPTER_BYTES} bytes) を超えています: {title}")]
    ChapterTooLarge { title: String },
    #[error("全章の合計本文サイズが上限 ({MAX_TOTAL_CHAPTER_BYTES} bytes) を超えています")]
    TotalSizeTooLarge,
    #[error("出典 URL が不正です（https:// のみ許可）")]
    InvalidSourceUrl,
    #[error("EPUB3 ZIP 生成に失敗しました: {0}")]
    Zip(String),
}

/// 書字方向。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WritingDirection {
    /// 横書き（左→右）
    #[default]
    HorizontalLtr,
    /// 縦書き（右→左、日本語小説向け）
    VerticalRtl,
}

/// EPUB3 生成用の書誌メタデータ。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NovelMetadata {
    pub title: String,
    #[serde(default)]
    pub author: String,
    #[serde(default = "default_language")]
    pub language: String,
    #[serde(default)]
    pub identifier: String,
    #[serde(default)]
    pub source_url: Option<String>,
    #[serde(default)]
    pub direction: WritingDirection,
}

fn default_language() -> String {
    "ja".to_string()
}

/// EPUB3 生成用の 1 章データ（プレーンテキストまたは青空文庫ルビ記法）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NovelChapter {
    pub title: String,
    pub body_text: String,
}

/// XML / HTML 特殊文字をエスケープする。
pub fn escape_xml(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

fn is_kanji(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x3005 | 0x3007
    )
}

/// 青空文庫形式のルビ（`｜漢字《かんじ》` または `漢字《かんじ》`）を
/// 安全に HTML `<ruby>` タグへ変換する（入力は必ず XML エスケープする）。
pub fn convert_aozora_ruby_to_html(line: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;

    while i < chars.len() {
        // 明示区切り: `｜親文字《ルビ》`
        if (chars[i] == '｜' || chars[i] == '|')
            && let Some(open) = chars[i + 1..].iter().position(|&c| c == '《')
        {
            let open_idx = i + 1 + open;
            if let Some(close) = chars[open_idx + 1..].iter().position(|&c| c == '》') {
                let close_idx = open_idx + 1 + close;
                let base: String = chars[i + 1..open_idx].iter().collect();
                let ruby: String = chars[open_idx + 1..close_idx].iter().collect();
                if !base.is_empty() && !ruby.is_empty() {
                    out.push_str("<ruby>");
                    out.push_str(&escape_xml(&base));
                    out.push_str("<rt>");
                    out.push_str(&escape_xml(&ruby));
                    out.push_str("</rt></ruby>");
                    i = close_idx + 1;
                    continue;
                }
            }
        }

        // 暗黙区切り: 連続する漢字の直後の `《ルビ》`
        if is_kanji(chars[i]) {
            let mut end = i;
            while end < chars.len() && is_kanji(chars[end]) {
                end += 1;
            }
            if end < chars.len()
                && chars[end] == '《'
                && let Some(close) = chars[end + 1..].iter().position(|&c| c == '》')
            {
                let close_idx = end + 1 + close;
                let base: String = chars[i..end].iter().collect();
                let ruby: String = chars[end + 1..close_idx].iter().collect();
                if !ruby.is_empty() {
                    out.push_str("<ruby>");
                    out.push_str(&escape_xml(&base));
                    out.push_str("<rt>");
                    out.push_str(&escape_xml(&ruby));
                    out.push_str("</rt></ruby>");
                    i = close_idx + 1;
                    continue;
                }
            }
            for &ch in &chars[i..end] {
                push_escaped_char(&mut out, ch);
            }
            i = end;
            continue;
        }

        push_escaped_char(&mut out, chars[i]);
        i += 1;
    }

    out
}

fn push_escaped_char(out: &mut String, ch: char) {
    match ch {
        '&' => out.push_str("&amp;"),
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        '"' => out.push_str("&quot;"),
        '\'' => out.push_str("&#39;"),
        _ => out.push(ch),
    }
}

const KANJI_NUMERALS: &[char] = &[
    '一', '二', '三', '四', '五', '六', '七', '八', '九', '十', '百', '千',
];

/// 小説本文の 1 行が見出し行なら、その章タイトルを返す。
///
/// 認識する形式は `第[0-9一二三四五六七八九十百千]+章`、Markdown の `# ` / `## `、
/// `プロローグ` / `エピローグ` 行。空の見出しは `None` を返す。
fn detect_chapter_heading(line: &str) -> Option<String> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 120 {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix("## ") {
        let title = rest.trim();
        return if title.is_empty() {
            None
        } else {
            Some(title.to_string())
        };
    }
    if let Some(rest) = trimmed.strip_prefix("# ") {
        let title = rest.trim();
        return if title.is_empty() {
            None
        } else {
            Some(title.to_string())
        };
    }
    if let Some(rest) = trimmed.strip_prefix('第') {
        let mut count = 0;
        let mut end = 0;
        for (idx, ch) in rest.char_indices() {
            if ch.is_ascii_digit() || KANJI_NUMERALS.contains(&ch) {
                count += 1;
                end = idx + ch.len_utf8();
            } else {
                break;
            }
        }
        if count > 0 && rest[end..].starts_with('章') {
            let after = &rest[end + '章'.len_utf8()..];
            if after.is_empty()
                || matches!(
                    after.chars().next(),
                    Some(' ' | '　' | ':' | '：' | '-' | '―' | '・' | '（' | '(')
                )
            {
                return Some(trimmed.to_string());
            }
        }
    }
    for keyword in ["プロローグ", "エピローグ"] {
        if let Some(rest) = trimmed.strip_prefix(keyword) {
            let rest = rest.trim();
            if rest.is_empty()
                || matches!(
                    rest.chars().next(),
                    Some(' ' | '　' | ':' | '：' | '-' | '―')
                )
            {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

fn trim_blank_lines(lines: &[&str]) -> String {
    let start = lines
        .iter()
        .position(|line| !line.trim().is_empty())
        .unwrap_or(lines.len());
    let end = lines
        .iter()
        .rposition(|line| !line.trim().is_empty())
        .map_or(start, |idx| idx + 1);
    lines[start..end]
        .iter()
        .map(|line| line.trim_end())
        .collect::<Vec<_>>()
        .join("\n")
}

/// 小説本文を章見出しで複数章へ自動分割する純粋関数。
///
/// 見出しが 1 つも無い入力は `fallback_title` の 1 章として返す。空・空白のみの
/// 入力は空ベクタを返し、呼び出し側で `EmptyChapters` として扱えるようにする。
pub fn split_novel_chapters(body: &str, fallback_title: &str) -> Vec<NovelChapter> {
    if body.trim().is_empty() {
        return Vec::new();
    }
    let fallback = fallback_title.trim();
    let fallback = if fallback.is_empty() {
        "本文"
    } else {
        fallback
    };

    let mut chapters = Vec::new();
    let mut current_title: Option<String> = None;
    let mut current_lines: Vec<&str> = Vec::new();

    for raw_line in body.lines() {
        let trimmed = raw_line.trim();
        if trimmed == "#" || trimmed == "##" {
            continue;
        }
        if let Some(title) = detect_chapter_heading(trimmed) {
            let has_content = current_lines.iter().any(|line| !line.trim().is_empty());
            if current_title.is_some() || has_content {
                chapters.push(NovelChapter {
                    title: current_title.take().unwrap_or_else(|| fallback.to_string()),
                    body_text: trim_blank_lines(&current_lines),
                });
            }
            current_title = Some(title);
            current_lines.clear();
        } else {
            current_lines.push(raw_line.trim_end());
        }
    }

    let has_content = current_lines.iter().any(|line| !line.trim().is_empty());
    if current_title.is_some() || has_content {
        chapters.push(NovelChapter {
            title: current_title.take().unwrap_or_else(|| fallback.to_string()),
            body_text: trim_blank_lines(&current_lines),
        });
    }

    if chapters.is_empty() {
        chapters.push(NovelChapter {
            title: fallback.to_string(),
            body_text: body.trim().to_string(),
        });
    }
    chapters
}

fn find_ascii_case_insensitive(haystack_lower: &str, needle: &str, from: usize) -> Option<usize> {
    haystack_lower[from..].find(needle).map(|idx| from + idx)
}

fn strip_tag_block(html: &str, tag: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let open_needle = format!("<{tag}");
    let close_needle = format!("</{tag}");
    let mut out = String::with_capacity(html.len());
    let mut cursor = 0;
    while let Some(mut rel_start) = find_ascii_case_insensitive(&lower, &open_needle, cursor) {
        loop {
            let after = lower[rel_start + open_needle.len()..].chars().next();
            if matches!(after, None | Some('>' | '/' | ' ' | '\t' | '\n' | '\r')) {
                break;
            }
            let next = rel_start + 1;
            let Some(found) = find_ascii_case_insensitive(&lower, &open_needle, next) else {
                out.push_str(&html[cursor..]);
                return out;
            };
            rel_start = found;
        }
        out.push_str(&html[cursor..rel_start]);
        let Some(open_end) = lower[rel_start..].find('>').map(|idx| rel_start + idx) else {
            return out;
        };
        let Some(close_start) = find_ascii_case_insensitive(&lower, &close_needle, open_end + 1)
        else {
            return out;
        };
        let Some(close_end) = lower[close_start..]
            .find('>')
            .map(|idx| close_start + idx + 1)
        else {
            return out;
        };
        cursor = close_end;
    }
    out.push_str(&html[cursor..]);
    out
}

fn strip_html_comments(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut cursor = 0;
    while let Some(rel_start) = html[cursor..].find("<!--").map(|idx| cursor + idx) {
        out.push_str(&html[cursor..rel_start]);
        let Some(rel_end) = html[rel_start + 4..].find("-->") else {
            return out;
        };
        cursor = rel_start + 4 + rel_end + 3;
    }
    out.push_str(&html[cursor..]);
    out
}

fn is_block_tag(tag_content: &str) -> bool {
    let name = tag_content
        .trim_start_matches('/')
        .split(|ch: char| ch.is_whitespace() || ch == '/')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        name.as_str(),
        "br" | "p"
            | "div"
            | "li"
            | "ul"
            | "ol"
            | "tr"
            | "table"
            | "section"
            | "article"
            | "header"
            | "footer"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "blockquote"
            | "pre"
            | "hr"
            | "title"
    )
}

fn decode_html_entity(entity: &str) -> Option<char> {
    match entity {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some(' '),
        _ => {
            let numeric = entity.strip_prefix('#')?;
            let code = if let Some(hex) = numeric
                .strip_prefix('x')
                .or_else(|| numeric.strip_prefix('X'))
            {
                u32::from_str_radix(hex, 16).ok()?
            } else {
                numeric.parse::<u32>().ok()?
            };
            char::from_u32(code).filter(|ch| !ch.is_control() || *ch == '\n')
        }
    }
}

fn decode_html_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 1..];
        if let Some(semi) = after.find(';').filter(|semi| *semi > 0 && *semi <= 10) {
            let entity = &after[..semi];
            if let Some(decoded) = decode_html_entity(entity) {
                out.push(decoded);
                rest = &after[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
}

/// ローカル HTML から `<script>` / `<style>` / コメントを除去し、
/// タグを落としたプレーンテキスト本文を抽出する（外部通信なし）。
///
/// `<body>` が存在する場合はその内側だけを対象にする。未閉じのタグやブロックは
/// fail-closed で以降の内容を破棄する。
pub fn extract_text_from_local_html(html: &str) -> String {
    let cleaned = strip_html_comments(&strip_tag_block(&strip_tag_block(html, "script"), "style"));

    let lower = cleaned.to_ascii_lowercase();
    let body_slice = if let Some(open_start) = find_ascii_case_insensitive(&lower, "<body", 0) {
        if let Some(open_end) = lower[open_start..]
            .find('>')
            .map(|idx| open_start + idx + 1)
        {
            let end =
                find_ascii_case_insensitive(&lower, "</body", open_end).unwrap_or(cleaned.len());
            &cleaned[open_end..end]
        } else {
            cleaned.as_str()
        }
    } else {
        cleaned.as_str()
    };

    let mut out = String::with_capacity(body_slice.len());
    let mut cursor = 0;
    let bytes = body_slice.as_bytes();
    while cursor < bytes.len() {
        if bytes[cursor] == b'<' {
            let Some(rel_end) = body_slice[cursor + 1..].find('>') else {
                break;
            };
            let tag_content = &body_slice[cursor + 1..cursor + 1 + rel_end];
            if is_block_tag(tag_content) {
                out.push('\n');
            }
            cursor += 1 + rel_end + 1;
        } else {
            let Some(ch) = body_slice[cursor..].chars().next() else {
                break;
            };
            out.push(ch);
            cursor += ch.len_utf8();
        }
    }

    let decoded = decode_html_entities(&out);
    let mut normalized: Vec<String> = Vec::new();
    let mut blank_run = 0usize;
    for line in decoded.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            blank_run += 1;
            if blank_run <= 1 && !normalized.is_empty() {
                normalized.push(String::new());
            }
        } else {
            blank_run = 0;
            normalized.push(trimmed.to_string());
        }
    }
    while normalized.last().is_some_and(|line| line.is_empty()) {
        normalized.pop();
    }
    normalized.join("\n")
}

fn render_chapter_body_html(body_text: &str) -> String {
    let mut out = String::new();
    for line in body_text.lines() {
        let trimmed = line.trim_end();
        if trimmed.is_empty() {
            out.push_str("<p class=\"blank\"><br/></p>\n");
        } else {
            out.push_str("<p>");
            out.push_str(&convert_aozora_ruby_to_html(trimmed));
            out.push_str("</p>\n");
        }
    }
    out
}

fn build_stylesheet(direction: WritingDirection) -> &'static str {
    match direction {
        WritingDirection::HorizontalLtr => {
            "body { font-family: serif; line-height: 1.85; margin: 1.2em; }\n\
             p { margin: 0 0 0.6em; }\n\
             p.blank { margin: 0.4em 0; }\n"
        }
        WritingDirection::VerticalRtl => {
            "html, body { writing-mode: vertical-rl; -webkit-writing-mode: vertical-rl; line-height: 1.9; font-family: serif; }\n\
             p { margin: 0 0 0 0.6em; }\n\
             p.blank { margin: 0 0 0 0.4em; }\n"
        }
    }
}

fn build_container_xml() -> &'static str {
    r#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>
"#
}

fn validate_source_url(raw: &str) -> Result<String, WebNovelError> {
    let trimmed = raw.trim();
    let parsed = Url::parse(trimmed).map_err(|_| WebNovelError::InvalidSourceUrl)?;
    if parsed.scheme() != "https"
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return Err(WebNovelError::InvalidSourceUrl);
    }
    Ok(parsed.to_string())
}

/// ローカル小説データから EPUB3 バイト列を生成する（外部通信ゼロ）。
pub fn build_epub3_bytes(
    metadata: &NovelMetadata,
    chapters: &[NovelChapter],
) -> Result<Vec<u8>, WebNovelError> {
    let title = metadata.title.trim();
    if title.is_empty() {
        return Err(WebNovelError::EmptyTitle);
    }
    if chapters.is_empty() {
        return Err(WebNovelError::EmptyChapters);
    }
    if chapters.len() > MAX_CHAPTERS {
        return Err(WebNovelError::TooManyChapters);
    }
    let mut total_bytes: usize = 0;
    for ch in chapters {
        if ch.body_text.len() > MAX_CHAPTER_BYTES {
            return Err(WebNovelError::ChapterTooLarge {
                title: ch.title.clone(),
            });
        }
        total_bytes = total_bytes.saturating_add(ch.body_text.len());
        if total_bytes > MAX_TOTAL_CHAPTER_BYTES {
            return Err(WebNovelError::TotalSizeTooLarge);
        }
    }

    let source_url = match metadata.source_url.as_deref() {
        Some(raw) if !raw.trim().is_empty() => Some(validate_source_url(raw)?),
        _ => None,
    };

    let lang = if metadata.language.trim().is_empty() {
        "ja"
    } else {
        metadata.language.trim()
    };
    let identifier = if metadata.identifier.trim().is_empty() {
        "urn:openrustbooks:local-novel"
    } else {
        metadata.identifier.trim()
    };
    let author = metadata.author.trim();
    let page_dir = match metadata.direction {
        WritingDirection::HorizontalLtr => "ltr",
        WritingDirection::VerticalRtl => "rtl",
    };

    let mut manifest = String::new();
    let mut spine = String::new();
    let mut nav_items = String::new();
    for (idx, chapter) in chapters.iter().enumerate() {
        let num = idx + 1;
        let ch_file = format!("chapter_{num:04}.xhtml");
        let ch_title = if chapter.title.trim().is_empty() {
            format!("第{num}章")
        } else {
            chapter.title.trim().to_string()
        };
        manifest.push_str(&format!(
            "    <item id=\"ch{num}\" href=\"{ch_file}\" media-type=\"application/xhtml+xml\"/>\n"
        ));
        spine.push_str(&format!("    <itemref idref=\"ch{num}\"/>\n"));
        nav_items.push_str(&format!(
            "        <li><a href=\"{ch_file}\">{}</a></li>\n",
            escape_xml(&ch_title)
        ));
    }

    let source_meta = source_url
        .as_deref()
        .map(|u| format!("    <dc:source>{}</dc:source>\n", escape_xml(u)))
        .unwrap_or_default();
    let author_meta = if author.is_empty() {
        String::new()
    } else {
        format!("    <dc:creator>{}</dc:creator>\n", escape_xml(author))
    };

    let opf = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="pub-id" xml:lang="{lang}">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="pub-id">{id}</dc:identifier>
    <dc:title>{title}</dc:title>
    <dc:language>{lang}</dc:language>
{author_meta}{source_meta}  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="style" href="style.css" media-type="text/css"/>
{manifest}  </manifest>
  <spine page-progression-direction="{page_dir}">
{spine}  </spine>
</package>
"#,
        lang = escape_xml(lang),
        id = escape_xml(identifier),
        title = escape_xml(title),
    );

    let nav_xhtml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" xml:lang="{lang}" lang="{lang}">
  <head>
    <meta charset="UTF-8"/>
    <title>{title}</title>
    <link rel="stylesheet" type="text/css" href="style.css"/>
  </head>
  <body>
    <nav epub:type="toc" id="toc">
      <h1>{title}</h1>
      <ol>
{nav_items}      </ol>
    </nav>
  </body>
</html>
"#,
        lang = escape_xml(lang),
        title = escape_xml(title),
    );

    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    // EPUB 仕様: mimetype は先頭・無圧縮で格納する。
    writer
        .start_file("mimetype", stored)
        .map_err(|e| WebNovelError::Zip(e.to_string()))?;
    writer
        .write_all(b"application/epub+zip")
        .map_err(|e| WebNovelError::Zip(e.to_string()))?;

    for (path, data) in [
        ("META-INF/container.xml", build_container_xml().as_bytes()),
        ("OEBPS/content.opf", opf.as_bytes()),
        ("OEBPS/nav.xhtml", nav_xhtml.as_bytes()),
        (
            "OEBPS/style.css",
            build_stylesheet(metadata.direction).as_bytes(),
        ),
    ] {
        writer
            .start_file(path, deflated)
            .map_err(|e| WebNovelError::Zip(e.to_string()))?;
        writer
            .write_all(data)
            .map_err(|e| WebNovelError::Zip(e.to_string()))?;
    }

    for (idx, chapter) in chapters.iter().enumerate() {
        let num = idx + 1;
        let ch_file = format!("OEBPS/chapter_{num:04}.xhtml");
        let ch_title = if chapter.title.trim().is_empty() {
            format!("第{num}章")
        } else {
            chapter.title.trim().to_string()
        };
        let xhtml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xml:lang="{lang}" lang="{lang}">
  <head>
    <meta charset="UTF-8"/>
    <title>{ch_title}</title>
    <link rel="stylesheet" type="text/css" href="style.css"/>
  </head>
  <body>
    <h1>{ch_title}</h1>
{body}  </body>
</html>
"#,
            lang = escape_xml(lang),
            ch_title = escape_xml(&ch_title),
            body = render_chapter_body_html(&chapter.body_text),
        );
        writer
            .start_file(&ch_file, deflated)
            .map_err(|e| WebNovelError::Zip(e.to_string()))?;
        writer
            .write_all(xhtml.as_bytes())
            .map_err(|e| WebNovelError::Zip(e.to_string()))?;
    }

    let cursor = writer
        .finish()
        .map_err(|e| WebNovelError::Zip(e.to_string()))?;
    Ok(cursor.into_inner())
}

/// 外部フェッチ時のサーバ負荷配慮ポリシー（ADR-0371）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PoliteFetchPolicy {
    /// 同一ホストへの最小間隔（ms）。常に `MIN_HOST_INTERVAL_MS` 以上へクランプする。
    pub min_interval_ms: u64,
    /// 1 セッションで許容する最大取得話数。
    pub max_episodes_per_session: usize,
    /// 429 / 503 / 403 受信時の既定クールダウン（ms）。
    pub circuit_breaker_cooldown_ms: u64,
    /// 明示オプトイン状態（既定 `false`）。
    pub enabled: bool,
}

impl Default for PoliteFetchPolicy {
    fn default() -> Self {
        Self {
            min_interval_ms: MIN_HOST_INTERVAL_MS,
            max_episodes_per_session: DEFAULT_MAX_EPISODES_PER_SESSION,
            circuit_breaker_cooldown_ms: DEFAULT_CIRCUIT_BREAKER_COOLDOWN_MS,
            enabled: false,
        }
    }
}

impl PoliteFetchPolicy {
    /// 下限を強制してポリシーを生成する。
    pub fn new(min_interval_ms: u64, max_episodes_per_session: usize, enabled: bool) -> Self {
        Self {
            min_interval_ms: min_interval_ms.max(MIN_HOST_INTERVAL_MS),
            max_episodes_per_session: max_episodes_per_session.max(1),
            circuit_breaker_cooldown_ms: DEFAULT_CIRCUIT_BREAKER_COOLDOWN_MS,
            enabled,
        }
    }
}

/// 自動取得を明示禁止しているホストかを fail-closed で判定する。
pub fn is_auto_fetch_denied_host(host: &str) -> bool {
    let normalized = host.trim().trim_end_matches('.').to_ascii_lowercase();
    DENIED_AUTO_FETCH_HOSTS
        .iter()
        .any(|denied| normalized == *denied || normalized.ends_with(&format!(".{denied}")))
}

/// リクエスト実行可否の判定結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchDecision {
    Allow,
    DisabledByPolicy,
    DeniedHost,
    SessionLimitReached,
    CircuitOpen { retry_after_ms: u64 },
    RateLimited { wait_ms: u64 },
}

/// ホスト単位のレート制限・サーキットブレーカー状態（単一同時接続想定）。
#[derive(Debug, Clone)]
pub struct HostRateLimiter {
    policy: PoliteFetchPolicy,
    last_request_ms: HashMap<String, u64>,
    blocked_until_ms: HashMap<String, u64>,
    fetched_episode_ids: HashSet<String>,
    session_requests: usize,
}

impl HostRateLimiter {
    fn effective_min_interval_ms(&self) -> u64 {
        self.policy.min_interval_ms.max(MIN_HOST_INTERVAL_MS)
    }

    pub fn new(policy: PoliteFetchPolicy) -> Self {
        Self {
            policy,
            last_request_ms: HashMap::new(),
            blocked_until_ms: HashMap::new(),
            fetched_episode_ids: HashSet::new(),
            session_requests: 0,
        }
    }

    /// 既取得エピソード ID を登録し、差分取得時の再取得を防ぐ。
    pub fn mark_episode_fetched(&mut self, episode_id: impl Into<String>) {
        self.fetched_episode_ids.insert(episode_id.into());
    }

    pub fn should_skip_episode(&self, episode_id: &str) -> bool {
        self.fetched_episode_ids.contains(episode_id)
    }

    /// 指定ホストへのリクエスト可否を判定する（副作用なし）。
    pub fn check(&self, host: &str, now_ms: u64) -> FetchDecision {
        if !self.policy.enabled {
            return FetchDecision::DisabledByPolicy;
        }
        let normalized = host.trim().trim_end_matches('.').to_ascii_lowercase();
        if normalized.is_empty() || is_auto_fetch_denied_host(&normalized) {
            return FetchDecision::DeniedHost;
        }
        if self.session_requests >= self.policy.max_episodes_per_session {
            return FetchDecision::SessionLimitReached;
        }
        if let Some(&until) = self.blocked_until_ms.get(&normalized)
            && now_ms < until
        {
            return FetchDecision::CircuitOpen {
                retry_after_ms: until - now_ms,
            };
        }
        if let Some(&last) = self.last_request_ms.get(&normalized) {
            let elapsed = now_ms.saturating_sub(last);
            let min_interval_ms = self.effective_min_interval_ms();
            if elapsed < min_interval_ms {
                return FetchDecision::RateLimited {
                    wait_ms: min_interval_ms - elapsed,
                };
            }
        }
        FetchDecision::Allow
    }

    /// 実際にリクエストを開始した時刻を記録する。
    pub fn record_request(&mut self, host: &str, now_ms: u64) {
        let normalized = host.trim().trim_end_matches('.').to_ascii_lowercase();
        self.last_request_ms.insert(normalized, now_ms);
        self.session_requests += 1;
    }

    /// HTTP 応答ステータスに応じてサーキットブレーカーを閉じる（`429`/`503`/`403`）。
    pub fn record_response_status(
        &mut self,
        host: &str,
        status: u16,
        now_ms: u64,
        retry_after_secs: Option<u64>,
    ) {
        if matches!(status, 403 | 429 | 503) {
            let header_ms = retry_after_secs.map(|s| s.saturating_mul(1_000));
            let cooldown_ms = header_ms
                .unwrap_or(self.policy.circuit_breaker_cooldown_ms)
                .max(self.effective_min_interval_ms());
            let normalized = host.trim().trim_end_matches('.').to_ascii_lowercase();
            self.blocked_until_ms
                .insert(normalized, now_ms.saturating_add(cooldown_ms));
        }
    }
}

/// 差分取得用のキャッシュメタデータ。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpisodeCacheEntry {
    pub episode_id: String,
    #[serde(default)]
    pub etag: Option<String>,
    #[serde(default)]
    pub last_modified: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::epub::EpubBook;

    #[test]
    fn converts_aozora_ruby_and_escapes_html() {
        let input = "｜吾輩《わがはい》は猫<script>alert(1)</script>である。";
        let html = convert_aozora_ruby_to_html(input);
        assert_eq!(
            html,
            "<ruby>吾輩<rt>わがはい</rt></ruby>は猫&lt;script&gt;alert(1)&lt;/script&gt;である。"
        );
    }

    #[test]
    fn converts_implicit_kanji_ruby() {
        let html = convert_aozora_ruby_to_html("今日は東京《とうきょう》へ行く。");
        assert_eq!(html, "今日は<ruby>東京<rt>とうきょう</rt></ruby>へ行く。");
    }

    #[test]
    fn builds_valid_epub3_readable_by_core() {
        let meta = NovelMetadata {
            title: "テスト短編".to_string(),
            author: "著者名".to_string(),
            language: "ja".to_string(),
            identifier: "urn:uuid:12345678-1234-1234-1234-1234567890ab".to_string(),
            source_url: Some("https://example.org/novel/1".to_string()),
            direction: WritingDirection::VerticalRtl,
        };
        let chapters = vec![
            NovelChapter {
                title: "第一話".to_string(),
                body_text: "｜羅生門《らしょうもん》の下で。\n\n雨が降っていた。".to_string(),
            },
            NovelChapter {
                title: "第二話".to_string(),
                body_text: "続きの本文。".to_string(),
            },
        ];

        let bytes = build_epub3_bytes(&meta, &chapters).expect("EPUB3 generation should succeed");
        let book = EpubBook::open(&bytes).expect("generated EPUB3 should be readable by EpubBook");
        assert_eq!(book.metadata().title.as_deref(), Some("テスト短編"));
        assert_eq!(book.metadata().creators, vec!["著者名".to_string()]);
        assert_eq!(book.chapters().len(), 2);
    }

    #[test]
    fn rejects_invalid_source_url_and_empty_inputs() {
        let meta = NovelMetadata {
            title: "".to_string(),
            author: String::new(),
            language: "ja".to_string(),
            identifier: String::new(),
            source_url: None,
            direction: WritingDirection::HorizontalLtr,
        };
        assert_eq!(
            build_epub3_bytes(&meta, &[]),
            Err(WebNovelError::EmptyTitle)
        );

        let meta_http = NovelMetadata {
            title: "題名".to_string(),
            source_url: Some("http://insecure.example/1".to_string()),
            ..meta
        };
        let ch = [NovelChapter {
            title: "1".to_string(),
            body_text: "text".to_string(),
        }];
        assert_eq!(
            build_epub3_bytes(&meta_http, &ch),
            Err(WebNovelError::InvalidSourceUrl)
        );
    }

    #[test]
    fn polite_rate_limiter_enforces_interval_opt_in_and_circuit_breaker() {
        let mut disabled = HostRateLimiter::new(PoliteFetchPolicy::default());
        assert_eq!(
            disabled.check("example.org", 10_000),
            FetchDecision::DisabledByPolicy
        );
        disabled.mark_episode_fetched("ep-1");
        assert!(disabled.should_skip_episode("ep-1"));

        let policy = PoliteFetchPolicy::new(100, 2, true);
        assert_eq!(policy.min_interval_ms, MIN_HOST_INTERVAL_MS);

        let mut limiter = HostRateLimiter::new(policy);
        assert_eq!(
            limiter.check("www.pixiv.net", 10_000),
            FetchDecision::DeniedHost
        );
        assert_eq!(limiter.check("example.org", 10_000), FetchDecision::Allow);

        limiter.record_request("example.org", 10_000);
        assert_eq!(
            limiter.check("example.org", 11_000),
            FetchDecision::RateLimited { wait_ms: 2_000 }
        );
        assert_eq!(limiter.check("example.org", 13_000), FetchDecision::Allow);

        limiter.record_response_status("example.org", 429, 13_000, Some(60));
        assert_eq!(
            limiter.check("example.org", 20_000),
            FetchDecision::CircuitOpen {
                retry_after_ms: 53_000
            }
        );

        limiter.record_request("example.org", 75_000);
        assert_eq!(
            limiter.check("example.org", 80_000),
            FetchDecision::SessionLimitReached
        );
    }

    #[test]
    fn polite_rate_limiter_clamps_interval_for_deserialized_and_literal_policies() {
        let deserialized: PoliteFetchPolicy = serde_json::from_str(
            r#"{"min_interval_ms":100,"max_episodes_per_session":5,"circuit_breaker_cooldown_ms":1000,"enabled":true}"#,
        )
        .unwrap();
        assert_eq!(deserialized.min_interval_ms, 100);
        let mut limiter = HostRateLimiter::new(deserialized);
        limiter.record_request("example.org", 10_000);
        assert_eq!(
            limiter.check("example.org", 11_000),
            FetchDecision::RateLimited { wait_ms: 2_000 }
        );

        let literal = PoliteFetchPolicy {
            min_interval_ms: 0,
            max_episodes_per_session: 5,
            circuit_breaker_cooldown_ms: 1_000,
            enabled: true,
        };
        let mut limiter = HostRateLimiter::new(literal);
        limiter.record_request("example.org", 10_000);
        assert_eq!(
            limiter.check("example.org", 10_001),
            FetchDecision::RateLimited { wait_ms: 2_999 }
        );

        let mut limiter = HostRateLimiter::new(PoliteFetchPolicy {
            min_interval_ms: 0,
            max_episodes_per_session: 5,
            circuit_breaker_cooldown_ms: 1_000,
            enabled: true,
        });
        limiter.record_response_status("example.org", 429, 10_000, None);
        assert_eq!(
            limiter.check("example.org", 10_000),
            FetchDecision::CircuitOpen {
                retry_after_ms: 3_000
            }
        );
    }

    #[test]
    fn splits_japanese_markdown_and_prologue_headings() {
        let body = "　プロローグ\nはじめの文。\n\n第一章 出会い\n章の本文。\n\n## 第二章 別れ\n第二章の本文。\n\nエピローグ\n終わりの文。";
        let chapters = split_novel_chapters(body, "短編集");
        assert_eq!(chapters.len(), 4);
        assert_eq!(chapters[0].title, "プロローグ");
        assert_eq!(chapters[0].body_text, "はじめの文。");
        assert_eq!(chapters[1].title, "第一章 出会い");
        assert_eq!(chapters[1].body_text, "章の本文。");
        assert_eq!(chapters[2].title, "第二章 別れ");
        assert_eq!(chapters[2].body_text, "第二章の本文。");
        assert_eq!(chapters[3].title, "エピローグ");
        assert_eq!(chapters[3].body_text, "終わりの文。");
    }

    #[test]
    fn split_keeps_preamble_and_handles_single_or_empty_input() {
        let body = "前書き。\n\n第1章\n本文一。";
        let chapters = split_novel_chapters(body, "作品名");
        assert_eq!(chapters.len(), 2);
        assert_eq!(chapters[0].title, "作品名");
        assert_eq!(chapters[0].body_text, "前書き。");
        assert_eq!(chapters[1].title, "第1章");
        assert_eq!(chapters[1].body_text, "本文一。");

        let single = split_novel_chapters("見出しのない本文だけ。", "作品名");
        assert_eq!(single.len(), 1);
        assert_eq!(single[0].title, "作品名");
        assert_eq!(single[0].body_text, "見出しのない本文だけ。");

        assert!(split_novel_chapters("   \n\t", "作品名").is_empty());
    }

    #[test]
    fn split_ignores_empty_markdown_headings_and_keeps_empty_heading_chapter_safe() {
        let body = "##\n#\n## 第一章\n\n### 見出しでない行";
        let chapters = split_novel_chapters(body, "作品名");
        assert_eq!(chapters.len(), 1);
        assert_eq!(chapters[0].title, "第一章");
        assert_eq!(chapters[0].body_text, "### 見出しでない行");
    }

    #[test]
    fn extracts_local_html_text_and_strips_scripts_styles_and_comments() {
        let html = r#"<!DOCTYPE html>
<html><head><title>題</title><style>body { color: red; }</style></head>
<body>
  <h1>第一章</h1>
  <p>本文 &amp; 続き。</p>
  <!-- コメント -->
  <script>alert("xss");</script>
  <p>二行目 &lt;ok&gt; &#12354;</p>
</body></html>"#;
        let text = extract_text_from_local_html(html);
        assert!(!text.contains("alert"));
        assert!(!text.contains("color: red"));
        assert!(!text.contains("コメント"));
        assert!(text.contains("第一章"));
        assert!(text.contains("本文 & 続き。"));
        assert!(text.contains("二行目 <ok> あ"));
    }

    #[test]
    fn extract_html_body_is_fail_closed_for_unclosed_tags() {
        let html = "<body><p>安全</p><script>alert(1)";
        let text = extract_text_from_local_html(html);
        assert_eq!(text, "安全");

        let body_only = extract_text_from_local_html("<p>のみ</p><style>p{}</style>");
        assert_eq!(body_only, "のみ");
    }

    #[test]
    fn rejects_source_url_with_embedded_credentials() {
        for bad_url in [
            "https://user:secret@example.org/novel/1",
            "https://user@example.org/novel/1",
        ] {
            let meta = NovelMetadata {
                title: "認証情報テスト".to_string(),
                author: String::new(),
                language: "ja".to_string(),
                identifier: String::new(),
                source_url: Some(bad_url.to_string()),
                direction: WritingDirection::HorizontalLtr,
            };
            let chapters = vec![NovelChapter {
                title: "第一章".to_string(),
                body_text: "本文".to_string(),
            }];
            assert_eq!(
                build_epub3_bytes(&meta, &chapters),
                Err(WebNovelError::InvalidSourceUrl),
                "expected rejection for {bad_url}"
            );
        }
    }

    #[test]
    fn rejects_cumulative_chapter_size_above_total_limit() {
        let meta = NovelMetadata {
            title: "巨大小説".to_string(),
            author: String::new(),
            language: "ja".to_string(),
            identifier: String::new(),
            source_url: None,
            direction: WritingDirection::HorizontalLtr,
        };
        let chunk = "a".repeat(MAX_CHAPTER_BYTES);
        let chapter_count = (MAX_TOTAL_CHAPTER_BYTES / MAX_CHAPTER_BYTES) + 1;
        let chapters: Vec<NovelChapter> = (0..chapter_count)
            .map(|i| NovelChapter {
                title: format!("第{}章", i + 1),
                body_text: chunk.clone(),
            })
            .collect();
        assert_eq!(
            build_epub3_bytes(&meta, &chapters),
            Err(WebNovelError::TotalSizeTooLarge)
        );
    }
}
