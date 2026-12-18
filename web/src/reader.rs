//! reader module (split from web/src/lib.rs).

#[cfg(target_arch = "wasm32")]
use crate::ai::DebounceSlot;
#[cfg(target_arch = "wasm32")]
use crate::converter::take_pending_local_epub;
#[cfg(target_arch = "wasm32")]
use crate::errors::{
    CHAPTER_LIST_FAILED_MESSAGE, CHAPTER_RENDER_FAILED_MESSAGE, EPUB_OPEN_FAILED_MESSAGE,
    FILE_READ_FAILED_MESSAGE, LANDMARK_PARSE_FAILED_MESSAGE, LINK_RESOLUTION_FAILED_MESSAGE,
    PAGE_LIST_PARSE_FAILED_MESSAGE, SAVE_ERROR_MESSAGE, SETTINGS_PRESERVED_MESSAGE,
    SaveErrorTarget, TOC_PARSE_FAILED_MESSAGE, position_prune_status, report_reader_error,
    take_position_prune_notice,
};
#[cfg(target_arch = "wasm32")]
use crate::reader_continuous::{
    AUTO_CONNECT_THRESHOLD_PX, ContinuousChapterChain, ContinuousLoadAction,
    MAX_CONNECTED_CHAPTERS, append_continuous_chapter, continuous_scroll_snapshot, near_scroll_end,
    remove_continuous_sections,
};
#[cfg(target_arch = "wasm32")]
use crate::reader_images::{
    IMAGE_ERROR_ATTRIBUTE, PositionApplyCtx, apply_position_after_render, count_images_with_src,
    downscale_large_images, find_large_image, is_current_render_image, object_url_for,
    resolve_images,
};
#[cfg(target_arch = "wasm32")]
use crate::reader_navigation::{
    decode_fragment, has_external_scheme, scroll_content_to_top, scroll_to_fragment,
};
#[cfg(target_arch = "wasm32")]
use crate::reader_progress::{
    content_horizontal_scroll_metrics, content_scroll_left, content_scroll_metrics,
    content_scroll_top, current_reading_progress, reading_progress_percent, saved_scroll_left,
};
#[cfg(target_arch = "wasm32")]
use crate::reader_search::{
    activate_reader_search_hit, apply_reader_search, reader_selection_is_non_empty,
    search_count_label, wrapped_search_hit_index,
};
#[cfg(target_arch = "wasm32")]
use crate::reader_settings::{
    DEFAULT_FONT_SCALE, DEFAULT_LINE_HEIGHT, DEFAULT_READER_FONT_FAMILY, DEFAULT_READER_WIDTH,
    FONT_SCALES, LINE_HEIGHTS, ReaderSettings, apply_dark_class, load_settings,
    parse_reader_font_family, parse_reader_width, reader_focus_mode_aria_pressed, save_settings,
    system_prefers_dark, toggled_reader_focus_mode,
};
#[cfg(target_arch = "wasm32")]
use crate::reader_tap::{ReaderTapZone, classify_reader_tap_zone, reader_tap_zones_active};
#[cfg(target_arch = "wasm32")]
use crate::storage::{
    HistoryEntry, IMPORT_JSON_TOO_LARGE_MESSAGE, RenderChapter, SavedPosition,
    clear_reading_positions, export_positions, format_saved_at, history_key,
    import_json_exceeds_limit, import_positions, load_history, load_position, now_millis,
    position_key, save_history, save_position,
};
// Shared crate-level imports used by this module.
use leptos::prelude::*;
#[cfg(target_arch = "wasm32")]
use openrustbooks_core::WasmEpubBook;
#[cfg(target_arch = "wasm32")]
use openrustbooks_core::sanitize::sanitize_epub_html;
#[cfg(target_arch = "wasm32")]
use send_wrapper::SendWrapper;
#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::*;

/// Reader component
#[cfg(target_arch = "wasm32")]
#[component]
pub(crate) fn Reader(doc_id: Signal<String>) -> impl IntoView {
    use js_sys::Uint8Array;
    use serde::Deserialize;
    use std::{
        cell::{Cell, RefCell},
        collections::HashMap,
        rc::Rc,
    };
    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::{JsFuture, spawn_local};
    use web_sys::{Event, HtmlInputElement};

    /// 読み込む EPUB のサイズ上限（core の `DEFAULT_MAX_READ_BYTES` から導出）。
    /// 表示用の MiB 値も同じ単一情報源から計算する（256 MiB は不変）。
    const MAX_EPUB_FILE_BYTES: f64 = openrustbooks_core::io::DEFAULT_MAX_READ_BYTES as f64;
    const MAX_EPUB_FILE_MIB: u64 = openrustbooks_core::io::DEFAULT_MAX_READ_BYTES / (1024 * 1024);
    /// 移動履歴の上限。
    const HISTORY_LIMIT: usize = 50;

    #[derive(Deserialize, Clone)]
    struct TocEntry {
        title: String,
        href: String,
        fragment: Option<String>,
        depth: usize,
    }

    #[derive(Deserialize)]
    struct ChapterLink {
        #[serde(rename = "chapterIndex")]
        chapter_index: usize,
        fragment: Option<String>,
    }

    #[derive(Deserialize)]
    struct CoverImage {
        href: String,
        bytes: Vec<u8>,
    }

    let book = Rc::new(RefCell::new(None::<WasmEpubBook>));
    // 非同期 EPUB ロードの世代。新しいファイル選択ごとにインクリメントし、
    // 完了が遅れた古いタスクが UI state を上書きするのを防ぐ（R6 PR-H03/TD-H03）。
    let load_generation = Rc::new(Cell::new(0_u64));
    let object_urls = Rc::new(RefCell::new(Vec::<String>::new()));
    let cover_url_state = Rc::new(RefCell::new(None::<String>));
    let position_key_state = Rc::new(RefCell::new(None::<String>));
    let history_key_state = Rc::new(RefCell::new(None::<String>));
    let touch_start = Rc::new(Cell::new(None::<(f64, f64)>));
    // 現在の章で適用中のフラグメント。スクロール保存で消さないために保持する。
    let current_fragment = Rc::new(RefCell::new(None::<String>));
    let history = Rc::new(RefCell::new(Vec::<HistoryEntry>::new()));
    let history_index = Rc::new(Cell::new(0_usize));
    let (history_state, set_history_state) = signal((0_usize, 0_usize));
    // 確認ダイアログの対象。"entry" / "clear" / ""（閉じている）。
    let (delete_target, set_delete_target) = signal(String::new());
    // 履歴一覧の UI 用。(履歴インデックス, 章インデックス, フラグメント, 保存時刻)。
    let (history_entries, set_history_entries) =
        signal(Vec::<(usize, usize, Option<String>, f64)>::new());
    let can_back = Memo::new(move |_| history_state.get().1 > 0);
    let can_forward = Memo::new(move |_| {
        let (len, index) = history_state.get();
        index + 1 < len
    });
    let (chapters, set_chapters) = signal(Vec::<(usize, String, Option<String>)>::new());
    let (chapter_filter, set_chapter_filter) = signal(String::new());
    // spine の href を章インデックス順に保持する（landmarks / page-list の解決用）。
    let (chapter_hrefs, set_chapter_hrefs) = signal(Vec::<String>::new());
    let (landmarks, set_landmarks) = signal(Vec::<TocEntry>::new());
    let (landmark_options, set_landmark_options) = signal(Vec::<(usize, String)>::new());
    let (page_list, set_page_list) = signal(Vec::<TocEntry>::new());
    let (current, set_current) = signal(0_usize);
    let (content, set_content) = signal(String::new());
    let (status, set_status) = signal(String::from("EPUB ファイルを選択してください。"));
    // 巨大画像の自然サイズは画像の読み込み完了時に確定する。位置適用の
    // セトリング待ちには 2 秒の上限があるため、それを過ぎて読み込まれる
    // 画像を取りこぼさないよう load イベントでも警告を検出する。
    // load はバブルしないため document でキャプチャする。
    if let Some(window) = web_sys::window()
        && let Some(document) = window.document()
    {
        let on_image_load = Closure::wrap(Box::new(move |_event: web_sys::Event| {
            if let Some(message) = find_large_image() {
                set_status.set(message);
            }
        }) as Box<dyn FnMut(web_sys::Event)>);
        let _ = document.add_event_listener_with_callback_and_bool(
            "load",
            on_image_load.as_ref().unchecked_ref(),
            true,
        );
        // 再マウント時に古い document の load リスナーが残らないよう cleanup で解除する。
        // on_cleanup は Send + Sync を要求するため、!Send な Document/Closure を
        // SendWrapper で包んだ Option で保持し、remove の後に drop する。
        let listener = SendWrapper::new(Some((document, on_image_load)));
        on_cleanup(move || {
            if let Some((document, callback)) = listener.take() {
                let _ = document.remove_event_listener_with_callback_and_bool(
                    "load",
                    callback.as_ref().unchecked_ref(),
                    true,
                );
            }
        });
    }
    // save 関数からの Reader 向け保存失敗通知だけを受け取り status に表示する。
    // Editor 向けイベントは受け取らず、status を競合させない（ADR-0164）。
    // 容量超過の削除通知は同じイベントで届くが、thread_local の数値ペイロードが
    // あれば専用文言、なければ既存の保存失敗文言を使う（ペイロードは読取りで消える）。
    if let Some(window) = web_sys::window() {
        let event_name = SaveErrorTarget::Reader.event_name();
        let on_save_error = Closure::wrap(Box::new(move |_event: web_sys::Event| {
            let message = match take_position_prune_notice() {
                Some((deleted, remaining, saved)) => {
                    position_prune_status(deleted, remaining, saved)
                }
                None => SAVE_ERROR_MESSAGE.to_string(),
            };
            set_status.set(message);
        }) as Box<dyn FnMut(web_sys::Event)>);
        let _ = window
            .add_event_listener_with_callback(event_name, on_save_error.as_ref().unchecked_ref());
        // SPA 再マウントで古い signal への set が残らないよう、Owner 破棄時に解除する。
        // on_cleanup は Send + Sync を要求するため、!Send な Window/Closure を
        // SendWrapper で包んだ Option で保持し、remove の後に drop する。
        let listener = SendWrapper::new(Some((window, event_name, on_save_error)));
        on_cleanup(move || {
            if let Some((window, event_name, callback)) = listener.take() {
                let _ = window.remove_event_listener_with_callback(
                    event_name,
                    callback.as_ref().unchecked_ref(),
                );
            }
        });
    }
    let (cover_url, set_cover_url) = signal(None::<String>);
    // 本文の言語（EPUB の metadata.language）。スクリーンリーダーの発音用。
    let (content_lang, set_content_lang) = signal(None::<String>);
    // remote-resources 宣言を持つ本を開いたときの警告。
    let (remote_resources_warning, set_remote_resources_warning) = signal(None::<String>);
    let initial_settings = load_settings();
    let (font_scale, set_font_scale) = signal(initial_settings.font_scale);
    let (line_height, set_line_height) = signal(initial_settings.line_height);
    let (dark, set_dark) = signal(initial_settings.dark);
    let (follow_system, set_follow_system) = signal(initial_settings.follow_system);
    let (swipe_threshold, set_swipe_threshold) = signal(initial_settings.swipe_threshold);
    let (vertical_scroll_threshold, set_vertical_scroll_threshold) =
        signal(initial_settings.vertical_scroll_threshold);
    let (downscale_images, set_downscale_images) = signal(initial_settings.downscale_images);
    let (jpeg_quality, set_jpeg_quality) = signal(initial_settings.jpeg_quality);
    let (font_family, set_font_family) = signal(initial_settings.font_family);
    let (reader_width, set_reader_width) = signal(initial_settings.reader_width);
    let (sepia, set_sepia) = signal(initial_settings.sepia);
    let (focus_mode, set_focus_mode) = signal(false);
    let (vertical, set_vertical) = signal(initial_settings.vertical);
    let (continuous_scroll, set_continuous_scroll) = signal(initial_settings.continuous_scroll);
    let (toc_open, set_toc_open) = signal(true);
    let focus_mode_action: Rc<dyn Fn()> = Rc::new(move || {
        set_focus_mode.set(toggled_reader_focus_mode(focus_mode.get()));
    });
    let (search_query, set_search_query) = signal(String::new());
    let (search_total, set_search_total) = signal(0_usize);
    let (search_active, set_search_active) = signal(None::<usize>);
    let (progress, set_progress) = signal(0_u8);
    let (dragging, set_dragging) = signal(false);
    // OS の prefers-color-scheme の現在値。OS 側の変更で更新する。
    let (system_dark, set_system_dark) = signal(system_prefers_dark());
    // 実際に適用するダーク表示。follow_system が true なら OS の設定に追従する。
    let effective_dark = Memo::new(move |_| {
        if sepia.get() {
            false
        } else if follow_system.get() {
            system_dark.get()
        } else {
            dark.get()
        }
    });
    // ダーク表示をアプリ全体（<html>）へ反映する。
    Effect::new(move || {
        apply_dark_class(effective_dark.get());
    });

    // OS の prefers-color-scheme が変わったら、follow_system が true の
    // ときだけダーク表示を更新する。
    if let Some(window) = web_sys::window()
        && let Ok(Some(mq)) = window.match_media("(prefers-color-scheme: dark)")
    {
        let callback = Closure::wrap(Box::new(move |_event: web_sys::Event| {
            set_system_dark.set(system_prefers_dark());
        }) as Box<dyn FnMut(web_sys::Event)>);
        let _ = mq.add_event_listener_with_callback("change", callback.as_ref().unchecked_ref());
        // 再マウント時に古い MediaQueryList のリスナーが残らないよう cleanup で解除する。
        // on_cleanup は Send + Sync を要求するため、!Send な MediaQueryList/Closure を
        // SendWrapper で包んだ Option で保持し、remove の後に drop する。
        let listener = SendWrapper::new(Some((mq, callback)));
        on_cleanup(move || {
            if let Some((mq, callback)) = listener.take() {
                let _ = mq.remove_event_listener_with_callback(
                    "change",
                    callback.as_ref().unchecked_ref(),
                );
            }
        });
    }

    // タイマーと Closure をまとめて保持し、章切替・アンマウント時に必ず drop する。
    let scroll_save_slot: DebounceSlot = Rc::new(std::cell::RefCell::new(None));
    {
        let slot = SendWrapper::new(Rc::clone(&scroll_save_slot));
        on_cleanup(move || {
            if let Some(window) = web_sys::window()
                && let Some((handle, _)) = (**slot).borrow_mut().take()
            {
                window.clear_timeout_with_handle(handle);
            }
        });
    }
    // 位置適用中はスクロール保存のデバウンスを無効にする。
    let applying_position = Rc::new(Cell::new(false));
    // 位置適用の完了時刻。適用直後のスクロール保存を抑制する。
    let last_apply_time = Rc::new(Cell::new(0.0_f64));
    // 章描画の世代カウンタ。描画のたびに進めて古い適用を無効化する。
    let current_generation = Rc::new(Cell::new(0_u32));
    // 現在描画中の章。古い画像の error を無視するため世代と併せて保持する。
    let current_chapter = Rc::new(Cell::new(0_usize));
    // 連続スクロールの連結済み章・取得中章を管理する（重複取得と上限を防ぐ）。
    let continuous_chain = Rc::new(RefCell::new(ContinuousChapterChain::new(
        MAX_CONNECTED_CHAPTERS,
    )));
    // 壊れた画像は complete() が true のまま自然幅 0 になり、位置復元が
    // 上限（2 秒）まで待たされる。error はバブルしないため document で
    // キャプチャし、現在の描画の画像にだけ失敗の印を付ける（ADR-0225）。
    if let Some(window) = web_sys::window()
        && let Some(document) = window.document()
    {
        let error_generation = Rc::clone(&current_generation);
        let error_chapter = Rc::clone(&current_chapter);
        let on_image_error = Closure::wrap(Box::new(move |event: web_sys::Event| {
            let Some(target) = event.target() else {
                return;
            };
            let Ok(image) = target.dyn_into::<web_sys::HtmlImageElement>() else {
                return;
            };
            if is_current_render_image(&image, error_generation.get(), error_chapter.get()) {
                let _ = image.set_attribute(IMAGE_ERROR_ATTRIBUTE, "1");
            }
        }) as Box<dyn FnMut(web_sys::Event)>);
        let _ = document.add_event_listener_with_callback_and_bool(
            "error",
            on_image_error.as_ref().unchecked_ref(),
            true,
        );
        // 再マウント時に古い document のリスナーが残らないよう cleanup で解除する。
        let listener = SendWrapper::new(Some((document, on_image_error)));
        on_cleanup(move || {
            if let Some((document, callback)) = listener.take() {
                let _ = document.remove_event_listener_with_callback_and_bool(
                    "error",
                    callback.as_ref().unchecked_ref(),
                    true,
                );
            }
        });
    }
    let render_chapter: RenderChapter = {
        let book = Rc::clone(&book);
        let object_urls = Rc::clone(&object_urls);
        let position_key = Rc::clone(&position_key_state);
        let current_fragment = Rc::clone(&current_fragment);
        let scroll_save_slot = Rc::clone(&scroll_save_slot);
        let applying_position = Rc::clone(&applying_position);
        let last_apply_time = Rc::clone(&last_apply_time);
        let current_generation = Rc::clone(&current_generation);
        let current_chapter = Rc::clone(&current_chapter);
        let continuous_chain = Rc::clone(&continuous_chain);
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
                    set_progress.set(reading_progress_percent(
                        index,
                        chapters.get_untracked().len(),
                        0,
                        0,
                        0,
                    ));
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
                                scroll_left: saved_scroll_left(
                                    vertical_mode,
                                    scroll_left.unwrap_or(0),
                                ),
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
                        downscale_images: downscale_images.get(),
                        object_urls: Rc::clone(&object_urls),
                        jpeg_quality: jpeg_quality.get(),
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
    };

    // 検索入力・章切り替え後に DOM へ安全にハイライトを適用する。
    let search_slot: DebounceSlot = Rc::new(std::cell::RefCell::new(None));
    {
        let slot = SendWrapper::new(Rc::clone(&search_slot));
        on_cleanup(move || {
            if let Some(window) = web_sys::window()
                && let Some((handle, _)) = (**slot).borrow_mut().take()
            {
                window.clear_timeout_with_handle(handle);
            }
        });
    }
    Effect::new(move |_| {
        let _ = content.get();
        let query = search_query.get();
        if let Some(window) = web_sys::window()
            && let Some((handle, _)) = search_slot.borrow_mut().take()
        {
            window.clear_timeout_with_handle(handle);
        }
        let callback = Closure::wrap(Box::new(move || {
            let total = apply_reader_search(&query);
            set_search_total.set(total);
            if total == 0 {
                set_search_active.set(None);
            } else {
                set_search_active.set(Some(0));
                activate_reader_search_hit(0);
            }
        }) as Box<dyn FnMut()>);
        if let Some(window) = web_sys::window()
            && let Ok(handle) = window.set_timeout_with_callback_and_timeout_and_arguments_0(
                callback.as_ref().unchecked_ref(),
                0,
            )
        {
            *search_slot.borrow_mut() = Some((handle, callback));
        }
    });

    // 履歴の件数と現在位置を UI 用の signal に反映する。
    let sync_history = {
        let history = Rc::clone(&history);
        let history_index = Rc::clone(&history_index);
        Rc::new(move || {
            set_history_state.set((history.borrow().len(), history_index.get()));
            let entries: Vec<(usize, usize, Option<String>, f64)> = history
                .borrow()
                .iter()
                .enumerate()
                .map(|(index, entry)| {
                    (
                        index,
                        entry.chapter_index,
                        entry.fragment.clone(),
                        entry.saved_at,
                    )
                })
                .collect();
            set_history_entries.set(entries);
        })
    };

    // 現在位置を記録して移動先を履歴に積む（再描画は呼び出し側が行う）。
    let push_history_entry = {
        let history = Rc::clone(&history);
        let history_index = Rc::clone(&history_index);
        let sync_history = Rc::clone(&sync_history);
        let history_key_state = Rc::clone(&history_key_state);
        Rc::new(
            move |index: usize,
                  fragment: Option<String>,
                  scroll_top: i32,
                  scroll_left: Option<i32>| {
                let current_index = history_index.get();
                {
                    let mut entries = history.borrow_mut();
                    // 移動前の位置を現在エントリへ記録する。
                    if let Some(entry) = entries.get_mut(current_index)
                        && entry.chapter_index == current.get()
                    {
                        entry.fragment = None;
                        entry.scroll_top = content_scroll_top();
                        entry.scroll_left =
                            saved_scroll_left(vertical.get_untracked(), content_scroll_left());
                    }
                    // 戻った後に新しい移動をしたら、進む方向は捨てる。
                    entries.truncate(current_index + 1);
                    entries.push(HistoryEntry {
                        chapter_index: index,
                        fragment,
                        scroll_top,
                        scroll_left,
                        saved_at: now_millis(),
                    });
                    if entries.len() > HISTORY_LIMIT {
                        let overflow = entries.len() - HISTORY_LIMIT;
                        entries.drain(0..overflow);
                    }
                    history_index.set(entries.len() - 1);
                }
                sync_history();
                if let Some(key) = history_key_state.borrow().as_ref() {
                    save_history(key, &history.borrow(), history_index.get());
                }
            },
        )
    };

    // 章を移動し、履歴に積む。
    let navigate_to: Rc<dyn Fn(usize, Option<String>)> = {
        let push_history_entry = Rc::clone(&push_history_entry);
        let render_chapter = Rc::clone(&render_chapter);
        Rc::new(move |index, fragment| {
            push_history_entry(index, fragment.clone(), 0, None);
            render_chapter(index, fragment, None, None);
        })
    };

    // 指定した履歴インデックスへジャンプする。戻る・進む・一覧選択で使う。
    let jump_to_history: Rc<dyn Fn(usize)> = {
        let history = Rc::clone(&history);
        let history_index = Rc::clone(&history_index);
        let sync_history = Rc::clone(&sync_history);
        let render_chapter = Rc::clone(&render_chapter);
        let history_key_state = Rc::clone(&history_key_state);
        Rc::new(move |new_index| {
            let entry = history.borrow().get(new_index).cloned();
            let Some(entry) = entry else {
                return;
            };
            let index = history_index.get();
            // 移動前の位置を現在エントリへ記録する。
            if let Some(previous) = history.borrow_mut().get_mut(index)
                && previous.chapter_index == current.get()
            {
                previous.fragment = None;
                previous.scroll_top = content_scroll_top();
                previous.scroll_left =
                    saved_scroll_left(vertical.get_untracked(), content_scroll_left());
            }
            history_index.set(new_index);
            sync_history();
            if let Some(key) = history_key_state.borrow().as_ref() {
                save_history(key, &history.borrow(), history_index.get());
            }
            render_chapter(
                entry.chapter_index,
                entry.fragment,
                Some(entry.scroll_top),
                entry.scroll_left,
            );
        })
    };

    let back_action: Rc<dyn Fn()> = {
        let history_index = Rc::clone(&history_index);
        let jump_to_history = Rc::clone(&jump_to_history);
        Rc::new(move || {
            let index = history_index.get();
            if index == 0 {
                return;
            }
            jump_to_history(index - 1);
        })
    };

    let forward_action: Rc<dyn Fn()> = {
        let history = Rc::clone(&history);
        let history_index = Rc::clone(&history_index);
        let jump_to_history = Rc::clone(&jump_to_history);
        Rc::new(move || {
            let index = history_index.get();
            if index + 1 >= history.borrow().len() {
                return;
            }
            jump_to_history(index + 1);
        })
    };

    let on_history_back = {
        let back_action = Rc::clone(&back_action);
        move |_| back_action()
    };
    let on_history_forward = {
        let forward_action = Rc::clone(&forward_action);
        move |_| forward_action()
    };
    let on_history_select = {
        let jump_to_history = Rc::clone(&jump_to_history);
        move |event: web_sys::Event| {
            let Some(select) = event
                .target()
                .and_then(|target| target.dyn_into::<web_sys::HtmlSelectElement>().ok())
            else {
                return;
            };
            let Ok(new_index) = select.value().parse::<usize>() else {
                return;
            };
            jump_to_history(new_index);
        }
    };
    let clear_history: Rc<dyn Fn()> = {
        let history = Rc::clone(&history);
        let history_index = Rc::clone(&history_index);
        let sync_history = Rc::clone(&sync_history);
        let history_key_state = Rc::clone(&history_key_state);
        let current_fragment = Rc::clone(&current_fragment);
        Rc::new(move || {
            // 現在位置だけを残して履歴を消す。
            let entry = HistoryEntry {
                chapter_index: current.get(),
                fragment: current_fragment.borrow().clone(),
                scroll_top: content_scroll_top(),
                scroll_left: saved_scroll_left(vertical.get_untracked(), content_scroll_left()),
                saved_at: now_millis(),
            };
            *history.borrow_mut() = vec![entry];
            history_index.set(0);
            sync_history();
            if let Some(key) = history_key_state.borrow().as_ref() {
                save_history(key, &history.borrow(), history_index.get());
            }
        })
    };

    let delete_entry: Rc<dyn Fn()> = {
        let history = Rc::clone(&history);
        let history_index = Rc::clone(&history_index);
        let sync_history = Rc::clone(&sync_history);
        let history_key_state = Rc::clone(&history_key_state);
        Rc::new(move || {
            let mut entries = history.borrow_mut();
            if entries.len() <= 1 {
                return;
            }
            let index = history_index.get();
            if index >= entries.len() {
                return;
            }
            entries.remove(index);
            // 削除した位置に次のエントリが繰り上がる。最後を消した場合は
            // 1 つ前へ戻す。
            let next_index = if index >= entries.len() {
                entries.len() - 1
            } else {
                index
            };
            history_index.set(next_index);
            let raw = entries.clone();
            drop(entries);
            sync_history();
            if let Some(key) = history_key_state.borrow().as_ref() {
                save_history(key, &raw, next_index);
            }
        })
    };

    // 削除ボタンは確認ダイアログを開くだけにする。
    let dialog_ref: NodeRef<leptos::html::Dialog> = NodeRef::new();
    let open_delete_dialog = move |target: &str| {
        set_delete_target.set(target.to_string());
        if let Some(dialog) = dialog_ref.get() {
            let _ = dialog.show_modal();
        }
    };
    let on_history_clear = {
        let open = open_delete_dialog;
        move |_: web_sys::MouseEvent| open("clear")
    };
    let on_history_delete = {
        let open = open_delete_dialog;
        move |_: web_sys::MouseEvent| open("entry")
    };
    let on_confirm_delete = {
        let clear = Rc::clone(&clear_history);
        let delete = Rc::clone(&delete_entry);
        move |_: web_sys::MouseEvent| {
            match delete_target.get().as_str() {
                "clear" => clear(),
                "entry" => delete(),
                _ => {}
            }
            set_delete_target.set(String::new());
            if let Some(dialog) = dialog_ref.get() {
                dialog.close();
            }
        }
    };
    let on_cancel_delete = move |_: web_sys::MouseEvent| {
        set_delete_target.set(String::new());
        if let Some(dialog) = dialog_ref.get() {
            dialog.close();
        }
    };

    let load_epub_file: Rc<dyn Fn(web_sys::File)> = {
        let book = Rc::clone(&book);
        let load_generation = Rc::clone(&load_generation);
        let object_urls = Rc::clone(&object_urls);
        let cover_url_state = Rc::clone(&cover_url_state);
        let position_key_state = Rc::clone(&position_key_state);
        let history_key_state = Rc::clone(&history_key_state);
        let render_chapter = Rc::clone(&render_chapter);
        let history = Rc::clone(&history);
        let history_index = Rc::clone(&history_index);
        let sync_history = Rc::clone(&sync_history);
        let continuous_chain = Rc::clone(&continuous_chain);
        Rc::new(move |file: web_sys::File| {
            if file.size() > MAX_EPUB_FILE_BYTES {
                set_status.set(format!(
                    "この EPUB が大きすぎます（上限: {MAX_EPUB_FILE_MIB} MiB）。"
                ));
                return;
            }
            // 有効なファイルが選ばれた時点で世代を進め、この選択に対応する
            // 非同期タスクだけを残す（不正な選択で進行中のロードを破棄しない）。
            // gen は Rust 2024 の予約語のため load_gen という名前を使う。
            load_generation.set(load_generation.get() + 1);
            let load_gen = load_generation.get();
            let key = position_key(&file);
            *position_key_state.borrow_mut() = Some(key.clone());
            // 別の本を開いたら履歴をリセットする。
            *history.borrow_mut() = Vec::new();
            history_index.set(0);
            sync_history();
            *history_key_state.borrow_mut() = Some(history_key(&file));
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
                    set_status.set("読み込み可能な章がありません。".to_string());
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
                    match result.ok().and_then(|value| {
                        serde_wasm_bindgen::from_value::<Vec<TocEntry>>(value).ok()
                    }) {
                        Some(entries) => entries,
                        None => {
                            report_reader_error(operation);
                            nav_warnings.push(message);
                            Vec::new()
                        }
                    }
                };
                let toc = parse_nav(opened.toc(), "TOC parse failed", TOC_PARSE_FAILED_MESSAGE);
                let mut toc_entries = HashMap::new();
                for entry in toc {
                    toc_entries.entry(entry.href).or_insert((
                        entry.title,
                        entry.fragment,
                        entry.depth,
                    ));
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
                let has_remote_resources = opened.has_remote_resources();
                // ここから先は UI state を書くので、直前に世代を確認する。
                // （cover の object URL 生成もここで行うため、無駄な URL を作らない。）
                if load_gen != load_generation.get() {
                    return;
                }
                let cover = opened
                    .cover_image()
                    .ok()
                    .and_then(|value| {
                        serde_wasm_bindgen::from_value::<Option<CoverImage>>(value).ok()
                    })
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

                let restored_history = load_history(&history_key(&file), count)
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
                if let Some(message) = remote_resources_warning.get() {
                    set_status.set(message);
                } else if let Some(message) = nav_warnings.first() {
                    set_status.set((*message).to_string());
                }
            });
        })
    };

    let on_file_change = {
        let load_epub_file = Rc::clone(&load_epub_file);
        move |event: Event| {
            let Some(input) = event
                .target()
                .and_then(|target| target.dyn_into::<HtmlInputElement>().ok())
            else {
                set_status.set("ファイルを読み込めませんでした。".to_string());
                return;
            };
            let Some(file) = input.files().and_then(|files| files.item(0)) else {
                return;
            };
            load_epub_file(file);
        }
    };

    // ローカル変換パネルの「すぐに開く」から渡された EPUB を一度だけ読み込む。
    #[cfg(target_arch = "wasm32")]
    if let Some((name, bytes)) = take_pending_local_epub() {
        let parts = js_sys::Array::new();
        parts.push(&Uint8Array::from(bytes.as_slice()));
        match web_sys::File::new_with_u8_array_sequence(parts.as_ref(), &name) {
            Ok(file) => load_epub_file(file),
            Err(_) => set_status.set("EPUB を開けませんでした。".to_string()),
        }
    }

    let on_drag_enter = move |event: web_sys::DragEvent| {
        if event.data_transfer().is_some() {
            event.prevent_default();
            set_dragging.set(true);
        }
    };
    let on_drag_over = move |event: web_sys::DragEvent| {
        if event.data_transfer().is_some() {
            event.prevent_default();
            set_dragging.set(true);
        }
    };
    let on_drag_leave = move |_event: web_sys::DragEvent| {
        set_dragging.set(false);
    };
    let on_drop = {
        let load_epub_file = Rc::clone(&load_epub_file);
        move |event: web_sys::DragEvent| {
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
            load_epub_file(file);
        }
    };

    let on_select = {
        let navigate_to = Rc::clone(&navigate_to);
        move |event: Event| {
            if let Some(select) = event
                .target()
                .and_then(|target| target.dyn_into::<web_sys::HtmlSelectElement>().ok())
                && let Ok(index) = select.value().parse::<usize>()
            {
                let fragment = chapters
                    .get()
                    .iter()
                    .find(|(chapter, _, _)| *chapter == index)
                    .and_then(|(_, _, fragment)| fragment.clone());
                navigate_to(index, fragment);
            }
        }
    };
    // 前後の章へ移動する。ボタンとキーボードの両方から使う。
    let prev_action: Rc<dyn Fn()> = {
        let navigate_to = Rc::clone(&navigate_to);
        Rc::new(move || {
            let index = current.get();
            if index > 0 {
                let fragment = chapters
                    .get()
                    .iter()
                    .find(|(chapter, _, _)| *chapter == index - 1)
                    .and_then(|(_, _, fragment)| fragment.clone());
                navigate_to(index - 1, fragment);
            }
        })
    };
    let next_action: Rc<dyn Fn()> = {
        let navigate_to = Rc::clone(&navigate_to);
        Rc::new(move || {
            let index = current.get();
            if chapters
                .get()
                .iter()
                .any(|(chapter, _, _)| *chapter > index)
            {
                let fragment = chapters
                    .get()
                    .iter()
                    .find(|(chapter, _, _)| *chapter == index + 1)
                    .and_then(|(_, _, fragment)| fragment.clone());
                navigate_to(index + 1, fragment);
            }
        })
    };
    let on_previous = {
        let prev_action = Rc::clone(&prev_action);
        move |_| prev_action()
    };
    let on_next = {
        let next_action = Rc::clone(&next_action);
        move |_| next_action()
    };
    let touch_start = Rc::clone(&touch_start);
    let on_touch_start = {
        let touch_start = Rc::clone(&touch_start);
        move |event: web_sys::TouchEvent| {
            if event.touches().length() != 1 {
                touch_start.set(None);
                return;
            }
            if let Some(touch) = event.touches().get(0) {
                touch_start.set(Some((touch.client_x() as f64, touch.client_y() as f64)));
            }
        }
    };
    let on_touch_end = {
        let touch_start = Rc::clone(&touch_start);
        let prev_action = Rc::clone(&prev_action);
        let next_action = Rc::clone(&next_action);
        move |event: web_sys::TouchEvent| {
            let Some((start_x, start_y)) = touch_start.get() else {
                return;
            };
            touch_start.set(None);
            if event.changed_touches().length() == 0 {
                return;
            }
            let Some(touch) = event.changed_touches().get(0) else {
                return;
            };
            let dx = touch.client_x() as f64 - start_x;
            let dy = touch.client_y() as f64 - start_y;
            // 縦移動が大きい場合はスクロールとみなして無視する。
            if (dy.abs() as usize) >= vertical_scroll_threshold.get() {
                return;
            }
            if (dx.abs() as usize) < swipe_threshold.get() {
                return;
            }
            if dx < 0.0 {
                next_action();
            } else {
                prev_action();
            }
        }
    };

    let on_landmark_select = {
        let navigate_to = Rc::clone(&navigate_to);
        move |event: web_sys::Event| {
            let Some(select) = event
                .target()
                .and_then(|target| target.dyn_into::<web_sys::HtmlSelectElement>().ok())
            else {
                return;
            };
            let Ok(index) = select.value().parse::<usize>() else {
                return;
            };
            let entry = landmarks.get().get(index).cloned();
            let Some(entry) = entry else {
                return;
            };
            let path = entry.href.split('#').next().unwrap_or(&entry.href);
            let target_index = chapter_hrefs.get().iter().position(|href| {
                href.rsplit('/').next().unwrap_or(href) == path.rsplit('/').next().unwrap_or(path)
            });
            if let Some(target_index) = target_index {
                navigate_to(target_index, entry.fragment);
            }
        }
    };

    let on_page_go = {
        let navigate_to = Rc::clone(&navigate_to);
        move |_| {
            let Some(window) = web_sys::window() else {
                return;
            };
            let Some(document) = window.document() else {
                return;
            };
            let Ok(Some(element)) = document.query_selector("#reader-page-input") else {
                return;
            };
            let Ok(input) = element.dyn_into::<web_sys::HtmlInputElement>() else {
                return;
            };
            let page = input.value();
            let normalized = page.trim().to_lowercase();
            let entry = page_list
                .get()
                .iter()
                .find(|entry| entry.title.trim().to_lowercase() == normalized)
                .cloned();
            let Some(entry) = entry else {
                // 数字だけなら既存の状態文言契約を維持し、それ以外は出さない。
                let label = page.trim();
                if !label.is_empty() && label.chars().all(|c| c.is_ascii_digit()) {
                    set_status.set(format!("ページ {label} が見つかりません。"));
                } else {
                    set_status.set("ページが見つかりません。".to_string());
                }
                return;
            };
            let path = entry.href.split('#').next().unwrap_or(&entry.href);
            let target_index = chapter_hrefs.get().iter().position(|href| {
                href.rsplit('/').next().unwrap_or(href) == path.rsplit('/').next().unwrap_or(path)
            });
            if let Some(target_index) = target_index {
                navigate_to(target_index, entry.fragment);
            } else if !page.trim().is_empty() && page.trim().chars().all(|c| c.is_ascii_digit()) {
                set_status.set(format!("ページ {} が見つかりません。", page.trim()));
            } else {
                set_status.set("ページが見つかりません。".to_string());
            }
        }
    };

    let on_page_go = Rc::new(on_page_go);
    let on_page_keydown = {
        let on_page_go = Rc::clone(&on_page_go);
        move |event: web_sys::KeyboardEvent| {
            // IME 変換中の Enter は確定操作なので、ページ移動を実行しない。
            if event.is_composing() {
                return;
            }
            if event.key() == "Enter" {
                event.prevent_default();
                on_page_go(web_sys::MouseEvent::new("click").unwrap());
            }
        }
    };

    let on_content_click = {
        let book = Rc::clone(&book);
        let navigate_to = Rc::clone(&navigate_to);
        let prev_action = Rc::clone(&prev_action);
        let next_action = Rc::clone(&next_action);
        let focus_mode_action = Rc::clone(&focus_mode_action);
        let push_history_entry = Rc::clone(&push_history_entry);
        let current_fragment = Rc::clone(&current_fragment);
        let history = Rc::clone(&history);
        let position_key = Rc::clone(&position_key_state);
        move |event: web_sys::MouseEvent| {
            let Some(target) = event
                .target()
                .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
            else {
                return;
            };
            if let Ok(Some(anchor)) = target.closest("a") {
                let Some(href) = anchor.get_attribute("href") else {
                    return;
                };
                event.prevent_default();
                if let Some(raw_fragment) = href.strip_prefix('#') {
                    // 未復号の文字列を位置指定子として使わない。復号失敗は
                    // リンクを開かせず fail-closed で報告する（core と同じ規則）。
                    let Some(fragment) = decode_fragment(raw_fragment) else {
                        set_status.set("このリンクは開けません。".to_string());
                        return;
                    };
                    // 同じフラグメントへの再移動なら履歴を増やさない。
                    if current_fragment.borrow().as_deref() != Some(fragment.as_str()) {
                        push_history_entry(current.get(), Some(fragment.clone()), 0, None);
                        *current_fragment.borrow_mut() = Some(fragment.clone());
                    }
                    scroll_to_fragment(&fragment);
                    let vertical_mode = vertical.get_untracked();
                    let current_left = saved_scroll_left(vertical_mode, content_scroll_left());
                    // スクロール後の実位置を新しい履歴エントリへ反映する。
                    if let Some(entry) = history.borrow_mut().last_mut() {
                        entry.scroll_top = content_scroll_top();
                        entry.scroll_left = current_left;
                    }
                    if let Some(key) = position_key.borrow().as_ref() {
                        save_position(
                            key,
                            &SavedPosition {
                                chapter_index: current.get(),
                                fragment: Some(fragment),
                                scroll_top: content_scroll_top(),
                                scroll_left: current_left,
                                saved_at: 0.0,
                            },
                        );
                    }
                    return;
                }
                if has_external_scheme(&href) {
                    // スキームの検出規則は core の `has_scheme` と同じ。外部リンクとして
                    // 開くのは http(s) / mailto だけに限り、file: / data: / javascript:
                    // などは章リンクとして解決させず拒否する（fail-closed）。
                    let scheme = href
                        .split_once(':')
                        .map(|(prefix, _)| prefix.to_ascii_lowercase())
                        .unwrap_or_default();
                    if !matches!(scheme.as_str(), "http" | "https" | "mailto") {
                        set_status.set("このリンクは開けません。".to_string());
                        return;
                    }
                    if let Some(window) = web_sys::window() {
                        let _ = window.open_with_url_and_target_and_features(
                            &href,
                            "_blank",
                            "noopener,noreferrer",
                        );
                    }
                    return;
                }
                let resolved = {
                    let book = book.borrow();
                    let Some(book) = book.as_ref() else {
                        return;
                    };
                    book.resolve_chapter_link(current.get(), href)
                };
                let link = match resolved {
                    Ok(value) if !value.is_null() => {
                        serde_wasm_bindgen::from_value::<ChapterLink>(value).ok()
                    }
                    Ok(_) => None,
                    Err(_) => {
                        report_reader_error("Link resolution failed");
                        set_status.set(LINK_RESOLUTION_FAILED_MESSAGE.to_string());
                        return;
                    }
                };
                let Some(link) = link else {
                    set_status.set("このリンクは開けません。".to_string());
                    return;
                };
                if link.chapter_index == current.get() {
                    let saved_fragment = link.fragment.clone();
                    match link.fragment {
                        Some(fragment) => scroll_to_fragment(&fragment),
                        None => scroll_content_to_top(),
                    }
                    if let Some(key) = position_key.borrow().as_ref() {
                        save_position(
                            key,
                            &SavedPosition {
                                chapter_index: link.chapter_index,
                                fragment: saved_fragment,
                                scroll_top: content_scroll_top(),
                                scroll_left: saved_scroll_left(
                                    vertical.get_untracked(),
                                    content_scroll_left(),
                                ),
                                saved_at: 0.0,
                            },
                        );
                    }
                } else {
                    navigate_to(link.chapter_index, link.fragment);
                }
                return;
            }
            if target.closest("button").ok().flatten().is_some() {
                return;
            }
            if reader_selection_is_non_empty() {
                return;
            }
            let Some(window) = web_sys::window() else {
                return;
            };
            let Some(document) = window.document() else {
                return;
            };
            let Ok(Some(content_element)) = document.query_selector(".reader-content") else {
                return;
            };
            let rect = content_element.get_bounding_client_rect();
            let viewport_width = window
                .inner_width()
                .ok()
                .and_then(|value| value.as_f64())
                .unwrap_or(0.0);
            let active =
                reader_tap_zones_active(viewport_width, window.navigator().max_touch_points());
            let zone = classify_reader_tap_zone(
                rect.width(),
                event.client_x() as f64 - rect.left(),
                active,
            );
            match zone {
                ReaderTapZone::PrevChapter => prev_action(),
                ReaderTapZone::NextChapter => next_action(),
                ReaderTapZone::ToggleFocus => focus_mode_action(),
                ReaderTapZone::Ignore => {}
            }
        }
    };
    // 末尾付近で次の章を取得・サニタイズ・画像解決して連結する。
    // 取得は同期だが、in-flight と loaded の管理で重複取得と DOM 肥大化を防ぐ。
    let auto_connect_next_chapter: Rc<dyn Fn()> = {
        let book = Rc::clone(&book);
        let continuous_chain = Rc::clone(&continuous_chain);
        let object_urls = Rc::clone(&object_urls);
        let current_generation = Rc::clone(&current_generation);
        Rc::new(move || {
            if !continuous_scroll.get_untracked() {
                return;
            }
            let chapter_count = chapters.get_untracked().len();
            if chapter_count == 0 {
                return;
            }
            let next = match continuous_chain.borrow_mut().request_next(chapter_count) {
                ContinuousLoadAction::Load(index) => index,
                ContinuousLoadAction::Busy
                | ContinuousLoadAction::LimitReached
                | ContinuousLoadAction::NoNextChapter
                | ContinuousLoadAction::StoppedAfterFailure => return,
            };
            let generation = current_generation.get();
            let result = book
                .borrow()
                .as_ref()
                .ok_or_else(|| String::from("開いている EPUB がありません。"))
                .and_then(|book| {
                    let html = book.chapter_html(next).map_err(|_| {
                        report_reader_error("Continuous chapter rendering failed");
                        String::from(CHAPTER_RENDER_FAILED_MESSAGE)
                    })?;
                    let safe = sanitize_epub_html(&html);
                    resolve_images(book, next, generation, &safe).map_err(|_| {
                        report_reader_error("Continuous image resolution failed");
                        String::from(CHAPTER_RENDER_FAILED_MESSAGE)
                    })
                });
            match result {
                Ok((html, urls)) => {
                    let title = chapters
                        .get_untracked()
                        .iter()
                        .find(|(index, _, _)| *index == next)
                        .map(|(_, title, _)| title.clone())
                        .unwrap_or_default();
                    match append_continuous_chapter(next, &title, &html) {
                        Ok(()) => {
                            object_urls.borrow_mut().extend(urls);
                            continuous_chain.borrow_mut().finish_load(next, true);
                            if downscale_images.get_untracked() {
                                let urls = Rc::clone(&object_urls);
                                let current = Rc::clone(&current_generation);
                                let quality = jpeg_quality.get_untracked();
                                wasm_bindgen_futures::spawn_local(async move {
                                    downscale_large_images(urls, quality, 0, generation, current)
                                        .await;
                                });
                            }
                        }
                        Err(_) => {
                            for url in urls {
                                let _ = web_sys::Url::revoke_object_url(&url);
                            }
                            continuous_chain.borrow_mut().finish_load(next, false);
                            report_reader_error("Continuous chapter append failed");
                            set_status.set(CHAPTER_RENDER_FAILED_MESSAGE.to_string());
                        }
                    }
                }
                Err(message) => {
                    continuous_chain.borrow_mut().finish_load(next, false);
                    set_status.set(message);
                }
            }
        })
    };
    // スクロール位置は 200ms のデバウンスで保存する。
    let on_scroll = {
        let position_key = Rc::clone(&position_key_state);
        let scroll_save_slot = Rc::clone(&scroll_save_slot);
        let applying_position = Rc::clone(&applying_position);
        let last_apply_time = Rc::clone(&last_apply_time);
        let auto_connect = Rc::clone(&auto_connect_next_chapter);
        let continuous_chain = Rc::clone(&continuous_chain);
        move |_event: web_sys::Event| {
            let vertical_mode = vertical.get();
            let chapter_count = chapters.get_untracked().len();
            let chain_len = continuous_chain.borrow().len();
            if continuous_scroll.get() && chain_len > 1 {
                let base = continuous_chain
                    .borrow()
                    .loaded()
                    .first()
                    .copied()
                    .unwrap_or_else(|| current.get_untracked());
                let snapshot = continuous_scroll_snapshot(base, chapter_count, vertical_mode);
                if snapshot.active_chapter != current.get_untracked() {
                    set_current.set(snapshot.active_chapter);
                    *current_fragment.borrow_mut() = None;
                }
                set_progress.set(snapshot.progress_percent);
            } else {
                set_progress.set(current_reading_progress(
                    current.get(),
                    chapter_count,
                    vertical_mode,
                ));
            }
            if applying_position.get() {
                return;
            }
            // 位置適用直後は保存しない（スクロールが落ち着くのを待つ）。
            if now_millis() - last_apply_time.get() < 250.0 {
                return;
            }
            let near_end = if vertical_mode {
                let (left, width, client) = content_horizontal_scroll_metrics();
                near_scroll_end(left, width, client, AUTO_CONNECT_THRESHOLD_PX)
            } else {
                let (top, height, client) = content_scroll_metrics();
                near_scroll_end(
                    f64::from(top),
                    f64::from(height),
                    f64::from(client),
                    AUTO_CONNECT_THRESHOLD_PX,
                )
            };
            if continuous_scroll.get_untracked() && near_end {
                auto_connect();
            }
            let Some(window) = web_sys::window() else {
                return;
            };
            if let Some((handle, _)) = scroll_save_slot.borrow_mut().take() {
                window.clear_timeout_with_handle(handle);
            }
            let position_key = Rc::clone(&position_key);
            let slot = Rc::clone(&scroll_save_slot);
            let current_fragment = Rc::clone(&current_fragment);
            let chain = Rc::clone(&continuous_chain);
            let chapter_index = current.get();
            let callback = Closure::wrap(Box::new(move || {
                // 章が切り替わった後の遅延保存は書き込まない。
                if current.get() != chapter_index {
                    return;
                }
                let vertical_mode = vertical.get_untracked();
                let (scroll_top, scroll_left, fragment) =
                    if continuous_scroll.get_untracked() && chain.borrow().len() > 1 {
                        let base = chain
                            .borrow()
                            .loaded()
                            .first()
                            .copied()
                            .unwrap_or(chapter_index);
                        let snapshot = continuous_scroll_snapshot(
                            base,
                            chapters.get_untracked().len(),
                            vertical_mode,
                        );
                        if snapshot.active_chapter != chapter_index {
                            return;
                        }
                        let fragment = if chapter_index == base {
                            current_fragment.borrow().clone()
                        } else {
                            None
                        };
                        (snapshot.scroll_top, snapshot.scroll_left, fragment)
                    } else {
                        // 適用中のフラグメントを消さずに位置だけ更新する。
                        (
                            content_scroll_top(),
                            saved_scroll_left(vertical_mode, content_scroll_left()),
                            current_fragment.borrow().clone(),
                        )
                    };
                if let Some(key) = position_key.borrow().as_ref() {
                    save_position(
                        key,
                        &SavedPosition {
                            chapter_index,
                            fragment,
                            scroll_top,
                            scroll_left,
                            saved_at: 0.0,
                        },
                    );
                }
            }) as Box<dyn FnMut()>);
            if let Ok(handle) = window.set_timeout_with_callback_and_timeout_and_arguments_0(
                callback.as_ref().unchecked_ref(),
                200,
            ) {
                *slot.borrow_mut() = Some((handle, callback));
            }
        }
    };

    let persist_settings = Rc::new(move || {
        save_settings(&ReaderSettings {
            font_scale: font_scale.get(),
            line_height: line_height.get(),
            dark: dark.get(),
            follow_system: follow_system.get(),
            swipe_threshold: swipe_threshold.get(),
            vertical_scroll_threshold: vertical_scroll_threshold.get(),
            downscale_images: downscale_images.get(),
            jpeg_quality: jpeg_quality.get(),
            font_family: font_family.get(),
            reader_width: reader_width.get(),
            sepia: sepia.get(),
            vertical: vertical.get(),
            continuous_scroll: continuous_scroll.get(),
        });
    });
    // 連続スクロールを無効にしたとき、連結表示を解除して単一章へ戻す。
    // 起点の章を表示中なら DOM を保ったまま追記セクションだけを取り除く。
    let disable_continuous_mode: Rc<dyn Fn()> = {
        let continuous_chain = Rc::clone(&continuous_chain);
        let render_chapter = Rc::clone(&render_chapter);
        Rc::new(move || {
            let chain_len = continuous_chain.borrow().len();
            if chain_len <= 1 {
                continuous_chain.borrow_mut().reset(current.get_untracked());
                return;
            }
            let base = continuous_chain
                .borrow()
                .loaded()
                .first()
                .copied()
                .unwrap_or_else(|| current.get_untracked());
            let snapshot = continuous_scroll_snapshot(
                base,
                chapters.get_untracked().len(),
                vertical.get_untracked(),
            );
            if snapshot.active_chapter == base {
                remove_continuous_sections();
                continuous_chain.borrow_mut().reset(base);
                set_current.set(base);
            } else {
                render_chapter(
                    snapshot.active_chapter,
                    None,
                    Some(snapshot.scroll_top),
                    snapshot.scroll_left,
                );
            }
        })
    };
    let continuous_scroll_action: Rc<dyn Fn()> = {
        let persist = Rc::clone(&persist_settings);
        let disable = Rc::clone(&disable_continuous_mode);
        let continuous_chain = Rc::clone(&continuous_chain);
        Rc::new(move || {
            let next = !continuous_scroll.get();
            set_continuous_scroll.set(next);
            persist();
            if next {
                continuous_chain.borrow_mut().reset(current.get_untracked());
            } else {
                disable();
            }
        })
    };
    let font_smaller_action: Rc<dyn Fn()> = {
        let persist = Rc::clone(&persist_settings);
        Rc::new(move || {
            set_font_scale.set(font_scale.get().saturating_sub(1));
            persist();
        })
    };
    let font_larger_action: Rc<dyn Fn()> = {
        let persist = Rc::clone(&persist_settings);
        Rc::new(move || {
            set_font_scale.set((font_scale.get() + 1).min(FONT_SCALES.len() - 1));
            persist();
        })
    };
    let dark_action: Rc<dyn Fn()> = {
        let persist = Rc::clone(&persist_settings);
        Rc::new(move || {
            // 手動で切り替えたら OS 追従は解除する。
            if follow_system.get() {
                set_follow_system.set(false);
            }
            set_sepia.set(false);
            set_dark.set(!dark.get());
            persist();
        })
    };
    let dark_auto_action: Rc<dyn Fn()> = {
        let persist = Rc::clone(&persist_settings);
        Rc::new(move || {
            let next = !follow_system.get();
            set_follow_system.set(next);
            if next {
                set_sepia.set(false);
                // 自動に切り替えたら、現在の OS 設定を反映する。
                set_system_dark.set(system_prefers_dark());
            }
            persist();
        })
    };
    let sepia_action: Rc<dyn Fn()> = {
        let persist = Rc::clone(&persist_settings);
        Rc::new(move || {
            let next = !sepia.get();
            set_sepia.set(next);
            if next {
                // セピアはダーク／OS 追従より優先し、排他にする。
                set_dark.set(false);
                set_follow_system.set(false);
            }
            persist();
        })
    };
    let vertical_action: Rc<dyn Fn()> = {
        let persist = Rc::clone(&persist_settings);
        let continuous_chain = Rc::clone(&continuous_chain);
        let render_chapter = Rc::clone(&render_chapter);
        Rc::new(move || {
            let next = !vertical.get();
            // 連結表示中に書字方向を変えると軸が変わり位置が飛ぶため、
            // 表示中の章を単一章として描画し直して安全に切り替える。
            if continuous_scroll.get_untracked() && continuous_chain.borrow().len() > 1 {
                let base = continuous_chain
                    .borrow()
                    .loaded()
                    .first()
                    .copied()
                    .unwrap_or_else(|| current.get_untracked());
                let snapshot = continuous_scroll_snapshot(
                    base,
                    chapters.get_untracked().len(),
                    vertical.get_untracked(),
                );
                set_vertical.set(next);
                persist();
                render_chapter(snapshot.active_chapter, None, None, None);
                return;
            }
            set_vertical.set(next);
            persist();
            set_progress.set(current_reading_progress(
                current.get(),
                chapters.get().len(),
                next,
            ));
        })
    };
    let on_font_family_change = {
        let persist = Rc::clone(&persist_settings);
        move |event: web_sys::Event| {
            let Some(select) = event
                .target()
                .and_then(|target| target.dyn_into::<web_sys::HtmlSelectElement>().ok())
            else {
                return;
            };
            let Some(next) = parse_reader_font_family(&select.value()) else {
                return;
            };
            set_font_family.set(next);
            persist();
        }
    };
    let on_reader_width_change = {
        let persist = Rc::clone(&persist_settings);
        move |event: web_sys::Event| {
            let Some(select) = event
                .target()
                .and_then(|target| target.dyn_into::<web_sys::HtmlSelectElement>().ok())
            else {
                return;
            };
            let Some(next) = parse_reader_width(&select.value()) else {
                return;
            };
            set_reader_width.set(next);
            persist();
        }
    };
    let on_swipe_threshold_change = {
        let persist = Rc::clone(&persist_settings);
        move |event: web_sys::Event| {
            let Some(input) = event
                .target()
                .and_then(|target| target.dyn_into::<web_sys::HtmlInputElement>().ok())
            else {
                return;
            };
            let value = input.value().parse::<usize>().unwrap_or(50).clamp(30, 120);
            set_swipe_threshold.set(value);
            persist();
        }
    };
    let on_vertical_scroll_threshold_change = {
        let persist = Rc::clone(&persist_settings);
        move |event: web_sys::Event| {
            let Some(input) = event
                .target()
                .and_then(|target| target.dyn_into::<web_sys::HtmlInputElement>().ok())
            else {
                return;
            };
            let value = input.value().parse::<usize>().unwrap_or(30).clamp(10, 80);
            set_vertical_scroll_threshold.set(value);
            persist();
        }
    };
    let on_font_smaller = {
        let action = Rc::clone(&font_smaller_action);
        move |_| action()
    };
    let on_font_larger = {
        let action = Rc::clone(&font_larger_action);
        move |_| action()
    };
    let on_line_spacing = {
        let persist = Rc::clone(&persist_settings);
        move |_| {
            set_line_height.set((line_height.get() + 1) % LINE_HEIGHTS.len());
            persist();
        }
    };
    let on_toggle_dark = {
        let action = Rc::clone(&dark_action);
        move |_| action()
    };
    let on_dark_auto = {
        let action = Rc::clone(&dark_auto_action);
        move |_: web_sys::MouseEvent| action()
    };
    let on_toggle_sepia = {
        let action = Rc::clone(&sepia_action);
        move |_: web_sys::MouseEvent| action()
    };
    let on_toggle_focus_mode = {
        let action = Rc::clone(&focus_mode_action);
        move |_: web_sys::MouseEvent| action()
    };
    let on_focus_mode_exit = {
        let action = Rc::clone(&focus_mode_action);
        move |_: web_sys::MouseEvent| action()
    };
    let on_toggle_vertical = {
        let action = Rc::clone(&vertical_action);
        move |_: web_sys::MouseEvent| action()
    };
    let on_toggle_continuous_scroll = {
        let action = Rc::clone(&continuous_scroll_action);
        move |_: web_sys::MouseEvent| action()
    };
    let on_toggle_toc = move |_: web_sys::MouseEvent| {
        set_toc_open.set(!toc_open.get());
    };
    let on_toc_click = {
        let navigate_to = Rc::clone(&navigate_to);
        move |event: web_sys::MouseEvent| {
            let Some(target) = event
                .target()
                .and_then(|target| target.dyn_into::<web_sys::Element>().ok())
            else {
                return;
            };
            let Ok(Some(button)) = target.closest("button[data-chapter-index]") else {
                return;
            };
            let Some(index) = button
                .get_attribute("data-chapter-index")
                .and_then(|value| value.parse::<usize>().ok())
            else {
                return;
            };
            let fragment = button
                .get_attribute("data-chapter-fragment")
                .filter(|value| !value.is_empty());
            navigate_to(index, fragment);
        }
    };
    let on_search_input = move |event: web_sys::Event| {
        let Some(input) = event
            .target()
            .and_then(|target| target.dyn_into::<web_sys::HtmlInputElement>().ok())
        else {
            return;
        };
        set_search_query.set(input.value());
    };
    let search_navigate: Rc<dyn Fn(bool)> = Rc::new(move |forward| {
        let total = search_total.get_untracked();
        let current = search_active.get_untracked();
        if let Some(next) = wrapped_search_hit_index(current, total, forward) {
            set_search_active.set(Some(next));
            activate_reader_search_hit(next);
        }
    });
    let on_search_prev = {
        let search_navigate = Rc::clone(&search_navigate);
        move |_: web_sys::MouseEvent| search_navigate(false)
    };
    let on_search_next = {
        let search_navigate = Rc::clone(&search_navigate);
        move |_: web_sys::MouseEvent| search_navigate(true)
    };
    let on_search_keydown = {
        let search_navigate = Rc::clone(&search_navigate);
        move |event: web_sys::KeyboardEvent| {
            if event.is_composing() || event.key() != "Enter" {
                return;
            }
            event.prevent_default();
            search_navigate(!event.shift_key());
        }
    };
    let on_jpeg_quality_change = {
        let persist = Rc::clone(&persist_settings);
        move |event: web_sys::Event| {
            let Some(input) = event
                .target()
                .and_then(|target| target.dyn_into::<web_sys::HtmlInputElement>().ok())
            else {
                return;
            };
            let value = input.value().parse::<usize>().unwrap_or(85).clamp(50, 100);
            set_jpeg_quality.set(value);
            persist();
        }
    };
    let on_downscale_toggle = {
        let persist = Rc::clone(&persist_settings);
        move |_: web_sys::MouseEvent| {
            set_downscale_images.set(!downscale_images.get());
            persist();
        }
    };
    let on_reset_settings = {
        let disable_continuous = Rc::clone(&disable_continuous_mode);
        move |_: web_sys::MouseEvent| {
            let was_continuous = continuous_scroll.get_untracked();
            set_continuous_scroll.set(false);
            if was_continuous {
                disable_continuous();
            }
            set_font_scale.set(DEFAULT_FONT_SCALE);
            set_line_height.set(DEFAULT_LINE_HEIGHT);
            set_dark.set(false);
            set_follow_system.set(false);
            set_swipe_threshold.set(50);
            set_vertical_scroll_threshold.set(30);
            set_downscale_images.set(false);
            set_jpeg_quality.set(85);
            set_font_family.set(DEFAULT_READER_FONT_FAMILY);
            set_reader_width.set(DEFAULT_READER_WIDTH);
            set_sepia.set(false);
            set_vertical.set(false);
            // 失敗時は report_save_failure のリスナーが status を更新済みなので
            // 成功文言で上書きしない（ADR-0165）。
            if save_settings(&ReaderSettings::default()) {
                set_status.set("表示設定をリセットしました。".to_string());
            }
        }
    };
    let on_clear_data = move |_| {
        // confirm が使える環境ではキャンセルを尊重する。window が無い / confirm が
        // 例外を投げる環境では None となり、既存どおり削除する（fail-safe）。
        let confirmed = (|| {
            web_sys::window()?
                .confirm_with_message(
                    "保存済みの読書位置をすべて削除します。この操作は取り消せず、元に戻せません。続けますか？",
                )
                .ok()
        })();
        if confirmed == Some(false) {
            return;
        }
        let (removed, failed) = clear_reading_positions();
        if failed {
            // 保存失敗通知がリスナー経由で status に反映済みなので上書きしない。
            return;
        }
        set_status.set(format!("保存済みの読書位置を {removed} 件削除しました。"));
    };
    let on_export = move |_: web_sys::MouseEvent| {
        let exported = export_positions();
        if exported == 0 {
            set_status.set("エクスポートする読書位置がありません。".to_string());
        } else {
            set_status.set(format!("読書位置を {exported} 件エクスポートしました。"));
        }
    };
    let on_import_click = move |_: web_sys::MouseEvent| {
        if let Some(window) = web_sys::window()
            && let Some(document) = window.document()
            && let Ok(Some(element)) = document.query_selector("#reader-import-file")
            && let Ok(input) = element.dyn_into::<web_sys::HtmlInputElement>()
        {
            input.click();
        }
    };
    let on_import_change = move |event: web_sys::Event| {
        let Some(input) = event
            .target()
            .and_then(|target| target.dyn_into::<web_sys::HtmlInputElement>().ok())
        else {
            return;
        };
        let Some(file) = input.files().and_then(|files| files.item(0)) else {
            return;
        };
        // 選択後は常にクリアし、同じファイルを再選択できるようにする。
        input.set_value("");
        // 巨大 JSON を text() で読む前にサイズを検査する（fail-closed）。
        // 上限超は confirm を出さず、固定文言だけを status に出す。
        if import_json_exceeds_limit(file.size()) {
            set_status.set(IMPORT_JSON_TOO_LARGE_MESSAGE.to_string());
            return;
        }
        // confirm が使える環境ではキャンセルを尊重する。window が無い / confirm が
        // 例外を投げる環境では None となり、既存どおり取り込む（fail-safe）。
        let confirmed = (|| {
            web_sys::window()?
                .confirm_with_message(
                    "バックアップを取り込みます。現在の読書位置を上書きする場合があります。上書きしたデータは元に戻せません。続けますか？",
                )
                .ok()
        })();
        if confirmed == Some(false) {
            return;
        }
        let file_clone = file.clone();
        spawn_local(async move {
            let Ok(buffer) = JsFuture::from(file_clone.text()).await else {
                set_status.set("インポートファイルを読み込めませんでした。".to_string());
                return;
            };
            let Some(raw) = buffer.as_string() else {
                set_status.set("インポートファイルを読み込めませんでした。".to_string());
                return;
            };
            // 読み取り中にサイズが増えた場合も拒否する（TOCTOU 対策）。
            if import_json_exceeds_limit(raw.len() as f64) {
                set_status.set(IMPORT_JSON_TOO_LARGE_MESSAGE.to_string());
                return;
            }
            let mut failed = 0usize;
            let mut settings_preserved = false;
            let result = import_positions(&raw, &mut failed, &mut settings_preserved);
            match result {
                Ok((count, history_count)) => {
                    // 成功件数と失敗件数だけを固定文言で返す（キー・値・パスは出さない）。
                    // 既存 E2E が期待する成功文言は維持し、失敗がある場合のみ末尾に追加する。
                    let mut message = format!(
                        "読書位置を {count} 件、履歴を {history_count} 件インポートしました。"
                    );
                    if failed > 0 {
                        // 保存失敗通知がリスナー経由で出ていても、成功件数と失敗件数を
                        // 利用者へ残すため呼び出し側で固定文言を上書きする。
                        message.push_str(&format!(" {failed} 件失敗しました。"));
                    }
                    if settings_preserved {
                        // 現在値保護で設定を復元しなかった理由を固定文言で告知する。
                        message.push(' ');
                        message.push_str(SETTINGS_PRESERVED_MESSAGE);
                    }
                    set_status.set(message);
                }
                Err(error) => set_status.set(error),
            }
        });
    };
    // view マクロ内の比較で `>` を使わないよう、条件を外で計算する。
    let font_larger_disabled = Memo::new(move |_| font_scale.get() + 1 >= FONT_SCALES.len());

    // キーボード操作。フォーカスが入力欄にあるときは無視する。
    // ショートカット一覧ダイアログ（? キーとボタンから開く）。
    let help_dialog: NodeRef<leptos::html::Dialog> = NodeRef::new();
    let open_help = move || {
        if let Some(dialog) = help_dialog.get() {
            let _ = dialog.show_modal();
        }
    };
    let on_help_click = {
        let open = open_help;
        move |_: web_sys::MouseEvent| open()
    };
    let key_handler = {
        let prev_action = Rc::clone(&prev_action);
        let next_action = Rc::clone(&next_action);
        let back_action = Rc::clone(&back_action);
        let forward_action = Rc::clone(&forward_action);
        let font_smaller_action = Rc::clone(&font_smaller_action);
        let font_larger_action = Rc::clone(&font_larger_action);
        let dark_action = Rc::clone(&dark_action);
        let focus_mode_action = Rc::clone(&focus_mode_action);
        move |event: web_sys::KeyboardEvent| {
            // モーダル表示中は背景のショートカットを止める（Esc は dialog に任せる）。
            if let Some(window) = web_sys::window()
                && let Some(document) = window.document()
                && let Ok(dialogs) = document.query_selector_all("dialog[open]")
                && dialogs.length() > 0
            {
                return;
            }
            // IME の変換中はキーを奪わない（確定時に誤操作しないため）。
            if event.is_composing() {
                return;
            }
            // Ctrl / Meta 併用はブラウザのショートカットを奪わない。
            if event.ctrl_key() || event.meta_key() {
                return;
            }
            // Alt は ArrowLeft / ArrowRight の章の戻る・進むにだけ使う。
            if event.alt_key() && event.key() != "ArrowLeft" && event.key() != "ArrowRight" {
                return;
            }
            // フォーカスが入力欄にあるときはキーを奪わない。
            if let Some(active) = web_sys::window()
                .and_then(|w| w.document())
                .and_then(|d| d.active_element())
            {
                let tag = active.tag_name().to_ascii_lowercase();
                if tag == "input" || tag == "select" || tag == "textarea" {
                    return;
                }
            }
            let key = event.key();
            let handled = match key.as_str() {
                "]" => {
                    next_action();
                    true
                }
                "[" => {
                    prev_action();
                    true
                }
                "+" | "=" => {
                    font_larger_action();
                    true
                }
                "-" | "_" => {
                    font_smaller_action();
                    true
                }
                "d" => {
                    dark_action();
                    true
                }
                "f" => {
                    focus_mode_action();
                    true
                }
                "Escape" if focus_mode.get() => {
                    focus_mode_action();
                    true
                }
                "ArrowLeft" if event.alt_key() => {
                    back_action();
                    true
                }
                "ArrowRight" if event.alt_key() => {
                    forward_action();
                    true
                }
                "?" => {
                    if let Some(dialog) = help_dialog.get() {
                        let _ = dialog.show_modal();
                    }
                    true
                }
                "/" => {
                    if let Some(window) = web_sys::window()
                        && let Some(document) = window.document()
                        && let Some(input) = document
                            .query_selector("#reader-chapter-filter")
                            .ok()
                            .flatten()
                        && let Some(html_input) = input.dyn_into::<web_sys::HtmlInputElement>().ok()
                    {
                        let _ = html_input.focus();
                    }
                    true
                }
                _ => false,
            };
            if handled {
                event.prevent_default();
            }
        }
    };
    // SPA 再マウント時に、章描画／ファイル切替で生成した object URL を確実に
    // 解放する。on_cleanup は Send + Sync を要求するため、!Send な
    // Rc<RefCell<...>> を SendWrapper で包んでキャプチャする（ADR-0166）。
    // 章再描画・ファイル切替時の revoke は維持し、ここでは残余のみを扱う。
    let cleanup_object_urls = SendWrapper::new(Rc::clone(&object_urls));
    let cleanup_cover_url_state = SendWrapper::new(Rc::clone(&cover_url_state));
    let key_listener = window_event_listener(leptos::ev::keydown, key_handler);
    on_cleanup(move || {
        key_listener.remove();
        for url in cleanup_object_urls.borrow_mut().drain(..) {
            let _ = web_sys::Url::revoke_object_url(&url);
        }
        if let Some(url) = cleanup_cover_url_state.borrow_mut().take() {
            let _ = web_sys::Url::revoke_object_url(&url);
        }
    });

    // 章タイトルの部分一致で絞り込む。現在の章は選択状態を保つため残す。
    let filtered_chapters = Memo::new(move |_| {
        let filter = chapter_filter.get().trim().to_lowercase();
        let active = current.get();
        chapters
            .get()
            .into_iter()
            .filter(|(index, title, _)| {
                *index == active || filter.is_empty() || title.to_lowercase().contains(&filter)
            })
            .collect::<Vec<_>>()
    });
    let current_title = Memo::new(move |_| {
        chapters
            .get()
            .iter()
            .find(|(chapter, _, _)| *chapter == current.get())
            .map(|(_, title, _)| title.clone())
            .unwrap_or_default()
    });

    view! {
        <div
            class="reader-container"
            class:reader-dark=move || effective_dark.get()
            class:reader-font-0=move || font_scale.get() == 0
            class:reader-font-1=move || font_scale.get() == 1
            class:reader-font-2=move || font_scale.get() == 2
            class:reader-font-3=move || font_scale.get() == 3
            class:reader-font-4=move || font_scale.get() == 4
            class:reader-line-0=move || line_height.get() == 0
            class:reader-line-1=move || line_height.get() == 1
            class:reader-line-2=move || line_height.get() == 2
            class:reader-sepia=move || sepia.get()
            class:reader-vertical=move || vertical.get()
            class:reader-font-sans=move || font_family.get() == 0
            class:reader-font-serif=move || font_family.get() == 1
            class:reader-width-narrow=move || reader_width.get() == 0
            class:reader-width-standard=move || reader_width.get() == 1
            class:reader-width-wide=move || reader_width.get() == 2
            class:reader-focus=move || focus_mode.get()
            class:reader-dragging=move || dragging.get()
            data-doc-id=move || doc_id.get()
            on:dragenter=on_drag_enter
            on:dragover=on_drag_over
            on:dragleave=on_drag_leave
            on:drop=on_drop
        >
            <button
                id="reader-focus-exit"
                type="button"
                class="btn reader-focus-exit"
                title="集中モードを終了 (f)"
                aria-label="集中モードを終了"
                on:click=on_focus_mode_exit
            >"集中モードを終了"</button>
            <div class="reader-toolbar">
                <label class="btn btn-primary" for="epub-file">"EPUB を開く"</label>
                <input id="epub-file" class="reader-file-input" type="file" accept=".epub,application/epub+zip" aria-label="EPUB ファイルを選択" aria-describedby="epub-file-help" on:change=on_file_change/>
                <span id="epub-file-help" class="visually-hidden">"Tab キーでこの入力へ移動し、Enter キーでファイル選択ダイアログを開きます。矢印キーでファイルを選べます。"</span>
                <button id="reader-font-smaller" class="btn" title="文字を小さくする" aria-label="Smaller text" aria-keyshortcuts="-" on:click=on_font_smaller disabled=move || font_scale.get() == 0>"A-"</button>
                <button id="reader-font-larger" class="btn" title="文字を大きくする" aria-label="Larger text" aria-keyshortcuts="+" on:click=on_font_larger disabled=move || font_larger_disabled.get()>"A+"</button>
                <button id="reader-line-spacing" class="btn" title="行間を切り替える" aria-label="行間を切り替える" on:click=on_line_spacing>"行間"</button>
                <select id="reader-font-family" class="reader-chapter-select" aria-label="フォントファミリー" title="フォントファミリー（システムフォントのみ）" on:change=on_font_family_change>
                    <option value="sans" prop:selected=move || font_family.get() == 0>"ゴシック"</option>
                    <option value="serif" prop:selected=move || font_family.get() == 1>"明朝"</option>
                </select>
                <select id="reader-width" class="reader-chapter-select" aria-label="本文幅" title="本文幅" on:change=on_reader_width_change>
                    <option value="narrow" prop:selected=move || reader_width.get() == 0>"狭め"</option>
                    <option value="standard" prop:selected=move || reader_width.get() == 1>"標準"</option>
                    <option value="wide" prop:selected=move || reader_width.get() == 2>"広め"</option>
                </select>
                // aria-pressed はボタン操作対象のダーク表示が実際に有効か（effective_dark）を示す。
                // 可視ラベルも同じ実効値に揃え、OS 追従中に状態表示と告知が食い違わないようにする。
                // 追従の ON/OFF は隣の #reader-theme-auto が follow_system で担う。
                <button id="reader-theme" class="btn" title="ダーク表示を切り替える" aria-label="ダーク表示を切り替える" aria-pressed=move || if effective_dark.get() { "true" } else { "false" } aria-keyshortcuts="d" on:click=on_toggle_dark>{move || if effective_dark.get() { "ライト表示" } else { "ダーク表示" }}</button>
                <button id="reader-theme-auto" class="btn" title="OS の配色設定に追従する" aria-label="OS の配色に追従する" aria-pressed=move || if follow_system.get() { "true" } else { "false" } on:click=on_dark_auto>{move || if follow_system.get() { "自動:on" } else { "自動:off" }}</button>
                <button id="reader-focus-mode" class="btn" title="集中（没入）モードを切り替える (f)" aria-label="集中（没入）モード" aria-pressed=move || reader_focus_mode_aria_pressed(focus_mode.get()) aria-keyshortcuts="f" on:click=on_toggle_focus_mode>"集中モード"</button>
                <button id="reader-help" class="btn" title="キーボードショートカット (?)" aria-label="キーボードショートカット" aria-keyshortcuts="?" on:click=on_help_click>"?"</button>
                <details id="reader-advanced-panel" class="reader-advanced-panel" open=true>
                    <summary class="reader-advanced-summary">"詳細設定・管理"</summary>
                    <div class="reader-advanced-content">
                        <div class="reader-search" role="search" aria-label="章内検索">
                            <input id="reader-search-input" class="reader-chapter-select reader-search-input" type="search" placeholder="章内を検索" aria-label="章内テキストを検索" prop:value=move || search_query.get() on:input=on_search_input on:keydown=on_search_keydown/>
                            <button id="reader-search-prev" type="button" class="btn" title="前の検索結果へ" aria-label="前の検索結果へ" on:click=on_search_prev disabled=move || search_total.get() == 0>"前へ"</button>
                            <button id="reader-search-next" type="button" class="btn" title="次の検索結果へ" aria-label="次の検索結果へ" on:click=on_search_next disabled=move || search_total.get() == 0>"次へ"</button>
                            <span id="reader-search-count" class="reader-search-count" aria-live="polite" aria-label="検索件数">{move || search_count_label(&search_query.get(), search_active.get(), search_total.get())}</span>
                        </div>
                        <button id="reader-sepia" class="btn" title="セピア表示を切り替える" aria-label="セピア表示を切り替える" aria-pressed=move || if sepia.get() { "true" } else { "false" } on:click=on_toggle_sepia>"セピア"</button>
                        <button id="reader-writing-mode" class="btn" title="縦書き／横書きを切り替える" aria-label=move || if vertical.get() { "横書きにする" } else { "縦書きにする" } aria-pressed=move || if vertical.get() { "true" } else { "false" } on:click=on_toggle_vertical>{move || if vertical.get() { "横書き" } else { "縦書き" }}</button>
                        <button id="reader-continuous-scroll" class="btn" title="連続スクロール（次の章を自動連結）" aria-label="連続スクロール（次の章を自動連結）" aria-pressed=move || if continuous_scroll.get() { "true" } else { "false" } on:click=on_toggle_continuous_scroll>"連続スクロール（次の章を自動連結）"</button>
                        <button id="reader-downscale" class="btn" title="巨大画像を縮小する" aria-label="巨大画像を縮小する" aria-pressed=move || if downscale_images.get() { "true" } else { "false" } on:click=on_downscale_toggle>{move || if downscale_images.get() { "縮小:on" } else { "縮小:off" }}</button>
                        <input id="reader-jpeg-quality" class="reader-chapter-select" type="number" min="50" max="100" aria-label="JPEG 品質" title="JPEG 品質 (%)" on:change=on_jpeg_quality_change style="max-width: 6rem;" prop:value=move || jpeg_quality.get().to_string()/>
                        <input id="reader-swipe-threshold" class="reader-chapter-select" type="number" min="30" max="120" aria-label="横スワイプのしきい値" title="横スワイプのしきい値 (px)" on:change=on_swipe_threshold_change style="max-width: 6rem;" prop:value=move || swipe_threshold.get().to_string()/>
                        <input id="reader-vertical-threshold" class="reader-chapter-select" type="number" min="10" max="80" aria-label="縦スクロールのしきい値" title="縦スクロールのしきい値 (px)" on:change=on_vertical_scroll_threshold_change style="max-width: 6rem;" prop:value=move || vertical_scroll_threshold.get().to_string()/>
                        <button id="reader-export" class="btn" title="保存済みの読書位置を書き出す" aria-label="保存済みの読書位置を書き出す" on:click=on_export>"書き出し"</button>
                        <button id="reader-import" class="btn" title="読書位置のバックアップを読み込む" aria-label="読書位置のバックアップを読み込む" on:click=on_import_click>"読み込み"</button>
                        <input id="reader-import-file" class="reader-file-input" type="file" accept=".json,application/json" aria-label="読書位置バックアップファイルを選択" aria-describedby="reader-import-file-help" on:change=on_import_change/>
                        <span id="reader-import-file-help" class="visually-hidden">"Tab キーでこの入力へ移動し、Enter キーでファイル選択ダイアログを開きます。既存の読書位置を上書きする場合があります。"</span>
                        // 設定 import の明示的な復元オプションは今回 UI を用意しないため未配線。
                        // 現在値保護の契約は変えず、settings-notice と同じ固定文言で告知する。
                        <p class="settings-notice">"設定の明示的な復元オプション: 未配線（現在の設定は保持され、バックアップの設定を明示的に復元する UI はありません）"</p>
                        <button id="reader-reset-settings" class="btn" title="表示設定をリセットする" aria-label="表示設定をリセットする" on:click=on_reset_settings>"表示設定をリセット"</button>
                        <button id="reader-clear-data" class="btn btn-danger" title="読書データを削除（元に戻せません）" aria-label="読書データを削除（元に戻せません）" on:click=on_clear_data>"読書データを削除"</button>
                    </div>
                </details>
                <button id="reader-back" class="btn" aria-label="前の履歴へ戻る" title="前の履歴へ戻る" aria-keyshortcuts="Alt+ArrowLeft" on:click=on_history_back disabled=move || !can_back.get()>"戻る"</button>
                <button id="reader-forward" class="btn" aria-label="次の履歴へ進む" title="次の履歴へ進む" aria-keyshortcuts="Alt+ArrowRight" on:click=on_history_forward disabled=move || !can_forward.get()>"進む"</button>
                <select id="reader-history" class="reader-chapter-select" aria-label="履歴" title="閲覧履歴" on:change=on_history_select prop:disabled=move || history_state.get().0 <= 1>
                    <For
                        each=move || history_entries.get()
                        key=|(index, chapter_index, fragment, _)| (*index, *chapter_index, fragment.clone())
                        children=move |(index, chapter_index, fragment, saved_at)| {
                            let label = chapters
                                .get()
                                .get(chapter_index)
                                .map(|(_, title, _)| title.trim_start().to_string())
                                .unwrap_or_else(|| format!("Chapter {}", chapter_index + 1));
                            let label = match fragment {
                                Some(fragment) => format!("{label}#{fragment}"),
                                None => label,
                            };
                            // 旧データ（savedAt=0）は日時を省略する。
                            let time = format_saved_at(saved_at);
                            let label = if time.is_empty() {
                                label
                            } else {
                                format!("{label} — {time}")
                            };
                            view! {
                                <option value=index.to_string() prop:selected=move || history_state.get().1 == index>
                                    {label}
                                </option>
                            }
                        }
                    />
                </select>
                <button class="btn" aria-label="前の章へ" title="前の章へ" aria-keyshortcuts="[" on:click=on_previous disabled=move || current.get() == 0>"◀"</button>
                <input id="reader-chapter-filter" class="reader-chapter-select" type="search" aria-label="章を絞り込む" placeholder="章を絞り込む" on:input=move |event: web_sys::Event| {
                    if let Some(input) = event.target().and_then(|target| target.dyn_into::<web_sys::HtmlInputElement>().ok()) {
                        set_chapter_filter.set(input.value());
                    }
                } style="max-width: 10rem;"/>
                <select id="reader-chapter-select" class="reader-chapter-select" aria-label="Chapter" title="章を選択" on:change=on_select prop:disabled=move || chapters.get().is_empty()>
                    <For
                        each=move || filtered_chapters.get()
                        key=|(index, _, _)| *index
                        children=move |(index, title, _)| view! {
                            <option value=index.to_string() prop:selected=move || current.get() == index>
                                {title}
                            </option>
                        }
                    />
                </select>
                <select id="reader-landmarks" class="reader-chapter-select" aria-label="ランドマーク" title="ランドマーク" on:change=on_landmark_select prop:disabled=move || landmark_options.get().is_empty()>
                    <option value="" disabled selected>"ランドマークを選択"</option>
                    <For
                        each=move || landmark_options.get()
                        key=|(index, _)| *index
                        children=move |(index, label)| view! {
                            <option value=index.to_string()>{label.clone()}</option>
                        }
                    />
                </select>
                <button id="reader-history-delete" class="btn" aria-label="選択した履歴を削除" title="選択した履歴を削除" on:click=on_history_delete disabled=move || history_state.get().0 <= 1>"削除"</button>
                <button id="reader-history-clear" class="btn" aria-label="閲覧履歴を消去" title="現在の位置を残して履歴を消去" on:click=on_history_clear disabled=move || history_state.get().0 <= 1>"履歴を消去"</button>
                <datalist id="reader-page-options">
                    <For each=move || page_list.get() key=|entry| entry.href.clone() children=move |entry| view! { <option value=entry.title.clone()/> }/>
                </datalist>
                <input id="reader-page-input" class="reader-chapter-select" type="text" list="reader-page-options" aria-label="ページ" placeholder="ページ" on:keydown=on_page_keydown prop:disabled=move || page_list.get().is_empty() style="max-width: 6rem;"/>
                <button id="reader-page-go" class="btn" aria-label="ページへ移動" title="ページへ移動" on:click=move |event| on_page_go(event) prop:disabled=move || page_list.get().is_empty()>"移動"</button>
                <button class="btn" aria-label="次の章へ" title="次の章へ" aria-keyshortcuts="]" on:click=on_next disabled=move || {
                    let index = current.get();
                    !chapters.get().iter().any(|(chapter, _, _)| *chapter > index)
                }>
                    "▶"
                </button>
                <span id="reader-chapter-title" class="reader-chapter-title">{move || current_title.get()}</span>
            </div>
            <p class="reader-status" role="status" aria-live="polite">{move || status.get()}</p>
            <div class="reader-progress-wrap">
                <div id="reader-progress-bar" class="reader-progress-bar" role="progressbar" aria-label="読書進捗" aria-valuemin="0" aria-valuemax="100" aria-valuenow=move || progress.get().to_string() aria-valuetext=move || format!("{}%", progress.get())>
                    <div class="reader-progress-fill" style:width=move || format!("{}%", progress.get())></div>
                </div>
                <span class="reader-progress-label" aria-hidden="true">{move || format!("{}%", progress.get())}</span>
            </div>
            // 削除の確認ダイアログ。ネイティブ <dialog> のモーダル機能を使う。
            <dialog id="reader-delete-dialog" node_ref=dialog_ref aria-labelledby="reader-delete-title">
                <h2 id="reader-delete-title">{move || if delete_target.get() == "clear" { "すべての閲覧履歴を消去しますか？" } else { "この履歴を削除しますか？" }}</h2>
                <p>{move || if delete_target.get() == "clear" {
                    "現在の位置は残り、それ以外の履歴がすべて削除されます。この操作は元に戻せません。"
                } else {
                    "選択した履歴が削除されます。この操作は元に戻せません。"
                }}</p>
                <div class="dialog-actions">
                    // E2E が textContent === 'Cancel' で安全側ボタンを特定するため、可視文言は変更しない。
                    <button type="button" class="btn" autofocus title="キャンセル（削除を取りやめる）" aria-label="キャンセル（削除を取りやめる）" on:click=on_cancel_delete>"Cancel"</button>
                    <button type="button" class="btn btn-danger" id="reader-delete-confirm" title="削除を確定する（元に戻せません）" on:click=on_confirm_delete>"削除する"</button>
                </div>
            </dialog>
            // キーボードショートカットの一覧。
            <dialog id="reader-help-dialog" node_ref=help_dialog aria-labelledby="reader-help-title">
                <h2 id="reader-help-title">"キーボードショートカット"</h2>
                <ul class="shortcut-list">
                    // E2E が 'Previous' / 'dark mode' で主要ショートカットを検証するため残す。
                    <li><kbd>"["</kbd> " / " <kbd>"]"</kbd> " — Previous / next chapter（前の章 / 次の章へ移動）"</li>
                    <li><kbd>"+"</kbd> " / " <kbd>"-"</kbd> " — 文字を大きく / 小さくする"</li>
                    <li><kbd>"d"</kbd> " — Toggle dark mode（ダーク表示を切り替える）"</li>
                    <li><kbd>"f"</kbd> " — 集中（没入）モードを切り替える（Esc で終了）"</li>
                    <li><kbd>"Alt+←"</kbd> " / " <kbd>"Alt+→"</kbd> " — 前の履歴 / 次の履歴へ移動"</li>
                    // E2E が 'chapter filter' という文字列で検証するため英語表記を残す。
                    <li><kbd>"/"</kbd> " — 章フィルター（chapter filter）にフォーカス"</li>
                    <li><kbd>"?"</kbd> " — このヘルプを表示"</li>
                </ul>
                <div class="dialog-actions">
                    <button type="button" class="btn" autofocus on:click=move |_| {
                        if let Some(dialog) = help_dialog.get() { dialog.close(); }
                    }>"閉じる"</button>
                </div>
            </dialog>
            <div class="reader-body">
                <aside
                    class="reader-sidebar"
                    hidden=move || cover_url.get().is_none() && chapters.get().is_empty()
                >
                    <Show when=move || cover_url.get().is_some()>
                        <img class="reader-cover" src=move || cover_url.get().unwrap_or_default() alt="表紙"/>
                    </Show>
                    <nav class="reader-toc" aria-label="目次">
                        <button
                            id="reader-toc-toggle"
                            type="button"
                            class="btn reader-toc-toggle"
                            title="目次を開閉する"
                            aria-controls="reader-toc-list"
                            aria-expanded=move || if toc_open.get() { "true" } else { "false" }
                            on:click=on_toggle_toc
                        >
                            {move || if toc_open.get() { "目次を閉じる" } else { "目次" }}
                        </button>
                        <ol id="reader-toc-list" class="reader-toc-list" hidden=move || !toc_open.get() on:click=on_toc_click>
                            <For
                                each=move || chapters.get()
                                key=|(index, _, _)| *index
                                children=move |(index, title, fragment)| {
                                    let label = title.trim_start().to_string();
                                    view! {
                                        <li class="reader-toc-item">
                                            <button
                                                type="button"
                                                class="reader-toc-link"
                                                data-chapter-index=index.to_string()
                                                data-chapter-fragment=fragment.unwrap_or_default()
                                                aria-current=move || if current.get() == index { Some("page") } else { None }
                                            >
                                                {label}
                                            </button>
                                        </li>
                                    }
                                }
                            />
                        </ol>
                    </nav>
                </aside>
                <div class="reader-content" role="region" aria-labelledby="reader-chapter-title" tabindex="0" on:click=on_content_click on:scroll=on_scroll on:touchstart=on_touch_start on:touchend=on_touch_end>
                    <div class="document-content reader-html" inner_html=move || content.get() lang=move || content_lang.get()></div>
                </div>
            </div>
        </div>
    }
}

/// ネイティブの型検査用 Reader。実際のファイル読込は Wasm ターゲット専用。
#[cfg(not(target_arch = "wasm32"))]
#[component]
pub(crate) fn Reader(doc_id: Signal<String>) -> impl IntoView {
    view! {
        <div class="reader-container" data-doc-id=move || doc_id.get()>
            <p>"EPUB reading is available in the browser build."</p>
        </div>
    }
}
