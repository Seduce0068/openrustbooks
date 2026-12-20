//! Web 小説のローカル保存・EPUB3 変換およびサーバ負荷配慮フェッチ基盤（ADR-0371）。
//!
//! 外部通信は一切行わず、以下の 2 つを native / wasm32 共通の純粋 Rust で提供する:
//! 1. ローカルテキスト／HTML（青空文庫ルビ記法対応）からクリーンな EPUB3 バイト列を生成するビルダー
//! 2. 外部取得を行う場合の fail-closed レート制限・サーキットブレーカー・差分取得ポリシー

use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Write};
use std::net::IpAddr;

use serde::{Deserialize, Serialize};
use url::{Host, Url};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// 1 冊の生成で許容する最大章数（DoS / メモリ枯渇防止）。
pub const MAX_CHAPTERS: usize = 2_000;
/// 1 章あたり許容する最大本文バイト数（4 MiB）。
pub const MAX_CHAPTER_BYTES: usize = 4 * 1024 * 1024;
/// 1 冊の生成で許容する全章合計の最大本文バイト数（64 MiB）。
pub const MAX_TOTAL_CHAPTER_BYTES: usize = 64 * 1024 * 1024;
/// 外部フェッチ時の 1 レスポンスあたり最大バイト数（4 MiB、fail-closed）。
pub const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
/// 外部フェッチ時の最大リダイレクト回数。
pub const MAX_REDIRECTS: usize = 3;
/// 外部フェッチ時の既定 HTTP タイムアウト（秒）。
pub const DEFAULT_FETCH_TIMEOUT_SECS: u64 = 20;
/// 連続 5xx エラーでサーキットブレーカーを開くしきい値。
pub const MAX_CONSECUTIVE_ERRORS: usize = 3;
/// 外部フェッチ時に送信する明示的な User-Agent。
pub const USER_AGENT: &str = "OpenRustBooks/0.2 (+https://github.com/Seduce0068/openrustbooks)";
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
    #[error("自動取得が禁止されているホストです")]
    DeniedHost,
    #[error("非公開・ローカルアドレスへのアクセスは拒否されました")]
    DisallowedAddress,
    #[error("レート制限により待機が必要です ({wait_ms} ms)")]
    RateLimited { wait_ms: u64 },
    #[error("サーバ負荷保護のため一時的に取得を停止しています ({retry_after_ms} ms)")]
    CircuitOpen { retry_after_ms: u64 },
    #[error("1 セッションあたりの最大取得話数上限に達しました")]
    SessionLimitReached,
    #[error("レスポンスサイズが上限 ({MAX_RESPONSE_BYTES} bytes) を超えています")]
    ResponseTooLarge,
    #[error("リダイレクト回数が上限 ({MAX_REDIRECTS}) を超えています")]
    TooManyRedirects,
    #[error("HTTP エラー ({0}) が返されました")]
    HttpStatus(u16),
    #[error("ネットワーク通信に失敗しました: {0}")]
    Network(String),
    #[error("ページの目次または本文を抽出できませんでした")]
    ParseFailed,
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

/// 小説本文コンテナとして優先抽出する属性トークン。
const LOCAL_HTML_BODY_ATTRS: [(&str, &str); 12] = [
    ("id", "novel_honbun"),
    ("class", "novel_honbun"),
    ("class", "p-novel__body"),
    ("class", "js-novel-text"),
    ("class", "widget-episodeBody"),
    ("id", "honbun"),
    ("class", "episode-body"),
    ("class", "p-novel__text"),
    ("class", "p-novel__text--afterword"),
    ("id", "novel_body"),
    ("class", "novel_body"),
    ("class", "widget-episodeBody--text"),
];

/// 本文コンテナ内部を抽出する。見つからない場合は `None`。
fn extract_local_html_body_container(cleaned: &str) -> Option<String> {
    LOCAL_HTML_BODY_ATTRS
        .into_iter()
        .find_map(|(attr, token)| extract_element_by_attr(cleaned, attr, token))
        .filter(|inner| !inner.trim().is_empty())
}

/// 汎用 HTML フォールバックでページ共通のナビゲーション領域を除去する。
fn strip_page_chrome(html: &str) -> String {
    ["header", "nav", "footer", "aside", "form", "noscript"]
        .into_iter()
        .fold(html.to_string(), |acc, tag| strip_tag_block(&acc, tag))
}

/// ローカル HTML から `<script>` / `<style>` / コメントを除去し、
/// タグを落としたプレーンテキスト本文を抽出する（外部通信なし）。
///
/// 既知の小説本文コンテナが存在する場合はその内部だけを対象にし、汎用 HTML の
/// フォールバックでは `<header>` / `<nav>` / `<footer>` / `<aside>` / `<form>` /
/// `<noscript>` を除去してサイト共通のナビ文言を本文へ混入させない。
/// `<body>` が存在する場合はその内側だけを対象にする。未閉じのタグやブロックは
/// fail-closed で以降の内容を破棄する。
pub fn extract_text_from_local_html(html: &str) -> String {
    let cleaned = strip_html_comments(&strip_tag_block(&strip_tag_block(html, "script"), "style"));
    let body_container = extract_local_html_body_container(&cleaned);

    let scope = body_container.as_deref().unwrap_or(cleaned.as_str());
    let lower = scope.to_ascii_lowercase();
    let body_scope = if let Some(open_start) = find_ascii_case_insensitive(&lower, "<body", 0) {
        if let Some(open_end) = lower[open_start..]
            .find('>')
            .map(|idx| open_start + idx + 1)
        {
            let end =
                find_ascii_case_insensitive(&lower, "</body", open_end).unwrap_or(scope.len());
            &scope[open_end..end]
        } else {
            scope
        }
    } else {
        scope
    };
    let fallback_cleaned;
    let body_slice = if body_container.is_some() {
        body_scope
    } else {
        fallback_cleaned = strip_page_chrome(body_scope);
        fallback_cleaned.as_str()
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
    consecutive_errors: HashMap<String, usize>,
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
            consecutive_errors: HashMap::new(),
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

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn remaining_session_requests(&self) -> usize {
        self.policy
            .max_episodes_per_session
            .saturating_sub(self.session_requests)
    }

    /// HTTP 応答ステータスに応じてサーキットブレーカーを閉じる（`429`/`503`/`403` は即時、連続 5xx はしきい値到達時）。
    pub fn record_response_status(
        &mut self,
        host: &str,
        status: u16,
        now_ms: u64,
        retry_after_secs: Option<u64>,
    ) {
        let normalized = host.trim().trim_end_matches('.').to_ascii_lowercase();
        if (200..400).contains(&status) {
            self.consecutive_errors.remove(&normalized);
            return;
        }
        if matches!(status, 403 | 429 | 503) {
            let header_ms = retry_after_secs.map(|s| s.saturating_mul(1_000));
            let cooldown_ms = header_ms
                .unwrap_or(self.policy.circuit_breaker_cooldown_ms)
                .max(self.effective_min_interval_ms());
            self.blocked_until_ms
                .insert(normalized.clone(), now_ms.saturating_add(cooldown_ms));
            self.consecutive_errors
                .insert(normalized, MAX_CONSECUTIVE_ERRORS);
            return;
        }
        if (500..600).contains(&status) {
            let count = self
                .consecutive_errors
                .entry(normalized.clone())
                .and_modify(|c| *c = c.saturating_add(1))
                .or_insert(1);
            if *count >= MAX_CONSECUTIVE_ERRORS {
                let header_ms = retry_after_secs.map(|s| s.saturating_mul(1_000));
                let cooldown_ms = header_ms
                    .unwrap_or(self.policy.circuit_breaker_cooldown_ms)
                    .max(self.effective_min_interval_ms());
                self.blocked_until_ms
                    .insert(normalized, now_ms.saturating_add(cooldown_ms));
            }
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

/// SSRF 対策: 非公開・ローカル・予約済み・IPv4-mapped IPv6 アドレスを fail-closed で拒否する。
pub fn is_disallowed_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let octets = v4.octets();
            let is_cgnat = octets[0] == 100 && (octets[1] & 0b1100_0000) == 64;
            let is_benchmarking = octets[0] == 198 && (octets[1] == 18 || octets[1] == 19);
            let is_reserved = octets[0] >= 240 || octets[0] == 0;
            v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                || v4.is_documentation()
                || is_cgnat
                || is_benchmarking
                || is_reserved
        }
        IpAddr::V6(v6) => {
            let segs = v6.segments();
            let is_ula = (segs[0] & 0xfe00) == 0xfc00;
            let is_link_local = (segs[0] & 0xffc0) == 0xfe80;
            let is_site_local = (segs[0] & 0xffc0) == 0xfec0;
            let is_documentation = segs[0] == 0x2001 && segs[1] == 0x0db8;
            let is_v4_mapped_or_compat = v6.to_ipv4_mapped().is_some() || v6.to_ipv4().is_some();
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || is_ula
                || is_link_local
                || is_site_local
                || is_documentation
                || is_v4_mapped_or_compat
        }
    }
}

fn is_disallowed_domain(domain: &str) -> bool {
    let normalized = domain.trim().trim_end_matches('.').to_ascii_lowercase();
    if normalized.is_empty() {
        return true;
    }
    if normalized == "localhost"
        || normalized.ends_with(".localhost")
        || normalized.ends_with(".local")
        || normalized.ends_with(".localdomain")
        || normalized.ends_with(".internal")
    {
        return true;
    }
    if let Ok(ip) = normalized.parse::<IpAddr>() {
        return is_disallowed_ip(ip);
    }
    false
}

/// 外部フェッチ用の fail-closed URL 検証（HTTPS のみ・userinfo 禁止・SSRF/禁止ホスト拒否）。
pub fn validate_public_https_url(raw: &str) -> Result<Url, WebNovelError> {
    let trimmed = raw.trim();
    let parsed = Url::parse(trimmed).map_err(|_| WebNovelError::InvalidSourceUrl)?;
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(WebNovelError::InvalidSourceUrl);
    }
    let Some(host) = parsed.host() else {
        return Err(WebNovelError::InvalidSourceUrl);
    };
    match host {
        Host::Domain(domain) => {
            if is_disallowed_domain(domain) {
                return Err(WebNovelError::DisallowedAddress);
            }
            if is_auto_fetch_denied_host(domain) {
                return Err(WebNovelError::DeniedHost);
            }
        }
        Host::Ipv4(v4) => {
            if is_disallowed_ip(IpAddr::V4(v4)) {
                return Err(WebNovelError::DisallowedAddress);
            }
        }
        Host::Ipv6(v6) => {
            if is_disallowed_ip(IpAddr::V6(v6)) {
                return Err(WebNovelError::DisallowedAddress);
            }
        }
    }
    Ok(parsed)
}

/// 目次ページから抽出した 1 エピソードのリンク情報。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NovelEpisodeLink {
    pub title: String,
    pub url: String,
}

/// 目次ページ解析結果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractedNovelToc {
    pub title: String,
    pub author: String,
    pub episodes: Vec<NovelEpisodeLink>,
}

/// Web 小説の取得・新着更新結果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FetchedWebNovel {
    pub title: String,
    pub author: String,
    pub source_url: String,
    pub chapter_count: usize,
    pub total_available_chapters: usize,
    pub new_chapters_count: usize,
    pub has_updates: bool,
    pub truncated: bool,
    pub epub_bytes: Vec<u8>,
}

/// 既存章数と目次話数から、今回取得すべき新着範囲を判定する純粋関数。
///
/// 戻り値は `(new_total_count, fetch_count, truncated)`。
pub fn compute_new_episode_slice(
    total_episodes: usize,
    existing_chapters: usize,
    max_episodes: usize,
) -> (usize, usize, bool) {
    let new_total = total_episodes.saturating_sub(existing_chapters);
    let limit = max_episodes.max(1);
    let fetch_count = new_total.min(limit);
    let truncated = new_total > limit;
    (new_total, fetch_count, truncated)
}

fn find_tag_close(html: &str, start: usize) -> Option<usize> {
    let bytes = html.as_bytes();
    let mut i = start;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(q) => {
                if b == q {
                    quote = None;
                }
            }
            None => {
                if b == b'"' || b == b'\'' {
                    quote = Some(b);
                } else if b == b'>' {
                    return Some(i);
                }
            }
        }
        i += 1;
    }
    None
}

fn extract_attr_value(tag_header: &str, attr_name: &str) -> Option<String> {
    let lower = tag_header.to_ascii_lowercase();
    let bytes = tag_header.as_bytes();
    let lower_bytes = lower.as_bytes();
    let needle = attr_name.to_ascii_lowercase();
    let mut cursor = 0;

    while let Some(rel) = lower[cursor..].find(&needle) {
        let pos = cursor + rel;
        let prev_ok = pos == 0 || lower_bytes[pos - 1].is_ascii_whitespace();
        let after_pos = pos + needle.len();
        if !prev_ok || after_pos >= bytes.len() {
            cursor = pos + 1;
            continue;
        }
        let mut eq = after_pos;
        while eq < bytes.len() && bytes[eq].is_ascii_whitespace() {
            eq += 1;
        }
        if eq >= bytes.len() || bytes[eq] != b'=' {
            cursor = pos + 1;
            continue;
        }
        let mut val_start = eq + 1;
        while val_start < bytes.len() && bytes[val_start].is_ascii_whitespace() {
            val_start += 1;
        }
        if val_start >= bytes.len() {
            return None;
        }
        let val = if bytes[val_start] == b'"' || bytes[val_start] == b'\'' {
            let q = bytes[val_start];
            let content_start = val_start + 1;
            let rel_end = tag_header[content_start..].find(q as char)?;
            &tag_header[content_start..content_start + rel_end]
        } else {
            let rel_end = tag_header[val_start..]
                .find(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/')
                .unwrap_or(tag_header.len() - val_start);
            &tag_header[val_start..val_start + rel_end]
        };
        return Some(decode_html_entities(val));
    }
    None
}

fn extract_matching_element_span(
    html: &str,
    open_pos: usize,
    tag_name: &str,
) -> Option<(String, usize)> {
    let open_end = find_tag_close(html, open_pos)?;
    let header = &html[open_pos..=open_end];
    if header.trim_end().ends_with("/>") {
        return Some((String::new(), open_end + 1));
    }
    let content_start = open_end + 1;
    let lower = html.to_ascii_lowercase();
    let open_pat = format!("<{tag_name}");
    let close_pat = format!("</{tag_name}");
    let mut depth = 1usize;
    let mut cursor = content_start;

    while cursor < html.len() {
        let next_open = find_ascii_case_insensitive(&lower, &open_pat, cursor);
        let next_close = find_ascii_case_insensitive(&lower, &close_pat, cursor);
        match (next_open, next_close) {
            (Some(o), Some(c)) if o < c => {
                let after = lower[o + open_pat.len()..].chars().next();
                if matches!(after, Some('>' | '/' | ' ' | '\t' | '\n' | '\r')) {
                    let end = find_tag_close(html, o)?;
                    if !html[o..=end].trim_end().ends_with("/>") {
                        depth += 1;
                    }
                    cursor = end + 1;
                } else {
                    cursor = o + 1;
                }
            }
            (_, Some(c)) => {
                let after = lower[c + close_pat.len()..].chars().next();
                if matches!(after, Some('>' | ' ' | '\t' | '\n' | '\r')) {
                    depth -= 1;
                    if depth == 0 {
                        let end = find_tag_close(html, c).map_or(html.len(), |e| e + 1);
                        return Some((html[content_start..c].to_string(), end));
                    }
                    cursor = find_tag_close(html, c).map_or(html.len(), |e| e + 1);
                } else {
                    cursor = c + 1;
                }
            }
            _ => return None,
        }
    }
    None
}

fn extract_matching_element_inner(html: &str, open_pos: usize, tag_name: &str) -> Option<String> {
    extract_matching_element_span(html, open_pos, tag_name).map(|(inner, _)| inner)
}

fn extract_element_by_attr(html: &str, attr_name: &str, token: &str) -> Option<String> {
    let bytes = html.as_bytes();
    let mut cursor = 0;
    while cursor < bytes.len() {
        let Some(rel) = html[cursor..].find('<') else {
            break;
        };
        let open_pos = cursor + rel;
        let Some(open_end) = find_tag_close(html, open_pos) else {
            break;
        };
        let tag_header = &html[open_pos + 1..open_end];
        if !tag_header.starts_with('/') && !tag_header.starts_with('!') {
            let tag_name = tag_header
                .split(|c: char| c.is_ascii_whitespace() || c == '/')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            if !tag_name.is_empty()
                && let Some(val) = extract_attr_value(tag_header, attr_name)
            {
                let matched = if attr_name.eq_ignore_ascii_case("class") {
                    val.split_whitespace().any(|cls| cls == token)
                } else {
                    val.trim() == token
                };
                if matched
                    && let Some(inner) = extract_matching_element_inner(html, open_pos, &tag_name)
                {
                    return Some(inner);
                }
            }
        }
        cursor = open_end + 1;
    }
    None
}

fn extract_all_elements_by_attr(html: &str, attr_name: &str, token: &str) -> Vec<String> {
    let bytes = html.as_bytes();
    let mut cursor = 0;
    let mut elements = Vec::new();
    while cursor < bytes.len() {
        let Some(rel) = html[cursor..].find('<') else {
            break;
        };
        let open_pos = cursor + rel;
        let Some(open_end) = find_tag_close(html, open_pos) else {
            break;
        };
        let tag_header = &html[open_pos + 1..open_end];
        if !tag_header.starts_with('/') && !tag_header.starts_with('!') {
            let tag_name = tag_header
                .split(|c: char| c.is_ascii_whitespace() || c == '/')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            if !tag_name.is_empty()
                && let Some(val) = extract_attr_value(tag_header, attr_name)
            {
                let matched = if attr_name.eq_ignore_ascii_case("class") {
                    val.split_whitespace().any(|cls| cls == token)
                } else {
                    val.trim() == token
                };
                if matched
                    && let Some((inner, end)) =
                        extract_matching_element_span(html, open_pos, &tag_name)
                {
                    elements.push(inner);
                    cursor = end;
                    continue;
                }
            }
        }
        cursor = open_end + 1;
    }
    elements
}

#[cfg(any(not(target_arch = "wasm32"), test))]
fn contains_element_attr_token(html: &str, attr_name: &str, token: &str) -> bool {
    let bytes = html.as_bytes();
    let mut cursor = 0;
    while cursor < bytes.len() {
        let Some(rel) = html[cursor..].find('<') else {
            break;
        };
        let open_pos = cursor + rel;
        let Some(open_end) = find_tag_close(html, open_pos) else {
            break;
        };
        let tag_header = &html[open_pos + 1..open_end];
        if !tag_header.starts_with('/')
            && !tag_header.starts_with('!')
            && let Some(val) = extract_attr_value(tag_header, attr_name)
        {
            let matched = if attr_name.eq_ignore_ascii_case("class") {
                val.split_whitespace().any(|cls| cls == token)
            } else {
                val.trim() == token
            };
            if matched {
                return true;
            }
        }
        cursor = open_end + 1;
    }
    false
}

fn extract_first_tag_inner(html: &str, tag_name: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let open_pat = format!("<{tag_name}");
    let mut cursor = 0;
    while let Some(pos) = find_ascii_case_insensitive(&lower, &open_pat, cursor) {
        let after = lower[pos + open_pat.len()..].chars().next();
        if matches!(after, Some('>' | '/' | ' ' | '\t' | '\n' | '\r')) {
            return extract_matching_element_inner(html, pos, tag_name);
        }
        cursor = pos + 1;
    }
    None
}

fn extract_meta_content(html: &str, name: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let mut cursor = 0;
    while let Some(pos) = find_ascii_case_insensitive(&lower, "<meta", cursor) {
        let Some(end) = find_tag_close(html, pos) else {
            break;
        };
        let header = &html[pos + 1..end];
        if let Some(meta_name) = extract_attr_value(header, "name")
            && meta_name.eq_ignore_ascii_case(name)
            && let Some(content) = extract_attr_value(header, "content")
        {
            let trimmed = content.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
        cursor = end + 1;
    }
    None
}

fn extract_anchor_links(html: &str) -> Vec<(String, String)> {
    let lower = html.to_ascii_lowercase();
    let mut links = Vec::new();
    let mut cursor = 0;
    while let Some(pos) = find_ascii_case_insensitive(&lower, "<a", cursor) {
        let after = lower[pos + 2..].chars().next();
        if !matches!(after, Some('>' | ' ' | '\t' | '\n' | '\r')) {
            cursor = pos + 2;
            continue;
        }
        let Some(open_end) = find_tag_close(html, pos) else {
            break;
        };
        let header = &html[pos + 1..open_end];
        let Some(close_pos) = find_ascii_case_insensitive(&lower, "</a", open_end + 1) else {
            cursor = open_end + 1;
            continue;
        };
        let Some(close_end) = find_tag_close(html, close_pos) else {
            break;
        };
        if let Some(href) = extract_attr_value(header, "href") {
            let label = extract_text_from_local_html(&html[open_end + 1..close_pos])
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            links.push((href, label));
        }
        cursor = close_end + 1;
    }
    links
}

/// HTML の `<ruby>親<rp>(</rp><rt>ルビ</rt><rp>)</rp></ruby>` を青空文庫ルビ記法へ変換する。
fn convert_html_ruby_to_aozora(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let mut out = String::with_capacity(html.len());
    let mut cursor = 0;

    while let Some(pos) = find_ascii_case_insensitive(&lower, "<ruby", cursor) {
        let after = lower[pos + 5..].chars().next();
        if !matches!(after, Some('>' | ' ' | '\t' | '\n' | '\r')) {
            out.push_str(&html[cursor..pos + 5]);
            cursor = pos + 5;
            continue;
        }
        out.push_str(&html[cursor..pos]);
        let Some(open_end) = find_tag_close(html, pos) else {
            out.push_str(&html[pos..]);
            return out;
        };
        let Some(close_pos) = find_ascii_case_insensitive(&lower, "</ruby", open_end + 1) else {
            out.push_str(&html[pos..]);
            return out;
        };
        let Some(close_end) = find_tag_close(html, close_pos) else {
            out.push_str(&html[pos..]);
            return out;
        };
        let inner = &html[open_end + 1..close_pos];
        let without_rp = strip_tag_block(inner, "rp");
        let rt_text = extract_first_tag_inner(&without_rp, "rt")
            .map(|rt| extract_text_from_local_html(&rt))
            .unwrap_or_default();
        let base_html = strip_tag_block(&without_rp, "rt");
        let base_text = extract_text_from_local_html(&base_html);
        if !base_text.is_empty() && !rt_text.is_empty() {
            out.push('｜');
            out.push_str(&base_text);
            out.push('《');
            out.push_str(&rt_text);
            out.push('》');
        } else {
            out.push_str(&base_text);
        }
        cursor = close_end + 1;
    }

    out.push_str(&html[cursor..]);
    out
}

fn clean_single_line_text(html_fragment: &str) -> String {
    extract_text_from_local_html(html_fragment)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn clean_author_label(raw: &str) -> String {
    let trimmed = raw.trim();
    for prefix in ["作者：", "作者:", "著者：", "著者:"] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            return rest.trim().to_string();
        }
    }
    trimmed.to_string()
}

fn is_syosetu_episode_path(base_path: &str, candidate_path: &str) -> bool {
    let base_trimmed = base_path.trim_matches('/');
    let cand_trimmed = candidate_path.trim_matches('/');
    if base_trimmed.is_empty() {
        return false;
    }
    let Some(rest) = cand_trimmed.strip_prefix(base_trimmed) else {
        return false;
    };
    let rest = rest.trim_matches('/');
    !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit())
}

fn is_kakuyomu_episode_path(base_path: &str, candidate_path: &str) -> bool {
    let base_trimmed = base_path.trim_matches('/');
    let cand_trimmed = candidate_path.trim_matches('/');
    if !cand_trimmed.contains("/episodes/") {
        return false;
    }
    if base_trimmed.starts_with("works/") {
        let work_prefix = base_trimmed
            .split("/episodes/")
            .next()
            .unwrap_or(base_trimmed);
        return cand_trimmed.starts_with(&format!("{work_prefix}/episodes/"));
    }
    true
}

const TOC_CONTAINER_ATTRS: [(&str, &str); 8] = [
    ("class", "p-eplist"),
    ("class", "index_box"),
    ("class", "widget-toc-items"),
    ("class", "toc-episodes"),
    ("id", "p-eplist"),
    ("id", "index_box"),
    ("id", "widget-toc-items"),
    ("id", "toc-episodes"),
];

const EPISODE_BODY_ATTRS: [(&str, &str); 12] = LOCAL_HTML_BODY_ATTRS;

/// 目次ページの特徴（目次コンテナあり・本文コンテナなし）を判定する。
#[cfg(any(not(target_arch = "wasm32"), test))]
fn looks_like_toc_page_without_body(html: &str) -> bool {
    let cleaned = strip_html_comments(&strip_tag_block(&strip_tag_block(html, "script"), "style"));
    let has_toc = TOC_CONTAINER_ATTRS
        .into_iter()
        .any(|(attr, token)| contains_element_attr_token(&cleaned, attr, token));
    let has_body = EPISODE_BODY_ATTRS
        .into_iter()
        .any(|(attr, token)| contains_element_attr_token(&cleaned, attr, token));
    has_toc && !has_body
}

/// 同一作品パスの `?p=2` 以降の目次ページネーション URL を page 番号順で抽出する。
#[cfg(any(not(target_arch = "wasm32"), test))]
fn extract_toc_pagination_urls(base_url: &Url, html: &str) -> Vec<Url> {
    let cleaned = strip_html_comments(&strip_tag_block(&strip_tag_block(html, "script"), "style"));
    let mut pages = Vec::new();
    let mut seen = HashSet::new();
    for (href, _) in extract_anchor_links(&cleaned) {
        let href_trimmed = href.trim();
        if href_trimmed.is_empty() || href_trimmed.starts_with('#') {
            continue;
        }
        let Ok(mut resolved) = base_url.join(href_trimmed) else {
            continue;
        };
        resolved.set_fragment(None);
        let Ok(validated) = validate_public_https_url(resolved.as_str()) else {
            continue;
        };
        if validated.host_str() != base_url.host_str() {
            continue;
        }
        if validated.path().trim_end_matches('/') != base_url.path().trim_end_matches('/') {
            continue;
        }
        let page_no = validated.query_pairs().find_map(|(key, value)| {
            if key == "p" {
                value.parse::<u32>().ok()
            } else {
                None
            }
        });
        let Some(page_no) = page_no.filter(|page| *page > 1) else {
            continue;
        };
        let key = validated.to_string();
        if seen.insert(key) {
            pages.push((page_no, validated));
        }
    }
    pages.sort_by_key(|(page_no, _)| *page_no);
    pages.into_iter().map(|(_, url)| url).collect()
}

/// Web 小説の目次 HTML からタイトル・著者・エピソードリンク一覧を抽出する（オフライン純粋関数）。
pub fn parse_novel_toc(base_url: &Url, html: &str) -> ExtractedNovelToc {
    let cleaned = strip_html_comments(&strip_tag_block(&strip_tag_block(html, "script"), "style"));

    let title = [
        ("class", "p-novel__title"),
        ("class", "novel_title"),
        ("class", "widget-workTitle"),
        ("class", "work-title"),
        ("id", "workTitle"),
    ]
    .into_iter()
    .find_map(|(attr, token)| extract_element_by_attr(&cleaned, attr, token))
    .or_else(|| extract_first_tag_inner(&cleaned, "h1"))
    .or_else(|| extract_first_tag_inner(&cleaned, "title"))
    .map(|frag| clean_single_line_text(&frag))
    .filter(|t| !t.is_empty())
    .unwrap_or_else(|| base_url.host_str().unwrap_or("Web小説").to_string());

    let author = [
        ("class", "p-novel__author"),
        ("class", "novel_writername"),
        ("class", "widget-workAuthor"),
        ("id", "workAuthor-activityName"),
    ]
    .into_iter()
    .find_map(|(attr, token)| extract_element_by_attr(&cleaned, attr, token))
    .map(|frag| clean_author_label(&clean_single_line_text(&frag)))
    .or_else(|| extract_meta_content(&cleaned, "author").map(|a| clean_author_label(&a)))
    .unwrap_or_default();

    let host = base_url.host_str().unwrap_or("").to_ascii_lowercase();
    let is_syosetu = host == "ncode.syosetu.com" || host == "novel18.syosetu.com";
    let is_kakuyomu = host == "kakuyomu.jp" || host.ends_with(".kakuyomu.jp");

    // 目次専用コンテナがあれば、一致するすべての目次コンテナからリンクを抽出する。
    let toc_fragments: Vec<String> = TOC_CONTAINER_ATTRS
        .into_iter()
        .flat_map(|(attr, token)| extract_all_elements_by_attr(&cleaned, attr, token))
        .collect();
    let toc_found = !toc_fragments.is_empty();
    let raw_links = if toc_found {
        toc_fragments
            .iter()
            .flat_map(|fragment| extract_anchor_links(fragment))
            .collect()
    } else {
        extract_anchor_links(&cleaned)
    };

    let base_normalized = base_url.as_str().trim_end_matches('/');
    let mut seen = HashSet::new();
    let mut episodes = Vec::new();

    for (href, label) in raw_links {
        let href_trimmed = href.trim();
        if href_trimmed.is_empty()
            || href_trimmed.starts_with('#')
            || href_trimmed.starts_with("javascript:")
            || href_trimmed.starts_with("mailto:")
        {
            continue;
        }
        let Ok(mut resolved) = base_url.join(href_trimmed) else {
            continue;
        };
        resolved.set_fragment(None);
        let Ok(validated) = validate_public_https_url(resolved.as_str()) else {
            continue;
        };
        if validated.host_str() != base_url.host_str() {
            continue;
        }
        if validated.as_str().trim_end_matches('/') == base_normalized {
            continue;
        }

        let matched = if is_syosetu {
            is_syosetu_episode_path(base_url.path(), validated.path())
        } else if is_kakuyomu {
            is_kakuyomu_episode_path(base_url.path(), validated.path())
        } else if toc_found {
            true
        } else {
            is_syosetu_episode_path(base_url.path(), validated.path())
                || is_kakuyomu_episode_path(base_url.path(), validated.path())
                || validated.path().contains("/episodes/")
                || validated.path().contains("/chapters/")
        };

        if !matched {
            continue;
        }
        let url_str = validated.to_string();
        if !seen.insert(url_str.clone()) {
            continue;
        }
        let ep_title = if label.trim().is_empty() {
            format!("第{}話", episodes.len() + 1)
        } else {
            label
        };
        episodes.push(NovelEpisodeLink {
            title: ep_title,
            url: url_str,
        });
    }

    ExtractedNovelToc {
        title,
        author,
        episodes,
    }
}

/// エピソード HTML から章タイトル・本文テキスト（ルビは青空文庫記法へ保持）を抽出する。
pub fn extract_episode_content(html: &str, fallback_title: &str) -> NovelChapter {
    let cleaned = strip_html_comments(&strip_tag_block(&strip_tag_block(html, "script"), "style"));

    let title = [
        ("class", "p-novel__title"),
        ("class", "novel_subtitle"),
        ("class", "widget-episodeTitle"),
        ("class", "episode-title"),
    ]
    .into_iter()
    .find_map(|(attr, token)| extract_element_by_attr(&cleaned, attr, token))
    .or_else(|| extract_first_tag_inner(&cleaned, "h1"))
    .map(|frag| clean_single_line_text(&frag))
    .filter(|t| !t.is_empty())
    .unwrap_or_else(|| {
        let fb = fallback_title.trim();
        if fb.is_empty() {
            "本文".to_string()
        } else {
            fb.to_string()
        }
    });

    let body_fragment = EPISODE_BODY_ATTRS
        .into_iter()
        .find_map(|(attr, token)| extract_element_by_attr(&cleaned, attr, token))
        .or_else(|| extract_first_tag_inner(&cleaned, "article"))
        .or_else(|| extract_first_tag_inner(&cleaned, "main"))
        .unwrap_or(cleaned);

    let with_aozora_ruby = convert_html_ruby_to_aozora(&body_fragment);
    let body_text = extract_text_from_local_html(&with_aozora_ruby);

    NovelChapter { title, body_text }
}

#[cfg(not(target_arch = "wasm32"))]
pub mod native_fetch {
    //! ネイティブ環境専用のレート制限付き Web 小説フェッチャー（ADR-0371）。

    use std::collections::{HashSet, VecDeque};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use async_trait::async_trait;
    use url::Url;

    use crate::epub::EpubBook;

    use super::{
        DEFAULT_FETCH_TIMEOUT_SECS, DEFAULT_MAX_EPISODES_PER_SESSION, ExtractedNovelToc,
        FetchDecision, FetchedWebNovel, HostRateLimiter, MAX_CHAPTERS, MAX_REDIRECTS,
        MAX_RESPONSE_BYTES, MIN_HOST_INTERVAL_MS, NovelChapter, NovelMetadata, PoliteFetchPolicy,
        USER_AGENT, WebNovelError, WritingDirection, build_epub3_bytes, compute_new_episode_slice,
        convert_html_ruby_to_aozora, extract_episode_content, extract_text_from_local_html,
        extract_toc_pagination_urls, is_disallowed_ip, looks_like_toc_page_without_body,
        parse_novel_toc, validate_public_https_url,
    };

    /// HTTP GET の抽象レスポンス。
    #[derive(Debug, Clone)]
    pub struct HttpFetchResponse {
        pub status: u16,
        pub body: String,
        pub retry_after_secs: Option<u64>,
        pub location: Option<String>,
    }

    /// 外部通信とオフラインモックを切り替える HTTP クライアント抽象。
    #[async_trait]
    pub trait WebNovelHttpClient: Send + Sync {
        async fn get(&self, url: &Url) -> Result<HttpFetchResponse, WebNovelError>;
    }

    /// 本番用 `reqwest` ベースの fail-closed HTTP クライアント。
    pub struct ReqwestWebNovelClient {
        client: reqwest::Client,
    }

    impl ReqwestWebNovelClient {
        pub fn new() -> Result<Self, WebNovelError> {
            let client = reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(DEFAULT_FETCH_TIMEOUT_SECS))
                .user_agent(USER_AGENT)
                .build()
                .map_err(|e| WebNovelError::Network(e.to_string()))?;
            Ok(Self { client })
        }
    }

    #[async_trait]
    impl WebNovelHttpClient for ReqwestWebNovelClient {
        async fn get(&self, url: &Url) -> Result<HttpFetchResponse, WebNovelError> {
            let host = url.host_str().ok_or(WebNovelError::InvalidSourceUrl)?;
            let port = url.port_or_known_default().unwrap_or(443);

            // DNS 解決先 IP に対しても SSRF 検査を適用する（fail-closed）。
            let resolved = tokio::net::lookup_host((host, port))
                .await
                .map_err(|e| WebNovelError::Network(e.to_string()))?;
            let mut saw_any = false;
            for addr in resolved {
                saw_any = true;
                if is_disallowed_ip(addr.ip()) {
                    return Err(WebNovelError::DisallowedAddress);
                }
            }
            if !saw_any {
                return Err(WebNovelError::DisallowedAddress);
            }

            let mut response = self
                .client
                .get(url.clone())
                .send()
                .await
                .map_err(|e| WebNovelError::Network(e.to_string()))?;

            let status = response.status().as_u16();
            let retry_after_secs = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.trim().parse::<u64>().ok());
            let location = response
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string);

            if let Some(content_len) = response.content_length()
                && content_len > MAX_RESPONSE_BYTES as u64
            {
                return Err(WebNovelError::ResponseTooLarge);
            }

            let mut buf = Vec::new();
            while let Some(chunk) = response
                .chunk()
                .await
                .map_err(|e| WebNovelError::Network(e.to_string()))?
            {
                if buf.len().saturating_add(chunk.len()) > MAX_RESPONSE_BYTES {
                    return Err(WebNovelError::ResponseTooLarge);
                }
                buf.extend_from_slice(&chunk);
            }

            let body = String::from_utf8_lossy(&buf).into_owned();
            Ok(HttpFetchResponse {
                status,
                body,
                retry_after_secs,
                location,
            })
        }
    }

    fn current_epoch_ms() -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }

    struct PoliteSession<'a, C: WebNovelHttpClient> {
        client: &'a C,
        limiter: HostRateLimiter,
        enforce_sleep: bool,
        virtual_now_ms: u64,
        total_waited_ms: u64,
    }

    impl<'a, C: WebNovelHttpClient> PoliteSession<'a, C> {
        fn new(client: &'a C, max_requests: usize, enforce_sleep: bool) -> Self {
            let policy = PoliteFetchPolicy::new(MIN_HOST_INTERVAL_MS, max_requests, true);
            Self {
                client,
                limiter: HostRateLimiter::new(policy),
                enforce_sleep,
                virtual_now_ms: if enforce_sleep {
                    current_epoch_ms()
                } else {
                    10_000
                },
                total_waited_ms: 0,
            }
        }

        fn now_ms(&self) -> u64 {
            if self.enforce_sleep {
                current_epoch_ms()
            } else {
                self.virtual_now_ms
            }
        }

        fn remaining_requests(&self) -> usize {
            self.limiter.remaining_session_requests()
        }

        async fn fetch_html(&mut self, initial_url: &Url) -> Result<(Url, String), WebNovelError> {
            let mut current = validate_public_https_url(initial_url.as_str())?;

            for redirect_step in 0..=MAX_REDIRECTS {
                let host = current
                    .host_str()
                    .ok_or(WebNovelError::InvalidSourceUrl)?
                    .to_string();

                let mut now = self.now_ms();
                match self.limiter.check(&host, now) {
                    FetchDecision::Allow => {}
                    FetchDecision::RateLimited { wait_ms } => {
                        self.total_waited_ms = self.total_waited_ms.saturating_add(wait_ms);
                        if self.enforce_sleep {
                            tokio::time::sleep(Duration::from_millis(wait_ms)).await;
                            now = current_epoch_ms();
                        } else {
                            self.virtual_now_ms = self.virtual_now_ms.saturating_add(wait_ms);
                            now = self.virtual_now_ms;
                        }
                    }
                    FetchDecision::DisabledByPolicy => {
                        return Err(WebNovelError::DeniedHost);
                    }
                    FetchDecision::DeniedHost => {
                        return Err(WebNovelError::DeniedHost);
                    }
                    FetchDecision::SessionLimitReached => {
                        return Err(WebNovelError::SessionLimitReached);
                    }
                    FetchDecision::CircuitOpen { retry_after_ms } => {
                        return Err(WebNovelError::CircuitOpen { retry_after_ms });
                    }
                }

                self.limiter.record_request(&host, now);
                let resp = self.client.get(&current).await?;
                self.limiter
                    .record_response_status(&host, resp.status, now, resp.retry_after_secs);

                if matches!(resp.status, 301 | 302 | 303 | 307 | 308) {
                    if redirect_step == MAX_REDIRECTS {
                        return Err(WebNovelError::TooManyRedirects);
                    }
                    let Some(location) = resp.location.as_deref() else {
                        return Err(WebNovelError::HttpStatus(resp.status));
                    };
                    let next = current
                        .join(location.trim())
                        .map_err(|_| WebNovelError::InvalidSourceUrl)?;
                    current = validate_public_https_url(next.as_str())?;
                    continue;
                }

                if !(200..300).contains(&resp.status) {
                    if let FetchDecision::CircuitOpen { retry_after_ms } =
                        self.limiter.check(&host, now)
                    {
                        return Err(WebNovelError::CircuitOpen { retry_after_ms });
                    }
                    return Err(WebNovelError::HttpStatus(resp.status));
                }

                return Ok((current, resp.body));
            }

            Err(WebNovelError::TooManyRedirects)
        }
    }

    fn extract_chapters_from_existing_epub(epub_bytes: &[u8]) -> Option<Vec<NovelChapter>> {
        let book = EpubBook::open(epub_bytes).ok()?;
        let count = book.chapters().len();
        if count == 0 {
            return None;
        }
        let mut chapters = Vec::with_capacity(count);
        for idx in 0..count {
            let title = book
                .chapter_title(idx)
                .ok()
                .flatten()
                .filter(|t| !t.trim().is_empty())
                .unwrap_or_else(|| format!("第{}話", idx + 1));
            let body_text = match book.chapter_html(idx) {
                Ok(html) => extract_text_from_local_html(&convert_html_ruby_to_aozora(&html)),
                Err(_) => book.chapter_text(idx).unwrap_or_default(),
            };
            chapters.push(NovelChapter { title, body_text });
        }
        Some(chapters)
    }

    async fn collect_toc_with_pagination<C: WebNovelHttpClient>(
        session: &mut PoliteSession<'_, C>,
        resolved_url: &Url,
        index_html: &str,
        max_ep: usize,
        target_episodes: usize,
    ) -> Result<(ExtractedNovelToc, bool), WebNovelError> {
        let mut toc = parse_novel_toc(resolved_url, index_html);
        let mut seen_episode_urls: HashSet<String> =
            toc.episodes.iter().map(|ep| ep.url.clone()).collect();
        let mut visited_pages: HashSet<String> = HashSet::from([resolved_url.to_string()]);
        let mut pending: VecDeque<Url> =
            extract_toc_pagination_urls(resolved_url, index_html).into();
        let mut has_more_pages = false;

        while toc.episodes.len() < target_episodes {
            let next_page = loop {
                let Some(candidate) = pending.pop_front() else {
                    break None;
                };
                if visited_pages.insert(candidate.to_string()) {
                    break Some(candidate);
                }
            };
            let Some(page_url) = next_page else {
                break;
            };
            // 話本文取得用の予算を必ず残し、目次ページ取得はその範囲内に収める。
            if session.remaining_requests() <= max_ep {
                has_more_pages = true;
                break;
            }
            let (page_resolved, page_html) = match session.fetch_html(&page_url).await {
                Ok(value) => value,
                Err(WebNovelError::SessionLimitReached) => {
                    has_more_pages = true;
                    break;
                }
                Err(error) => return Err(error),
            };
            let page_toc = parse_novel_toc(&page_resolved, &page_html);
            for episode in page_toc.episodes {
                if seen_episode_urls.insert(episode.url.clone()) {
                    toc.episodes.push(episode);
                }
            }
            for next_page in extract_toc_pagination_urls(&page_resolved, &page_html) {
                let key = next_page.to_string();
                if !visited_pages.contains(&key) && !pending.iter().any(|url| url.as_str() == key) {
                    pending.push_back(next_page);
                }
            }
        }

        if toc.episodes.len() >= target_episodes && !pending.is_empty() {
            has_more_pages = true;
        }
        Ok((toc, has_more_pages))
    }

    /// URL から Web 小説を取得し、EPUB3 を生成する（本番用）。
    pub async fn fetch_web_novel_from_url(
        url: &str,
        vertical: bool,
        max_episodes: Option<usize>,
    ) -> Result<FetchedWebNovel, WebNovelError> {
        let client = ReqwestWebNovelClient::new()?;
        fetch_web_novel_with_client(&client, url, vertical, max_episodes, true).await
    }

    /// 登録済み Web 小説の新着話を確認し、新着があれば追記した最新 EPUB3 を生成する（本番用）。
    pub async fn check_web_novel_updates(
        source_url: &str,
        existing_chapters: usize,
        existing_epub_bytes: Option<&[u8]>,
        vertical: bool,
        max_episodes: Option<usize>,
    ) -> Result<FetchedWebNovel, WebNovelError> {
        let client = ReqwestWebNovelClient::new()?;
        check_web_novel_updates_with_client(
            &client,
            source_url,
            existing_chapters,
            existing_epub_bytes,
            vertical,
            max_episodes,
            true,
        )
        .await
    }

    /// 任意の `WebNovelHttpClient` を用いて Web 小説を取得・EPUB3 化する（テスト可能）。
    pub async fn fetch_web_novel_with_client<C: WebNovelHttpClient>(
        client: &C,
        url: &str,
        vertical: bool,
        max_episodes: Option<usize>,
        enforce_sleep: bool,
    ) -> Result<FetchedWebNovel, WebNovelError> {
        let validated = validate_public_https_url(url)?;
        let max_ep = max_episodes
            .unwrap_or(DEFAULT_MAX_EPISODES_PER_SESSION)
            .clamp(1, MAX_CHAPTERS);
        // 目次 + 最大話数 + リダイレクト余裕分をセッション上限に設定する。
        let session_budget = max_ep.saturating_add(MAX_REDIRECTS).saturating_add(2);
        let mut session = PoliteSession::new(client, session_budget, enforce_sleep);

        let (resolved_url, index_html) = session.fetch_html(&validated).await?;
        let (toc, has_more_toc_pages) =
            collect_toc_with_pagination(&mut session, &resolved_url, &index_html, max_ep, max_ep)
                .await?;

        let direction = if vertical {
            WritingDirection::VerticalRtl
        } else {
            WritingDirection::HorizontalLtr
        };

        let mut chapters = Vec::new();
        let total_available;
        let truncated;

        if toc.episodes.is_empty() {
            if looks_like_toc_page_without_body(&index_html) {
                return Err(WebNovelError::ParseFailed);
            }
            // 単一ページ小説（短編・汎用 HTML）のフォールバック抽出。
            let single = extract_episode_content(&index_html, &toc.title);
            if single.body_text.trim().is_empty() {
                return Err(WebNovelError::ParseFailed);
            }
            chapters.push(single);
            total_available = 1;
            truncated = false;
        } else {
            total_available = toc.episodes.len();
            let (_, fetch_count, is_truncated) =
                compute_new_episode_slice(total_available, 0, max_ep);
            truncated = is_truncated || has_more_toc_pages;
            for ep in toc.episodes.iter().take(fetch_count) {
                let ep_url = validate_public_https_url(&ep.url)?;
                let (_, ep_html) = session.fetch_html(&ep_url).await?;
                let chapter = extract_episode_content(&ep_html, &ep.title);
                chapters.push(chapter);
            }
        }

        let metadata = NovelMetadata {
            title: toc.title.clone(),
            author: toc.author.clone(),
            language: "ja".to_string(),
            identifier: format!("urn:openrustbooks:web-novel:{}", resolved_url),
            source_url: Some(resolved_url.to_string()),
            direction,
        };
        let epub_bytes = build_epub3_bytes(&metadata, &chapters)?;
        let chapter_count = chapters.len();

        Ok(FetchedWebNovel {
            title: toc.title,
            author: toc.author,
            source_url: resolved_url.to_string(),
            chapter_count,
            total_available_chapters: total_available,
            new_chapters_count: chapter_count,
            has_updates: true,
            truncated,
            epub_bytes,
        })
    }

    /// 任意の `WebNovelHttpClient` を用いて新着話チェック＋差分追記 EPUB3 を生成する（テスト可能）。
    pub async fn check_web_novel_updates_with_client<C: WebNovelHttpClient>(
        client: &C,
        source_url: &str,
        existing_chapters: usize,
        existing_epub_bytes: Option<&[u8]>,
        vertical: bool,
        max_episodes: Option<usize>,
        enforce_sleep: bool,
    ) -> Result<FetchedWebNovel, WebNovelError> {
        let validated = validate_public_https_url(source_url)?;
        let max_ep = max_episodes
            .unwrap_or(DEFAULT_MAX_EPISODES_PER_SESSION)
            .clamp(1, MAX_CHAPTERS);
        let session_budget = max_ep.saturating_add(MAX_REDIRECTS).saturating_add(2);
        let mut session = PoliteSession::new(client, session_budget, enforce_sleep);

        let (resolved_url, index_html) = session.fetch_html(&validated).await?;
        let target_episodes = existing_chapters.saturating_add(max_ep);
        let (toc, has_more_toc_pages) = collect_toc_with_pagination(
            &mut session,
            &resolved_url,
            &index_html,
            max_ep,
            target_episodes,
        )
        .await?;

        if toc.episodes.is_empty() {
            if looks_like_toc_page_without_body(&index_html) {
                return Err(WebNovelError::ParseFailed);
            }
            // 単一ページ作品: 既存章数が 1 以上なら新着なし扱い。
            if existing_chapters >= 1 {
                return Ok(FetchedWebNovel {
                    title: toc.title,
                    author: toc.author,
                    source_url: resolved_url.to_string(),
                    chapter_count: existing_chapters,
                    total_available_chapters: 1,
                    new_chapters_count: 0,
                    has_updates: false,
                    truncated: has_more_toc_pages,
                    epub_bytes: Vec::new(),
                });
            }
            let single = extract_episode_content(&index_html, &toc.title);
            if single.body_text.trim().is_empty() {
                return Err(WebNovelError::ParseFailed);
            }
            let direction = if vertical {
                WritingDirection::VerticalRtl
            } else {
                WritingDirection::HorizontalLtr
            };
            let metadata = NovelMetadata {
                title: toc.title.clone(),
                author: toc.author.clone(),
                language: "ja".to_string(),
                identifier: format!("urn:openrustbooks:web-novel:{}", resolved_url),
                source_url: Some(resolved_url.to_string()),
                direction,
            };
            let epub_bytes = build_epub3_bytes(&metadata, &[single])?;
            return Ok(FetchedWebNovel {
                title: toc.title,
                author: toc.author,
                source_url: resolved_url.to_string(),
                chapter_count: 1,
                total_available_chapters: 1,
                new_chapters_count: 1,
                has_updates: true,
                truncated: false,
                epub_bytes,
            });
        }

        let total_available = toc.episodes.len();
        let (new_total, fetch_count, truncated) =
            compute_new_episode_slice(total_available, existing_chapters, max_ep);

        if new_total == 0 {
            return Ok(FetchedWebNovel {
                title: toc.title,
                author: toc.author,
                source_url: resolved_url.to_string(),
                chapter_count: existing_chapters,
                total_available_chapters: total_available,
                new_chapters_count: 0,
                has_updates: false,
                truncated: has_more_toc_pages,
                epub_bytes: Vec::new(),
            });
        }

        let direction = if vertical {
            WritingDirection::VerticalRtl
        } else {
            WritingDirection::HorizontalLtr
        };

        // 既存 EPUB が利用可能かつ章数が一致する場合は新着分だけ追加取得して追記する。
        let mut chapters = if let Some(existing_bytes) = existing_epub_bytes
            && let Some(parsed_existing) = extract_chapters_from_existing_epub(existing_bytes)
            && parsed_existing.len() == existing_chapters
        {
            let mut merged = parsed_existing;
            for ep in toc
                .episodes
                .iter()
                .skip(existing_chapters)
                .take(fetch_count)
            {
                let ep_url = validate_public_https_url(&ep.url)?;
                let (_, ep_html) = session.fetch_html(&ep_url).await?;
                merged.push(extract_episode_content(&ep_html, &ep.title));
            }
            merged
        } else {
            // 既存 EPUB が未キャッシュの場合は先頭から最大話数まで取得して最新 EPUB3 を構成する。
            let target_total = total_available.min(max_ep);
            let mut rebuilt = Vec::with_capacity(target_total);
            for ep in toc.episodes.iter().take(target_total) {
                let ep_url = validate_public_https_url(&ep.url)?;
                let (_, ep_html) = session.fetch_html(&ep_url).await?;
                rebuilt.push(extract_episode_content(&ep_html, &ep.title));
            }
            rebuilt
        };

        if chapters.is_empty() {
            return Err(WebNovelError::EmptyChapters);
        }
        if chapters.len() > MAX_CHAPTERS {
            chapters.truncate(MAX_CHAPTERS);
        }

        let metadata = NovelMetadata {
            title: toc.title.clone(),
            author: toc.author.clone(),
            language: "ja".to_string(),
            identifier: format!("urn:openrustbooks:web-novel:{}", resolved_url),
            source_url: Some(resolved_url.to_string()),
            direction,
        };
        let epub_bytes = build_epub3_bytes(&metadata, &chapters)?;
        let chapter_count = chapters.len();

        Ok(FetchedWebNovel {
            title: toc.title,
            author: toc.author,
            source_url: resolved_url.to_string(),
            chapter_count,
            total_available_chapters: total_available,
            new_chapters_count: fetch_count,
            has_updates: true,
            truncated: truncated || has_more_toc_pages,
            epub_bytes,
        })
    }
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
    fn extracts_only_known_novel_body_container_and_skips_site_navigation() {
        let html = r#"<!DOCTYPE html>
<html><body>
<header><nav>小説検索 ログイン</nav></header>
<div class="p-novel__body"><p>合成本文</p><p>次の段落</p></div>
<footer>フッター</footer>
</body></html>"#;
        let text = extract_text_from_local_html(html);
        assert_eq!(text, "合成本文\n\n次の段落");
        assert!(!text.contains("小説検索"));
        assert!(!text.contains("フッター"));

        let with_id = r#"<html><body>
<nav>共通ナビ</nav>
<div id="novel_honbun"><p>ID 本文</p></div>
</body></html>"#;
        assert_eq!(extract_text_from_local_html(with_id), "ID 本文");

        let with_class = r#"<html><body>
<header>ヘッダー</header>
<div class="js-novel-text"><p>JS 本文</p></div>
</body></html>"#;
        assert_eq!(extract_text_from_local_html(with_class), "JS 本文");

        let with_honbun_id = r#"<html><body>
<nav>共通ナビ</nav>
<div id="honbun"><p>汎用本文</p></div>
</body></html>"#;
        assert_eq!(extract_text_from_local_html(with_honbun_id), "汎用本文");
    }

    #[test]
    fn generic_html_fallback_strips_page_chrome_blocks() {
        let html = r#"<!DOCTYPE html>
<html><body>
<header><nav>小説検索 ログイン</nav></header>
<nav>作品一覧 ランキング</nav>
<aside>広告枠</aside>
<main><p>合成本文</p><p>続き本文</p></main>
<form><label>検索</label><input type="search" value="入力"><button>送信</button></form>
<noscript>JavaScript を有効にしてください</noscript>
<footer>サイト共通フッター</footer>
</body></html>"#;
        let text = extract_text_from_local_html(html);
        assert_eq!(text, "合成本文\n\n続き本文");
        for excluded in [
            "小説検索",
            "ログイン",
            "作品一覧",
            "ランキング",
            "広告枠",
            "検索",
            "送信",
            "JavaScript",
            "サイト共通フッター",
        ] {
            assert!(
                !text.contains(excluded),
                "除去対象が残っています: {excluded}"
            );
        }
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

    #[test]
    fn validate_public_https_url_blocks_ssrf_and_denied_hosts() {
        for bad_scheme_or_cred in [
            "http://example.org/novel/1",
            "ftp://example.org/novel/1",
            "file:///etc/passwd",
            "https://user:pass@example.org/novel/1",
            "https://user@example.org/novel/1",
            "not-a-url",
        ] {
            assert_eq!(
                validate_public_https_url(bad_scheme_or_cred),
                Err(WebNovelError::InvalidSourceUrl),
                "expected InvalidSourceUrl for {bad_scheme_or_cred}"
            );
        }

        for disallowed in [
            "https://localhost/novel",
            "https://sub.localhost/novel",
            "https://printer.local/novel",
            "https://metadata.internal/novel",
            "https://127.0.0.1/novel",
            "https://10.0.0.1/novel",
            "https://172.16.0.1/novel",
            "https://192.168.1.10/novel",
            "https://169.254.169.254/latest/meta-data",
            "https://0.0.0.0/novel",
            "https://255.255.255.255/novel",
            "https://224.0.0.1/novel",
            "https://100.64.0.1/novel",
            "https://[::1]/novel",
            "https://[::]/novel",
            "https://[fe80::1]/novel",
            "https://[fc00::1]/novel",
            "https://[ff02::1]/novel",
            "https://[::ffff:127.0.0.1]/novel",
            "https://[::ffff:192.168.0.1]/novel",
        ] {
            assert_eq!(
                validate_public_https_url(disallowed),
                Err(WebNovelError::DisallowedAddress),
                "expected DisallowedAddress for {disallowed}"
            );
        }

        assert_eq!(
            validate_public_https_url("https://novel.pixiv.net/12345"),
            Err(WebNovelError::DeniedHost)
        );

        assert!(validate_public_https_url("https://ncode.syosetu.com/n1234ab/").is_ok());
        assert!(validate_public_https_url("https://kakuyomu.jp/works/117735405488").is_ok());
    }

    #[test]
    fn parses_syosetu_and_kakuyomu_toc_and_extracts_ruby_body() {
        let syosetu_url = Url::parse("https://ncode.syosetu.com/n1234ab/").unwrap();
        let syosetu_html = r#"<!DOCTYPE html><html><body>
            <h1 class="p-novel__title">異世界テスト記</h1>
            <div class="p-novel__author">作者：テスト著者</div>
            <div class="p-eplist">
                <a class="p-eplist__subtitle" href="/n1234ab/1/">第一話 はじまり</a>
                <a class="p-eplist__subtitle" href="/n1234ab/2/">第二話 旅立ち</a>
                <a href="https://evil.example/other">外部リンク</a>
            </div>
        </body></html>"#;
        let toc = parse_novel_toc(&syosetu_url, syosetu_html);
        assert_eq!(toc.title, "異世界テスト記");
        assert_eq!(toc.author, "テスト著者");
        assert_eq!(toc.episodes.len(), 2);
        assert_eq!(toc.episodes[0].url, "https://ncode.syosetu.com/n1234ab/1/");
        assert_eq!(toc.episodes[1].title, "第二話 旅立ち");

        let ep_html = r#"<html><body>
            <h1 class="p-novel__title">第一話 はじまり</h1>
            <div class="p-novel__body">
                <p><ruby>魔法<rp>(</rp><rt>まほう</rt><rp>)</rp></ruby>を使った。</p>
                <script>alert(1)</script>
                <p>次の段落。</p>
            </div>
        </body></html>"#;
        let chapter = extract_episode_content(ep_html, "fallback");
        assert_eq!(chapter.title, "第一話 はじまり");
        assert!(chapter.body_text.contains("｜魔法《まほう》を使った。"));
        assert!(chapter.body_text.contains("次の段落。"));
        assert!(!chapter.body_text.contains("alert"));

        let kakuyomu_url = Url::parse("https://kakuyomu.jp/works/999").unwrap();
        let kakuyomu_html = r#"<html><body>
            <h1 id="workTitle">カクヨム作品</h1>
            <meta name="author" content="カクヨム著者" />
            <div class="widget-toc-items">
                <a href="/works/999/episodes/101">エピソード1</a>
                <a href="/works/999/episodes/102">エピソード2</a>
            </div>
        </body></html>"#;
        let k_toc = parse_novel_toc(&kakuyomu_url, kakuyomu_html);
        assert_eq!(k_toc.title, "カクヨム作品");
        assert_eq!(k_toc.author, "カクヨム著者");
        assert_eq!(k_toc.episodes.len(), 2);
        assert_eq!(
            k_toc.episodes[0].url,
            "https://kakuyomu.jp/works/999/episodes/101"
        );
    }

    #[test]
    fn consecutive_5xx_errors_open_circuit_breaker() {
        let policy = PoliteFetchPolicy::new(MIN_HOST_INTERVAL_MS, 10, true);
        let mut limiter = HostRateLimiter::new(policy);
        limiter.record_response_status("example.org", 500, 10_000, None);
        assert_eq!(limiter.check("example.org", 15_000), FetchDecision::Allow);
        limiter.record_response_status("example.org", 502, 15_000, None);
        assert_eq!(limiter.check("example.org", 20_000), FetchDecision::Allow);
        limiter.record_response_status("example.org", 500, 20_000, None);
        assert!(matches!(
            limiter.check("example.org", 25_000),
            FetchDecision::CircuitOpen { .. }
        ));
    }

    #[test]
    fn parse_novel_toc_merges_all_matching_toc_containers() {
        let base = Url::parse("https://ncode.syosetu.com/n0000aa/").unwrap();
        let html = r#"<html><body>
            <h1 class="p-novel__title">合成作品</h1>
            <div class="p-eplist">
                <a href="/n0000aa/1/">第1話 はじまり</a>
                <a href="/n0000aa/2/">第2話 つづき</a>
            </div>
            <div class="index_box">
                <a href="/n0000aa/3/">第3話 さらに</a>
            </div>
            <div class="widget-toc-items">
                <a href="/n0000aa/4/">第4話 後半</a>
            </div>
            <div class="toc-episodes">
                <a href="/n0000aa/5/">第5話 結末</a>
            </div>
        </body></html>"#;
        let toc = parse_novel_toc(&base, html);
        assert_eq!(toc.title, "合成作品");
        let urls: Vec<&str> = toc.episodes.iter().map(|ep| ep.url.as_str()).collect();
        assert_eq!(
            urls,
            vec![
                "https://ncode.syosetu.com/n0000aa/1/",
                "https://ncode.syosetu.com/n0000aa/2/",
                "https://ncode.syosetu.com/n0000aa/3/",
                "https://ncode.syosetu.com/n0000aa/4/",
                "https://ncode.syosetu.com/n0000aa/5/",
            ]
        );
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn extract_toc_pagination_urls_only_keeps_same_work_page_links() {
        let base = Url::parse("https://ncode.syosetu.com/n0000aa/").unwrap();
        let html = r#"<html><body>
            <a href="/n0000aa/?p=3">3</a>
            <a href="/n0000aa/?p=2">2</a>
            <a href="/n0000aa/?p=1">1</a>
            <a href="/n0000aa/1/">1</a>
            <a href="/n9999zz/?p=2">別作品</a>
            <a href="https://127.0.0.1/n0000aa/?p=4">ローカル</a>
        </body></html>"#;
        let pages = extract_toc_pagination_urls(&base, html);
        let urls: Vec<&str> = pages.iter().map(Url::as_str).collect();
        assert_eq!(
            urls,
            vec![
                "https://ncode.syosetu.com/n0000aa/?p=2",
                "https://ncode.syosetu.com/n0000aa/?p=3",
            ]
        );
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn toc_page_without_body_markers_is_detected() {
        assert!(looks_like_toc_page_without_body(
            r#"<html><body><div class="p-eplist"></div></body></html>"#
        ));
        assert!(looks_like_toc_page_without_body(
            r#"<html><body><div id="index_box"><a href="/x/1/">1</a></div></body></html>"#
        ));
        assert!(!looks_like_toc_page_without_body(
            r#"<html><body><div class="p-eplist"></div><div class="p-novel__body"><p>本文</p></div></body></html>"#
        ));
        assert!(!looks_like_toc_page_without_body(
            r#"<html><body><article><p>本文</p></article></body></html>"#
        ));
    }

    #[cfg(not(target_arch = "wasm32"))]
    mod native_fetch_tests {
        use std::collections::HashMap;
        use std::sync::Mutex;

        use async_trait::async_trait;

        use super::*;
        use crate::web_novel::native_fetch::{
            HttpFetchResponse, WebNovelHttpClient, check_web_novel_updates_with_client,
            fetch_web_novel_with_client,
        };

        struct MockHttpClient {
            responses: HashMap<String, HttpFetchResponse>,
            requested_urls: Mutex<Vec<String>>,
        }

        impl MockHttpClient {
            fn new(entries: Vec<(&str, HttpFetchResponse)>) -> Self {
                let responses = entries
                    .into_iter()
                    .map(|(k, v)| (k.to_string(), v))
                    .collect();
                Self {
                    responses,
                    requested_urls: Mutex::new(Vec::new()),
                }
            }

            fn requested(&self) -> Vec<String> {
                self.requested_urls.lock().unwrap().clone()
            }
        }

        #[async_trait]
        impl WebNovelHttpClient for MockHttpClient {
            async fn get(&self, url: &Url) -> Result<HttpFetchResponse, WebNovelError> {
                self.requested_urls.lock().unwrap().push(url.to_string());
                self.responses
                    .get(url.as_str())
                    .cloned()
                    .ok_or(WebNovelError::HttpStatus(404))
            }
        }

        fn ok_html(body: &str) -> HttpFetchResponse {
            HttpFetchResponse {
                status: 200,
                body: body.to_string(),
                retry_after_secs: None,
                location: None,
            }
        }

        #[tokio::test]
        async fn fetches_multi_chapter_novel_and_appends_only_new_chapters_on_update() {
            let toc_2 = r#"<html><body>
                <h1 class="p-novel__title">テスト連載</h1>
                <div class="p-novel__author">作者：山田</div>
                <div class="p-eplist">
                    <a href="/n9999zz/1/">第1話</a>
                    <a href="/n9999zz/2/">第2話</a>
                </div>
            </body></html>"#;
            let ep1 = r#"<html><body><h1 class="p-novel__title">第1話</h1><div class="p-novel__body"><p>一話本文。</p></div></body></html>"#;
            let ep2 = r#"<html><body><h1 class="p-novel__title">第2話</h1><div class="p-novel__body"><p>二話本文。</p></div></body></html>"#;
            let ep3 = r#"<html><body><h1 class="p-novel__title">第3話</h1><div class="p-novel__body"><p>三話の新着本文。</p></div></body></html>"#;

            let initial_client = MockHttpClient::new(vec![
                ("https://ncode.syosetu.com/n9999zz/", ok_html(toc_2)),
                ("https://ncode.syosetu.com/n9999zz/1/", ok_html(ep1)),
                ("https://ncode.syosetu.com/n9999zz/2/", ok_html(ep2)),
            ]);

            let initial = fetch_web_novel_with_client(
                &initial_client,
                "https://ncode.syosetu.com/n9999zz/",
                true,
                Some(10),
                false,
            )
            .await
            .expect("initial fetch should succeed");

            assert_eq!(initial.title, "テスト連載");
            assert_eq!(initial.author, "山田");
            assert_eq!(initial.chapter_count, 2);
            assert_eq!(initial.total_available_chapters, 2);
            let book = EpubBook::open(&initial.epub_bytes).expect("valid EPUB3");
            assert_eq!(book.chapters().len(), 2);

            // 更新なし時は目次のみ取得し、本文リクエストは行わない。
            let no_update_client =
                MockHttpClient::new(vec![("https://ncode.syosetu.com/n9999zz/", ok_html(toc_2))]);
            let no_update = check_web_novel_updates_with_client(
                &no_update_client,
                "https://ncode.syosetu.com/n9999zz/",
                2,
                Some(&initial.epub_bytes),
                true,
                Some(10),
                false,
            )
            .await
            .expect("no-update check should succeed");
            assert!(!no_update.has_updates);
            assert_eq!(no_update.new_chapters_count, 0);
            assert!(no_update.epub_bytes.is_empty());
            assert_eq!(no_update_client.requested().len(), 1);

            // 新着 1 話追加時は目次 + 第3話のみを取得し、既存 2 話へ追記した 3 章 EPUB3 を生成する。
            let toc_3 = r#"<html><body>
                <h1 class="p-novel__title">テスト連載</h1>
                <div class="p-novel__author">作者：山田</div>
                <div class="p-eplist">
                    <a href="/n9999zz/1/">第1話</a>
                    <a href="/n9999zz/2/">第2話</a>
                    <a href="/n9999zz/3/">第3話</a>
                </div>
            </body></html>"#;
            let update_client = MockHttpClient::new(vec![
                ("https://ncode.syosetu.com/n9999zz/", ok_html(toc_3)),
                ("https://ncode.syosetu.com/n9999zz/3/", ok_html(ep3)),
            ]);
            let updated = check_web_novel_updates_with_client(
                &update_client,
                "https://ncode.syosetu.com/n9999zz/",
                2,
                Some(&initial.epub_bytes),
                true,
                Some(10),
                false,
            )
            .await
            .expect("incremental update should succeed");
            assert!(updated.has_updates);
            assert_eq!(updated.new_chapters_count, 1);
            assert_eq!(updated.chapter_count, 3);
            assert_eq!(
                update_client.requested(),
                vec![
                    "https://ncode.syosetu.com/n9999zz/".to_string(),
                    "https://ncode.syosetu.com/n9999zz/3/".to_string(),
                ]
            );
            let updated_book = EpubBook::open(&updated.epub_bytes).expect("updated EPUB3 valid");
            assert_eq!(updated_book.chapters().len(), 3);
            assert!(
                updated_book
                    .chapter_text(2)
                    .unwrap()
                    .contains("三話の新着本文。")
            );
        }

        #[tokio::test]
        async fn falls_back_to_single_page_extraction_and_blocks_ssrf_redirects() {
            let single_html = r#"<html><head><title>短編タイトル</title></head>
                <body><article><h1>短編タイトル</h1><p>単一ページの本文。</p></article></body></html>"#;
            let single_client = MockHttpClient::new(vec![(
                "https://example.org/short-story",
                ok_html(single_html),
            )]);
            let fetched = fetch_web_novel_with_client(
                &single_client,
                "https://example.org/short-story",
                false,
                Some(5),
                false,
            )
            .await
            .expect("single page fetch should succeed");
            assert_eq!(fetched.chapter_count, 1);
            assert_eq!(fetched.title, "短編タイトル");

            let redirect_ssrf = MockHttpClient::new(vec![(
                "https://example.org/redirect",
                HttpFetchResponse {
                    status: 302,
                    body: String::new(),
                    retry_after_secs: None,
                    location: Some("https://127.0.0.1/secret".to_string()),
                },
            )]);
            let err = fetch_web_novel_with_client(
                &redirect_ssrf,
                "https://example.org/redirect",
                false,
                Some(5),
                false,
            )
            .await
            .expect_err("SSRF redirect must fail closed");
            assert_eq!(err, WebNovelError::DisallowedAddress);
        }

        #[tokio::test]
        async fn circuit_breaker_triggers_on_429() {
            let rate_limited = MockHttpClient::new(vec![(
                "https://example.org/busy",
                HttpFetchResponse {
                    status: 429,
                    body: String::new(),
                    retry_after_secs: Some(120),
                    location: None,
                },
            )]);
            let err = fetch_web_novel_with_client(
                &rate_limited,
                "https://example.org/busy",
                false,
                Some(5),
                false,
            )
            .await
            .expect_err("429 should trigger circuit breaker");
            assert!(matches!(err, WebNovelError::CircuitOpen { .. }));
        }

        #[tokio::test]
        async fn follows_syosetu_toc_pagination_within_max_episodes() {
            let toc_page1 = r#"<html><body>
                <h1 class="p-novel__title">合成連載</h1>
                <div class="p-novel__author">作者：合成著者</div>
                <div class="p-eplist">
                    <a href="/n0000ab/1/">第1話</a>
                </div>
                <a href="/n0000ab/?p=2">2</a>
            </body></html>"#;
            let toc_page2 = r#"<html><body>
                <h1 class="p-novel__title">合成連載</h1>
                <div class="p-eplist">
                    <a href="/n0000ab/2/">第2話</a>
                    <a href="/n0000ab/3/">第3話</a>
                </div>
            </body></html>"#;
            let ep1 =
                r#"<html><body><div class="p-novel__body"><p>一話本文。</p></div></body></html>"#;
            let ep2 =
                r#"<html><body><div class="p-novel__body"><p>二話本文。</p></div></body></html>"#;
            let ep3 =
                r#"<html><body><div class="p-novel__body"><p>三話本文。</p></div></body></html>"#;
            let client = MockHttpClient::new(vec![
                ("https://ncode.syosetu.com/n0000ab/", ok_html(toc_page1)),
                ("https://ncode.syosetu.com/n0000ab/?p=2", ok_html(toc_page2)),
                ("https://ncode.syosetu.com/n0000ab/1/", ok_html(ep1)),
                ("https://ncode.syosetu.com/n0000ab/2/", ok_html(ep2)),
                ("https://ncode.syosetu.com/n0000ab/3/", ok_html(ep3)),
            ]);
            let fetched = fetch_web_novel_with_client(
                &client,
                "https://ncode.syosetu.com/n0000ab/",
                false,
                Some(10),
                false,
            )
            .await
            .expect("paginated fetch should succeed");
            assert_eq!(fetched.chapter_count, 3);
            assert_eq!(fetched.total_available_chapters, 3);
            assert!(!fetched.truncated);
            assert!(
                client
                    .requested()
                    .contains(&"https://ncode.syosetu.com/n0000ab/?p=2".to_string())
            );
            let book = EpubBook::open(&fetched.epub_bytes).expect("valid epub");
            assert_eq!(book.chapters().len(), 3);
            assert!(book.chapter_text(2).unwrap().contains("三話本文。"));

            let limited = MockHttpClient::new(vec![
                ("https://ncode.syosetu.com/n0000ab/", ok_html(toc_page1)),
                ("https://ncode.syosetu.com/n0000ab/1/", ok_html(ep1)),
                ("https://ncode.syosetu.com/n0000ab/?p=2", ok_html(toc_page2)),
            ]);
            let limited_fetch = fetch_web_novel_with_client(
                &limited,
                "https://ncode.syosetu.com/n0000ab/",
                false,
                Some(1),
                false,
            )
            .await
            .expect("max episode limited fetch");
            assert_eq!(limited_fetch.chapter_count, 1);
            assert!(limited_fetch.truncated);
            assert!(
                !limited
                    .requested()
                    .contains(&"https://ncode.syosetu.com/n0000ab/?p=2".to_string())
            );
        }

        #[tokio::test]
        async fn update_check_follows_toc_pagination_for_new_chapters() {
            let toc_page1 = r#"<html><body>
                <h1 class="p-novel__title">合成連載</h1>
                <div class="p-eplist">
                    <a href="/n0000ac/1/">第1話</a>
                </div>
                <a href="/n0000ac/?p=2">2</a>
            </body></html>"#;
            let toc_page2 = r#"<html><body>
                <h1 class="p-novel__title">合成連載</h1>
                <div class="p-eplist">
                    <a href="/n0000ac/2/">第2話</a>
                </div>
            </body></html>"#;
            let ep1 =
                r#"<html><body><div class="p-novel__body"><p>既存本文。</p></div></body></html>"#;
            let ep2 =
                r#"<html><body><div class="p-novel__body"><p>新着本文。</p></div></body></html>"#;
            let initial = MockHttpClient::new(vec![
                ("https://ncode.syosetu.com/n0000ac/", ok_html(toc_page1)),
                ("https://ncode.syosetu.com/n0000ac/1/", ok_html(ep1)),
                ("https://ncode.syosetu.com/n0000ac/?p=2", ok_html(toc_page2)),
                ("https://ncode.syosetu.com/n0000ac/2/", ok_html(ep2)),
            ]);
            let base_epub = fetch_web_novel_with_client(
                &initial,
                "https://ncode.syosetu.com/n0000ac/",
                false,
                Some(1),
                false,
            )
            .await
            .expect("initial paginated fetch")
            .epub_bytes;

            let update_client = MockHttpClient::new(vec![
                ("https://ncode.syosetu.com/n0000ac/", ok_html(toc_page1)),
                ("https://ncode.syosetu.com/n0000ac/?p=2", ok_html(toc_page2)),
                ("https://ncode.syosetu.com/n0000ac/2/", ok_html(ep2)),
            ]);
            let updated = check_web_novel_updates_with_client(
                &update_client,
                "https://ncode.syosetu.com/n0000ac/",
                1,
                Some(&base_epub),
                false,
                Some(10),
                false,
            )
            .await
            .expect("paginated update check");
            assert!(updated.has_updates);
            assert_eq!(updated.new_chapters_count, 1);
            assert_eq!(updated.chapter_count, 2);
            assert_eq!(updated.total_available_chapters, 2);
            assert!(
                update_client
                    .requested()
                    .contains(&"https://ncode.syosetu.com/n0000ac/?p=2".to_string())
            );
        }

        #[tokio::test]
        async fn toc_html_without_episode_body_returns_parse_failed_instead_of_fallback() {
            let toc_only = r#"<html><body>
                <h1 class="p-novel__title">合成目次</h1>
                <div class="p-eplist"></div>
            </body></html>"#;
            let client = MockHttpClient::new(vec![(
                "https://ncode.syosetu.com/n0000ad/",
                ok_html(toc_only),
            )]);
            let err = fetch_web_novel_with_client(
                &client,
                "https://ncode.syosetu.com/n0000ad/",
                false,
                Some(5),
                false,
            )
            .await
            .expect_err("toc page must not become plain text chapter");
            assert_eq!(err, WebNovelError::ParseFailed);

            let update_client = MockHttpClient::new(vec![(
                "https://ncode.syosetu.com/n0000ad/",
                ok_html(toc_only),
            )]);
            let update_err = check_web_novel_updates_with_client(
                &update_client,
                "https://ncode.syosetu.com/n0000ad/",
                0,
                None,
                false,
                Some(5),
                false,
            )
            .await
            .expect_err("toc page must fail update check too");
            assert_eq!(update_err, WebNovelError::ParseFailed);
        }
    }
}
