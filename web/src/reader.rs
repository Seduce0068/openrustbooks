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
use crate::reader_load::{ReaderFileInput, build_file_handlers, build_render_chapter};
#[cfg(target_arch = "wasm32")]
use crate::reader_progress::{capture_reader_scroll_snapshot, restore_reader_scroll_snapshot};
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

/// 本文未キャッシュ／0 話の本棚項目からリーダーを開いた際の案内文言。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn bookshelf_reader_guidance(chapter_count: usize) -> &'static str {
    if chapter_count == 0 {
        "この作品は本文が未登録（0 話）です。本棚側からバックアップを再取り込みするか、『EPUB を開く』から EPUB ファイルを選択してください。"
    } else {
        "この作品の本文はこのセッションに未キャッシュです。本棚側から同じバックアップを再取り込みするか、『EPUB を開く』から EPUB ファイルを選択してください。"
    }
}

/// 0 話の EPUB を開いた際の案内文言。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn empty_epub_reader_guidance() -> &'static str {
    "この EPUB には読み込み可能な章がありません（0 話）。本棚側から同じバックアップを再取り込みするか、別の EPUB ファイルを選択してください。"
}

/// リーダー見出しへ表示する作品タイトル。空・空白のみは固定文言へフォールバックする。
pub(crate) fn display_reader_title(title: Option<&str>) -> String {
    title
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("リーダー")
        .to_string()
}

/// 本棚キャッシュにある作品タイトルを解決する。未知の ID は「リーダー」にする。
pub(crate) fn reader_title_for_doc(doc_id: &str) -> String {
    let cached_title = crate::storage_bookshelf::load_bookshelf()
        .into_iter()
        .find(|item| item.id == doc_id)
        .map(|item| item.title);
    display_reader_title(cached_title.as_deref())
}

/// Reader component
#[cfg(target_arch = "wasm32")]
#[component]
pub(crate) fn Reader(doc_id: Signal<String>, set_book_title: WriteSignal<String>) -> impl IntoView {
    use js_sys::Uint8Array;

    let signals = ReaderSignals::new(set_book_title);
    let runtime = ReaderRuntime::new();
    init_reader_effects(&signals, &runtime);

    let focus_mode_action: Rc<dyn Fn()> = {
        let ReaderSignals {
            focus_mode,
            set_focus_mode,
            ..
        } = signals;
        Rc::new(move || {
            let scroll_snapshot = capture_reader_scroll_snapshot();
            set_focus_mode.set(toggled_reader_focus_mode(focus_mode.get_untracked()));
            if let Some(snapshot) = scroll_snapshot {
                restore_reader_scroll_snapshot(snapshot);
            }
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

    // ローカル変換パネルの「すぐに開く」／本棚から渡された EPUB を一度だけ読み込む。
    let initial_doc_id = doc_id.get_untracked();
    if let Some((name, bytes, stable_position_key)) = take_pending_local_epub() {
        let parts = js_sys::Array::new();
        parts.push(&Uint8Array::from(bytes.as_slice()));
        match web_sys::File::new_with_u8_array_sequence(parts.as_ref(), &name) {
            Ok(file) => (file_handlers.load_epub_file)(ReaderFileInput {
                file,
                stable_position_key,
            }),
            Err(_) => {
                let ReaderSignals { set_status, .. } = signals;
                set_status.set("EPUB を開けませんでした。".to_string());
            }
        }
    } else if let Some(shelf_item) = crate::storage_bookshelf::load_bookshelf()
        .into_iter()
        .find(|item| item.id == initial_doc_id)
    {
        let ReaderSignals { set_status, .. } = signals;
        if shelf_item.chapter_count == 0 {
            set_status.set(bookshelf_reader_guidance(0).to_string());
        } else {
            let load_epub_file = Rc::clone(&file_handlers.load_epub_file);
            let filename = shelf_item.filename;
            let stable_position_key = shelf_item.position_key;
            let chapter_count = shelf_item.chapter_count;
            let doc_id_task = initial_doc_id.clone();
            wasm_bindgen_futures::spawn_local(async move {
                match crate::storage_bookshelf::load_bookshelf_epub(&doc_id_task).await {
                    Ok(Some(bytes)) if !bytes.is_empty() => {
                        let name = if filename.trim().is_empty() {
                            format!("{doc_id_task}.epub")
                        } else {
                            filename
                        };
                        let parts = js_sys::Array::new();
                        parts.push(&Uint8Array::from(bytes.as_slice()));
                        match web_sys::File::new_with_u8_array_sequence(parts.as_ref(), &name) {
                            Ok(file) => load_epub_file(ReaderFileInput {
                                file,
                                stable_position_key: Some(stable_position_key),
                            }),
                            Err(_) => {
                                set_status.set("EPUB を開けませんでした。".to_string());
                            }
                        }
                    }
                    Ok(_) => {
                        set_status.set(bookshelf_reader_guidance(chapter_count).to_string());
                    }
                    Err(err) => {
                        set_status.set(format!(
                            "{} リーダー画面で EPUB ファイルを選択してください。",
                            err.user_message()
                        ));
                    }
                }
            });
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
pub(crate) fn Reader(doc_id: Signal<String>, set_book_title: WriteSignal<String>) -> impl IntoView {
    let _ = set_book_title;
    view! {
        <div class="reader-container" data-doc-id=move || doc_id.get()>
            <p>"EPUB reading is available in the browser build."</p>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::{
        bookshelf_reader_guidance, display_reader_title, empty_epub_reader_guidance,
        reader_title_for_doc,
    };

    #[test]
    fn bookshelf_reader_guidance_explains_reimport_or_epub_selection() {
        let zero = bookshelf_reader_guidance(0);
        assert!(zero.contains("0 話"));
        assert!(zero.contains("再取り込み"));
        assert!(zero.contains("EPUB"));

        let uncached = bookshelf_reader_guidance(3);
        assert!(uncached.contains("未キャッシュ"));
        assert!(uncached.contains("再取り込み"));
        assert!(uncached.contains("EPUB"));
    }

    #[test]
    fn empty_epub_reader_guidance_explains_zero_chapters_and_reimport() {
        let message = empty_epub_reader_guidance();
        assert!(message.contains("0 話"));
        assert!(message.contains("再取り込み"));
        assert!(message.contains("EPUB"));
    }

    #[test]
    fn display_reader_title_uses_fallback_only_for_blank_titles() {
        assert_eq!(display_reader_title(Some("合成作品")), "合成作品");
        assert_eq!(display_reader_title(Some("  合成作品  ")), "合成作品");
        assert_eq!(display_reader_title(Some("   ")), "リーダー");
        assert_eq!(display_reader_title(None), "リーダー");
    }

    #[test]
    fn reader_title_for_doc_returns_fallback_for_unknown_id() {
        assert_eq!(reader_title_for_doc("wnr-synthetic-unknown"), "リーダー");
    }
}
