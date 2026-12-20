//! Reader の表示設定・データ管理・キーボードショートカット。

use std::rc::Rc;

use leptos::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::{JsFuture, spawn_local};

use crate::errors::SETTINGS_PRESERVED_MESSAGE;
use crate::reader_continuous::continuous_scroll_snapshot;
use crate::reader_progress::current_reading_progress;
use crate::reader_search::{activate_reader_search_hit, wrapped_search_hit_index};
use crate::reader_settings::{
    DEFAULT_FONT_SCALE, DEFAULT_LINE_HEIGHT, DEFAULT_READER_FONT_FAMILY, DEFAULT_READER_WIDTH,
    FONT_SCALES, LINE_HEIGHTS, ReaderSettings, parse_reader_font_family, parse_reader_width,
    save_settings, system_prefers_dark,
};
use crate::storage::{
    IMPORT_JSON_TOO_LARGE_MESSAGE, clear_reading_positions, export_positions,
    import_json_exceeds_limit, import_positions,
};

use super::reader_history::ReaderHistoryActions;
use super::reader_interaction::ReaderNavigationHandlers;
use super::reader_state::{ReaderRuntime, ReaderSignals};
use crate::storage::RenderChapter;

/// confirm の結果が `Some(true)` のときだけ操作を許可する（fail-closed）。
pub(crate) fn confirmation_allows_action(confirmed: Option<bool>) -> bool {
    confirmed == Some(true)
}

/// 表示設定・データ管理・キーボード操作のハンドラー。
pub(crate) struct ReaderControlsHandlers {
    pub(crate) on_font_smaller: Rc<dyn Fn(web_sys::MouseEvent)>,
    pub(crate) on_font_larger: Rc<dyn Fn(web_sys::MouseEvent)>,
    pub(crate) on_line_spacing: Rc<dyn Fn(web_sys::MouseEvent)>,
    pub(crate) on_toggle_dark: Rc<dyn Fn(web_sys::MouseEvent)>,
    pub(crate) on_dark_auto: Rc<dyn Fn(web_sys::MouseEvent)>,
    pub(crate) on_toggle_sepia: Rc<dyn Fn(web_sys::MouseEvent)>,
    pub(crate) on_toggle_focus_mode: Rc<dyn Fn(web_sys::MouseEvent)>,
    pub(crate) on_focus_mode_exit: Rc<dyn Fn(web_sys::MouseEvent)>,
    pub(crate) on_toggle_vertical: Rc<dyn Fn(web_sys::MouseEvent)>,
    pub(crate) on_toggle_continuous_scroll: Rc<dyn Fn(web_sys::MouseEvent)>,
    pub(crate) on_toggle_tap_zones: Rc<dyn Fn(web_sys::MouseEvent)>,
    pub(crate) on_search_input: Rc<dyn Fn(web_sys::Event)>,
    pub(crate) on_search_prev: Rc<dyn Fn(web_sys::MouseEvent)>,
    pub(crate) on_search_next: Rc<dyn Fn(web_sys::MouseEvent)>,
    pub(crate) on_search_keydown: Rc<dyn Fn(web_sys::KeyboardEvent)>,
    pub(crate) on_font_family_change: Rc<dyn Fn(web_sys::Event)>,
    pub(crate) on_reader_width_change: Rc<dyn Fn(web_sys::Event)>,
    pub(crate) on_swipe_threshold_change: Rc<dyn Fn(web_sys::Event)>,
    pub(crate) on_vertical_scroll_threshold_change: Rc<dyn Fn(web_sys::Event)>,
    pub(crate) on_jpeg_quality_change: Rc<dyn Fn(web_sys::Event)>,
    pub(crate) on_downscale_toggle: Rc<dyn Fn(web_sys::MouseEvent)>,
    pub(crate) on_reset_settings: Rc<dyn Fn(web_sys::MouseEvent)>,
    pub(crate) on_clear_data: Rc<dyn Fn(web_sys::MouseEvent)>,
    pub(crate) on_export: Rc<dyn Fn(web_sys::MouseEvent)>,
    pub(crate) on_import_click: Rc<dyn Fn(web_sys::MouseEvent)>,
    pub(crate) on_import_change: Rc<dyn Fn(web_sys::Event)>,
    pub(crate) help_dialog: NodeRef<leptos::html::Dialog>,
    pub(crate) on_help_click: Rc<dyn Fn(web_sys::MouseEvent)>,
    pub(crate) key_handler: Rc<dyn Fn(web_sys::KeyboardEvent)>,
}

/// 表示設定・データ管理・キーボードのハンドラーを構築する。
pub(crate) fn build_controls_handlers(
    runtime: &ReaderRuntime,
    signals: &ReaderSignals,
    render_chapter: RenderChapter,
    disable_continuous_mode: Rc<dyn Fn()>,
    navigation: &ReaderNavigationHandlers,
    history: &ReaderHistoryActions,
    focus_mode_action: Rc<dyn Fn()>,
) -> ReaderControlsHandlers {
    let continuous_chain = Rc::clone(&runtime.continuous_chain);
    let ReaderSignals {
        font_scale,
        set_font_scale,
        line_height,
        set_line_height,
        dark,
        set_dark,
        follow_system,
        set_follow_system,
        swipe_threshold,
        set_swipe_threshold,
        vertical_scroll_threshold,
        set_vertical_scroll_threshold,
        downscale_images,
        set_downscale_images,
        jpeg_quality,
        set_jpeg_quality,
        font_family,
        set_font_family,
        reader_width,
        set_reader_width,
        sepia,
        set_sepia,
        vertical,
        set_vertical,
        continuous_scroll,
        set_continuous_scroll,
        tap_zones_enabled,
        set_tap_zones_enabled,
        set_system_dark,
        set_status,
        current,
        chapters,
        set_progress,
        focus_mode,
        set_search_query,
        search_total,
        set_search_active,
        search_active,
        ..
    } = *signals;

    let persist_settings: Rc<dyn Fn()> = Rc::new(move || {
        save_settings(&ReaderSettings {
            font_scale: font_scale.get_untracked(),
            line_height: line_height.get_untracked(),
            dark: dark.get_untracked(),
            follow_system: follow_system.get_untracked(),
            swipe_threshold: swipe_threshold.get_untracked(),
            vertical_scroll_threshold: vertical_scroll_threshold.get_untracked(),
            downscale_images: downscale_images.get_untracked(),
            jpeg_quality: jpeg_quality.get_untracked(),
            font_family: font_family.get_untracked(),
            reader_width: reader_width.get_untracked(),
            sepia: sepia.get_untracked(),
            vertical: vertical.get_untracked(),
            continuous_scroll: continuous_scroll.get_untracked(),
            tap_zones_enabled: tap_zones_enabled.get_untracked(),
        });
    });

    let continuous_scroll_action: Rc<dyn Fn()> = {
        let persist = Rc::clone(&persist_settings);
        let disable = Rc::clone(&disable_continuous_mode);
        let continuous_chain = Rc::clone(&continuous_chain);
        Rc::new(move || {
            let next = !continuous_scroll.get_untracked();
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
            set_font_scale.set(font_scale.get_untracked().saturating_sub(1));
            persist();
        })
    };
    let font_larger_action: Rc<dyn Fn()> = {
        let persist = Rc::clone(&persist_settings);
        Rc::new(move || {
            set_font_scale.set(
                font_scale
                    .get_untracked()
                    .saturating_add(1)
                    .min(FONT_SCALES.len().saturating_sub(1)),
            );
            persist();
        })
    };
    let dark_action: Rc<dyn Fn()> = {
        let persist = Rc::clone(&persist_settings);
        Rc::new(move || {
            // 手動で切り替えたら OS 追従は解除する。
            if follow_system.get_untracked() {
                set_follow_system.set(false);
            }
            set_sepia.set(false);
            set_dark.set(!dark.get_untracked());
            persist();
        })
    };
    let dark_auto_action: Rc<dyn Fn()> = {
        let persist = Rc::clone(&persist_settings);
        Rc::new(move || {
            let next = !follow_system.get_untracked();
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
            let next = !sepia.get_untracked();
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
            let next = !vertical.get_untracked();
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
                current.get_untracked(),
                chapters.get_untracked().len(),
                next,
            ));
        })
    };

    let on_font_family_change: Rc<dyn Fn(web_sys::Event)> = {
        let persist = Rc::clone(&persist_settings);
        Rc::new(move |event: web_sys::Event| {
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
        })
    };
    let on_reader_width_change: Rc<dyn Fn(web_sys::Event)> = {
        let persist = Rc::clone(&persist_settings);
        Rc::new(move |event: web_sys::Event| {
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
        })
    };
    let on_swipe_threshold_change: Rc<dyn Fn(web_sys::Event)> = {
        let persist = Rc::clone(&persist_settings);
        Rc::new(move |event: web_sys::Event| {
            let Some(input) = event
                .target()
                .and_then(|target| target.dyn_into::<web_sys::HtmlInputElement>().ok())
            else {
                return;
            };
            let value = input.value().parse::<usize>().unwrap_or(50).clamp(30, 120);
            set_swipe_threshold.set(value);
            persist();
        })
    };
    let on_vertical_scroll_threshold_change: Rc<dyn Fn(web_sys::Event)> = {
        let persist = Rc::clone(&persist_settings);
        Rc::new(move |event: web_sys::Event| {
            let Some(input) = event
                .target()
                .and_then(|target| target.dyn_into::<web_sys::HtmlInputElement>().ok())
            else {
                return;
            };
            let value = input.value().parse::<usize>().unwrap_or(30).clamp(10, 80);
            set_vertical_scroll_threshold.set(value);
            persist();
        })
    };
    let on_font_smaller: Rc<dyn Fn(web_sys::MouseEvent)> = {
        let action = Rc::clone(&font_smaller_action);
        Rc::new(move |_: web_sys::MouseEvent| action())
    };
    let on_font_larger: Rc<dyn Fn(web_sys::MouseEvent)> = {
        let action = Rc::clone(&font_larger_action);
        Rc::new(move |_: web_sys::MouseEvent| action())
    };
    let on_line_spacing: Rc<dyn Fn(web_sys::MouseEvent)> = {
        let persist = Rc::clone(&persist_settings);
        Rc::new(move |_: web_sys::MouseEvent| {
            set_line_height.set((line_height.get_untracked() + 1) % LINE_HEIGHTS.len());
            persist();
        })
    };
    let on_toggle_dark: Rc<dyn Fn(web_sys::MouseEvent)> = {
        let action = Rc::clone(&dark_action);
        Rc::new(move |_: web_sys::MouseEvent| action())
    };
    let on_dark_auto: Rc<dyn Fn(web_sys::MouseEvent)> = {
        let action = Rc::clone(&dark_auto_action);
        Rc::new(move |_: web_sys::MouseEvent| action())
    };
    let on_toggle_sepia: Rc<dyn Fn(web_sys::MouseEvent)> = {
        let action = Rc::clone(&sepia_action);
        Rc::new(move |_: web_sys::MouseEvent| action())
    };
    let on_toggle_focus_mode: Rc<dyn Fn(web_sys::MouseEvent)> = {
        let action = Rc::clone(&focus_mode_action);
        Rc::new(move |_: web_sys::MouseEvent| action())
    };
    let on_focus_mode_exit: Rc<dyn Fn(web_sys::MouseEvent)> = {
        let action = Rc::clone(&focus_mode_action);
        Rc::new(move |_: web_sys::MouseEvent| action())
    };
    let on_toggle_vertical: Rc<dyn Fn(web_sys::MouseEvent)> = {
        let action = Rc::clone(&vertical_action);
        Rc::new(move |_: web_sys::MouseEvent| action())
    };
    let on_toggle_continuous_scroll: Rc<dyn Fn(web_sys::MouseEvent)> = {
        let action = Rc::clone(&continuous_scroll_action);
        Rc::new(move |_: web_sys::MouseEvent| action())
    };
    let on_toggle_tap_zones: Rc<dyn Fn(web_sys::MouseEvent)> = {
        let persist = Rc::clone(&persist_settings);
        Rc::new(move |_: web_sys::MouseEvent| {
            set_tap_zones_enabled.set(!tap_zones_enabled.get_untracked());
            persist();
        })
    };
    let on_search_input: Rc<dyn Fn(web_sys::Event)> = Rc::new(move |event: web_sys::Event| {
        let Some(input) = event
            .target()
            .and_then(|target| target.dyn_into::<web_sys::HtmlInputElement>().ok())
        else {
            return;
        };
        set_search_query.set(input.value());
    });
    let search_navigate: Rc<dyn Fn(bool)> = Rc::new(move |forward| {
        let total = search_total.get_untracked();
        let current = search_active.get_untracked();
        if let Some(next) = wrapped_search_hit_index(current, total, forward) {
            set_search_active.set(Some(next));
            activate_reader_search_hit(next);
        }
    });
    let on_search_prev: Rc<dyn Fn(web_sys::MouseEvent)> = {
        let search_navigate = Rc::clone(&search_navigate);
        Rc::new(move |_: web_sys::MouseEvent| search_navigate(false))
    };
    let on_search_next: Rc<dyn Fn(web_sys::MouseEvent)> = {
        let search_navigate = Rc::clone(&search_navigate);
        Rc::new(move |_: web_sys::MouseEvent| search_navigate(true))
    };
    let on_search_keydown: Rc<dyn Fn(web_sys::KeyboardEvent)> = {
        let search_navigate = Rc::clone(&search_navigate);
        Rc::new(move |event: web_sys::KeyboardEvent| {
            if event.is_composing() || event.key() != "Enter" {
                return;
            }
            event.prevent_default();
            search_navigate(!event.shift_key());
        })
    };
    let on_jpeg_quality_change: Rc<dyn Fn(web_sys::Event)> = {
        let persist = Rc::clone(&persist_settings);
        Rc::new(move |event: web_sys::Event| {
            let Some(input) = event
                .target()
                .and_then(|target| target.dyn_into::<web_sys::HtmlInputElement>().ok())
            else {
                return;
            };
            let value = input.value().parse::<usize>().unwrap_or(85).clamp(50, 100);
            set_jpeg_quality.set(value);
            persist();
        })
    };
    let on_downscale_toggle: Rc<dyn Fn(web_sys::MouseEvent)> = {
        let persist = Rc::clone(&persist_settings);
        Rc::new(move |_: web_sys::MouseEvent| {
            set_downscale_images.set(!downscale_images.get_untracked());
            persist();
        })
    };
    let on_reset_settings: Rc<dyn Fn(web_sys::MouseEvent)> = {
        let disable_continuous = Rc::clone(&disable_continuous_mode);
        Rc::new(move |_: web_sys::MouseEvent| {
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
            set_tap_zones_enabled.set(false);
            // 失敗時は report_save_failure のリスナーが status を更新済みなので
            // 成功文言で上書きしない（ADR-0165）。
            if save_settings(&ReaderSettings::default()) {
                set_status.set("表示設定をリセットしました。".to_string());
            }
        })
    };
    let on_clear_data: Rc<dyn Fn(web_sys::MouseEvent)> = Rc::new(move |_: web_sys::MouseEvent| {
        // confirm が使える環境ではキャンセルを尊重する。window が無い / confirm が
        // 例外を投げる環境では None となり、削除を実行しない（fail-closed）。
        let confirmed = (|| {
            web_sys::window()?
                    .confirm_with_message(
                        "保存済みの読書位置をすべて削除します。この操作は取り消せず、元に戻せません。続けますか？",
                    )
                    .ok()
        })();
        if !confirmation_allows_action(confirmed) {
            return;
        }
        let (removed, failed) = clear_reading_positions();
        if failed {
            // 保存失敗通知がリスナー経由で status に反映済みなので上書きしない。
            return;
        }
        set_status.set(format!("保存済みの読書位置を {removed} 件削除しました。"));
    });
    let on_export: Rc<dyn Fn(web_sys::MouseEvent)> = Rc::new(move |_: web_sys::MouseEvent| {
        let exported = export_positions();
        if exported == 0 {
            set_status.set("エクスポートする読書位置がありません。".to_string());
        } else {
            set_status.set(format!("読書位置を {exported} 件エクスポートしました。"));
        }
    });
    let on_import_click: Rc<dyn Fn(web_sys::MouseEvent)> =
        Rc::new(move |_: web_sys::MouseEvent| {
            if let Some(window) = web_sys::window()
                && let Some(document) = window.document()
                && let Ok(Some(element)) = document.query_selector("#reader-import-file")
                && let Ok(input) = element.dyn_into::<web_sys::HtmlInputElement>()
            {
                input.click();
            }
        });
    let on_import_change: Rc<dyn Fn(web_sys::Event)> = Rc::new(move |event: web_sys::Event| {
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
        // 例外を投げる環境では None となり、取り込みを実行しない（fail-closed）。
        let confirmed = (|| {
            web_sys::window()?
                    .confirm_with_message(
                        "バックアップを取り込みます。現在の読書位置を上書きする場合があります。上書きしたデータは元に戻せません。続けますか？",
                    )
                    .ok()
        })();
        if !confirmation_allows_action(confirmed) {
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
    });

    // キーボード操作。フォーカスが入力欄にあるときは無視する。
    // ショートカット一覧ダイアログ（? キーとボタンから開く）。
    let help_dialog: NodeRef<leptos::html::Dialog> = NodeRef::new();
    let open_help = move || {
        if let Some(dialog) = help_dialog.get() {
            let _ = dialog.show_modal();
        }
    };
    let on_help_click: Rc<dyn Fn(web_sys::MouseEvent)> = {
        let open = open_help;
        Rc::new(move |_: web_sys::MouseEvent| open())
    };
    let key_handler: Rc<dyn Fn(web_sys::KeyboardEvent)> = {
        let prev_action = Rc::clone(&navigation.prev_action);
        let next_action = Rc::clone(&navigation.next_action);
        let back_action = Rc::clone(&history.back_action);
        let forward_action = Rc::clone(&history.forward_action);
        let font_smaller_action = Rc::clone(&font_smaller_action);
        let font_larger_action = Rc::clone(&font_larger_action);
        let dark_action = Rc::clone(&dark_action);
        let focus_mode_action = Rc::clone(&focus_mode_action);
        Rc::new(move |event: web_sys::KeyboardEvent| {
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
                "Escape" if focus_mode.get_untracked() => {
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
        })
    };

    ReaderControlsHandlers {
        on_font_smaller,
        on_font_larger,
        on_line_spacing,
        on_toggle_dark,
        on_dark_auto,
        on_toggle_sepia,
        on_toggle_focus_mode,
        on_focus_mode_exit,
        on_toggle_vertical,
        on_toggle_continuous_scroll,
        on_toggle_tap_zones,
        on_search_input,
        on_search_prev,
        on_search_next,
        on_search_keydown,
        on_font_family_change,
        on_reader_width_change,
        on_swipe_threshold_change,
        on_vertical_scroll_threshold_change,
        on_jpeg_quality_change,
        on_downscale_toggle,
        on_reset_settings,
        on_clear_data,
        on_export,
        on_import_click,
        on_import_change,
        help_dialog,
        on_help_click,
        key_handler,
    }
}

#[cfg(test)]
mod confirmation_tests {
    use super::confirmation_allows_action;

    #[test]
    fn confirmation_is_fail_closed_without_explicit_true() {
        assert!(confirmation_allows_action(Some(true)));
        assert!(!confirmation_allows_action(Some(false)));
        assert!(!confirmation_allows_action(None));
    }
}
