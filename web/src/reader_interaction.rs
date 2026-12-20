//! Reader の章移動ハンドラー・本文クリック・連続スクロール制御。

use std::rc::Rc;

use leptos::prelude::*;
use openrustbooks_core::sanitize::sanitize_epub_html;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

use crate::errors::{
    CHAPTER_RENDER_FAILED_MESSAGE, LINK_RESOLUTION_FAILED_MESSAGE, report_reader_error,
};
use crate::reader_continuous::{
    AUTO_CONNECT_THRESHOLD_PX, ContinuousLoadAction, append_continuous_chapter,
    continuous_scroll_snapshot, near_scroll_end, remove_continuous_sections,
};
use crate::reader_images::{downscale_large_images, resolve_images};
use crate::reader_navigation::{
    decode_fragment, find_chapter_by_filter, has_external_scheme, scroll_content_to_top,
    scroll_to_fragment,
};
use crate::reader_progress::{
    content_horizontal_scroll_metrics, content_scroll_left, content_scroll_metrics,
    content_scroll_top, current_reading_progress, saved_scroll_left,
    vertical_swipe_scrolls_content, vertical_wheel_scroll_left,
};
use crate::reader_search::reader_selection_is_non_empty;
use crate::reader_tap::{ReaderTapZone, classify_reader_tap_zone, reader_tap_zones_enabled};
use crate::storage::{RenderChapter, SavedPosition, now_millis, save_position};

use super::reader_history::ReaderHistoryActions;
use super::reader_state::{ReaderRuntime, ReaderSignals};
use crate::reader::ChapterLink;

/// 章選択・前後移動・タッチ操作・ページ／ランドマーク移動のハンドラー。
pub(crate) struct ReaderNavigationHandlers {
    pub(crate) on_select: Rc<dyn Fn(web_sys::Event)>,
    pub(crate) prev_action: Rc<dyn Fn()>,
    pub(crate) next_action: Rc<dyn Fn()>,
    pub(crate) on_previous: Rc<dyn Fn(web_sys::MouseEvent)>,
    pub(crate) on_next: Rc<dyn Fn(web_sys::MouseEvent)>,
    pub(crate) on_touch_start: Rc<dyn Fn(web_sys::TouchEvent)>,
    pub(crate) on_touch_end: Rc<dyn Fn(web_sys::TouchEvent)>,
    pub(crate) on_landmark_select: Rc<dyn Fn(web_sys::Event)>,
    pub(crate) on_page_go: Rc<dyn Fn(web_sys::MouseEvent)>,
    pub(crate) on_page_keydown: Rc<dyn Fn(web_sys::KeyboardEvent)>,
    pub(crate) on_toc_click: Rc<dyn Fn(web_sys::MouseEvent)>,
    pub(crate) on_chapter_filter_keydown: Rc<dyn Fn(web_sys::KeyboardEvent)>,
}

/// 章ナビゲーションのハンドラーを構築する。
pub(crate) fn build_navigation_handlers(
    runtime: &ReaderRuntime,
    signals: &ReaderSignals,
    navigate_to: Rc<dyn Fn(usize, Option<String>)>,
) -> ReaderNavigationHandlers {
    let touch_start = Rc::clone(&runtime.touch_start);
    let ReaderSignals {
        chapters,
        current,
        swipe_threshold,
        vertical_scroll_threshold,
        vertical,
        landmarks,
        chapter_hrefs,
        page_list,
        set_status,
        set_toc_open,
        ..
    } = *signals;

    let on_select: Rc<dyn Fn(web_sys::Event)> = {
        let navigate_to = Rc::clone(&navigate_to);
        Rc::new(move |event: web_sys::Event| {
            if let Some(select) = event
                .target()
                .and_then(|target| target.dyn_into::<web_sys::HtmlSelectElement>().ok())
                && let Ok(index) = select.value().parse::<usize>()
            {
                let fragment = chapters
                    .get_untracked()
                    .iter()
                    .find(|(chapter, _, _)| *chapter == index)
                    .and_then(|(_, _, fragment)| fragment.clone());
                navigate_to(index, fragment);
            }
        })
    };
    // 前後の章へ移動する。ボタンとキーボードの両方から使う。
    let prev_action: Rc<dyn Fn()> = {
        let navigate_to = Rc::clone(&navigate_to);
        Rc::new(move || {
            let index = current.get_untracked();
            if index > 0 {
                let fragment = chapters
                    .get_untracked()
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
            let index = current.get_untracked();
            if chapters
                .get_untracked()
                .iter()
                .any(|(chapter, _, _)| *chapter > index)
            {
                let fragment = chapters
                    .get_untracked()
                    .iter()
                    .find(|(chapter, _, _)| *chapter == index + 1)
                    .and_then(|(_, _, fragment)| fragment.clone());
                navigate_to(index + 1, fragment);
            }
        })
    };
    let on_previous: Rc<dyn Fn(web_sys::MouseEvent)> = {
        let prev_action = Rc::clone(&prev_action);
        Rc::new(move |_: web_sys::MouseEvent| prev_action())
    };
    let on_next: Rc<dyn Fn(web_sys::MouseEvent)> = {
        let next_action = Rc::clone(&next_action);
        Rc::new(move |_: web_sys::MouseEvent| next_action())
    };
    let on_touch_start: Rc<dyn Fn(web_sys::TouchEvent)> = {
        let touch_start = Rc::clone(&touch_start);
        Rc::new(move |event: web_sys::TouchEvent| {
            if event.touches().length() != 1 {
                touch_start.set(None);
                return;
            }
            if let Some(touch) = event.touches().get(0) {
                touch_start.set(Some((touch.client_x() as f64, touch.client_y() as f64)));
            }
        })
    };
    let on_touch_end: Rc<dyn Fn(web_sys::TouchEvent)> = {
        let touch_start = Rc::clone(&touch_start);
        let prev_action = Rc::clone(&prev_action);
        let next_action = Rc::clone(&next_action);
        Rc::new(move |event: web_sys::TouchEvent| {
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
            if vertical.get_untracked() {
                let (_, scroll_width, client_width) = content_horizontal_scroll_metrics();
                if vertical_swipe_scrolls_content(true, scroll_width, client_width) {
                    return;
                }
            }
            // 縦移動が大きい場合はスクロールとみなして無視する。
            if (dy.abs() as usize) >= vertical_scroll_threshold.get_untracked() {
                return;
            }
            if (dx.abs() as usize) < swipe_threshold.get_untracked() {
                return;
            }
            if dx < 0.0 {
                next_action();
            } else {
                prev_action();
            }
        })
    };

    let on_landmark_select: Rc<dyn Fn(web_sys::Event)> = {
        let navigate_to = Rc::clone(&navigate_to);
        Rc::new(move |event: web_sys::Event| {
            let Some(select) = event
                .target()
                .and_then(|target| target.dyn_into::<web_sys::HtmlSelectElement>().ok())
            else {
                return;
            };
            let Ok(index) = select.value().parse::<usize>() else {
                return;
            };
            let entry = landmarks.get_untracked().get(index).cloned();
            let Some(entry) = entry else {
                return;
            };
            let path = entry.href.split('#').next().unwrap_or(&entry.href);
            let target_index = chapter_hrefs.get_untracked().iter().position(|href| {
                href.rsplit('/').next().unwrap_or(href) == path.rsplit('/').next().unwrap_or(path)
            });
            if let Some(target_index) = target_index {
                navigate_to(target_index, entry.fragment);
            }
        })
    };

    let go_to_page: Rc<dyn Fn()> = {
        let navigate_to = Rc::clone(&navigate_to);
        Rc::new(move || {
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
                .get_untracked()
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
            let target_index = chapter_hrefs.get_untracked().iter().position(|href| {
                href.rsplit('/').next().unwrap_or(href) == path.rsplit('/').next().unwrap_or(path)
            });
            if let Some(target_index) = target_index {
                navigate_to(target_index, entry.fragment);
            } else if !page.trim().is_empty() && page.trim().chars().all(|c| c.is_ascii_digit()) {
                set_status.set(format!("ページ {} が見つかりません。", page.trim()));
            } else {
                set_status.set("ページが見つかりません。".to_string());
            }
        })
    };
    let on_page_go: Rc<dyn Fn(web_sys::MouseEvent)> = {
        let go_to_page = Rc::clone(&go_to_page);
        Rc::new(move |_: web_sys::MouseEvent| {
            go_to_page();
        })
    };
    let on_page_keydown: Rc<dyn Fn(web_sys::KeyboardEvent)> = {
        let go_to_page = Rc::clone(&go_to_page);
        Rc::new(move |event: web_sys::KeyboardEvent| {
            // IME 変換中の Enter は確定操作なので、ページ移動を実行しない。
            if event.is_composing() {
                return;
            }
            if event.key() == "Enter" {
                event.prevent_default();
                go_to_page();
            }
        })
    };

    let on_toc_click: Rc<dyn Fn(web_sys::MouseEvent)> = {
        let navigate_to = Rc::clone(&navigate_to);
        Rc::new(move |event: web_sys::MouseEvent| {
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
            let is_mobile = web_sys::window().is_some_and(|window| {
                let width = window
                    .inner_width()
                    .ok()
                    .and_then(|value| value.as_f64())
                    .unwrap_or(f64::INFINITY);
                let height = window
                    .inner_height()
                    .ok()
                    .and_then(|value| value.as_f64())
                    .unwrap_or(f64::INFINITY);
                width <= 768.0 || height <= 540.0
            });
            if is_mobile {
                set_toc_open.set(false);
            }
        })
    };

    let on_chapter_filter_keydown: Rc<dyn Fn(web_sys::KeyboardEvent)> = {
        let navigate_to = Rc::clone(&navigate_to);
        Rc::new(move |event: web_sys::KeyboardEvent| {
            // IME 変換中の Enter は確定操作なので、章移動を実行しない。
            if event.is_composing() || event.key() != "Enter" {
                return;
            }
            let Some(input) = event
                .target()
                .and_then(|target| target.dyn_into::<web_sys::HtmlInputElement>().ok())
            else {
                return;
            };
            let target_index = {
                let chapters = chapters.get_untracked();
                find_chapter_by_filter(&chapters, &input.value())
            };
            let Some(index) = target_index else {
                return;
            };
            let fragment = chapters
                .get_untracked()
                .iter()
                .find(|(chapter, _, _)| *chapter == index)
                .and_then(|(_, _, fragment)| fragment.clone());
            event.prevent_default();
            navigate_to(index, fragment);
        })
    };

    ReaderNavigationHandlers {
        on_select,
        prev_action,
        next_action,
        on_previous,
        on_next,
        on_touch_start,
        on_touch_end,
        on_landmark_select,
        on_page_go,
        on_page_keydown,
        on_toc_click,
        on_chapter_filter_keydown,
    }
}

/// 本文クリック・スクロール・連続スクロール解除のハンドラー。
pub(crate) struct ReaderInteractionHandlers {
    pub(crate) on_content_click: Rc<dyn Fn(web_sys::MouseEvent)>,
    pub(crate) on_scroll: Rc<dyn Fn(web_sys::Event)>,
    pub(crate) on_content_wheel: Rc<dyn Fn(web_sys::WheelEvent)>,
    pub(crate) disable_continuous_mode: Rc<dyn Fn()>,
}

/// 本文操作と連続スクロールのハンドラーを構築する。
pub(crate) fn build_interaction_handlers(
    runtime: &ReaderRuntime,
    signals: &ReaderSignals,
    history: &ReaderHistoryActions,
    navigation: &ReaderNavigationHandlers,
    render_chapter: RenderChapter,
    focus_mode_action: Rc<dyn Fn()>,
) -> ReaderInteractionHandlers {
    let book = Rc::clone(&runtime.book);
    let object_urls = Rc::clone(&runtime.object_urls);
    let current_generation = Rc::clone(&runtime.current_generation);
    let continuous_chain = Rc::clone(&runtime.continuous_chain);
    let position_key_state = Rc::clone(&runtime.position_key_state);
    let current_fragment = Rc::clone(&runtime.current_fragment);
    let history_state = Rc::clone(&runtime.history);
    let applying_position = Rc::clone(&runtime.applying_position);
    let last_apply_time = Rc::clone(&runtime.last_apply_time);
    let scroll_save_slot = Rc::clone(&runtime.scroll_save_slot);
    let ReaderSignals {
        current,
        set_current,
        set_progress,
        chapters,
        set_status,
        continuous_scroll,
        tap_zones_enabled,
        downscale_images,
        jpeg_quality,
        vertical,
        ..
    } = *signals;

    let on_content_click: Rc<dyn Fn(web_sys::MouseEvent)> = {
        let book = Rc::clone(&book);
        let navigate_to = Rc::clone(&history.navigate_to);
        let prev_action = Rc::clone(&navigation.prev_action);
        let next_action = Rc::clone(&navigation.next_action);
        let focus_mode_action = Rc::clone(&focus_mode_action);
        let push_history_entry = Rc::clone(&history.push_history_entry);
        let current_fragment = Rc::clone(&current_fragment);
        let history = Rc::clone(&history_state);
        let position_key = Rc::clone(&position_key_state);
        Rc::new(move |event: web_sys::MouseEvent| {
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
                        push_history_entry(
                            current.get_untracked(),
                            Some(fragment.clone()),
                            0,
                            None,
                        );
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
                                chapter_index: current.get_untracked(),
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
                    book.resolve_chapter_link(current.get_untracked(), href)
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
                if link.chapter_index == current.get_untracked() {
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
            let active = reader_tap_zones_enabled(
                tap_zones_enabled.get_untracked(),
                viewport_width,
                window.navigator().max_touch_points(),
            );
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
        })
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
    let on_scroll: Rc<dyn Fn(web_sys::Event)> = {
        let position_key = Rc::clone(&position_key_state);
        let scroll_save_slot = Rc::clone(&scroll_save_slot);
        let applying_position = Rc::clone(&applying_position);
        let last_apply_time = Rc::clone(&last_apply_time);
        let auto_connect = Rc::clone(&auto_connect_next_chapter);
        let continuous_chain = Rc::clone(&continuous_chain);
        let current_fragment = Rc::clone(&current_fragment);
        Rc::new(move |_event: web_sys::Event| {
            let vertical_mode = vertical.get_untracked();
            let chapter_count = chapters.get_untracked().len();
            let chain_len = continuous_chain.borrow().len();
            if continuous_scroll.get_untracked() && chain_len > 1 {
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
                    current.get_untracked(),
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
            let chapter_index = current.get_untracked();
            let callback = Closure::wrap(Box::new(move || {
                // 章が切り替わった後の遅延保存は書き込まない。
                if current.get_untracked() != chapter_index {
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
        })
    };

    // 縦書き時は通常マウスの縦ホイール（deltaY）を横方向の読み進めへ変換する。
    let on_content_wheel: Rc<dyn Fn(web_sys::WheelEvent)> =
        Rc::new(move |event: web_sys::WheelEvent| {
            if !vertical.get_untracked() {
                return;
            }
            let dx = event.delta_x();
            let dy = event.delta_y();
            if dy == 0.0 || dx != 0.0 {
                return;
            }
            event.prevent_default();
            let Some(document) = web_sys::window().and_then(|window| window.document()) else {
                return;
            };
            let Ok(Some(element)) = document.query_selector(".reader-content") else {
                return;
            };
            let delta_y = match event.delta_mode() {
                web_sys::WheelEvent::DOM_DELTA_LINE => dy * 16.0,
                web_sys::WheelEvent::DOM_DELTA_PAGE => {
                    dy * f64::from(element.client_height().max(1))
                }
                _ => dy,
            };
            let next = vertical_wheel_scroll_left(
                element.scroll_left(),
                delta_y,
                element.scroll_width(),
                element.client_width(),
            );
            element.set_scroll_left(next);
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

    ReaderInteractionHandlers {
        on_content_click,
        on_scroll,
        on_content_wheel,
        disable_continuous_mode,
    }
}
