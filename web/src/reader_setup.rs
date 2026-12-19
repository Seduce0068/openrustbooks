//! Reader の初期 Effect と DOM イベントリスナー登録。

use leptos::prelude::*;
use send_wrapper::SendWrapper;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

use crate::errors::{
    SAVE_ERROR_MESSAGE, SaveErrorTarget, position_prune_status, take_position_prune_notice,
};
use crate::reader_images::{IMAGE_ERROR_ATTRIBUTE, find_large_image, is_current_render_image};
use crate::reader_settings::{apply_dark_class, apply_sepia_class, system_prefers_dark};

use super::reader_state::{ReaderRuntime, ReaderSignals};

/// Reader マウント時に必要な Effect とイベントリスナーを登録する。
pub(crate) fn init_reader_effects(signals: &ReaderSignals, runtime: &ReaderRuntime) {
    let ReaderSignals {
        set_status,
        set_system_dark,
        effective_dark,
        sepia,
        ..
    } = *signals;

    // ダーク／セピア表示をアプリ全体（<html>）へ反映する。
    Effect::new(move |_| {
        let dark_now = effective_dark.get();
        let sepia_now = sepia.get();
        apply_dark_class(dark_now);
        apply_sepia_class(sepia_now, dark_now);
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
    {
        let slot = SendWrapper::new(runtime.scroll_save_slot.clone());
        on_cleanup(move || {
            if let Some(window) = web_sys::window()
                && let Some((handle, _)) = (**slot).borrow_mut().take()
            {
                window.clear_timeout_with_handle(handle);
            }
        });
    }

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

    // 壊れた画像は complete() が true のまま自然幅 0 になり、位置復元が
    // 上限（2 秒）まで待たされる。error はバブルしないため document で
    // キャプチャし、現在の描画の画像にだけ失敗の印を付ける（ADR-0225）。
    if let Some(window) = web_sys::window()
        && let Some(document) = window.document()
    {
        let error_generation = runtime.current_generation.clone();
        let error_chapter = runtime.current_chapter.clone();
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
}
