//! WebNovelReader backup file (.json / .zip) import handler.

use leptos::prelude::*;

use super::status::BookshelfStatus;
#[cfg(target_arch = "wasm32")]
use super::status::{
    BookshelfStatusKind, backup_import_status_kind, format_backup_import_status,
    format_backup_too_large_message, format_import_progress_message,
};
#[cfg(target_arch = "wasm32")]
use crate::converter::{local_file_title, web_novel_filename};
#[cfg(target_arch = "wasm32")]
use crate::storage::now_millis;
use crate::storage_bookshelf::{BackupImportLimit, BookshelfItem};
#[cfg(target_arch = "wasm32")]
use crate::storage_bookshelf::{
    BookshelfUpsertOutcome, cache_bookshelf_epub, find_bookshelf_match_index,
    persist_bookshelf_epub, save_bookshelf, upsert_bookshelf_item_with_outcome,
};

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
#[allow(clippy::too_many_arguments)]
pub(super) fn handle_backup_file_selection(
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

        // WORKAROUND(android-webview): clear input.value only after array_buffer() completes.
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
pub(super) fn handle_backup_file_selection(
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
