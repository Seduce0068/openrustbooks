//! 本棚（ライブラリ）ホーム UI と WebNovelReader バックアップ取り込み。

mod card;
mod import;
mod import_panel;
#[cfg(target_arch = "wasm32")]
mod share;
mod status;
#[cfg(test)]
mod tests;
mod web_novel;

#[allow(unused_imports)]
pub(crate) use status::{BookshelfStatus, BookshelfStatusKind, url_input_error_status};
#[cfg(any(target_arch = "wasm32", test))]
#[allow(unused_imports)]
pub(crate) use status::{
    backup_import_status_kind, format_backup_import_status, format_backup_too_large_message,
    format_import_progress_message, format_update_check_status, format_url_fetch_status,
};

use card::BookshelfCard;
use import_panel::BookshelfImportPanel;
use leptos::prelude::*;
use leptos_router::hooks::use_navigate;
use web_novel::handle_batch_check;
#[cfg(target_arch = "wasm32")]
use web_novel::run_scheduled_fetch_if_due;

use crate::converter::{event_input_value, set_pending_local_epub_with_position_key};
use crate::storage_bookshelf::{
    BookshelfItem, BookshelfSortOrder, BookshelfViewMode, add_tag_to_item,
    assign_stable_position_key_if_missing, bookshelf_page_bounds, bookshelf_page_count,
    bookshelf_position_key, cache_bookshelf_epub, clamp_bookshelf_page, collect_all_tags,
    filter_and_sort_bookshelf, get_cached_bookshelf_epub, load_bookshelf, load_bookshelf_view_mode,
    remove_cached_bookshelf_epub, remove_tag_from_item, save_bookshelf, save_bookshelf_view_mode,
};
#[cfg(target_arch = "wasm32")]
use crate::storage_bookshelf::{
    delete_bookshelf_epub, load_bookshelf_epub, load_persisted_bookshelf_epub_ids,
    persist_bookshelf_epub, replace_persisted_bookshelf_epub_ids,
    unmark_persisted_bookshelf_epub_id,
};
use crate::web_novel_schedule::{
    ScheduledFetchInterval, load_scheduled_fetch_settings, save_scheduled_fetch_settings,
};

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
    let (query, set_query) = signal(String::new());
    let (favorites_only, set_favorites_only) = signal(false);
    let (active_tag, set_active_tag) = signal::<Option<String>>(None);
    let (sort_order, set_sort_order) = signal(BookshelfSortOrder::Recent);
    let (page, set_page) = signal(0_usize);
    let (status, set_status) = signal(BookshelfStatus::default());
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

    let toggle_favorite = Callback::new(move |book_id: String| {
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
    });

    let remove_book = Callback::new(move |book_id: String| {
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
    });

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

    let add_tag = Callback::new(move |(book_id, raw_tag): (String, String)| {
        let mut list = items.get_untracked();
        if let Some(book) = list.iter_mut().find(|item| item.id == book_id)
            && add_tag_to_item(book, &raw_tag)
        {
            let _ = save_bookshelf(&list);
            set_items.set(list);
            set_status.set(BookshelfStatus::ok("タグを追加しました。"));
        }
    });

    let remove_tag = Callback::new(move |(book_id, tag): (String, String)| {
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
    });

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

            <BookshelfImportPanel
                import_open=import_open
                items=items
                set_items=set_items
                set_cache_revision=set_cache_revision
                set_status=set_status
            />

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
                                view! {
                                    <BookshelfCard
                                        initial_book=book
                                        items=items
                                        set_items=set_items
                                        updating_book_id=updating_book_id
                                        set_updating_book_id=set_updating_book_id
                                        batch_fetching=batch_fetching
                                        cache_revision=cache_revision
                                        set_cache_revision=set_cache_revision
                                        set_status=set_status
                                        toggle_favorite=toggle_favorite
                                        remove_book=remove_book
                                        add_tag=add_tag
                                        remove_tag=remove_tag
                                        open_in_reader=open_in_reader
                                    />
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
