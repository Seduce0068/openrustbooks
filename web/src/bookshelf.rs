//! 本棚（ライブラリ）ホーム UI と WebNovelReader バックアップ取り込み。

use leptos::prelude::*;
use leptos_router::hooks::use_navigate;

use crate::converter::{event_input_value, set_pending_local_epub};
#[cfg(target_arch = "wasm32")]
use crate::converter::{local_file_title, web_novel_filename};
use crate::storage_bookshelf::{
    BookshelfItem, BookshelfSortOrder, BookshelfViewMode, add_tag_to_item, collect_all_tags,
    filter_and_sort_bookshelf, get_cached_bookshelf_epub, has_cached_bookshelf_epub,
    load_bookshelf, load_bookshelf_view_mode, remove_cached_bookshelf_epub, remove_tag_from_item,
    save_bookshelf, save_bookshelf_view_mode,
};
#[cfg(target_arch = "wasm32")]
use crate::storage_bookshelf::{cache_bookshelf_epub, upsert_bookshelf_item};

#[cfg(target_arch = "wasm32")]
use crate::storage::{format_saved_at, now_millis};

/// WebNovelReader バックアップ取り込み結果の通知文言を組み立てる。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn format_backup_import_status(
    imported: usize,
    failed: usize,
    first_error: Option<&str>,
) -> String {
    match (imported, failed) {
        (0, 0) => "取り込める作品が見つかりませんでした。".to_string(),
        (ok, 0) => format!("{ok} 冊を本棚へインポートしました。"),
        (0, ng) => match first_error {
            Some(reason) if !reason.trim().is_empty() => {
                format!("インポートに失敗しました（失敗: {ng} 件 — {reason}）。")
            }
            _ => format!("インポートに失敗しました（失敗: {ng} 件）。"),
        },
        (ok, ng) => match first_error {
            Some(reason) if !reason.trim().is_empty() => {
                format!("{ok} 冊を本棚へインポートしました（失敗: {ng} 件 — {reason}）。")
            }
            _ => format!("{ok} 冊を本棚へインポートしました（失敗: {ng} 件）。"),
        },
    }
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

/// WebNovelReader バックアップファイル（`.json` / `.zip`）を読み込み、本棚へ登録する。
#[cfg(target_arch = "wasm32")]
fn handle_backup_file_selection(
    event: web_sys::Event,
    items: ReadSignal<Vec<BookshelfItem>>,
    set_items: WriteSignal<Vec<BookshelfItem>>,
    set_status: WriteSignal<String>,
) {
    use js_sys::Uint8Array;
    use openrustbooks_core::novel_archive::{
        BackupImportReport, MAX_BACKUP_JSON_BYTES, MAX_BACKUP_ZIP_BYTES,
    };
    use openrustbooks_core::wasm::{
        import_web_novel_backup_json_wasm, import_web_novel_backup_zip_wasm,
    };
    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::{JsFuture, spawn_local};

    let Some(input) = event
        .target()
        .and_then(|target| target.dyn_into::<web_sys::HtmlInputElement>().ok())
    else {
        return;
    };
    let Some(file) = input.files().and_then(|files| files.item(0)) else {
        return;
    };
    // 同じファイルを再選択できるよう値をリセットする。
    input.set_value("");

    let filename = file.name();
    let lower = filename.to_ascii_lowercase();
    let is_json = lower.ends_with(".json");
    let is_zip = lower.ends_with(".zip");
    if !is_json && !is_zip {
        set_status.set("対応形式は .json または .zip のバックアップファイルです。".to_string());
        return;
    }

    let max_bytes = if is_json {
        MAX_BACKUP_JSON_BYTES
    } else {
        MAX_BACKUP_ZIP_BYTES
    };
    if !file.size().is_finite() || file.size() > max_bytes as f64 {
        let max_mib = max_bytes / (1024 * 1024);
        set_status.set(format!(
            "バックアップファイルが大きすぎます（上限: {max_mib} MiB）。"
        ));
        return;
    }

    set_status.set(format!("{filename} を解析しています…"));

    spawn_local(async move {
        let buffer = match JsFuture::from(file.array_buffer()).await {
            Ok(buf) => buf,
            Err(_) => {
                set_status.set("バックアップファイルを読み込めませんでした。".to_string());
                return;
            }
        };
        let bytes = Uint8Array::new(&buffer).to_vec();
        if bytes.len() > max_bytes {
            let max_mib = max_bytes / (1024 * 1024);
            set_status.set(format!(
                "バックアップファイルが大きすぎます（上限: {max_mib} MiB）。"
            ));
            return;
        }

        let vertical = crate::reader_settings::load_settings().vertical;
        let wasm_result = if is_json {
            match std::str::from_utf8(&bytes) {
                Ok(text) => import_web_novel_backup_json_wasm(text, vertical),
                Err(_) => {
                    set_status
                        .set("JSON ファイルを UTF-8 として読み取れませんでした。".to_string());
                    return;
                }
            }
        } else {
            let fallback_title = local_file_title(&filename);
            import_web_novel_backup_zip_wasm(&bytes, &fallback_title, vertical)
        };

        let js_report = match wasm_result {
            Ok(val) => val,
            Err(err) => {
                let reason = err
                    .as_string()
                    .unwrap_or_else(|| "バックアップの解析に失敗しました".to_string());
                set_status.set(format!("インポートに失敗しました: {reason}"));
                return;
            }
        };

        let report: BackupImportReport = match serde_wasm_bindgen::from_value(js_report) {
            Ok(parsed) => parsed,
            Err(_) => {
                set_status.set("インポート結果の変換に失敗しました。".to_string());
                return;
            }
        };

        let now = now_millis();
        let mut current = items.get_untracked();
        let imported_count = report.books.len();
        for book in report.books {
            let id = format!("wnr-{}", uuid::Uuid::new_v4());
            let epub_filename = web_novel_filename(&book.title);
            if let Some(epub_bytes) = book.epub_bytes {
                cache_bookshelf_epub(&id, epub_filename.clone(), epub_bytes);
            }
            upsert_bookshelf_item(
                &mut current,
                BookshelfItem {
                    id,
                    title: book.title,
                    author: book.author,
                    filename: epub_filename,
                    position_key: String::new(),
                    favorite: book.favorite,
                    tags: book.tags,
                    progress_percent: book.progress_percent,
                    last_opened_at: 0.0,
                    added_at: now,
                    chapter_count: book.chapter_count,
                    source_url: book.source_url,
                },
            );
        }

        if imported_count > 0 {
            let _ = save_bookshelf(&current);
            set_items.set(current);
        }

        let first_error = report.errors.first().map(String::as_str);
        set_status.set(format_backup_import_status(
            imported_count,
            report.failed_count,
            first_error,
        ));
    });
}

#[cfg(not(target_arch = "wasm32"))]
fn handle_backup_file_selection(
    _event: web_sys::Event,
    _items: ReadSignal<Vec<BookshelfItem>>,
    _set_items: WriteSignal<Vec<BookshelfItem>>,
    set_status: WriteSignal<String>,
) {
    set_status.set("バックアップ取り込みはブラウザ版で利用できます。".to_string());
}

/// 本棚（ライブラリ）セクションコンポーネント。
#[component]
pub(crate) fn Bookshelf() -> impl IntoView {
    let navigate = use_navigate();
    let (items, set_items) = signal(load_bookshelf());
    let (view_mode, set_view_mode) = signal(load_bookshelf_view_mode());
    let (query, set_query) = signal(String::new());
    let (favorites_only, set_favorites_only) = signal(false);
    let (active_tag, set_active_tag) = signal::<Option<String>>(None);
    let (sort_order, set_sort_order) = signal(BookshelfSortOrder::Recent);
    let (status, set_status) = signal(String::new());

    let all_tags = Signal::derive(move || collect_all_tags(&items.get()));
    let filtered_items = Signal::derive(move || {
        let all = items.get();
        let q = query.get();
        let fav = favorites_only.get();
        let tag = active_tag.get();
        let sort = sort_order.get();
        filter_and_sort_bookshelf(&all, &q, fav, tag.as_deref(), sort)
    });

    let toggle_favorite = move |book_id: String| {
        let mut list = items.get_untracked();
        if let Some(book) = list.iter_mut().find(|item| item.id == book_id) {
            book.favorite = !book.favorite;
            let is_fav = book.favorite;
            let title = book.title.clone();
            let _ = save_bookshelf(&list);
            set_items.set(list);
            set_status.set(if is_fav {
                format!("「{title}」をお気に入りに登録しました。")
            } else {
                format!("「{title}」のお気に入りを解除しました。")
            });
        }
    };

    let remove_book = move |book_id: String| {
        let mut list = items.get_untracked();
        let removed_title = list
            .iter()
            .find(|item| item.id == book_id)
            .map(|item| item.title.clone());
        list.retain(|item| item.id != book_id);
        remove_cached_bookshelf_epub(&book_id);
        let _ = save_bookshelf(&list);
        set_items.set(list);
        if let Some(title) = removed_title {
            set_status.set(format!("「{title}」を本棚から削除しました。"));
        }
    };

    let add_tag = move |book_id: String, raw_tag: String| {
        let mut list = items.get_untracked();
        if let Some(book) = list.iter_mut().find(|item| item.id == book_id)
            && add_tag_to_item(book, &raw_tag)
        {
            let _ = save_bookshelf(&list);
            set_items.set(list);
            set_status.set("タグを追加しました。".to_string());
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
            }
            set_status.set("タグを削除しました。".to_string());
        }
    };

    let open_in_reader = Callback::new(move |book_id: String| {
        if let Some((filename, bytes)) = get_cached_bookshelf_epub(&book_id) {
            set_pending_local_epub(filename, bytes);
            navigate(&format!("/reader/{book_id}"), Default::default());
        } else {
            set_status.set(
                "この書籍の本文データはこのセッションに未キャッシュです。リーダー画面で EPUB ファイルを選択してください。"
                    .to_string(),
            );
            navigate(&format!("/reader/{book_id}"), Default::default());
        }
    });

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

                    <label class="btn btn-primary bookshelf-import-label" for="bookshelf-backup-import">
                        "バックアップ取込（JSON / ZIP）"
                    </label>
                    <input
                        id="bookshelf-backup-import"
                        class="visually-hidden"
                        type="file"
                        accept=".json,.zip,application/json,application/zip"
                        on:change=move |ev| handle_backup_file_selection(ev, items, set_items, set_status)
                    />
                </div>
            </div>

            <div class="bookshelf-controls">
                <div class="bookshelf-search-wrap">
                    <label class="visually-hidden" for="bookshelf-search">"本棚を検索"</label>
                    <input
                        id="bookshelf-search"
                        class="bookshelf-search-input"
                        type="search"
                        placeholder="タイトル・著者・タグで検索"
                        prop:value=move || query.get()
                        on:input=move |ev| set_query.set(event_input_value(&ev))
                    />
                </div>

                <button
                    id="bookshelf-filter-favorites"
                    type="button"
                    class="btn btn-secondary bookshelf-fav-filter"
                    aria-pressed=move || if favorites_only.get() { "true" } else { "false" }
                    on:click=move |_| {
                        set_favorites_only.set(!favorites_only.get_untracked());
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
                        }
                    >
                        <option value="recent">"最近読んだ順"</option>
                        <option value="favorite">"お気に入り優先"</option>
                        <option value="title">"タイトル順"</option>
                        <option value="added">"追加順"</option>
                    </select>
                </label>
            </div>

            <Show when=move || !all_tags.get().is_empty()>
                <div class="bookshelf-tags-bar" role="group" aria-label="タグ・フォルダ絞り込み">
                    <button
                        type="button"
                        class="bookshelf-tag-chip"
                        aria-pressed=move || if active_tag.get().is_none() { "true" } else { "false" }
                        on:click=move |_| set_active_tag.set(None)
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
                                    }
                                >
                                    {tag}
                                </button>
                            }
                        }
                    />
                </div>
            </Show>

            <p id="bookshelf-status" class="bookshelf-status" role="status" aria-live="polite">
                {move || status.get()}
            </p>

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
                            each=move || filtered_items.get()
                            key=|book| {
                                format!(
                                    "{}:{}:{}:{}",
                                    book.id,
                                    book.favorite,
                                    book.progress_percent,
                                    book.tags.join(",")
                                )
                            }
                            children=move |book| {
                                let (new_tag, set_new_tag) = signal(String::new());
                                let book_id_fav = book.id.clone();
                                let book_id_open = book.id.clone();
                                let book_id_del = book.id.clone();
                                let book_id_add_tag = book.id.clone();
                                let book_id_rm_tag = book.id.clone();
                                let is_favorite = book.favorite;
                                let progress_pct = book.progress_percent;
                                let progress_text = format!("{progress_pct}%");
                                let has_cached = has_cached_bookshelf_epub(&book.id);
                                let open_label = if has_cached {
                                    "リーダーで開く"
                                } else {
                                    "リーダーを開く"
                                };
                                let fav_aria = if is_favorite {
                                    format!("{} のお気に入りを解除", book.title)
                                } else {
                                    format!("{} をお気に入りに登録", book.title)
                                };
                                let last_opened = format_last_opened(book.last_opened_at);
                                let chapter_label = if book.chapter_count > 0 {
                                    format!("全 {} 章", book.chapter_count)
                                } else {
                                    String::new()
                                };
                                let tags = book.tags.clone();

                                view! {
                                    <article
                                        class="bookshelf-card"
                                        data-favorite=if is_favorite { "true" } else { "false" }
                                    >
                                        <header class="bookshelf-card-header">
                                            <h3 class="bookshelf-card-title">{book.title.clone()}</h3>
                                            <button
                                                type="button"
                                                class="bookshelf-fav-btn"
                                                aria-pressed=if is_favorite { "true" } else { "false" }
                                                aria-label=fav_aria
                                                on:click=move |_| toggle_favorite(book_id_fav.clone())
                                            >
                                                <span aria-hidden="true">{if is_favorite { "★" } else { "☆" }}</span>
                                            </button>
                                        </header>

                                        <div class="bookshelf-card-body">
                                            {(!book.author.is_empty()).then(|| view! {
                                                <p class="bookshelf-author">{book.author.clone()}</p>
                                            })}

                                            <div class="bookshelf-progress-row">
                                                <progress
                                                    class="bookshelf-progress"
                                                    max="100"
                                                    value=progress_pct
                                                    aria-label=format!("読書進捗 {progress_pct}%")
                                                >
                                                    {progress_text.clone()}
                                                </progress>
                                                <span class="bookshelf-progress-label">{progress_text}</span>
                                            </div>

                                            <p class="bookshelf-meta">
                                                <span>"最終閲覧: " {last_opened}</span>
                                                {(!chapter_label.is_empty()).then(|| view! {
                                                    <span>" / " {chapter_label}</span>
                                                })}
                                            </p>

                                            <div class="bookshelf-card-tags">
                                                {tags
                                                    .into_iter()
                                                    .map(|tag| {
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
                                                    })
                                                    .collect_view()}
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
                                            <button
                                                type="button"
                                                class="btn btn-primary"
                                                on:click=move |_| open_in_reader.run(book_id_open.clone())
                                            >
                                                {open_label}
                                            </button>
                                            <button
                                                type="button"
                                                class="btn btn-secondary"
                                                on:click=move |_| remove_book(book_id_del.clone())
                                            >
                                                "削除"
                                            </button>
                                        </footer>
                                    </article>
                                }
                            }
                        />
                    </div>
                </Show>
            </div>
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::format_backup_import_status;

    #[test]
    fn format_backup_import_status_reports_counts_and_first_error() {
        assert_eq!(
            format_backup_import_status(3, 0, None),
            "3 冊を本棚へインポートしました。"
        );
        assert_eq!(
            format_backup_import_status(2, 1, Some("タイトルが空です")),
            "2 冊を本棚へインポートしました（失敗: 1 件 — タイトルが空です）。"
        );
        assert_eq!(
            format_backup_import_status(0, 2, Some("サイズ超過")),
            "インポートに失敗しました（失敗: 2 件 — サイズ超過）。"
        );
        assert_eq!(
            format_backup_import_status(0, 0, None),
            "取り込める作品が見つかりませんでした。"
        );
    }
}
