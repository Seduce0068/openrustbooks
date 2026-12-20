//! Individual bookshelf card component.

use leptos::prelude::*;

use super::status::{BookshelfStatus, format_last_opened};
use super::web_novel::handle_check_book_updates;
use crate::converter::event_input_value;
use crate::storage_bookshelf::{BookshelfItem, has_bookshelf_epub_available};

#[component]
pub(super) fn BookshelfCard(
    initial_book: BookshelfItem,
    items: ReadSignal<Vec<BookshelfItem>>,
    set_items: WriteSignal<Vec<BookshelfItem>>,
    updating_book_id: ReadSignal<Option<String>>,
    set_updating_book_id: WriteSignal<Option<String>>,
    batch_fetching: ReadSignal<bool>,
    cache_revision: ReadSignal<u64>,
    set_cache_revision: WriteSignal<u64>,
    set_status: WriteSignal<BookshelfStatus>,
    toggle_favorite: Callback<String>,
    remove_book: Callback<String>,
    add_tag: Callback<(String, String)>,
    remove_tag: Callback<(String, String)>,
    open_in_reader: Callback<String>,
) -> impl IntoView {
    let (new_tag, set_new_tag) = signal(String::new());
    let book_id = initial_book.id.clone();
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
    let book_id_cached = book_id;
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
                    on:click=move |_| toggle_favorite.run(book_id_fav.clone())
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
                                            remove_tag.run((id_for_rm.clone(), tag_for_rm.clone()));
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
                            add_tag.run((book_id_add_tag.clone(), val));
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
                                        if updating_book_id.get_untracked().is_some()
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
                        on:click=move |_| remove_book.run(book_id_del.clone())
                    >
                        "削除"
                    </button>
                </div>
            </footer>
        </article>
    }
}
