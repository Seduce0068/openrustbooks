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
    if parsed.scheme() != "https" || parsed.host_str().is_none() {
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
    for ch in chapters {
        if ch.body_text.len() > MAX_CHAPTER_BYTES {
            return Err(WebNovelError::ChapterTooLarge {
                title: ch.title.clone(),
            });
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
}
