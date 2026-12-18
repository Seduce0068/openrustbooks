//! reader module (split from web/src/lib.rs).
//!
//! Reader コンポーネントの構成と、機能別サブモジュール間の配線を担当する。

#[cfg(target_arch = "wasm32")]
use std::rc::Rc;

use leptos::prelude::*;
#[cfg(target_arch = "wasm32")]
use send_wrapper::SendWrapper;
#[cfg(target_arch = "wasm32")]
use serde::Deserialize;

#[cfg(target_arch = "wasm32")]
use crate::converter::take_pending_local_epub;
#[cfg(target_arch = "wasm32")]
use crate::reader_controls::build_controls_handlers;
#[cfg(target_arch = "wasm32")]
use crate::reader_history::{
    build_history_actions, build_history_view_handlers, init_reader_search_effect,
};
#[cfg(target_arch = "wasm32")]
use crate::reader_interaction::{build_interaction_handlers, build_navigation_handlers};
#[cfg(target_arch = "wasm32")]
use crate::reader_load::{build_file_handlers, build_render_chapter};
#[cfg(target_arch = "wasm32")]
use crate::reader_settings::toggled_reader_focus_mode;
#[cfg(target_arch = "wasm32")]
use crate::reader_setup::init_reader_effects;
#[cfg(target_arch = "wasm32")]
use crate::reader_state::{ReaderRuntime, ReaderSignals};
#[cfg(target_arch = "wasm32")]
use crate::reader_view::reader_view;

/// 目次・ランドマーク・ページ一覧の項目。
#[cfg(target_arch = "wasm32")]
#[derive(Deserialize, Clone)]
pub(crate) struct TocEntry {
    pub(crate) title: String,
    pub(crate) href: String,
    pub(crate) fragment: Option<String>,
    pub(crate) depth: usize,
}

/// 章内リンクの解決結果。
#[cfg(target_arch = "wasm32")]
#[derive(Deserialize)]
pub(crate) struct ChapterLink {
    #[serde(rename = "chapterIndex")]
    pub(crate) chapter_index: usize,
    pub(crate) fragment: Option<String>,
}

/// EPUB の表紙画像。
#[cfg(target_arch = "wasm32")]
#[derive(Deserialize)]
pub(crate) struct CoverImage {
    pub(crate) href: String,
    pub(crate) bytes: Vec<u8>,
}

/// Reader component
#[cfg(target_arch = "wasm32")]
#[component]
pub(crate) fn Reader(doc_id: Signal<String>) -> impl IntoView {
    use js_sys::Uint8Array;

    let signals = ReaderSignals::new();
    let runtime = ReaderRuntime::new();
    init_reader_effects(&signals, &runtime);

    let focus_mode_action: Rc<dyn Fn()> = {
        let ReaderSignals {
            focus_mode,
            set_focus_mode,
            ..
        } = signals;
        Rc::new(move || {
            set_focus_mode.set(toggled_reader_focus_mode(focus_mode.get_untracked()));
        })
    };

    let render_chapter = build_render_chapter(&runtime, &signals);
    init_reader_search_effect(&signals);
    let history = build_history_actions(&runtime, &signals, Rc::clone(&render_chapter));
    let file_handlers = build_file_handlers(
        &runtime,
        &signals,
        Rc::clone(&render_chapter),
        Rc::clone(&history.sync_history),
    );

    // ローカル変換パネルの「すぐに開く」から渡された EPUB を一度だけ読み込む。
    if let Some((name, bytes)) = take_pending_local_epub() {
        let parts = js_sys::Array::new();
        parts.push(&Uint8Array::from(bytes.as_slice()));
        match web_sys::File::new_with_u8_array_sequence(parts.as_ref(), &name) {
            Ok(file) => (file_handlers.load_epub_file)(file),
            Err(_) => {
                let ReaderSignals { set_status, .. } = signals;
                set_status.set("EPUB を開けませんでした。".to_string());
            }
        }
    }

    let navigation = build_navigation_handlers(&runtime, &signals, Rc::clone(&history.navigate_to));
    let interaction = build_interaction_handlers(
        &runtime,
        &signals,
        &history,
        &navigation,
        Rc::clone(&render_chapter),
        Rc::clone(&focus_mode_action),
    );
    let controls = build_controls_handlers(
        &runtime,
        &signals,
        Rc::clone(&render_chapter),
        Rc::clone(&interaction.disable_continuous_mode),
        &navigation,
        &history,
        Rc::clone(&focus_mode_action),
    );
    let history_view = build_history_view_handlers(&signals, &history);

    // SPA 再マウント時に、章描画／ファイル切替で生成した object URL を確実に
    // 解放する。on_cleanup は Send + Sync を要求するため、!Send な
    // Rc<RefCell<...>> を SendWrapper で包んでキャプチャする（ADR-0166）。
    // 章再描画・ファイル切替時の revoke は維持し、ここでは残余のみを扱う。
    let key_listener = {
        let key_handler = Rc::clone(&controls.key_handler);
        window_event_listener(leptos::ev::keydown, move |event: web_sys::KeyboardEvent| {
            key_handler(event)
        })
    };
    let cleanup_object_urls = SendWrapper::new(Rc::clone(&runtime.object_urls));
    let cleanup_cover_url_state = SendWrapper::new(Rc::clone(&runtime.cover_url_state));
    on_cleanup(move || {
        key_listener.remove();
        for url in cleanup_object_urls.borrow_mut().drain(..) {
            let _ = web_sys::Url::revoke_object_url(&url);
        }
        if let Some(url) = cleanup_cover_url_state.borrow_mut().take() {
            let _ = web_sys::Url::revoke_object_url(&url);
        }
    });

    reader_view(
        doc_id,
        signals,
        file_handlers,
        history_view,
        navigation,
        interaction,
        controls,
    )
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
