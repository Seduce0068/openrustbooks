//! Web novel URL fetching, update checks, and scheduled/batch fetching.

use leptos::prelude::*;

use super::status::BookshelfStatus;
#[cfg(target_arch = "wasm32")]
use super::status::{BookshelfStatusKind, format_update_check_status, format_url_fetch_status};
#[cfg(target_arch = "wasm32")]
use crate::config::is_tauri_runtime;
#[cfg(target_arch = "wasm32")]
use crate::converter::web_novel_filename;
#[cfg(target_arch = "wasm32")]
use crate::storage::now_millis;
use crate::storage_bookshelf::BookshelfItem;
#[cfg(target_arch = "wasm32")]
use crate::storage_bookshelf::{
    bookmark_title_from_url, cache_bookshelf_epub, find_bookshelf_match_index,
    get_cached_bookshelf_epub, load_bookshelf_epub, persist_bookshelf_epub, save_bookshelf,
    stable_url_source_key, upsert_bookshelf_item_with_outcome,
};
use crate::web_novel_schedule::ScheduledFetchSettings;
#[cfg(target_arch = "wasm32")]
use crate::web_novel_schedule::{
    format_batch_fetch_cancelled, format_batch_fetch_progress, format_batch_fetch_summary,
    save_scheduled_fetch_settings, scheduled_fetch_due, select_batch_fetch_targets,
};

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
pub(super) fn handle_web_novel_url_submit(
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
pub(super) fn handle_web_novel_url_submit(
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
#[allow(clippy::too_many_arguments)]
pub(super) fn handle_check_book_updates(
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
            book.chapter_count = book.chapter_count.max(resp.chapter_count);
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
pub(super) fn handle_batch_check(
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
pub(super) fn run_scheduled_fetch_if_due(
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
pub(super) fn handle_check_book_updates(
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
pub(super) fn handle_batch_check(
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
