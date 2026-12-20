//! Reader の EPUB 読み込み・章描画・ファイルドロップ処理。

use std::rc::Rc;

use js_sys::Uint8Array;
use leptos::prelude::*;
use openrustbooks_core::WasmEpubBook;
use openrustbooks_core::sanitize::sanitize_epub_html;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::{JsFuture, spawn_local};

use crate::errors::{
    CHAPTER_LIST_FAILED_MESSAGE, CHAPTER_RENDER_FAILED_MESSAGE, EPUB_OPEN_FAILED_MESSAGE,
    FILE_READ_FAILED_MESSAGE, LANDMARK_PARSE_FAILED_MESSAGE, PAGE_LIST_PARSE_FAILED_MESSAGE,
    TOC_PARSE_FAILED_MESSAGE, report_reader_error,
};
use crate::reader_continuous::remove_continuous_sections;
use crate::reader_images::{
    PositionApplyCtx, apply_position_after_render, count_images_with_src, object_url_for,
    resolve_images,
};
use crate::reader_navigation::scroll_content_to_top;
use crate::reader_progress::{reading_progress_percent, saved_scroll_left};
use crate::storage::{
    BookshelfItem, HistoryEntry, RenderChapter, SavedPosition, cache_bookshelf_epub, history_key,
    history_key_for_stable_position_key, load_history, load_position, now_millis, position_key,
    save_position, update_bookshelf_progress_by_position_key, upsert_bookshelf_in_storage,
};

use super::reader_state::{ReaderRuntime, ReaderSignals};
use crate::reader::{CoverImage, TocEntry};

/// 読み込む EPUB のサイズ上限（core の `DEFAULT_MAX_READ_BYTES` から導出）。
/// 表示用の MiB 値も同じ単一情報源から計算する（256 MiB は不変）。
const MAX_EPUB_FILE_BYTES: f64 = openrustbooks_core::io::DEFAULT_MAX_READ_BYTES as f64;
const MAX_EPUB_FILE_MIB: u64 = openrustbooks_core::io::DEFAULT_MAX_READ_BYTES / (1024 * 1024);

/// 章描画クロージャを構築する。
pub(crate) fn build_render_chapter(
    runtime: &ReaderRuntime,
    signals: &ReaderSignals,
) -> RenderChapter {
    let book = Rc::clone(&runtime.book);
    let object_urls = Rc::clone(&runtime.object_urls);
    let position_key = Rc::clone(&runtime.position_key_state);
    let current_fragment = Rc::clone(&runtime.current_fragment);
    let scroll_save_slot = Rc::clone(&runtime.scroll_save_slot);
    let applying_position = Rc::clone(&runtime.applying_position);
    let last_apply_time = Rc::clone(&runtime.last_apply_time);
    let current_generation = Rc::clone(&runtime.current_generation);
    let current_chapter = Rc::clone(&runtime.current_chapter);
    let continuous_chain = Rc::clone(&runtime.continuous_chain);
    let ReaderSignals {
        chapters,
        set_current,
        set_progress,
        set_search_query,
        set_search_total,
        set_search_active,
        set_content,
        set_status,
        downscale_images,
        jpeg_quality,
        vertical,
        ..
    } = *signals;

    Rc::new(move |index, fragment, scroll_top, scroll_left| {
        // 章の切り替えで古いスクロールのデバウンス保存をキャンセルする。
        if let Some(window) = web_sys::window()
            && let Some((handle, _)) = scroll_save_slot.borrow_mut().take()
        {
            window.clear_timeout_with_handle(handle);
        }
        applying_position.set(true);
        *current_fragment.borrow_mut() = fragment.clone();
        // 描画の開始時に世代と章を進め、古い画像の error / 位置適用を
        // 無効化する。resolve_images にも同じ世代を渡して属性に埋め込む。
        let generation = current_generation.get().wrapping_add(1);
        current_generation.set(generation);
        current_chapter.set(index);
        let result = book
            .borrow()
            .as_ref()
            .ok_or_else(|| String::from("開いている EPUB がありません。"))
            .and_then(|book| {
                let html = book.chapter_html(index).map_err(|_| {
                    report_reader_error("Chapter rendering failed");
                    String::from(CHAPTER_RENDER_FAILED_MESSAGE)
                })?;
                let safe = sanitize_epub_html(&html);
                resolve_images(book, index, generation, &safe).map_err(|_| {
                    report_reader_error("Image resolution failed");
                    String::from(CHAPTER_RENDER_FAILED_MESSAGE)
                })
            });
        match result {
            Ok((html, urls)) => {
                for url in object_urls.borrow_mut().drain(..) {
                    let _ = web_sys::Url::revoke_object_url(&url);
                }
                *object_urls.borrow_mut() = urls;
                // 明示的な章描画では連結表示を解除し、単一章の状態へ戻す。
                remove_continuous_sections();
                continuous_chain.borrow_mut().reset(index);
                // `set_content` は html を move するため、先に読み込む画像数を数える。
                // src を削除された画像は待たないため、src を持つ img だけを数える。
                let expected_images = count_images_with_src(&html);
                set_current.set(index);
                let progress_pct =
                    reading_progress_percent(index, chapters.get_untracked().len(), 0, 0, 0);
                set_progress.set(progress_pct);
                if let Some(key) = position_key.borrow().as_ref() {
                    update_bookshelf_progress_by_position_key(key, progress_pct);
                }
                // DOM の更新前にスクロール位置をリセットする（ブラウザの
                // スクロール保持を避けるため）。
                if fragment.is_none() {
                    scroll_content_to_top();
                }
                set_search_query.set(String::new());
                set_search_total.set(0);
                set_search_active.set(None);
                set_content.set(html);
                set_status.set(String::new());
                let vertical_mode = vertical.get_untracked();
                // 位置を意図した値で即座に保存する（DOM の更新を待たない）。
                if fragment.is_none()
                    && let Some(key) = position_key.borrow().as_ref()
                {
                    save_position(
                        key,
                        &SavedPosition {
                            chapter_index: index,
                            fragment: None,
                            scroll_top: scroll_top.unwrap_or(0),
                            scroll_left: saved_scroll_left(vertical_mode, scroll_left.unwrap_or(0)),
                            saved_at: 0.0,
                        },
                    );
                }
                apply_position_after_render(PositionApplyCtx {
                    chapter_index: index,
                    fragment,
                    scroll_top,
                    scroll_left,
                    vertical: vertical_mode,
                    expected_images,
                    position_key: Rc::clone(&position_key),
                    applying: Rc::clone(&applying_position),
                    last_apply_time: Rc::clone(&last_apply_time),
                    generation,
                    current_generation: Rc::clone(&current_generation),
                    set_status: Rc::new({
                        let set_status = set_status;
                        move |message: String| set_status.set(message)
                    }),
                    downscale_images: downscale_images.get_untracked(),
                    object_urls: Rc::clone(&object_urls),
                    jpeg_quality: jpeg_quality.get_untracked(),
                });
            }
            // ここに来る文字列は上の map_err で固定文言化済み（生エラーは渡さない）。
            Err(message) => {
                // 描画に失敗したら適用中フラグを戻し、以後のスクロール保存が
                // 抑制されたままにならないようにする。
                applying_position.set(false);
                set_status.set(message);
            }
        }
    })
}

/// リーダーへ読み込む EPUB 入力。安定した読書位置キーを任意で伴う。
pub(crate) struct ReaderFileInput {
    pub(crate) file: web_sys::File,
    pub(crate) stable_position_key: Option<String>,
}

/// ファイル選択・ドラッグ&ドロップで共有するハンドラー群。
#[derive(Clone)]
pub(crate) struct ReaderFileHandlers {
    pub(crate) load_epub_file: Rc<dyn Fn(ReaderFileInput)>,
    pub(crate) on_file_change: Rc<dyn Fn(web_sys::Event)>,
    pub(crate) on_drag_enter: Rc<dyn Fn(web_sys::DragEvent)>,
    pub(crate) on_drag_over: Rc<dyn Fn(web_sys::DragEvent)>,
    pub(crate) on_drag_leave: Rc<dyn Fn(web_sys::DragEvent)>,
    pub(crate) on_drop: Rc<dyn Fn(web_sys::DragEvent)>,
}

/// EPUB ファイル読み込みとドラッグ&ドロップのハンドラーを構築する。
pub(crate) fn build_file_handlers(
    runtime: &ReaderRuntime,
    signals: &ReaderSignals,
    render_chapter: RenderChapter,
    sync_history: Rc<dyn Fn()>,
) -> ReaderFileHandlers {
    let book = Rc::clone(&runtime.book);
    let load_generation = Rc::clone(&runtime.load_generation);
    let object_urls = Rc::clone(&runtime.object_urls);
    let cover_url_state = Rc::clone(&runtime.cover_url_state);
    let position_key_state = Rc::clone(&runtime.position_key_state);
    let history_key_state = Rc::clone(&runtime.history_key_state);
    let history = Rc::clone(&runtime.history);
    let history_index = Rc::clone(&runtime.history_index);
    let continuous_chain = Rc::clone(&runtime.continuous_chain);
    let ReaderSignals {
        status,
        set_status,
        set_content,
        set_chapters,
        set_progress,
        set_chapter_filter,
        set_search_query,
        set_search_total,
        set_search_active,
        set_chapter_hrefs,
        set_landmarks,
        set_landmark_options,
        set_page_list,
        set_cover_url,
        set_content_lang,
        set_remote_resources_warning,
        remote_resources_warning,
        set_dragging,
        set_book_title,
        ..
    } = *signals;

    let render_chapter = Rc::clone(&render_chapter);
    let load_epub_file: Rc<dyn Fn(ReaderFileInput)> = Rc::new(move |input: ReaderFileInput| {
        let ReaderFileInput {
            file,
            stable_position_key,
        } = input;
        if file.size() > MAX_EPUB_FILE_BYTES {
            set_status.set(format!(
                "この EPUB が大きすぎます（上限: {MAX_EPUB_FILE_MIB} MiB）。"
            ));
            return;
        }
        // 有効なファイルが選ばれた時点で世代を進め、この選択に対応する
        // 非同期タスクだけを残す（不正な選択で進行中のロードを破棄しない）。
        // gen は Rust 2024 の予約語のため load_gen という名前を使う。
        load_generation.set(load_generation.get().wrapping_add(1));
        let load_gen = load_generation.get();
        let (key, load_history_key) = match stable_position_key.filter(|key| !key.trim().is_empty())
        {
            Some(key) => {
                let history_key = history_key_for_stable_position_key(&key);
                (key, history_key)
            }
            None => {
                let key = position_key(&file);
                let history_key = history_key(&file);
                (key, history_key)
            }
        };
        *position_key_state.borrow_mut() = Some(key.clone());
        // 別の本を開いたら履歴をリセットする。
        *history.borrow_mut() = Vec::new();
        history_index.set(0);
        sync_history();
        *history_key_state.borrow_mut() = Some(load_history_key.clone());
        set_status.set(format!("{} を開いています…", file.name()));
        set_content.set(String::new());
        set_chapters.set(Vec::new());
        set_progress.set(0);
        set_chapter_filter.set(String::new());
        set_search_query.set(String::new());
        set_search_total.set(0);
        set_search_active.set(None);
        set_chapter_hrefs.set(Vec::new());
        set_landmarks.set(Vec::new());
        set_landmark_options.set(Vec::new());
        set_page_list.set(Vec::new());
        *book.borrow_mut() = None;
        continuous_chain.borrow_mut().clear();
        for url in object_urls.borrow_mut().drain(..) {
            let _ = web_sys::Url::revoke_object_url(&url);
        }
        if let Some(url) = cover_url_state.borrow_mut().take() {
            let _ = web_sys::Url::revoke_object_url(&url);
        }
        set_cover_url.set(None);
        set_content_lang.set(None);
        set_remote_resources_warning.set(None);

        let book = Rc::clone(&book);
        let load_generation = Rc::clone(&load_generation);
        let cover_url_state = Rc::clone(&cover_url_state);
        let render_chapter = Rc::clone(&render_chapter);
        let history = Rc::clone(&history);
        let history_index = Rc::clone(&history_index);
        let sync_history = Rc::clone(&sync_history);
        let load_history_key = load_history_key;
        spawn_local(async move {
            // 古い選択のタスクは、ここで即座に終了する。
            if load_gen != load_generation.get() {
                return;
            }
            // array_buffer() の前に on_file_change で file.size() を
            // MAX_EPUB_FILE_BYTES（256 MiB）と比較済み。上限超は既に return
            // しているため、ここでは巨大ファイルを読み込まない。
            let buffer = match JsFuture::from(file.array_buffer()).await {
                Ok(buffer) => buffer,
                Err(_) => {
                    // await 中に新しい選択が入っていれば status を書かない。
                    report_reader_error("File read failed");
                    if load_gen == load_generation.get() {
                        set_status.set(FILE_READ_FAILED_MESSAGE.to_string());
                    }
                    return;
                }
            };
            if load_gen != load_generation.get() {
                return;
            }
            let bytes = Uint8Array::new(&buffer).to_vec();
            // 読み取り中にサイズが増えた場合も拒否する（TOCTOU 対策）。
            if bytes.len() as f64 > MAX_EPUB_FILE_BYTES {
                if load_gen == load_generation.get() {
                    set_status.set(format!(
                        "この EPUB が大きすぎます（上限: {MAX_EPUB_FILE_MIB} MiB）。"
                    ));
                }
                return;
            }
            let cached_bytes_for_shelf = bytes.clone();
            let opened = match WasmEpubBook::new(bytes) {
                Ok(opened) => opened,
                Err(_) => {
                    if load_gen != load_generation.get() {
                        return;
                    }
                    report_reader_error("EPUB open failed");
                    set_status.set(EPUB_OPEN_FAILED_MESSAGE.to_string());
                    return;
                }
            };
            if load_gen != load_generation.get() {
                return;
            }

            let count = opened.chapter_count();
            if count == 0 {
                if load_gen != load_generation.get() {
                    return;
                }
                set_status.set(crate::reader::empty_epub_reader_guidance().to_string());
                return;
            }
            let mut spine = Vec::with_capacity(count);
            for index in 0..count {
                match opened.chapter_href(index) {
                    Ok(href) => spine.push((index, href)),
                    Err(_) => {
                        if load_gen != load_generation.get() {
                            return;
                        }
                        report_reader_error("Chapter list failed");
                        set_status.set(CHAPTER_LIST_FAILED_MESSAGE.to_string());
                        return;
                    }
                }
            }

            // nav の解析失敗は「情報源なし（空配列）」と区別して固定文言を status へ出す。
            // 生エラー・href・タイトルは console / status のどちらにも載せない。
            let mut nav_warnings: Vec<&'static str> = Vec::new();
            let mut parse_nav = |result: Result<JsValue, JsValue>,
                                 operation: &'static str,
                                 message: &'static str|
             -> Vec<TocEntry> {
                match result
                    .ok()
                    .and_then(|value| serde_wasm_bindgen::from_value::<Vec<TocEntry>>(value).ok())
                {
                    Some(entries) => entries,
                    None => {
                        report_reader_error(operation);
                        nav_warnings.push(message);
                        Vec::new()
                    }
                }
            };
            let toc = parse_nav(opened.toc(), "TOC parse failed", TOC_PARSE_FAILED_MESSAGE);
            let mut toc_entries = std::collections::HashMap::new();
            for entry in toc {
                toc_entries
                    .entry(entry.href)
                    .or_insert((entry.title, entry.fragment, entry.depth));
            }
            let hrefs: Vec<String> = spine.iter().map(|(_, href)| href.clone()).collect();
            let options: Vec<(usize, String, Option<String>)> = spine
                .into_iter()
                .map(|(index, href)| {
                    let (title, fragment, depth) =
                        toc_entries.remove(&href).unwrap_or((href.clone(), None, 0));
                    let indent = "　".repeat(depth.min(8));
                    (index, format!("{indent}{title}"), fragment)
                })
                .collect();

            let landmarks = parse_nav(
                opened.landmarks(),
                "Landmark parse failed",
                LANDMARK_PARSE_FAILED_MESSAGE,
            );

            let page_list = parse_nav(
                opened.page_list(),
                "Page list parse failed",
                PAGE_LIST_PARSE_FAILED_MESSAGE,
            );

            let language = opened.language();
            let book_title = opened.title().unwrap_or_default();
            let display_book_title = book_title.trim();
            if !display_book_title.is_empty() {
                set_book_title.set(display_book_title.to_string());
            }
            let book_author = opened.author().unwrap_or_default();
            let has_remote_resources = opened.has_remote_resources();
            // ここから先は UI state を書くので、直前に世代を確認する。
            // （cover の object URL 生成もここで行うため、無駄な URL を作らない。）
            if load_gen != load_generation.get() {
                return;
            }
            let cover = opened
                .cover_image()
                .ok()
                .and_then(|value| serde_wasm_bindgen::from_value::<Option<CoverImage>>(value).ok())
                .flatten()
                .and_then(|cover| object_url_for(&cover.bytes, &cover.href).ok());
            if let Some(url) = cover {
                *cover_url_state.borrow_mut() = Some(url.clone());
                set_cover_url.set(Some(url));
            }

            let saved = load_position(&key).filter(|position| position.chapter_index < count);
            let (start_index, start_fragment, start_scroll, start_scroll_left) = saved
                .map(|position| {
                    (
                        position.chapter_index,
                        position.fragment,
                        position.scroll_top,
                        position.scroll_left,
                    )
                })
                .unwrap_or((0, None, 0, None));

            // 読み込んだ EPUB を本棚へ自動登録・更新し、セッションキャッシュにも保持する。
            let shelf_id = format!("epub-{}", uuid::Uuid::new_v4());
            let initial_progress = reading_progress_percent(start_index, count, 0, 0, 0);
            let opened_now = now_millis();
            let file_name_for_shelf = file.name();
            let resolved_shelf_id = upsert_bookshelf_in_storage(BookshelfItem {
                id: shelf_id,
                title: book_title,
                author: book_author,
                filename: file_name_for_shelf.clone(),
                position_key: key.clone(),
                favorite: false,
                tags: Vec::new(),
                progress_percent: initial_progress,
                last_opened_at: opened_now,
                added_at: opened_now,
                chapter_count: count,
                source_url: None,
                stable_source_key: None,
            });
            let persistence_warning = match crate::storage_bookshelf::persist_bookshelf_epub(
                &resolved_shelf_id,
                &cached_bytes_for_shelf,
            )
            .await
            {
                Ok(()) => None,
                Err(err) => Some(err.user_message().to_string()),
            };
            cache_bookshelf_epub(
                &resolved_shelf_id,
                file_name_for_shelf,
                cached_bytes_for_shelf,
            );

            let restored_history = load_history(&load_history_key, count)
                .map(|saved| {
                    (
                        saved
                            .entries
                            .into_iter()
                            .map(|entry| HistoryEntry {
                                chapter_index: entry.chapter_index,
                                fragment: entry.fragment,
                                scroll_top: entry.scroll_top,
                                scroll_left: entry.scroll_left,
                                saved_at: entry.saved_at,
                            })
                            .collect::<Vec<_>>(),
                        saved.index,
                    )
                })
                .filter(|(entries, index)| *index < entries.len() && entries.len() > 1);
            let (history_entries, history_idx) = restored_history.unwrap_or_else(|| {
                (
                    vec![HistoryEntry {
                        chapter_index: start_index,
                        fragment: start_fragment.clone(),
                        scroll_top: start_scroll,
                        scroll_left: start_scroll_left,
                        saved_at: now_millis(),
                    }],
                    0,
                )
            });

            // 履歴・book などの UI state 適用直前に再確認する。
            if load_gen != load_generation.get() {
                return;
            }
            *history.borrow_mut() = history_entries;
            history_index.set(history_idx);
            sync_history();

            *book.borrow_mut() = Some(opened);
            set_content_lang.set(language);
            set_remote_resources_warning.set(if has_remote_resources {
                Some(String::from(
                    "この EPUB はリモートリソースを宣言しています。",
                ))
            } else {
                None
            });
            set_chapters.set(options);
            set_chapter_hrefs.set(hrefs);
            set_landmarks.set(landmarks.clone());
            let lopts: Vec<(usize, String)> = landmarks
                .iter()
                .enumerate()
                .map(|(index, entry)| (index, entry.title.clone()))
                .collect();
            set_landmark_options.set(lopts);
            set_page_list.set(page_list);
            // render_chapter は object_urls を差し替えるため、古いタスクから呼ばせない。
            if load_gen != load_generation.get() {
                return;
            }
            render_chapter(
                start_index,
                start_fragment,
                Some(start_scroll),
                start_scroll_left,
            );
            // 章描画で status がクリアされるため、その後に警告を出す。
            // 既存のリモートリソース警告を優先し、nav 失敗は先頭の 1 件だけ告知する。
            if let Some(message) = remote_resources_warning.get_untracked() {
                set_status.set(message);
            } else if let Some(message) = nav_warnings.first() {
                set_status.set((*message).to_string());
            }
            if let Some(warning) = persistence_warning {
                let current = status.get_untracked();
                if current.trim().is_empty() {
                    set_status.set(warning);
                } else if !current.contains(&warning) {
                    set_status.set(format!("{current} {warning}"));
                }
            }
        });
    });

    let on_file_change: Rc<dyn Fn(web_sys::Event)> = {
        let load_epub_file = Rc::clone(&load_epub_file);
        Rc::new(move |event: web_sys::Event| {
            let Some(input) = event
                .target()
                .and_then(|target| target.dyn_into::<web_sys::HtmlInputElement>().ok())
            else {
                set_status.set("ファイルを読み込めませんでした。".to_string());
                return;
            };
            let Some(file) = input.files().and_then(|files| files.item(0)) else {
                return;
            };
            load_epub_file(ReaderFileInput {
                file,
                stable_position_key: None,
            });
            input.set_value("");
        })
    };

    let on_drag_enter: Rc<dyn Fn(web_sys::DragEvent)> =
        Rc::new(move |event: web_sys::DragEvent| {
            if event.data_transfer().is_some() {
                event.prevent_default();
                set_dragging.set(true);
            }
        });
    let on_drag_over: Rc<dyn Fn(web_sys::DragEvent)> = Rc::new(move |event: web_sys::DragEvent| {
        if event.data_transfer().is_some() {
            event.prevent_default();
            set_dragging.set(true);
        }
    });
    let on_drag_leave: Rc<dyn Fn(web_sys::DragEvent)> =
        Rc::new(move |_event: web_sys::DragEvent| {
            set_dragging.set(false);
        });
    let on_drop: Rc<dyn Fn(web_sys::DragEvent)> = {
        let load_epub_file = Rc::clone(&load_epub_file);
        Rc::new(move |event: web_sys::DragEvent| {
            event.prevent_default();
            set_dragging.set(false);
            let Some(file) = event
                .data_transfer()
                .and_then(|transfer| transfer.files())
                .and_then(|files| files.item(0))
            else {
                return;
            };
            if !file.name().to_ascii_lowercase().ends_with(".epub") {
                set_status.set("EPUB ファイル（.epub）をドロップしてください。".to_string());
                return;
            }
            load_epub_file(ReaderFileInput {
                file,
                stable_position_key: None,
            });
        })
    };

    ReaderFileHandlers {
        load_epub_file,
        on_file_change,
        on_drag_enter,
        on_drag_over,
        on_drag_leave,
        on_drop,
    }
}
