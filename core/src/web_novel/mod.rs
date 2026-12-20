//! Web 小説のローカル保存・EPUB3 変換およびサーバ負荷配慮フェッチ基盤（ADR-0371）。
//!
//! 外部通信は一切行わず、以下の 2 つを native / wasm32 共通の純粋 Rust で提供する:
//! 1. ローカルテキスト／HTML（青空文庫ルビ記法対応）からクリーンな EPUB3 バイト列を生成するビルダー
//! 2. 外部取得を行う場合の fail-closed レート制限・サーキットブレーカー・差分取得ポリシー

use serde::{Deserialize, Serialize};

mod epub_builder;
mod html;
#[cfg(not(target_arch = "wasm32"))]
pub mod native_fetch;
mod policy;
#[cfg(test)]
mod tests;
mod text;
mod toc;

pub use epub_builder::build_epub3_bytes;
pub use html::extract_text_from_local_html;
pub use policy::{
    EpisodeCacheEntry, FetchDecision, HostRateLimiter, PoliteFetchPolicy,
    compute_new_episode_slice, is_auto_fetch_denied_host, is_disallowed_ip,
    validate_public_https_url,
};
pub use text::{convert_aozora_ruby_to_html, escape_xml, split_novel_chapters};
pub use toc::{extract_episode_content, parse_novel_toc};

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
