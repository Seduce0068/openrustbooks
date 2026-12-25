//! openrustbooks-web: Web application (Wasm) for openrustbooks.
//!
//! This crate compiles to WebAssembly and provides the browser-based
//! version of the application using Leptos.

use leptos::prelude::*;
use leptos_router::components::{Route, Router, Routes};
use leptos_router::path;
use openrustbooks_core::init;
use wasm_bindgen::prelude::*;

mod ai;
mod app_update;
mod bookshelf;
mod config;
mod converter;
mod editor;
#[cfg(any(target_arch = "wasm32", test))]
mod epub_store;
mod errors;
mod file_tree;
mod pages;
mod reader;
mod reader_continuous;
#[cfg(target_arch = "wasm32")]
mod reader_controls;
#[cfg(target_arch = "wasm32")]
mod reader_history;
mod reader_images;
#[cfg(target_arch = "wasm32")]
mod reader_interaction;
#[cfg(target_arch = "wasm32")]
mod reader_load;
mod reader_navigation;
mod reader_progress;
mod reader_search;
mod reader_settings;
#[cfg(target_arch = "wasm32")]
mod reader_setup;
#[cfg(target_arch = "wasm32")]
mod reader_state;
mod reader_tap;
#[cfg(target_arch = "wasm32")]
mod reader_view;
mod settings;
#[cfg(any(target_arch = "wasm32", test))]
mod share_target;
mod storage;
mod storage_bookshelf;
#[cfg(any(target_arch = "wasm32", test))]
mod storage_history;
#[cfg(any(target_arch = "wasm32", test))]
mod storage_import_validation;
#[cfg(test)]
mod storage_tests;
mod web_novel_schedule;

use pages::{AboutPage, EditorPage, HomePage, ReaderPage, SettingsPage};

/// E2E の起動診断用に Wasm の実行段階へタイムスタンプを付ける。
/// wasm-bindgen の init() が完了したか、Leptos のマウントまで進んだかを
/// ブラウザ側から判別できるようにする（本番の挙動には影響しない）。
#[cfg(target_arch = "wasm32")]
fn mark_boot_stage(name: &str) {
    if let Some(window) = web_sys::window() {
        let _ = js_sys::Reflect::set(
            &window,
            &JsValue::from_str(name),
            &JsValue::from_f64(js_sys::Date::now()),
        );
    }
}

// Initialize panic hook and tracing for Wasm
#[wasm_bindgen(start)]
pub fn main() {
    init();
    leptos::logging::log!("openrustbooks-web starting...");
    #[cfg(target_arch = "wasm32")]
    mark_boot_stage("__orbRustStartedAt");

    // Mount the Leptos app
    mount_to_body(|| view! { <App/> });

    #[cfg(target_arch = "wasm32")]
    mark_boot_stage("__orbRustMountedAt");
    leptos::logging::log!("openrustbooks-web mounted");
}

/// Main application component
#[component]
fn App() -> impl IntoView {
    #[cfg(target_arch = "wasm32")]
    {
        reader_settings::apply_saved_theme_classes();
        provide_context(share_target::SharedUrlInbox::new());
    }

    view! {
        <a class="skip-link" href="#main-content">"メインコンテンツへスキップ"</a>
        <Router>
            <AppRoutes/>
        </Router>
    }
}

/// Router 配下で共有 URL ブリッジを初期化してルートを描画する。
#[component]
fn AppRoutes() -> impl IntoView {
    #[cfg(target_arch = "wasm32")]
    share_target::setup_share_target_bridge();

    view! {
            <Routes fallback=|| view! { <p class="not-found">"ページが見つかりません"</p> }>
                <Route path=path!("/") view=HomePage/>
                <Route path=path!("/editor/:id") view=EditorPage/>
                <Route path=path!("/reader/:id") view=ReaderPage/>
                <Route path=path!("/settings") view=SettingsPage/>
                <Route path=path!("/about") view=AboutPage/>
            </Routes>
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests_snapshots;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod ui_snapshot;
