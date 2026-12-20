//! 本棚（ライブラリ）ホーム UI と WebNovelReader バックアップ取り込み。

use leptos::prelude::*;
use leptos_router::hooks::use_navigate;

#[cfg(target_arch = "wasm32")]
use crate::config::is_tauri_runtime;
use crate::converter::{
    WebNovelConverter, event_input_value, set_pending_local_epub_with_position_key,
};
#[cfg(target_arch = "wasm32")]
use crate::converter::{local_file_title, web_novel_filename};
#[cfg(target_arch = "wasm32")]
use crate::share_target::{
    SharedUrlInbox, extract_shared_url, extract_shared_url_from_query, query_has_share_parameter,
};
use crate::storage_bookshelf::{
    BackupImportLimit, BookshelfItem, BookshelfSortOrder, BookshelfViewMode, add_tag_to_item,
    assign_stable_position_key_if_missing, bookshelf_page_bounds, bookshelf_page_count,
    bookshelf_position_key, cache_bookshelf_epub, clamp_bookshelf_page, collect_all_tags,
    filter_and_sort_bookshelf, get_cached_bookshelf_epub, has_bookshelf_epub_available,
    load_backup_import_limit, load_bookshelf, load_bookshelf_view_mode,
    remove_cached_bookshelf_epub, remove_tag_from_item, save_backup_import_limit, save_bookshelf,
    save_bookshelf_view_mode, validate_web_novel_url_input,
};
#[cfg(target_arch = "wasm32")]
use crate::storage_bookshelf::{
    BookshelfUpsertOutcome, bookmark_title_from_url, delete_bookshelf_epub,
    find_bookshelf_match_index, load_bookshelf_epub, load_persisted_bookshelf_epub_ids,
    persist_bookshelf_epub, replace_persisted_bookshelf_epub_ids, stable_url_source_key,
    unmark_persisted_bookshelf_epub_id, upsert_bookshelf_item_with_outcome,
};
use crate::web_novel_schedule::{
    ScheduledFetchInterval, ScheduledFetchSettings, load_scheduled_fetch_settings,
    save_scheduled_fetch_settings,
};
#[cfg(target_arch = "wasm32")]
use crate::web_novel_schedule::{
    format_batch_fetch_cancelled, format_batch_fetch_progress, format_batch_fetch_summary,
    scheduled_fetch_due, select_batch_fetch_targets,
};

#[cfg(target_arch = "wasm32")]
use crate::storage::{format_saved_at, now_millis};

/// 本棚のステータス種別。通知文言の部分一致ではなく明示的な種別で管理する。
#[cfg_attr(not(any(target_arch = "wasm32", test)), allow(dead_code))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum BookshelfStatusKind {
    #[default]
    Empty,
    Busy,
    Ok,
    Warning,
    Error,
}

impl BookshelfStatusKind {
    pub(crate) fn as_data_state(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Busy => "busy",
            Self::Ok => "ok",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct BookshelfStatus {
    pub(crate) kind: BookshelfStatusKind,
    pub(crate) message: String,
}

#[cfg_attr(not(any(target_arch = "wasm32", test)), allow(dead_code))]
impl BookshelfStatus {
    pub(crate) fn busy(message: impl Into<String>) -> Self {
        Self {
            kind: BookshelfStatusKind::Busy,
            message: message.into(),
        }
    }

    pub(crate) fn ok(message: impl Into<String>) -> Self {
        Self {
            kind: BookshelfStatusKind::Ok,
            message: message.into(),
        }
    }

    pub(crate) fn warning(message: impl Into<String>) -> Self {
        Self {
            kind: BookshelfStatusKind::Warning,
            message: message.into(),
        }
    }

    pub(crate) fn error(message: impl Into<String>) -> Self {
        Self {
            kind: BookshelfStatusKind::Error,
            message: message.into(),
        }
    }
}

/// WebNovelReader バックアップ取り込み結果の通知文言を組み立てる。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn format_backup_import_status(
    added: usize,
    updated: usize,
    duplicate_or_skipped: usize,
    failed: usize,
    first_error: Option<&str>,
) -> String {
    let reached_shelf = added > 0 || updated > 0 || duplicate_or_skipped > 0;
    if !reached_shelf && failed == 0 {
        return "取り込める作品が見つかりませんでした。".to_string();
    }
    if !reached_shelf {
        return match first_error {
            Some(reason) if !reason.trim().is_empty() => format!(
                "インポートに失敗しました（新規 0 冊・更新 0 冊・重複/スキップ 0 冊・失敗 {failed} 件 — {reason}）。"
            ),
            _ => format!(
                "インポートに失敗しました（新規 0 冊・更新 0 冊・重複/スキップ 0 冊・失敗 {failed} 件）。"
            ),
        };
    }
    let summary = format!(
        "取り込み結果: 新規 {added} 冊・更新 {updated} 冊・重複/スキップ {duplicate_or_skipped} 冊・失敗 {failed} 件。"
    );
    if failed > 0
        && let Some(reason) = first_error
        && !reason.trim().is_empty()
    {
        format!("{summary}（最初の失敗: {reason}）")
    } else {
        summary
    }
}

/// バックアップ取り込み結果からステータス種別を決める。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn backup_import_status_kind(
    added: usize,
    updated: usize,
    duplicate_or_skipped: usize,
    failed: usize,
) -> BookshelfStatusKind {
    let saved = added + updated + duplicate_or_skipped;
    if failed > 0 && saved > 0 {
        BookshelfStatusKind::Warning
    } else if failed > 0 {
        BookshelfStatusKind::Error
    } else if saved > 0 {
        BookshelfStatusKind::Ok
    } else {
        BookshelfStatusKind::Warning
    }
}

/// 取り込み上限超過時のアクション案内付きメッセージを組み立てる。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn format_backup_too_large_message(limit_mib: u32) -> String {
    format!(
        "バックアップファイルが大きすぎます（上限: {limit_mib} MiB）。『取り込み上限』を 256 MiB 以上（必要ならカスタム／制限なし）へ変更してから再度選択してください。"
    )
}

/// バックアップ取り込み中の進捗表示を組み立てる。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn format_import_progress_message(
    processed: usize,
    total: usize,
    warning: Option<&str>,
) -> String {
    match warning.map(str::trim).filter(|message| !message.is_empty()) {
        Some(warning) => format!("取込中: {processed} / {total} 冊…（{warning}）"),
        None => format!("取込中: {processed} / {total} 冊…"),
    }
}

/// URL 入力検証エラーを Warning ステータスへ変換する。
pub(crate) fn url_input_error_status(message: impl Into<String>) -> BookshelfStatus {
    BookshelfStatus::warning(message)
}

#[cfg(target_arch = "wasm32")]
fn format_last_opened(ts: f64) -> String {
    let formatted = format_saved_at(ts);
    if formatted.is_empty() {
        "未閲覧".to_string()
    } else {
        formatted
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn format_last_opened(_ts: f64) -> String {
    "未閲覧".to_string()
}

/// 同期的な WASM 解析へ入る前に 1 ティック譲り、DOM の進行表示を画面へ描画させる。
#[cfg(target_arch = "wasm32")]
async fn yield_to_browser_paint() {
    use wasm_bindgen_futures::JsFuture;

    let promise = js_sys::Promise::new(&mut |resolve, _reject| {
        if let Some(window) = web_sys::window() {
            let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, 0);
        } else {
            let _ = resolve.call0(&wasm_bindgen::JsValue::UNDEFINED);
        }
    });
    let _ = JsFuture::from(promise).await;
}

/// 非同期処理終了時に取り込み中フラグを必ず解除するガード。
#[cfg(target_arch = "wasm32")]
struct ImportBusyGuard(WriteSignal<bool>);

#[cfg(target_arch = "wasm32")]
impl Drop for ImportBusyGuard {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

/// WebNovelReader バックアップファイル（`.json` / `.zip`）を読み込み、本棚へ登録する。
#[cfg(target_arch = "wasm32")]
fn handle_backup_file_selection(
    event: web_sys::Event,
    import_limit: BackupImportLimit,
    import_busy: ReadSignal<bool>,
    set_import_busy: WriteSignal<bool>,
    items: ReadSignal<Vec<BookshelfItem>>,
    set_items: WriteSignal<Vec<BookshelfItem>>,
    set_cache_revision: WriteSignal<u64>,
    set_status: WriteSignal<BookshelfStatus>,
) {
    use js_sys::Uint8Array;
    use openrustbooks_core::novel_archive::BackupImportSession;
    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::{JsFuture, spawn_local};

    if import_busy.get_untracked() {
        return;
    }

    let Some(input) = event
        .target()
        .and_then(|target| target.dyn_into::<web_sys::HtmlInputElement>().ok())
    else {
        return;
    };
    let Some(file) = input.files().and_then(|files| files.item(0)) else {
        return;
    };

    let filename = file.name();
    let lower = filename.to_ascii_lowercase();
    let is_json = lower.ends_with(".json");
    let is_zip = lower.ends_with(".zip");
    if !is_json && !is_zip {
        input.set_value("");
        set_status.set(BookshelfStatus::error(
            "対応形式は .json または .zip のバックアップファイルです。",
        ));
        return;
    }

    let max_bytes = import_limit.max_bytes();
    let max_mib = import_limit.max_mib();
    if !file.size().is_finite() {
        input.set_value("");
        set_status.set(BookshelfStatus::error(
            "バックアップファイルのサイズを取得できませんでした。",
        ));
        return;
    }
    if let Some(limit) = max_bytes
        && file.size() > limit as f64
    {
        input.set_value("");
        let label_mib = max_mib.unwrap_or(0);
        set_status.set(BookshelfStatus::error(format_backup_too_large_message(
            label_mib,
        )));
        return;
    }

    set_import_busy.set(true);
    set_status.set(BookshelfStatus::busy(format!(
        "{filename} を解析しています…"
    )));

    spawn_local(async move {
        let _busy_guard = ImportBusyGuard(set_import_busy);

        // Android WebView では array_buffer() 完了前に input.value を空にすると
        // File ハンドルが無効化されることがあるため、読み込み完了後にリセットする。
        let buffer_result = JsFuture::from(file.array_buffer()).await;
        input.set_value("");

        let buffer = match buffer_result {
            Ok(buf) => buf,
            Err(_) => {
                set_status.set(BookshelfStatus::error(
                    "バックアップファイルを読み込めませんでした。",
                ));
                return;
            }
        };
        let bytes = Uint8Array::new(&buffer).to_vec();
        if let Some(limit) = max_bytes
            && bytes.len() > limit
        {
            let label_mib = max_mib.unwrap_or(0);
            set_status.set(BookshelfStatus::error(format_backup_too_large_message(
                label_mib,
            )));
            return;
        }

        // 同期的な WASM 解析へ入る前に 1 ティック譲り、「解析しています…」を確実に描画する。
        yield_to_browser_paint().await;

        let vertical = crate::reader_settings::load_settings().vertical;
        let session_result: Result<BackupImportSession, String> = if is_json {
            let result = match std::str::from_utf8(&bytes) {
                Ok(text) => BackupImportSession::from_json_str(text, vertical, max_bytes)
                    .map_err(|err| err.to_string()),
                Err(_) => Err("JSON ファイルを UTF-8 として読み取れませんでした。".to_string()),
            };
            drop(bytes);
            result
        } else {
            let fallback_title = local_file_title(&filename);
            BackupImportSession::from_zip_bytes(bytes, &fallback_title, vertical, max_bytes)
                .map_err(|err| err.to_string())
        };

        let mut session = match session_result {
            Ok(session) => session,
            Err(reason) => {
                if reason == "JSON ファイルを UTF-8 として読み取れませんでした。"
                {
                    set_status.set(BookshelfStatus::error(reason));
                } else {
                    set_status.set(BookshelfStatus::error(format!(
                        "インポートに失敗しました: {reason}"
                    )));
                }
                return;
            }
        };
        let total_books = session.total_books();

        let now = now_millis();
        let mut current = items.get_untracked();
        let mut added = 0usize;
        let mut updated = 0usize;
        let mut duplicate_or_skipped = 0usize;
        let mut cached_any = false;
        let mut persistence_warning: Option<String> = None;

        set_status.set(BookshelfStatus::busy(format_import_progress_message(
            0,
            total_books,
            persistence_warning.as_deref(),
        )));

        loop {
            yield_to_browser_paint().await;
            let book = match session.next_book() {
                Ok(Some(book)) => book,
                Ok(None) => break,
                Err(err) => {
                    if added > 0 || updated > 0 {
                        let _ = save_bookshelf(&current);
                        set_items.set(current);
                    }
                    set_status.set(BookshelfStatus::error(format!(
                        "インポートに失敗しました: {err}"
                    )));
                    return;
                }
            };
            let processed = session.processed_books();
            let generated_id = format!("wnr-{}", uuid::Uuid::new_v4());
            let epub_filename = web_novel_filename(&book.title);
            let mut incoming = BookshelfItem {
                id: generated_id.clone(),
                title: book.title,
                author: book.author,
                filename: epub_filename.clone(),
                position_key: String::new(),
                favorite: book.favorite,
                tags: book.tags,
                progress_percent: book.progress_percent,
                last_opened_at: 0.0,
                added_at: now,
                chapter_count: book.chapter_count,
                source_url: book.source_url,
                stable_source_key: book.stable_source_key,
            };
            let resolved_id = find_bookshelf_match_index(&current, &incoming)
                .map(|idx| current[idx].id.clone())
                .unwrap_or(generated_id);
            incoming.id = resolved_id.clone();
            if let Some(epub_bytes) = book.epub_bytes {
                if !epub_bytes.is_empty() {
                    match persist_bookshelf_epub(&resolved_id, &epub_bytes).await {
                        Ok(()) => {}
                        Err(err) => {
                            cache_bookshelf_epub(&resolved_id, epub_filename, epub_bytes);
                            cached_any = true;
                            if persistence_warning.is_none() {
                                persistence_warning = Some(err.user_message().to_string());
                            }
                        }
                    }
                }
            }
            match upsert_bookshelf_item_with_outcome(&mut current, incoming) {
                BookshelfUpsertOutcome::Inserted => added += 1,
                BookshelfUpsertOutcome::Updated => updated += 1,
                BookshelfUpsertOutcome::DuplicateOrSkipped => duplicate_or_skipped += 1,
            }
            set_status.set(BookshelfStatus::busy(format_import_progress_message(
                processed,
                total_books,
                persistence_warning.as_deref(),
            )));
        }

        if added > 0 || updated > 0 {
            let _ = save_bookshelf(&current);
            set_items.set(current);
        }
        if cached_any {
            set_cache_revision.update(|revision| *revision = revision.wrapping_add(1));
        }

        let failed_count = session.failed_count();
        let first_error = session.errors().first().cloned();
        let mut message = format_backup_import_status(
            added,
            updated,
            duplicate_or_skipped,
            failed_count,
            first_error.as_deref(),
        );
        let mut kind =
            backup_import_status_kind(added, updated, duplicate_or_skipped, failed_count);
        if let Some(warning) = persistence_warning {
            message.push(' ');
            message.push_str(&warning);
            if kind == BookshelfStatusKind::Ok {
                kind = BookshelfStatusKind::Warning;
            }
        }
        set_status.set(BookshelfStatus { kind, message });
    });
}

#[cfg(not(target_arch = "wasm32"))]
#[allow(clippy::too_many_arguments)]
fn handle_backup_file_selection(
    _event: web_sys::Event,
    _import_limit: BackupImportLimit,
    _import_busy: ReadSignal<bool>,
    _set_import_busy: WriteSignal<bool>,
    _items: ReadSignal<Vec<BookshelfItem>>,
    _set_items: WriteSignal<Vec<BookshelfItem>>,
    _set_cache_revision: WriteSignal<u64>,
    set_status: WriteSignal<BookshelfStatus>,
) {
    set_status.set(BookshelfStatus::warning(
        "バックアップ取り込みはブラウザ版で利用できます。",
    ));
}

/// Web 小説 URL 取得結果の通知文言を組み立てる。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn format_url_fetch_status(
    title: &str,
    chapter_count: usize,
    total_available: usize,
    truncated: bool,
) -> String {
    if truncated {
        format!(
            "「{title}」を {chapter_count} / {total_available} 話まで取得し、EPUB3 として本棚へ保存しました（上限により一部のみ取得）。"
        )
    } else {
        format!("「{title}」を全 {chapter_count} 話取得し、EPUB3 として本棚へ保存しました。")
    }
}

/// 新着話確認結果の通知文言を組み立てる。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn format_update_check_status(
    title: &str,
    has_updates: bool,
    new_chapters: usize,
    chapter_count: usize,
    total_available: usize,
    truncated: bool,
) -> String {
    if !has_updates || new_chapters == 0 {
        format!("「{title}」に新着話はありませんでした（全 {total_available} 話）。")
    } else if truncated {
        format!(
            "「{title}」の新着 {new_chapters} 話を追記しました（現在 {chapter_count} / {total_available} 話・上限により一部のみ取得）。"
        )
    } else {
        format!(
            "「{title}」の新着 {new_chapters} 話を追記し、EPUB3 を更新しました（全 {chapter_count} 話）。"
        )
    }
}

#[cfg(target_arch = "wasm32")]
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct FetchWebNovelRequestDto {
    url: String,
    vertical: bool,
    max_episodes: Option<usize>,
}

#[cfg(target_arch = "wasm32")]
#[derive(serde::Serialize)]
struct FetchWebNovelCommandArgs {
    request: FetchWebNovelRequestDto,
}

#[cfg(target_arch = "wasm32")]
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct CheckWebNovelUpdatesRequestDto {
    source_url: String,
    existing_chapters: usize,
    existing_epub_bytes: Option<Vec<u8>>,
    vertical: bool,
    max_episodes: Option<usize>,
}

#[cfg(target_arch = "wasm32")]
#[derive(serde::Serialize)]
struct CheckWebNovelUpdatesCommandArgs {
    request: CheckWebNovelUpdatesRequestDto,
}

#[cfg(target_arch = "wasm32")]
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct WebNovelFetchResponseDto {
    title: String,
    author: String,
    source_url: String,
    chapter_count: usize,
    total_available_chapters: usize,
    new_chapters_count: usize,
    has_updates: bool,
    truncated: bool,
    epub_bytes: Vec<u8>,
}

#[cfg(target_arch = "wasm32")]
async fn invoke_tauri_web_novel(
    command: &str,
    args: &wasm_bindgen::JsValue,
) -> Result<WebNovelFetchResponseDto, String> {
    use crate::config::TauriInvokeError;

    let result = crate::config::invoke_tauri_command(command, args)
        .await
        .map_err(|error| match error {
            TauriInvokeError::Unavailable => "desktop only".to_string(),
            TauriInvokeError::Dispatch => "アプリ連携の呼び出しに失敗しました。".to_string(),
            TauriInvokeError::Rejected(err) => err
                .as_string()
                .unwrap_or_else(|| "Web 小説の取得に失敗しました。".to_string()),
        })?;
    serde_wasm_bindgen::from_value(result).map_err(|_| "取得結果の変換に失敗しました。".to_string())
}

#[cfg(target_arch = "wasm32")]
fn handle_web_novel_url_submit(
    validated_url: String,
    items: ReadSignal<Vec<BookshelfItem>>,
    set_items: WriteSignal<Vec<BookshelfItem>>,
    set_url_input: WriteSignal<String>,
    set_url_busy: WriteSignal<bool>,
    set_cache_revision: WriteSignal<u64>,
    set_status: WriteSignal<BookshelfStatus>,
) {
    use wasm_bindgen_futures::spawn_local;

    if !is_tauri_runtime() {
        let now = now_millis();
        let mut current = items.get_untracked();
        let generated_id = format!("web-{}", uuid::Uuid::new_v4());
        let mut incoming = BookshelfItem {
            id: generated_id.clone(),
            title: bookmark_title_from_url(&validated_url),
            author: String::new(),
            filename: String::new(),
            position_key: String::new(),
            favorite: false,
            tags: vec!["Web小説".to_string()],
            progress_percent: 0,
            last_opened_at: 0.0,
            added_at: now,
            chapter_count: 0,
            source_url: Some(validated_url.clone()),
            stable_source_key: stable_url_source_key(&validated_url),
        };
        let existing_idx = find_bookshelf_match_index(&current, &incoming);
        if let Some(idx) = existing_idx {
            incoming.id = current[idx].id.clone();
            if !current[idx].title.trim().is_empty() {
                incoming.title = current[idx].title.clone();
            }
        } else {
            incoming.id = generated_id;
        }
        upsert_bookshelf_item_with_outcome(&mut current, incoming);
        let _ = save_bookshelf(&current);
        set_items.set(current);
        set_url_input.set(String::new());
        set_status.set(BookshelfStatus::ok(
            "URL をブックマークとして本棚へ登録しました。ブラウザ単独環境では CORS 制約により外部サイトを直接取得できないため、本文の自動取得・EPUB3 生成はデスクトップ／Android アプリ版をご利用ください。"
        ));
        return;
    }

    set_url_busy.set(true);
    set_status.set(BookshelfStatus::busy(
        "Web 小説を取得しています（サーバ負荷配慮のため各話 3 秒以上の間隔で取得します）…",
    ));

    spawn_local(async move {
        let vertical = crate::reader_settings::load_settings().vertical;
        let args_dto = FetchWebNovelCommandArgs {
            request: FetchWebNovelRequestDto {
                url: validated_url.clone(),
                vertical,
                max_episodes: None,
            },
        };
        let Ok(args_js) = serde_wasm_bindgen::to_value(&args_dto) else {
            set_status.set(BookshelfStatus::error(
                "リクエストの組み立てに失敗しました。",
            ));
            set_url_busy.set(false);
            return;
        };

        match invoke_tauri_web_novel("fetch_web_novel_from_url", &args_js).await {
            Ok(resp) => {
                let now = now_millis();
                let mut current = items.get_untracked();
                let epub_filename = web_novel_filename(&resp.title);
                let generated_id = format!("web-{}", uuid::Uuid::new_v4());
                let mut incoming = BookshelfItem {
                    id: generated_id.clone(),
                    title: resp.title.clone(),
                    author: resp.author.clone(),
                    filename: epub_filename.clone(),
                    position_key: String::new(),
                    favorite: false,
                    tags: vec!["Web小説".to_string()],
                    progress_percent: 0,
                    last_opened_at: 0.0,
                    added_at: now,
                    chapter_count: resp.chapter_count,
                    source_url: Some(resp.source_url.clone()),
                    stable_source_key: stable_url_source_key(&resp.source_url),
                };
                let existing_idx = find_bookshelf_match_index(&current, &incoming).or_else(|| {
                    current
                        .iter()
                        .position(|item| item.source_url.as_deref() == Some(validated_url.as_str()))
                });
                let id = existing_idx
                    .map(|idx| current[idx].id.clone())
                    .unwrap_or(generated_id);
                incoming.id = id.clone();
                let mut persistence_warning: Option<String> = None;
                if !resp.epub_bytes.is_empty() {
                    if let Err(err) = persist_bookshelf_epub(&id, &resp.epub_bytes).await {
                        persistence_warning = Some(err.user_message().to_string());
                    }
                    cache_bookshelf_epub(&id, epub_filename.clone(), resp.epub_bytes);
                }
                upsert_bookshelf_item_with_outcome(&mut current, incoming);
                let _ = save_bookshelf(&current);
                set_items.set(current);
                set_cache_revision.update(|r| *r = r.wrapping_add(1));
                set_url_input.set(String::new());
                let mut message = format_url_fetch_status(
                    &resp.title,
                    resp.chapter_count,
                    resp.total_available_chapters,
                    resp.truncated,
                );
                let mut kind = BookshelfStatusKind::Ok;
                if let Some(warning) = persistence_warning {
                    message.push(' ');
                    message.push_str(&warning);
                    kind = BookshelfStatusKind::Warning;
                }
                set_status.set(BookshelfStatus { kind, message });
            }
            Err(err) => {
                set_status.set(BookshelfStatus::error(format!("取得に失敗しました: {err}")));
            }
        }
        set_url_busy.set(false);
    });
}

#[cfg(not(target_arch = "wasm32"))]
fn handle_web_novel_url_submit(
    _validated_url: String,
    _items: ReadSignal<Vec<BookshelfItem>>,
    _set_items: WriteSignal<Vec<BookshelfItem>>,
    _set_url_input: WriteSignal<String>,
    _set_url_busy: WriteSignal<bool>,
    _set_cache_revision: WriteSignal<u64>,
    set_status: WriteSignal<BookshelfStatus>,
) {
    set_status.set(BookshelfStatus::warning(
        "Web 小説の取得はアプリ版またはブラウザ版で利用できます。",
    ));
}

#[cfg(target_arch = "wasm32")]
fn handle_check_book_updates(
    book_id: String,
    source_url: String,
    existing_chapters: usize,
    book_title: String,
    items: ReadSignal<Vec<BookshelfItem>>,
    set_items: WriteSignal<Vec<BookshelfItem>>,
    set_updating_book_id: WriteSignal<Option<String>>,
    set_cache_revision: WriteSignal<u64>,
    set_status: WriteSignal<BookshelfStatus>,
) {
    use wasm_bindgen_futures::spawn_local;

    if !is_tauri_runtime() {
        set_status.set(BookshelfStatus::warning(
            "新着話の確認・追記取得はデスクトップ／Android アプリ版で利用できます（ブラウザ単独環境では CORS 制約により外部サイトへ直接アクセスできません）。",
        ));
        return;
    }

    set_updating_book_id.set(Some(book_id.clone()));
    set_status.set(BookshelfStatus::busy(format!(
        "「{book_title}」の新着話を確認しています…"
    )));

    spawn_local(async move {
        match check_book_updates_once(
            book_id,
            source_url,
            existing_chapters,
            book_title,
            items,
            set_items,
            set_cache_revision,
        )
        .await
        {
            Ok(outcome) => {
                let mut message = format_update_check_status(
                    &outcome.title,
                    outcome.has_updates,
                    outcome.new_chapters,
                    outcome.chapter_count,
                    outcome.total_available,
                    outcome.truncated,
                );
                let mut kind = BookshelfStatusKind::Ok;
                if let Some(warning) = outcome.persistence_warning {
                    message.push(' ');
                    message.push_str(&warning);
                    kind = BookshelfStatusKind::Warning;
                }
                set_status.set(BookshelfStatus { kind, message });
            }
            Err(err) => {
                set_status.set(BookshelfStatus::error(format!(
                    "新着確認に失敗しました: {err}"
                )));
            }
        }
        set_updating_book_id.set(None);
    });
}

#[cfg(target_arch = "wasm32")]
struct BookUpdateCheckOutcome {
    title: String,
    has_updates: bool,
    new_chapters: usize,
    chapter_count: usize,
    total_available: usize,
    truncated: bool,
    persistence_warning: Option<String>,
}

#[cfg(target_arch = "wasm32")]
#[allow(clippy::too_many_arguments)]
async fn check_book_updates_once(
    book_id: String,
    source_url: String,
    existing_chapters: usize,
    book_title: String,
    items: ReadSignal<Vec<BookshelfItem>>,
    set_items: WriteSignal<Vec<BookshelfItem>>,
    set_cache_revision: WriteSignal<u64>,
) -> Result<BookUpdateCheckOutcome, String> {
    let vertical = crate::reader_settings::load_settings().vertical;
    let existing_epub_bytes = match get_cached_bookshelf_epub(&book_id) {
        Some((_, bytes)) => Some(bytes),
        None => load_bookshelf_epub(&book_id).await.ok().flatten(),
    };
    let args_dto = CheckWebNovelUpdatesCommandArgs {
        request: CheckWebNovelUpdatesRequestDto {
            source_url: source_url.clone(),
            existing_chapters,
            existing_epub_bytes,
            vertical,
            max_episodes: None,
        },
    };
    let Ok(args_js) = serde_wasm_bindgen::to_value(&args_dto) else {
        return Err("リクエストの組み立てに失敗しました。".to_string());
    };

    let resp = invoke_tauri_web_novel("check_web_novel_updates", &args_js).await?;
    let mut persistence_warning: Option<String> = None;
    if resp.has_updates && !resp.epub_bytes.is_empty() {
        let epub_filename = web_novel_filename(&resp.title);
        if let Err(err) = persist_bookshelf_epub(&book_id, &resp.epub_bytes).await {
            persistence_warning = Some(err.user_message().to_string());
        }
        cache_bookshelf_epub(&book_id, epub_filename.clone(), resp.epub_bytes);
        let mut current = items.get_untracked();
        if let Some(book) = current.iter_mut().find(|item| item.id == book_id) {
            if !resp.title.is_empty() {
                book.title = resp.title.clone();
            }
            if !resp.author.is_empty() {
                book.author = resp.author.clone();
            }
            book.filename = epub_filename;
            book.chapter_count = resp.chapter_count;
            book.source_url = Some(resp.source_url.clone());
        }
        let _ = save_bookshelf(&current);
        set_items.set(current);
        set_cache_revision.update(|revision| *revision = revision.wrapping_add(1));
    }
    let display_title = if resp.title.is_empty() {
        book_title
    } else {
        resp.title
    };
    Ok(BookUpdateCheckOutcome {
        title: display_title,
        has_updates: resp.has_updates,
        new_chapters: resp.new_chapters_count,
        chapter_count: resp.chapter_count,
        total_available: resp.total_available_chapters,
        truncated: resp.truncated,
        persistence_warning,
    })
}

/// 一括新着確認のリクエスト間隔（外部サイトへの負荷を抑える）。
#[cfg(target_arch = "wasm32")]
const BATCH_FETCH_INTERVAL_MS: i32 = 1_500;

#[cfg(target_arch = "wasm32")]
async fn sleep_ms(ms: i32) {
    use wasm_bindgen_futures::JsFuture;

    let promise = js_sys::Promise::new(&mut |resolve, _reject| {
        if let Some(window) = web_sys::window() {
            let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, ms);
        } else {
            let _ = resolve.call0(&wasm_bindgen::JsValue::UNDEFINED);
        }
    });
    let _ = JsFuture::from(promise).await;
}

#[cfg(target_arch = "wasm32")]
fn is_online() -> bool {
    let Some(window) = web_sys::window() else {
        return false;
    };
    let navigator: wasm_bindgen::JsValue = window.navigator().into();
    js_sys::Reflect::get(&navigator, &wasm_bindgen::JsValue::from_str("onLine"))
        .ok()
        .and_then(|value| value.as_bool())
        .unwrap_or(true)
}

#[cfg(target_arch = "wasm32")]
#[allow(clippy::too_many_arguments)]
fn start_batch_fetch(
    targets: Vec<BookshelfItem>,
    items: ReadSignal<Vec<BookshelfItem>>,
    set_items: WriteSignal<Vec<BookshelfItem>>,
    set_updating_book_id: WriteSignal<Option<String>>,
    set_batch_fetching: WriteSignal<bool>,
    batch_cancel: RwSignal<bool>,
    scheduled_settings: RwSignal<ScheduledFetchSettings>,
    set_cache_revision: WriteSignal<u64>,
    set_status: WriteSignal<BookshelfStatus>,
) {
    use wasm_bindgen_futures::spawn_local;

    let total = targets.len();
    if batch_cancel.get_untracked() {
        batch_cancel.set(false);
    }
    set_batch_fetching.set(true);
    set_status.set(BookshelfStatus::busy(format_batch_fetch_progress(
        0, total, 0, 0,
    )));

    spawn_local(async move {
        let mut processed = 0usize;
        let mut updated = 0usize;
        let mut failed = 0usize;
        let mut cancelled = false;
        for (index, target) in targets.into_iter().enumerate() {
            if batch_cancel.get_untracked() {
                cancelled = true;
                break;
            }
            if index > 0 {
                sleep_ms(BATCH_FETCH_INTERVAL_MS).await;
                if batch_cancel.get_untracked() {
                    cancelled = true;
                    break;
                }
            }
            let Some(source_url) = target.source_url.clone() else {
                continue;
            };
            set_updating_book_id.set(Some(target.id.clone()));
            match check_book_updates_once(
                target.id.clone(),
                source_url,
                target.chapter_count,
                target.title.clone(),
                items,
                set_items,
                set_cache_revision,
            )
            .await
            {
                Ok(outcome) => {
                    if outcome.has_updates {
                        updated += 1;
                    }
                }
                Err(_) => {
                    failed += 1;
                }
            }
            processed += 1;
            set_status.set(BookshelfStatus::busy(format_batch_fetch_progress(
                processed, total, updated, failed,
            )));
        }
        set_updating_book_id.set(None);
        scheduled_settings.update(|settings| {
            settings.last_checked_at = Some(now_millis());
        });
        let updated_settings = scheduled_settings.get_untracked();
        let _ = save_scheduled_fetch_settings(&updated_settings);
        set_batch_fetching.set(false);
        if cancelled {
            set_status.set(BookshelfStatus::warning(format_batch_fetch_cancelled(
                processed, total, updated, failed,
            )));
        } else {
            let kind = if failed > 0 {
                BookshelfStatusKind::Warning
            } else {
                BookshelfStatusKind::Ok
            };
            set_status.set(BookshelfStatus {
                kind,
                message: format_batch_fetch_summary(processed, updated, failed),
            });
        }
    });
}

#[cfg(target_arch = "wasm32")]
#[allow(clippy::too_many_arguments)]
fn handle_batch_check(
    items: ReadSignal<Vec<BookshelfItem>>,
    set_items: WriteSignal<Vec<BookshelfItem>>,
    updating_book_id: ReadSignal<Option<String>>,
    set_updating_book_id: WriteSignal<Option<String>>,
    batch_fetching: ReadSignal<bool>,
    set_batch_fetching: WriteSignal<bool>,
    batch_cancel: RwSignal<bool>,
    scheduled_settings: RwSignal<ScheduledFetchSettings>,
    set_cache_revision: WriteSignal<u64>,
    set_status: WriteSignal<BookshelfStatus>,
) {
    if !is_tauri_runtime() {
        set_status.set(BookshelfStatus::warning(
            "一括新着確認はデスクトップ／Android アプリ版で利用できます。",
        ));
        return;
    }
    if batch_fetching.get_untracked() || updating_book_id.get_untracked().is_some() {
        return;
    }
    let targets = select_batch_fetch_targets(&items.get_untracked());
    if targets.is_empty() {
        set_status.set(BookshelfStatus::warning(
            "一括新着確認の対象となる Web 小説がありません。",
        ));
        return;
    }
    start_batch_fetch(
        targets,
        items,
        set_items,
        set_updating_book_id,
        set_batch_fetching,
        batch_cancel,
        scheduled_settings,
        set_cache_revision,
        set_status,
    );
}

#[cfg(target_arch = "wasm32")]
#[allow(clippy::too_many_arguments)]
fn run_scheduled_fetch_if_due(
    scheduled_settings: RwSignal<ScheduledFetchSettings>,
    items: ReadSignal<Vec<BookshelfItem>>,
    set_items: WriteSignal<Vec<BookshelfItem>>,
    updating_book_id: ReadSignal<Option<String>>,
    set_updating_book_id: WriteSignal<Option<String>>,
    batch_fetching: ReadSignal<bool>,
    set_batch_fetching: WriteSignal<bool>,
    batch_cancel: RwSignal<bool>,
    set_cache_revision: WriteSignal<u64>,
    set_status: WriteSignal<BookshelfStatus>,
    startup_pending: RwSignal<bool>,
) {
    let startup = startup_pending.get_untracked();
    if startup {
        startup_pending.set(false);
    }
    let settings = scheduled_settings.get_untracked();
    if !scheduled_fetch_due(&settings, now_millis(), startup) {
        return;
    }
    if !is_tauri_runtime() {
        return;
    }
    if batch_fetching.get_untracked() || updating_book_id.get_untracked().is_some() {
        return;
    }
    if !is_online() {
        return;
    }
    let targets = select_batch_fetch_targets(&items.get_untracked());
    if targets.is_empty() {
        return;
    }
    start_batch_fetch(
        targets,
        items,
        set_items,
        set_updating_book_id,
        set_batch_fetching,
        batch_cancel,
        scheduled_settings,
        set_cache_revision,
        set_status,
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[allow(clippy::too_many_arguments)]
fn handle_check_book_updates(
    _book_id: String,
    _source_url: String,
    _existing_chapters: usize,
    _book_title: String,
    _items: ReadSignal<Vec<BookshelfItem>>,
    _set_items: WriteSignal<Vec<BookshelfItem>>,
    _set_updating_book_id: WriteSignal<Option<String>>,
    _set_cache_revision: WriteSignal<u64>,
    set_status: WriteSignal<BookshelfStatus>,
) {
    set_status.set(BookshelfStatus::warning(
        "新着確認はデスクトップ／Android アプリ版で利用できます。",
    ));
}

#[cfg(not(target_arch = "wasm32"))]
#[allow(clippy::too_many_arguments)]
fn handle_batch_check(
    _items: ReadSignal<Vec<BookshelfItem>>,
    _set_items: WriteSignal<Vec<BookshelfItem>>,
    _updating_book_id: ReadSignal<Option<String>>,
    _set_updating_book_id: WriteSignal<Option<String>>,
    _batch_fetching: ReadSignal<bool>,
    _set_batch_fetching: WriteSignal<bool>,
    _batch_cancel: RwSignal<bool>,
    _scheduled_settings: RwSignal<ScheduledFetchSettings>,
    _set_cache_revision: WriteSignal<u64>,
    set_status: WriteSignal<BookshelfStatus>,
) {
    set_status.set(BookshelfStatus::warning(
        "一括新着確認はデスクトップ／Android アプリ版で利用できます。",
    ));
}

#[cfg(target_arch = "wasm32")]
const SHARED_URL_BUSY_MESSAGE: &str = "共有された URL の取得が進行中のため二重送信しませんでした。URL を入力欄に設定したので、現在の取得完了後に登録してください。";

#[cfg(target_arch = "wasm32")]
fn clear_shared_query_from_location() {
    let Some(window) = web_sys::window() else {
        return;
    };
    let pathname = window
        .location()
        .pathname()
        .unwrap_or_else(|_| "/".to_string());
    let pathname = if pathname.is_empty() {
        "/".to_string()
    } else {
        pathname
    };
    let hash = window.location().hash().unwrap_or_default();
    let clean = format!("{pathname}{hash}");
    if let Ok(history) = window.history() {
        let _ = history.replace_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some(&clean));
    }
}

#[cfg(target_arch = "wasm32")]
#[allow(clippy::too_many_arguments)]
fn submit_validated_shared_url(
    validated_url: String,
    items: ReadSignal<Vec<BookshelfItem>>,
    set_items: WriteSignal<Vec<BookshelfItem>>,
    set_url_input: WriteSignal<String>,
    set_url_input_invalid: WriteSignal<bool>,
    url_busy: ReadSignal<bool>,
    set_url_busy: WriteSignal<bool>,
    set_cache_revision: WriteSignal<u64>,
    set_status: WriteSignal<BookshelfStatus>,
) {
    set_url_input_invalid.set(false);
    set_url_input.set(validated_url.clone());
    if url_busy.get_untracked() {
        set_status.set(BookshelfStatus::warning(SHARED_URL_BUSY_MESSAGE));
        return;
    }
    handle_web_novel_url_submit(
        validated_url,
        items,
        set_items,
        set_url_input,
        set_url_busy,
        set_cache_revision,
        set_status,
    );
}

#[cfg(target_arch = "wasm32")]
fn reject_shared_url_candidate(
    candidate: &str,
    set_url_input: WriteSignal<String>,
    set_url_input_invalid: WriteSignal<bool>,
    set_status: WriteSignal<BookshelfStatus>,
    message: &'static str,
) {
    set_url_input.set(candidate.to_string());
    set_url_input_invalid.set(true);
    set_status.set(url_input_error_status(message));
}

#[cfg(target_arch = "wasm32")]
#[allow(clippy::too_many_arguments)]
fn process_shared_url(
    raw_text: &str,
    items: ReadSignal<Vec<BookshelfItem>>,
    set_items: WriteSignal<Vec<BookshelfItem>>,
    set_url_input: WriteSignal<String>,
    set_url_input_invalid: WriteSignal<bool>,
    url_busy: ReadSignal<bool>,
    set_url_busy: WriteSignal<bool>,
    set_cache_revision: WriteSignal<u64>,
    set_status: WriteSignal<BookshelfStatus>,
) {
    let trimmed = raw_text.trim();
    let candidate = extract_shared_url(trimmed).unwrap_or_else(|| trimmed.to_string());
    let candidate = candidate.trim().to_string();
    if candidate.is_empty() {
        let message = validate_web_novel_url_input("")
            .err()
            .unwrap_or("共有されたデータに URL が含まれていません。");
        reject_shared_url_candidate(
            "",
            set_url_input,
            set_url_input_invalid,
            set_status,
            message,
        );
        return;
    }
    match validate_web_novel_url_input(&candidate) {
        Ok(validated_url) => submit_validated_shared_url(
            validated_url,
            items,
            set_items,
            set_url_input,
            set_url_input_invalid,
            url_busy,
            set_url_busy,
            set_cache_revision,
            set_status,
        ),
        Err(message) => reject_shared_url_candidate(
            &candidate,
            set_url_input,
            set_url_input_invalid,
            set_status,
            message,
        ),
    }
}

#[cfg(target_arch = "wasm32")]
#[allow(clippy::too_many_arguments)]
fn process_shared_query(
    query: &str,
    items: ReadSignal<Vec<BookshelfItem>>,
    set_items: WriteSignal<Vec<BookshelfItem>>,
    set_url_input: WriteSignal<String>,
    set_url_input_invalid: WriteSignal<bool>,
    url_busy: ReadSignal<bool>,
    set_url_busy: WriteSignal<bool>,
    set_cache_revision: WriteSignal<u64>,
    set_status: WriteSignal<BookshelfStatus>,
) -> bool {
    if !query_has_share_parameter(query) {
        return false;
    }
    let Some(candidate) = extract_shared_url_from_query(query) else {
        let message = validate_web_novel_url_input("")
            .err()
            .unwrap_or("共有されたデータに URL が含まれていません。");
        reject_shared_url_candidate(
            "",
            set_url_input,
            set_url_input_invalid,
            set_status,
            message,
        );
        return true;
    };
    match validate_web_novel_url_input(&candidate) {
        Ok(validated_url) => {
            clear_shared_query_from_location();
            submit_validated_shared_url(
                validated_url,
                items,
                set_items,
                set_url_input,
                set_url_input_invalid,
                url_busy,
                set_url_busy,
                set_cache_revision,
                set_status,
            );
            true
        }
        Err(message) => {
            reject_shared_url_candidate(
                &candidate,
                set_url_input,
                set_url_input_invalid,
                set_status,
                message,
            );
            true
        }
    }
}

#[derive(Clone)]
struct DeletedBookUndo {
    index: usize,
    item: BookshelfItem,
    cached_epub: Option<(String, Vec<u8>)>,
}

/// 本棚（ライブラリ）セクションコンポーネント。
#[component]
pub(crate) fn Bookshelf() -> impl IntoView {
    let navigate = use_navigate();
    let initial_items = load_bookshelf();
    let (import_open, set_import_open) = signal(initial_items.is_empty());
    let (items, set_items) = signal(initial_items);
    let (view_mode, set_view_mode) = signal(load_bookshelf_view_mode());
    let initial_import_limit = load_backup_import_limit();
    let (import_limit, set_import_limit) = signal(initial_import_limit);
    let (custom_mib_input, set_custom_mib_input) = signal(match initial_import_limit {
        BackupImportLimit::Custom(mib) => mib.to_string(),
        _ => "128".to_string(),
    });
    let (query, set_query) = signal(String::new());
    let (favorites_only, set_favorites_only) = signal(false);
    let (active_tag, set_active_tag) = signal::<Option<String>>(None);
    let (sort_order, set_sort_order) = signal(BookshelfSortOrder::Recent);
    let (page, set_page) = signal(0_usize);
    let (status, set_status) = signal(BookshelfStatus::default());
    let (import_busy, set_import_busy) = signal(false);
    let (url_input, set_url_input) = signal(String::new());
    let (url_input_invalid, set_url_input_invalid) = signal(false);
    let (url_busy, set_url_busy) = signal(false);
    let (updating_book_id, set_updating_book_id) = signal::<Option<String>>(None);
    let (batch_fetching, set_batch_fetching) = signal(false);
    let batch_cancel = RwSignal::new(false);
    let scheduled_settings = RwSignal::new(load_scheduled_fetch_settings());
    let (cache_revision, set_cache_revision) = signal(0u64);
    let (undo_entry, set_undo_entry) = signal(None::<DeletedBookUndo>);

    #[cfg(target_arch = "wasm32")]
    {
        use wasm_bindgen_futures::spawn_local;

        spawn_local(async move {
            if let Ok(ids) = load_persisted_bookshelf_epub_ids().await {
                replace_persisted_bookshelf_epub_ids(ids);
                set_cache_revision.update(|revision| *revision = revision.wrapping_add(1));
            }
        });
    }

    #[cfg(target_arch = "wasm32")]
    {
        if let Some(window) = web_sys::window()
            && let Ok(search) = window.location().search()
        {
            let _ = process_shared_query(
                &search,
                items,
                set_items,
                set_url_input,
                set_url_input_invalid,
                url_busy,
                set_url_busy,
                set_cache_revision,
                set_status,
            );
        }

        if let Some(inbox) = use_context::<SharedUrlInbox>() {
            Effect::new(move |_| {
                if let Some(raw) = inbox.take() {
                    process_shared_url(
                        &raw,
                        items,
                        set_items,
                        set_url_input,
                        set_url_input_invalid,
                        url_busy,
                        set_url_busy,
                        set_cache_revision,
                        set_status,
                    );
                }
            });
        }
    }

    #[cfg(target_arch = "wasm32")]
    {
        use send_wrapper::SendWrapper;
        use std::cell::RefCell;
        use std::rc::Rc;
        use wasm_bindgen::JsCast;
        use wasm_bindgen::closure::Closure;

        let startup_pending = RwSignal::new(true);
        Effect::new(move |_| {
            run_scheduled_fetch_if_due(
                scheduled_settings,
                items,
                set_items,
                updating_book_id,
                set_updating_book_id,
                batch_fetching,
                set_batch_fetching,
                batch_cancel,
                set_cache_revision,
                set_status,
                startup_pending,
            );
        });

        let tick = Closure::wrap(Box::new(move || {
            run_scheduled_fetch_if_due(
                scheduled_settings,
                items,
                set_items,
                updating_book_id,
                set_updating_book_id,
                batch_fetching,
                set_batch_fetching,
                batch_cancel,
                set_cache_revision,
                set_status,
                startup_pending,
            );
        }) as Box<dyn FnMut()>);
        if let Some(window) = web_sys::window()
            && let Ok(handle) = window.set_interval_with_callback_and_timeout_and_arguments_0(
                tick.as_ref().unchecked_ref(),
                30_000,
            )
        {
            let slot = Rc::new(RefCell::new(Some((handle, tick))));
            let cleanup_slot = SendWrapper::new(Rc::clone(&slot));
            on_cleanup(move || {
                if let Some(window) = web_sys::window()
                    && let Some((handle, _)) = (**cleanup_slot).borrow_mut().take()
                {
                    window.clear_interval_with_handle(handle);
                }
            });
        }
    }

    let all_tags = Signal::derive(move || collect_all_tags(&items.get()));
    let filtered_items = Signal::derive(move || {
        let all = items.get();
        let q = query.get();
        let fav = favorites_only.get();
        let tag = active_tag.get();
        let sort = sort_order.get();
        filter_and_sort_bookshelf(&all, &q, fav, tag.as_deref(), sort)
    });
    let total_pages = Memo::new(move |_| bookshelf_page_count(filtered_items.get().len()));
    let current_page =
        Memo::new(move |_| clamp_bookshelf_page(page.get(), filtered_items.get().len()));
    let paged_items = Signal::derive(move || {
        let all = filtered_items.get();
        let bounds = bookshelf_page_bounds(current_page.get(), all.len());
        all[bounds].to_vec()
    });
    let page_range_label = Signal::derive(move || {
        let total = filtered_items.get().len();
        if total == 0 {
            return String::new();
        }
        let bounds = bookshelf_page_bounds(current_page.get(), total);
        format!("{}–{} / {} 冊", bounds.start + 1, bounds.end, total)
    });

    let toggle_favorite = move |book_id: String| {
        let mut list = items.get_untracked();
        if let Some(book) = list.iter_mut().find(|item| item.id == book_id) {
            book.favorite = !book.favorite;
            let is_fav = book.favorite;
            let title = book.title.clone();
            let _ = save_bookshelf(&list);
            set_items.set(list);
            set_status.set(BookshelfStatus::ok(if is_fav {
                format!("「{title}」をお気に入りに登録しました。")
            } else {
                format!("「{title}」のお気に入りを解除しました。")
            }));
        }
    };

    let remove_book = move |book_id: String| {
        let mut list = items.get_untracked();
        let Some(index) = list.iter().position(|item| item.id == book_id) else {
            return;
        };
        let removed = list.remove(index);
        let removed_title = removed.title.clone();
        #[cfg(target_arch = "wasm32")]
        let removed_filename = removed.filename.clone();
        let cached_epub = get_cached_bookshelf_epub(&book_id);
        #[cfg(target_arch = "wasm32")]
        let had_cached = cached_epub.is_some();
        remove_cached_bookshelf_epub(&book_id);
        #[cfg(target_arch = "wasm32")]
        unmark_persisted_bookshelf_epub_id(&book_id);
        let _ = save_bookshelf(&list);
        set_items.set(list);
        set_undo_entry.set(Some(DeletedBookUndo {
            index,
            item: removed,
            cached_epub,
        }));
        set_cache_revision.update(|revision| *revision = revision.wrapping_add(1));
        set_status.set(BookshelfStatus::ok(format!(
            "「{removed_title}」を本棚から削除しました。"
        )));

        #[cfg(target_arch = "wasm32")]
        {
            use wasm_bindgen_futures::spawn_local;

            let book_id_for_delete = book_id;
            spawn_local(async move {
                let fetched_bytes = if had_cached {
                    None
                } else {
                    load_bookshelf_epub(&book_id_for_delete)
                        .await
                        .ok()
                        .flatten()
                };
                let _ = delete_bookshelf_epub(&book_id_for_delete).await;
                if let Some(bytes) = fetched_bytes {
                    set_undo_entry.update(|entry| {
                        if let Some(entry) = entry
                            && entry.item.id == book_id_for_delete
                            && entry.cached_epub.is_none()
                        {
                            entry.cached_epub = Some((removed_filename, bytes));
                        }
                    });
                    set_cache_revision.update(|revision| *revision = revision.wrapping_add(1));
                }
            });
        }
    };

    let undo_delete = move |_| {
        let Some(entry) = undo_entry.get_untracked() else {
            return;
        };
        let mut list = items.get_untracked();
        if !list.iter().any(|item| item.id == entry.item.id) {
            let restored_title = entry.item.title.clone();
            let restored_id = entry.item.id.clone();
            let restore_index = entry.index.min(list.len());
            list.insert(restore_index, entry.item.clone());
            if let Some((filename, bytes)) = entry.cached_epub
                && !bytes.is_empty()
            {
                cache_bookshelf_epub(&restored_id, filename, bytes.clone());
                #[cfg(target_arch = "wasm32")]
                {
                    use wasm_bindgen_futures::spawn_local;

                    spawn_local(async move {
                        let _ = persist_bookshelf_epub(&restored_id, &bytes).await;
                    });
                }
            }
            let _ = save_bookshelf(&list);
            set_items.set(list);
            set_cache_revision.update(|revision| *revision = revision.wrapping_add(1));
            set_status.set(BookshelfStatus::ok(format!(
                "「{restored_title}」を本棚に復元しました。"
            )));
        }
        set_undo_entry.set(None);
    };

    let add_tag = move |book_id: String, raw_tag: String| {
        let mut list = items.get_untracked();
        if let Some(book) = list.iter_mut().find(|item| item.id == book_id)
            && add_tag_to_item(book, &raw_tag)
        {
            let _ = save_bookshelf(&list);
            set_items.set(list);
            set_status.set(BookshelfStatus::ok("タグを追加しました。"));
        }
    };

    let remove_tag = move |book_id: String, tag: String| {
        let mut list = items.get_untracked();
        if let Some(book) = list.iter_mut().find(|item| item.id == book_id)
            && remove_tag_from_item(book, &tag)
        {
            let _ = save_bookshelf(&list);
            set_items.set(list);
            if active_tag.get_untracked().as_deref() == Some(tag.as_str()) {
                set_active_tag.set(None);
                set_page.set(0);
            }
            set_status.set(BookshelfStatus::ok("タグを削除しました。"));
        }
    };

    let open_in_reader = Callback::new(move |book_id: String| {
        let stable_key = {
            let mut list = items.get_untracked();
            if let Some(book) = list.iter_mut().find(|item| item.id == book_id) {
                let changed = assign_stable_position_key_if_missing(book);
                let key = book.position_key.clone();
                if changed {
                    let _ = save_bookshelf(&list);
                    set_items.set(list);
                }
                key
            } else {
                bookshelf_position_key(&book_id)
            }
        };
        if let Some((filename, bytes)) = get_cached_bookshelf_epub(&book_id) {
            set_pending_local_epub_with_position_key(filename, bytes, Some(stable_key));
            navigate(&format!("/reader/{book_id}"), Default::default());
            return;
        }

        #[cfg(target_arch = "wasm32")]
        {
            use wasm_bindgen_futures::spawn_local;

            let book_id_async = book_id.clone();
            let navigate_async = navigate.clone();
            let filename = items
                .get_untracked()
                .into_iter()
                .find(|item| item.id == book_id_async)
                .map(|item| item.filename)
                .unwrap_or_default();
            set_status.set(BookshelfStatus::busy(
                "EPUB を IndexedDB から読み込んでいます…",
            ));
            spawn_local(async move {
                match load_bookshelf_epub(&book_id_async).await {
                    Ok(Some(bytes)) if !bytes.is_empty() => {
                        let name = if filename.trim().is_empty() {
                            format!("{book_id_async}.epub")
                        } else {
                            filename
                        };
                        set_pending_local_epub_with_position_key(name, bytes, Some(stable_key));
                        navigate_async(&format!("/reader/{book_id_async}"), Default::default());
                    }
                    Ok(_) => {
                        set_status.set(BookshelfStatus::warning(
                            "この書籍の本文データはこのセッションに未キャッシュです。本棚からバックアップを再取り込みするか、リーダー画面で EPUB ファイルを選択してください。",
                        ));
                        navigate_async(&format!("/reader/{book_id_async}"), Default::default());
                    }
                    Err(err) => {
                        set_status.set(BookshelfStatus::warning(format!(
                            "{} リーダー画面で EPUB ファイルを選択してください。",
                            err.user_message()
                        )));
                        navigate_async(&format!("/reader/{book_id_async}"), Default::default());
                    }
                }
            });
        }

        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = stable_key;
            set_status.set(BookshelfStatus::warning(
                "この書籍の本文データはこのセッションに未キャッシュです。本棚からバックアップを再取り込みするか、リーダー画面で EPUB ファイルを選択してください。",
            ));
            navigate(&format!("/reader/{book_id}"), Default::default());
        }
    });

    let go_previous_page = move |_| {
        let current =
            clamp_bookshelf_page(page.get_untracked(), filtered_items.get_untracked().len());
        set_page.set(current.saturating_sub(1));
    };
    let go_next_page = move |_| {
        let total = filtered_items.get_untracked().len();
        let current = clamp_bookshelf_page(page.get_untracked(), total);
        let last_page = bookshelf_page_count(total).saturating_sub(1);
        set_page.set((current + 1).min(last_page));
    };

    view! {
        <section id="bookshelf" class="bookshelf" aria-labelledby="bookshelf-heading">
            <div class="bookshelf-header">
                <div class="bookshelf-title-group">
                    <h2 id="bookshelf-heading">"本棚"</h2>
                    <span class="bookshelf-count" aria-live="polite">
                        {move || {
                            let total = items.get().len();
                            let shown = filtered_items.get().len();
                            if shown == total {
                                format!("{total} 冊")
                            } else {
                                format!("{shown} / {total} 冊")
                            }
                        }}
                    </span>
                </div>

                <div class="bookshelf-header-actions">
                    <button
                        id="bookshelf-import-toggle"
                        type="button"
                        class="btn btn-primary bookshelf-import-toggle"
                        aria-controls="bookshelf-import-panel"
                        aria-expanded=move || if import_open.get() { "true" } else { "false" }
                        on:click=move |_| set_import_open.set(!import_open.get_untracked())
                    >
                        "+ 取り込み・追加"
                    </button>
                </div>
            </div>

            <div
                id="bookshelf-import-panel"
                class="bookshelf-import-panel"
                hidden=move || !import_open.get()
            >
                    <div class="bookshelf-import-controls">
                        <label class="bookshelf-import-limit-label" for="bookshelf-import-limit">
                            <span>"取り込み上限"</span>
                            <select
                                id="bookshelf-import-limit"
                                class="bookshelf-import-limit-select"
                                prop:value=move || import_limit.get().select_value()
                                on:change=move |ev| {
                                    let val = event_input_value(&ev);
                                    let custom_mib = BackupImportLimit::parse_custom_mib(
                                        &custom_mib_input.get_untracked(),
                                    )
                                    .unwrap_or(128);
                                    let next =
                                        BackupImportLimit::from_select_value(&val, custom_mib);
                                    set_import_limit.set(next);
                                    save_backup_import_limit(next);
                                }
                            >
                                <option value="64">"64 MiB（標準）"</option>
                                <option value="256">"256 MiB（大きめ）"</option>
                                <option value="512">"512 MiB（大容量）"</option>
                                <option value="1024">"1 GiB"</option>
                                <option value="unlimited">"制限なし（自己責任）"</option>
                                <option value="custom">"カスタム（MiB 指定）"</option>
                            </select>
                        </label>

                        <Show when=move || matches!(import_limit.get(), BackupImportLimit::Custom(_))>
                            <label
                                class="bookshelf-import-custom-label"
                                for="bookshelf-import-limit-custom"
                            >
                                <input
                                    id="bookshelf-import-limit-custom"
                                    class="bookshelf-import-custom-input"
                                    type="number"
                                    inputmode="numeric"
                                    min="1"
                                    max="4096"
                                    step="1"
                                    aria-label="カスタム取り込み上限（MiB）"
                                    prop:value=move || custom_mib_input.get()
                                    on:input=move |ev| {
                                        let raw = event_input_value(&ev);
                                        set_custom_mib_input.set(raw.clone());
                                        if let Some(mib) = BackupImportLimit::parse_custom_mib(&raw)
                                        {
                                            let next = BackupImportLimit::Custom(mib);
                                            set_import_limit.set(next);
                                            save_backup_import_limit(next);
                                        }
                                    }
                                    on:change=move |ev| {
                                        let raw = event_input_value(&ev);
                                        if let Some(mib) = BackupImportLimit::parse_custom_mib(&raw)
                                        {
                                            let next = BackupImportLimit::Custom(mib);
                                            set_custom_mib_input.set(mib.to_string());
                                            set_import_limit.set(next);
                                            save_backup_import_limit(next);
                                        } else if let BackupImportLimit::Custom(current) =
                                            import_limit.get_untracked()
                                        {
                                            set_custom_mib_input.set(current.to_string());
                                        }
                                    }
                                />
                                <span>"MiB"</span>
                            </label>
                        </Show>

                        <label
                            class="btn btn-primary bookshelf-import-label"
                            for="bookshelf-backup-import"
                            data-busy=move || if import_busy.get() { "true" } else { "false" }
                            aria-busy=move || if import_busy.get() { "true" } else { "false" }
                        >
                            {move || {
                                if import_busy.get() {
                                    "バックアップ解析中…"
                                } else {
                                    "バックアップ取込（JSON / ZIP）"
                                }
                            }}
                            <input
                                id="bookshelf-backup-import"
                                class="visually-hidden"
                                type="file"
                                accept=".json,.zip,application/json,application/zip"
                                disabled=move || import_busy.get()
                                on:change=move |ev| {
                                    handle_backup_file_selection(
                                        ev,
                                        import_limit.get_untracked(),
                                        import_busy,
                                        set_import_busy,
                                        items,
                                        set_items,
                                        set_cache_revision,
                                        set_status,
                                    )
                                }
                            />
                        </label>
                    </div>

            <Show when=move || import_limit.get().needs_memory_warning()>
                <p
                    id="bookshelf-import-limit-warning"
                    class="bookshelf-import-warning"
                    role="note"
                >
                    "注意: 256 MiB 以上または「制限なし」を選択中は、端末メモリや WASM / WebView の上限を超えるファイルで読み込みが失敗する場合があります。"
                </p>
            </Show>

            <form
                id="bookshelf-url-form"
                class="bookshelf-url-form"
                novalidate=true
                on:submit=move |ev: web_sys::SubmitEvent| {
                    ev.prevent_default();
                    if url_busy.get_untracked() {
                        return;
                    }
                    let raw = url_input.get_untracked();
                    match validate_web_novel_url_input(&raw) {
                        Ok(validated_url) => {
                            set_url_input_invalid.set(false);
                            handle_web_novel_url_submit(
                                validated_url,
                                items,
                                set_items,
                                set_url_input,
                                set_url_busy,
                                set_cache_revision,
                                set_status,
                            );
                        }
                        Err(msg) => {
                            set_url_input_invalid.set(true);
                            set_status.set(url_input_error_status(msg));
                        }
                    }
                }
            >
                <div class="bookshelf-url-input-wrap">
                    <label class="visually-hidden" for="bookshelf-url-input">
                        "Web 小説 URL を登録・取得"
                    </label>
                    <input
                        id="bookshelf-url-input"
                        class="bookshelf-url-input"
                        type="url"
                        inputmode="url"
                        placeholder="Web 小説 URL（https://ncode.syosetu.com/... や https://kakuyomu.jp/...）"
                        aria-invalid=move || if url_input_invalid.get() { "true" } else { "false" }
                        aria-describedby="bookshelf-status"
                        prop:value=move || url_input.get()
                        on:input=move |ev| {
                            set_url_input.set(event_input_value(&ev));
                            if url_input_invalid.get_untracked() {
                                set_url_input_invalid.set(false);
                            }
                        }
                    />
                </div>
                <button
                    id="bookshelf-url-submit"
                    type="submit"
                    class="btn btn-primary bookshelf-url-submit"
                    disabled=move || url_busy.get()
                >
                    {move || if url_busy.get() { "取得中…" } else { "URL 登録・取得" }}
                </button>
            </form>
                <WebNovelConverter/>
            </div>

            <p
                id="bookshelf-status"
                class="bookshelf-status"
                role="status"
                aria-live="polite"
                data-state=move || status.get().kind.as_data_state()
            >
                {move || status.get().message}
            </p>

            <Show when=move || undo_entry.get().is_some()>
                <div id="bookshelf-undo" class="bookshelf-undo" role="group" aria-label="削除の取り消し">
                    <span class="bookshelf-undo-text">
                        {move || {
                            undo_entry
                                .get()
                                .map(|entry| {
                                    format!("「{}」を本棚から削除しました。", entry.item.title)
                                })
                                .unwrap_or_default()
                        }}
                    </span>
                    <div class="bookshelf-undo-actions">
                        <button
                            id="bookshelf-undo-button"
                            type="button"
                            class="btn btn-primary"
                            on:click=undo_delete
                        >
                            "元に戻す"
                        </button>
                        <button
                            id="bookshelf-undo-dismiss"
                            type="button"
                            class="btn btn-secondary"
                            on:click=move |_| set_undo_entry.set(None)
                        >
                            "閉じる"
                        </button>
                    </div>
                </div>
            </Show>

            <div class="bookshelf-controls">
                <div class="bookshelf-view-toggle" role="group" aria-label="表示切替">
                    <button
                        id="bookshelf-view-card"
                        type="button"
                        class="btn btn-secondary"
                        aria-pressed=move || {
                            if view_mode.get() == BookshelfViewMode::Card { "true" } else { "false" }
                        }
                        on:click=move |_| {
                            set_view_mode.set(BookshelfViewMode::Card);
                            save_bookshelf_view_mode(BookshelfViewMode::Card);
                        }
                    >
                        "カード"
                    </button>
                    <button
                        id="bookshelf-view-list"
                        type="button"
                        class="btn btn-secondary"
                        aria-pressed=move || {
                            if view_mode.get() == BookshelfViewMode::List { "true" } else { "false" }
                        }
                        on:click=move |_| {
                            set_view_mode.set(BookshelfViewMode::List);
                            save_bookshelf_view_mode(BookshelfViewMode::List);
                        }
                    >
                        "リスト"
                    </button>
                </div>

                <div class="bookshelf-search-wrap">
                    <label class="visually-hidden" for="bookshelf-search">"本棚を検索"</label>
                    <input
                        id="bookshelf-search"
                        class="bookshelf-search-input"
                        type="search"
                        placeholder="タイトル・著者・タグで検索"
                        prop:value=move || query.get()
                        on:input=move |ev| {
                            set_query.set(event_input_value(&ev));
                            set_page.set(0);
                        }
                    />
                </div>

                <button
                    id="bookshelf-filter-favorites"
                    type="button"
                    class="btn btn-secondary bookshelf-fav-filter"
                    aria-pressed=move || if favorites_only.get() { "true" } else { "false" }
                    on:click=move |_| {
                        set_favorites_only.set(!favorites_only.get_untracked());
                        set_page.set(0);
                    }
                >
                    {move || if favorites_only.get() { "★ お気に入りのみ" } else { "☆ お気に入り" }}
                </button>

                <label class="bookshelf-sort-label" for="bookshelf-sort">
                    <span>"並び替え"</span>
                    <select
                        id="bookshelf-sort"
                        class="bookshelf-sort-select"
                        prop:value=move || sort_order.get().as_str()
                        on:change=move |ev| {
                            set_sort_order.set(BookshelfSortOrder::from_str(&event_input_value(&ev)));
                            set_page.set(0);
                        }
                    >
                        <option value="recent">"最近読んだ順"</option>
                        <option value="favorite">"お気に入り優先"</option>
                        <option value="title">"タイトル順"</option>
                        <option value="added">"追加順"</option>
                    </select>
                </label>

                <label class="bookshelf-sort-label" for="bookshelf-scheduled-fetch">
                    <span>"自動新着確認"</span>
                    <select
                        id="bookshelf-scheduled-fetch"
                        class="bookshelf-sort-select"
                        prop:value=move || scheduled_settings.get().interval.as_str()
                        on:change=move |ev| {
                            let next =
                                ScheduledFetchInterval::from_value(&event_input_value(&ev));
                            scheduled_settings.update(|settings| {
                                settings.interval = next;
                            });
                            let updated = scheduled_settings.get_untracked();
                            let _ = save_scheduled_fetch_settings(&updated);
                        }
                    >
                        <option value=ScheduledFetchInterval::Off.as_str()>{ScheduledFetchInterval::Off.label()}</option>
                        <option value=ScheduledFetchInterval::OnStartup.as_str()>{ScheduledFetchInterval::OnStartup.label()}</option>
                        <option value=ScheduledFetchInterval::Hourly.as_str()>{ScheduledFetchInterval::Hourly.label()}</option>
                        <option value=ScheduledFetchInterval::Every6Hours.as_str()>{ScheduledFetchInterval::Every6Hours.label()}</option>
                        <option value=ScheduledFetchInterval::Daily.as_str()>{ScheduledFetchInterval::Daily.label()}</option>
                    </select>
                </label>

                <div class="bookshelf-batch-controls">
                    <button
                        id="bookshelf-batch-check"
                        type="button"
                        class="btn btn-secondary"
                        disabled=move || {
                            batch_fetching.get() || updating_book_id.get().is_some()
                        }
                        on:click=move |_| {
                            handle_batch_check(
                                items,
                                set_items,
                                updating_book_id,
                                set_updating_book_id,
                                batch_fetching,
                                set_batch_fetching,
                                batch_cancel,
                                scheduled_settings,
                                set_cache_revision,
                                set_status,
                            );
                        }
                    >
                        {move || {
                            if batch_fetching.get() {
                                "一括確認中…"
                            } else {
                                "一括新着確認"
                            }
                        }}
                    </button>
                    <Show when=move || batch_fetching.get()>
                        <button
                            id="bookshelf-batch-cancel"
                            type="button"
                            class="btn btn-secondary"
                            on:click=move |_| {
                                if !batch_cancel.get_untracked() {
                                    batch_cancel.set(true);
                                }
                                set_status.set(BookshelfStatus::busy(
                                    "一括新着確認を中止しています…",
                                ));
                            }
                        >
                            "中止"
                        </button>
                    </Show>
                </div>
            </div>

            <Show when=move || !all_tags.get().is_empty()>
                <div class="bookshelf-tags-bar" role="group" aria-label="タグ・フォルダ絞り込み">
                    <button
                        type="button"
                        class="bookshelf-tag-chip"
                        aria-pressed=move || if active_tag.get().is_none() { "true" } else { "false" }
                        on:click=move |_| {
                            set_active_tag.set(None);
                            set_page.set(0);
                        }
                    >
                        "すべて"
                    </button>
                    <For
                        each=move || all_tags.get()
                        key=|tag| tag.clone()
                        children=move |tag| {
                            let tag_for_pressed = tag.clone();
                            let tag_for_click = tag.clone();
                            view! {
                                <button
                                    type="button"
                                    class="bookshelf-tag-chip"
                                    aria-pressed=move || {
                                        if active_tag.get().as_deref() == Some(tag_for_pressed.as_str()) {
                                            "true"
                                        } else {
                                            "false"
                                        }
                                    }
                                    on:click=move |_| {
                                        let current = active_tag.get_untracked();
                                        if current.as_deref() == Some(tag_for_click.as_str()) {
                                            set_active_tag.set(None);
                                        } else {
                                            set_active_tag.set(Some(tag_for_click.clone()));
                                        }
                                        set_page.set(0);
                                    }
                                >
                                    {tag}
                                </button>
                            }
                        }
                    />
                </div>
            </Show>

            <div
                class="bookshelf-grid-shell"
                data-view=move || match view_mode.get() {
                    BookshelfViewMode::Card => "card",
                    BookshelfViewMode::List => "list",
                }
            >
                <Show
                    when=move || !filtered_items.get().is_empty()
                    fallback=move || {
                        let empty_msg = if items.get().is_empty() {
                            "本棚に書籍がありません。リーダーで EPUB を開くか、WebNovelReader バックアップ（JSON / ZIP）を取り込むと自動で追加されます。"
                        } else {
                            "条件に一致する書籍が見つかりませんでした。"
                        };
                        view! {
                            <p class="bookshelf-empty">{empty_msg}</p>
                        }
                    }
                >
                    <div class="bookshelf-grid">
                        <For
                            each=move || {
                                let _ = cache_revision.get();
                                paged_items.get()
                            }
                            key=|book| book.id.clone()
                            children=move |book| {
                                let (new_tag, set_new_tag) = signal(String::new());
                                let book_id = book.id.clone();
                                let initial_book = book;
                                // 安定した ID をキーにし、カード内の表示だけを選択的に更新する。
                                let card_book = Signal::derive({
                                    let book_id = book_id.clone();
                                    move || {
                                        items
                                            .get()
                                            .into_iter()
                                            .find(|item| item.id == book_id)
                                            .unwrap_or_else(|| initial_book.clone())
                                    }
                                });
                                let book_id_fav = book_id.clone();
                                let book_id_open = book_id.clone();
                                let book_id_del = book_id.clone();
                                let book_id_add_tag = book_id.clone();
                                let book_id_rm_tag = book_id.clone();
                                let book_id_update = book_id.clone();
                                let book_id_cached = book_id.clone();
                                let book_data_fav = card_book;
                                let article_book = card_book;
                                let book_for_fav = card_book;
                                let fav_book_pressed = card_book;
                                let fav_book_label = card_book;
                                let book_author_show = card_book;
                                let book_author_text = card_book;
                                let book_progress_value = card_book;
                                let book_progress_aria = card_book;
                                let book_progress_text = card_book;
                                let book_progress_label = card_book;
                                let book_meta_time = card_book;
                                let book_meta_chapters_show = card_book;
                                let book_meta_chapters_text = card_book;
                                let book_for_tags = card_book;
                                let book_for_update_show = card_book;
                                let book_for_update_click = card_book;

                                view! {
                                    <article
                                        class="bookshelf-card"
                                        data-favorite=move || if book_data_fav.get().favorite { "true" } else { "false" }
                                    >
                                        <header class="bookshelf-card-header">
                                            <h3 class="bookshelf-card-title" title=move || article_book.get().title>{move || article_book.get().title}</h3>
                                            <button
                                                type="button"
                                                class="bookshelf-fav-btn"
                                                aria-pressed=move || if fav_book_pressed.get().favorite { "true" } else { "false" }
                                                aria-label=move || {
                                                    let book = fav_book_label.get();
                                                    if book.favorite {
                                                        format!("{} のお気に入りを解除", book.title)
                                                    } else {
                                                        format!("{} をお気に入りに登録", book.title)
                                                    }
                                                }
                                                on:click=move |_| toggle_favorite(book_id_fav.clone())
                                            >
                                                <span aria-hidden="true">
                                                    {move || if book_for_fav.get().favorite { "★" } else { "☆" }}
                                                </span>
                                            </button>
                                        </header>

                                        <div class="bookshelf-card-body">
                                            <Show when=move || !book_author_show.get().author.is_empty()>
                                                <p class="bookshelf-author">
                                                    {move || book_author_text.get().author}
                                                </p>
                                            </Show>

                                            <div class="bookshelf-progress-row">
                                                <progress
                                                    class="bookshelf-progress"
                                                    max="100"
                                                    value=move || book_progress_value.get().progress_percent.to_string()
                                                    aria-label=move || {
                                                        format!("読書進捗 {}%", book_progress_aria.get().progress_percent)
                                                    }
                                                >
                                                    {move || format!("{}%", book_progress_text.get().progress_percent)}
                                                </progress>
                                                <span class="bookshelf-progress-label">
                                                    {move || format!("{}%", book_progress_label.get().progress_percent)}
                                                </span>
                                            </div>

                                            <p class="bookshelf-meta">
                                                <span>
                                                    "最終閲覧: "
                                                    {move || format_last_opened(book_meta_time.get().last_opened_at)}
                                                </span>
                                                <Show when=move || book_meta_chapters_show.get().chapter_count != 0>
                                                    <span>
                                                        " / "
                                                        {move || format!("全 {} 章", book_meta_chapters_text.get().chapter_count)}
                                                    </span>
                                                </Show>
                                            </p>

                                            <div class="bookshelf-card-tags">
                                                <For
                                                    each=move || book_for_tags.get().tags
                                                    key=|tag| tag.clone()
                                                    children=move |tag| {
                                                        let id_for_rm = book_id_rm_tag.clone();
                                                        let tag_for_rm = tag.clone();
                                                        let rm_label = format!("タグ「{tag}」を削除");
                                                        view! {
                                                            <span class="bookshelf-tag-pill">
                                                                <span>{tag}</span>
                                                                <button
                                                                    type="button"
                                                                    class="bookshelf-tag-remove"
                                                                    aria-label=rm_label
                                                                    on:click=move |_| {
                                                                        remove_tag(id_for_rm.clone(), tag_for_rm.clone());
                                                                    }
                                                                >
                                                                    <span aria-hidden="true">"×"</span>
                                                                </button>
                                                            </span>
                                                        }
                                                    }
                                                />
                                            </div>

                                            <form
                                                class="bookshelf-tag-form"
                                                on:submit=move |ev: web_sys::SubmitEvent| {
                                                    ev.prevent_default();
                                                    let val = new_tag.get_untracked();
                                                    if !val.trim().is_empty() {
                                                        add_tag(book_id_add_tag.clone(), val);
                                                        set_new_tag.set(String::new());
                                                    }
                                                }
                                            >
                                                <input
                                                    type="text"
                                                    class="bookshelf-tag-input"
                                                    placeholder="タグ・フォルダを追加"
                                                    aria-label="タグ・フォルダを追加"
                                                    prop:value=move || new_tag.get()
                                                    on:input=move |ev| set_new_tag.set(event_input_value(&ev))
                                                />
                                                <button type="submit" class="btn btn-secondary bookshelf-tag-add-btn">
                                                    "追加"
                                                </button>
                                            </form>
                                        </div>

                                        <footer class="bookshelf-card-actions">
                                            <div class="bookshelf-primary-action">
                                                <button
                                                    type="button"
                                                    class="btn btn-primary"
                                                    on:click=move |_| open_in_reader.run(book_id_open.clone())
                                                >
                                                    <span class="bookshelf-open-label-long">
                                                        {move || {
                                                            let _ = cache_revision.get();
                                                            if has_bookshelf_epub_available(&book_id_cached) {
                                                                "リーダーで開く"
                                                            } else {
                                                                "リーダーを開く"
                                                            }
                                                        }}
                                                    </span>
                                                    <span class="bookshelf-open-label-short">"開く"</span>
                                                </button>
                                            </div>
                                            <div class="bookshelf-secondary-actions">
                                                <Show when=move || book_for_update_show.get().source_url.is_some()>
                                                    {
                                                        let id_for_click = book_id_update.clone();
                                                        let id_for_label = book_id_update.clone();
                                                    view! {
                                                        <button
                                                            type="button"
                                                            class="btn btn-secondary bookshelf-update-btn"
                                                            disabled=move || {
                                                                batch_fetching.get()
                                                                    || updating_book_id.get().is_some()
                                                            }
                                                            on:click=move |_| {
                                                                if updating_book_id
                                                                    .get_untracked()
                                                                    .is_some()
                                                                || batch_fetching.get_untracked()
                                                                {
                                                                    return;
                                                                }
                                                                let book = book_for_update_click.get_untracked();
                                                                let Some(src_url) = book.source_url else {
                                                                    return;
                                                                };
                                                                handle_check_book_updates(
                                                                    id_for_click.clone(),
                                                                    src_url,
                                                                    book.chapter_count,
                                                                    book.title,
                                                                    items,
                                                                    set_items,
                                                                    set_updating_book_id,
                                                                    set_cache_revision,
                                                                    set_status,
                                                                );
                                                            }
                                                        >
                                                            {move || {
                                                                if updating_book_id.get().as_deref()
                                                                    == Some(id_for_label.as_str())
                                                                {
                                                                    "確認中…"
                                                                } else {
                                                                    "新着確認"
                                                                }
                                                            }}
                                                        </button>
                                                    }
                                                    }
                                                </Show>
                                                <button
                                                    type="button"
                                                    class="btn btn-secondary"
                                                    on:click=move |_| remove_book(book_id_del.clone())
                                                >
                                                    "削除"
                                                </button>
                                            </div>
                                        </footer>
                                    </article>
                                }
                            }
                        />
                    </div>
                </Show>
            </div>
            <Show when=move || total_pages.get() != 1>
                <nav class="bookshelf-pagination" aria-label="本棚のページ送り">
                    <button
                        id="bookshelf-page-prev"
                        type="button"
                        class="btn btn-secondary"
                        disabled=move || current_page.get() == 0
                        on:click=go_previous_page
                    >
                        "前へ"
                    </button>
                    <span id="bookshelf-page-info" class="bookshelf-page-info" aria-live="polite">
                        {move || format!(
                            "{} / {} ページ（{}）",
                            current_page.get() + 1,
                            total_pages.get(),
                            page_range_label.get()
                        )}
                    </span>
                    <button
                        id="bookshelf-page-next"
                        type="button"
                        class="btn btn-secondary"
                        disabled=move || current_page.get() + 1 == total_pages.get()
                        on:click=go_next_page
                    >
                        "次へ"
                    </button>
                </nav>
            </Show>
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::{
        BookshelfStatus, BookshelfStatusKind, backup_import_status_kind,
        format_backup_import_status, format_backup_too_large_message,
        format_import_progress_message, format_update_check_status, format_url_fetch_status,
        url_input_error_status,
    };

    #[test]
    fn format_backup_import_status_reports_counts_and_first_error() {
        assert_eq!(
            format_backup_import_status(3, 0, 0, 0, None),
            "取り込み結果: 新規 3 冊・更新 0 冊・重複/スキップ 0 冊・失敗 0 件。"
        );
        assert_eq!(
            format_backup_import_status(2, 0, 0, 1, Some("タイトルが空です")),
            "取り込み結果: 新規 2 冊・更新 0 冊・重複/スキップ 0 冊・失敗 1 件。（最初の失敗: タイトルが空です）"
        );
        assert_eq!(
            format_backup_import_status(0, 0, 0, 2, Some("サイズ超過")),
            "インポートに失敗しました（新規 0 冊・更新 0 冊・重複/スキップ 0 冊・失敗 2 件 — サイズ超過）。"
        );
        assert_eq!(
            format_backup_import_status(0, 0, 0, 0, None),
            "取り込める作品が見つかりませんでした。"
        );
        assert_eq!(
            format_backup_import_status(1, 2, 3, 1, Some("空の作品")),
            "取り込み結果: 新規 1 冊・更新 2 冊・重複/スキップ 3 冊・失敗 1 件。（最初の失敗: 空の作品）"
        );
    }

    #[test]
    fn backup_import_status_kind_reflects_outcomes() {
        assert_eq!(
            backup_import_status_kind(1, 0, 0, 0),
            BookshelfStatusKind::Ok
        );
        assert_eq!(
            backup_import_status_kind(0, 1, 0, 0),
            BookshelfStatusKind::Ok
        );
        assert_eq!(
            backup_import_status_kind(0, 0, 1, 0),
            BookshelfStatusKind::Ok
        );
        assert_eq!(
            backup_import_status_kind(1, 0, 0, 1),
            BookshelfStatusKind::Warning
        );
        assert_eq!(
            backup_import_status_kind(0, 0, 0, 1),
            BookshelfStatusKind::Error
        );
        assert_eq!(
            backup_import_status_kind(0, 0, 0, 0),
            BookshelfStatusKind::Warning
        );
    }

    #[test]
    fn backup_too_large_message_guides_limit_change() {
        let message = format_backup_too_large_message(64);
        assert!(message.contains("上限: 64 MiB"));
        assert!(message.contains("『取り込み上限』を 256 MiB 以上"));
        assert!(message.contains("カスタム／制限なし"));
        assert!(message.contains("再度選択してください"));
    }

    #[test]
    fn import_progress_message_shows_processed_and_total_books() {
        assert_eq!(
            format_import_progress_message(42, 255, None),
            "取込中: 42 / 255 冊…"
        );
        assert_eq!(
            format_import_progress_message(0, 0, None),
            "取込中: 0 / 0 冊…"
        );
        let with_warning = format_import_progress_message(42, 255, Some("IndexedDB 保存に失敗"));
        assert!(with_warning.starts_with("取込中: 42 / 255 冊…"));
        assert!(with_warning.contains("IndexedDB 保存に失敗"));
        assert_eq!(
            format_import_progress_message(1, 2, Some("   ")),
            "取込中: 1 / 2 冊…"
        );
    }

    #[test]
    fn bookshelf_status_uses_explicit_kinds() {
        assert_eq!(BookshelfStatusKind::Empty.as_data_state(), "empty");
        assert_eq!(BookshelfStatusKind::Busy.as_data_state(), "busy");
        assert_eq!(BookshelfStatusKind::Ok.as_data_state(), "ok");
        assert_eq!(BookshelfStatusKind::Warning.as_data_state(), "warning");
        assert_eq!(BookshelfStatusKind::Error.as_data_state(), "error");
        assert_eq!(BookshelfStatus::default().kind, BookshelfStatusKind::Empty);
        assert_eq!(
            BookshelfStatus::busy("処理中").kind,
            BookshelfStatusKind::Busy
        );
        assert_eq!(BookshelfStatus::ok("完了").kind, BookshelfStatusKind::Ok);
        assert_eq!(
            BookshelfStatus::warning("注意").kind,
            BookshelfStatusKind::Warning
        );
        assert_eq!(
            BookshelfStatus::error("失敗").kind,
            BookshelfStatusKind::Error
        );
    }

    #[test]
    fn url_input_validation_errors_use_warning_state() {
        let empty_message = crate::storage_bookshelf::validate_web_novel_url_input("")
            .expect_err("empty URL must be rejected");
        let empty_status = url_input_error_status(empty_message);
        assert_eq!(empty_status.kind, BookshelfStatusKind::Warning);
        assert_ne!(empty_status.kind.as_data_state(), "ok");

        let invalid_message = crate::storage_bookshelf::validate_web_novel_url_input("not a url")
            .expect_err("invalid URL must be rejected");
        let invalid_status = url_input_error_status(invalid_message);
        assert_eq!(invalid_status.kind, BookshelfStatusKind::Warning);
        assert_ne!(invalid_status.kind.as_data_state(), "ok");
    }

    #[test]
    fn format_url_and_update_status_messages_are_clear() {
        assert_eq!(
            format_url_fetch_status("銀河鉄道", 12, 12, false),
            "「銀河鉄道」を全 12 話取得し、EPUB3 として本棚へ保存しました。"
        );
        assert_eq!(
            format_url_fetch_status("長編作品", 50, 120, true),
            "「長編作品」を 50 / 120 話まで取得し、EPUB3 として本棚へ保存しました（上限により一部のみ取得）。"
        );
        assert_eq!(
            format_update_check_status("テスト小説", false, 0, 10, 10, false),
            "「テスト小説」に新着話はありませんでした（全 10 話）。"
        );
        assert_eq!(
            format_update_check_status("テスト小説", true, 3, 13, 13, false),
            "「テスト小説」の新着 3 話を追記し、EPUB3 を更新しました（全 13 話）。"
        );
    }
}
