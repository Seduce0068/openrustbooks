//! Web 小説 URL 取得・新着話チェック Tauri コマンド（ADR-0371）。
//!
//! 外部フェッチは `openrustbooks_core::web_novel::native_fetch` へ委譲し、
//! エラーは内部パス・ホスト・生レスポンスを含めない固定の日本語文言へ変換する。

use openrustbooks_core::web_novel::{
    FetchedWebNovel, WebNovelError,
    native_fetch::{
        check_web_novel_updates as core_check_updates, fetch_web_novel_from_url as core_fetch_url,
    },
};
use serde::{Deserialize, Serialize};

/// `fetch_web_novel_from_url` の入力 DTO。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FetchWebNovelRequest {
    pub url: String,
    #[serde(default)]
    pub vertical: bool,
    #[serde(default)]
    pub max_episodes: Option<usize>,
}

/// `check_web_novel_updates` の入力 DTO。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckWebNovelUpdatesRequest {
    pub source_url: String,
    pub existing_chapters: usize,
    #[serde(default)]
    pub existing_epub_bytes: Option<Vec<u8>>,
    #[serde(default)]
    pub vertical: bool,
    #[serde(default)]
    pub max_episodes: Option<usize>,
}

/// Web 小説取得・新着確認の IPC 応答 DTO。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebNovelFetchResponse {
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

impl From<FetchedWebNovel> for WebNovelFetchResponse {
    fn from(value: FetchedWebNovel) -> Self {
        Self {
            title: value.title,
            author: value.author,
            source_url: value.source_url,
            chapter_count: value.chapter_count,
            total_available_chapters: value.total_available_chapters,
            new_chapters_count: value.new_chapters_count,
            has_updates: value.has_updates,
            truncated: value.truncated,
            epub_bytes: value.epub_bytes,
        }
    }
}

/// `WebNovelError` を内部情報・パス・機密を含めない固定の日本語エラー文言へ変換する。
pub(crate) fn web_novel_error_message(error: &WebNovelError) -> &'static str {
    match error {
        WebNovelError::EmptyTitle => "作品タイトルを取得できませんでした。",
        WebNovelError::EmptyChapters => "取得できる章が見つかりませんでした。",
        WebNovelError::TooManyChapters => {
            "章数が上限を超えているため EPUB を生成できませんでした。"
        }
        WebNovelError::ChapterTooLarge { .. } => {
            "章本文のサイズが上限を超えているため処理できませんでした。"
        }
        WebNovelError::TotalSizeTooLarge => {
            "作品全体のサイズが大きすぎるため EPUB を生成できませんでした。"
        }
        WebNovelError::InvalidSourceUrl => {
            "URL の形式が不正です。https:// で始まる公開 URL を指定してください。"
        }
        WebNovelError::DeniedHost => "このサイトは自動取得の対象外（禁止ホスト）です。",
        WebNovelError::DisallowedAddress => {
            "ローカルまたは非公開ネットワークのアドレスにはアクセスできません。"
        }
        WebNovelError::RateLimited { .. } => {
            "リクエスト間隔の制限により一時的に待機が必要です。しばらくしてから再試行してください。"
        }
        WebNovelError::CircuitOpen { .. } => {
            "接続先サーバの負荷保護のため一時的に取得を停止しています。時間をおいて再試行してください。"
        }
        WebNovelError::SessionLimitReached => "1 回の取得上限話数に達しました。",
        WebNovelError::ResponseTooLarge => "取得ページのサイズが大きすぎるため処理を中断しました。",
        WebNovelError::TooManyRedirects => "リダイレクト回数が上限を超えたため取得を中断しました。",
        WebNovelError::HttpStatus(404) => "指定されたページが見つかりませんでした（HTTP 404）。",
        WebNovelError::HttpStatus(403) => "接続先サイトからアクセスが拒否されました（HTTP 403）。",
        WebNovelError::HttpStatus(429) => {
            "接続先サイトからアクセス制限が返されました（HTTP 429）。時間をおいて再試行してください。"
        }
        WebNovelError::HttpStatus(_) => {
            "接続先サイトからエラー応答が返されました。時間をおいて再試行してください。"
        }
        WebNovelError::Network(_) => {
            "接続先サイトへの通信に失敗しました。ネットワーク接続と URL を確認してください。"
        }
        WebNovelError::ParseFailed => "ページから目次または本文を抽出できませんでした。",
        WebNovelError::Zip(_) => "EPUB3 ファイルの生成に失敗しました。",
    }
}

/// Web 小説 URL をレート制限付きでフェッチし、EPUB3 と書誌メタデータを返す。
#[tauri::command]
pub async fn fetch_web_novel_from_url(
    request: FetchWebNovelRequest,
) -> Result<WebNovelFetchResponse, String> {
    core_fetch_url(&request.url, request.vertical, request.max_episodes)
        .await
        .map(WebNovelFetchResponse::from)
        .map_err(|err| web_novel_error_message(&err).to_string())
}

/// 登録済み Web 小説の新着話を確認し、新着があれば追記済みの最新 EPUB3 を返す。
#[tauri::command]
pub async fn check_web_novel_updates(
    request: CheckWebNovelUpdatesRequest,
) -> Result<WebNovelFetchResponse, String> {
    core_check_updates(
        &request.source_url,
        request.existing_chapters,
        request.existing_epub_bytes.as_deref(),
        request.vertical,
        request.max_episodes,
    )
    .await
    .map(WebNovelFetchResponse::from)
    .map_err(|err| web_novel_error_message(&err).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_novel_error_message_never_leaks_internal_details() {
        let secret = "sk-secret-token";
        let path = "/home/user/.config/secret";
        let host = "https://internal.corp.local";

        let cases = [
            WebNovelError::Network(format!("failed {host} {path} {secret}")),
            WebNovelError::Zip(format!("io err at {path} {secret}")),
            WebNovelError::ChapterTooLarge {
                title: format!("secret-{secret}-{path}"),
            },
            WebNovelError::InvalidSourceUrl,
            WebNovelError::DisallowedAddress,
            WebNovelError::DeniedHost,
            WebNovelError::CircuitOpen {
                retry_after_ms: 90_000,
            },
            WebNovelError::HttpStatus(503),
        ];

        for err in cases {
            let msg = web_novel_error_message(&err);
            assert!(!msg.is_empty());
            for needle in [secret, path, host] {
                assert!(!msg.contains(needle), "IPC error leaked {needle}: {msg}");
            }
        }
    }
}
