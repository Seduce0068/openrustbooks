//! pages module (split from web/src/lib.rs).

// Shared crate-level imports used by this module.
use crate::bookshelf::Bookshelf;
use crate::converter::WebNovelConverter;
use crate::editor::{Editor, is_placeholder_doc_id};
use crate::file_tree::{FileTree, is_uuid_id};
use crate::reader::Reader;
use crate::settings::SettingsForm;
use leptos::prelude::*;
use leptos_router::hooks::use_params_map;
use openrustbooks_core::wasm::render_markdown_wasm;
use wasm_bindgen::prelude::*;

/// Web Install API が使えるブラウザでのみ表示するインストールボタン（REQ-011）。
///
/// `navigator.install()` は Progressive Enhancement であり、Safari を含む
/// 非対応ブラウザではボタンを hidden にする。その場合は About の固定文言で
/// 「共有 → ホーム画面に追加」を案内する（modern-web-guidance: install-web-app）。
pub(crate) const INSTALL_SUCCESS_MESSAGE: &str =
    "インストールが完了しました（または既にインストール済みです）。";
pub(crate) const INSTALL_ERROR_MESSAGE: &str = "インストールを開始できませんでした。";
pub(crate) const IOS_INSTALL_GUIDE: &str =
    "iOS は Safari の「共有」→「ホーム画面に追加」でインストールします。";

/// `typeof Navigator.prototype.install === "function"` と同じ判定を Rust 側で行う。
pub(crate) fn supports_web_install() -> bool {
    let Some(window) = web_sys::window() else {
        return false;
    };
    let Ok(navigator_ctor) = js_sys::Reflect::get(&window, &JsValue::from_str("Navigator")) else {
        return false;
    };
    let Ok(prototype) = js_sys::Reflect::get(&navigator_ctor, &JsValue::from_str("prototype"))
    else {
        return false;
    };
    matches!(
        js_sys::Reflect::get(&prototype, &JsValue::from_str("install")),
        Ok(value) if value.is_function()
    )
}

#[component]
pub(crate) fn InstallAppButton() -> impl IntoView {
    let supported = supports_web_install();
    let (status, set_status) = signal(String::new());

    view! {
        <div class="pwa-install">
            <button
                id="pwa-install"
                class="btn btn-primary"
                type="button"
                hidden=!supported
                on:click=move |_| {
                    let Some(window) = web_sys::window() else {
                        return;
                    };
                    let navigator = window.navigator();
                    let Ok(install) = js_sys::Reflect::get(&navigator, &JsValue::from_str("install"))
                    else {
                        return;
                    };
                    let Ok(function) = install.dyn_into::<js_sys::Function>() else {
                        return;
                    };
                    // ユーザー操作の最中に呼ばないと transient user activation を失う。
                    match function.call0(&navigator) {
                        Ok(value) => {
                            if let Ok(promise) = value.dyn_into::<js_sys::Promise>() {
                                let future = wasm_bindgen_futures::JsFuture::from(promise);
                                wasm_bindgen_futures::spawn_local(async move {
                                    match future.await {
                                        Ok(_) => {
                                            set_status.set(INSTALL_SUCCESS_MESSAGE.to_string());
                                        }
                                        Err(_) => {
                                            set_status.set(INSTALL_ERROR_MESSAGE.to_string());
                                        }
                                    }
                                });
                            }
                        }
                        Err(_) => set_status.set(INSTALL_ERROR_MESSAGE.to_string()),
                    }
                }
            >
                "このアプリをインストール"
            </button>
            <p class="pwa-install-status" role="status" aria-live="polite">{move || status.get()}</p>
        </div>
    }
}
/// Home page - document browser
#[component]
pub(crate) fn HomePage() -> impl IntoView {
    view! {
        <div class="app home-page">
            <header class="app-header">
                <h1>"openrustbooks"</h1>
                <nav aria-label="メインナビゲーション">
                    <a href="/reader/sample" title="サンプル文書をリーダーで開く" aria-label="サンプル文書をリーダーで開く">"リーダー（サンプル）"</a>
                    <a href="/editor/sample" title="サンプル文書をエディターで編集" aria-label="サンプル文書をエディターで編集">"エディター（サンプル）"</a>
                    <a href="/settings" title="設定を開く" aria-label="設定を開く">"設定"</a>
                    <a href="/about" title="このアプリについて表示" aria-label="このアプリについて表示">"このアプリについて"</a>
                </nav>
            </header>
            <main id="main-content" class="app-main" tabindex="-1">
                <InstallAppButton/>
                <Bookshelf/>
                <WebNovelConverter/>
                <section class="document-browser">
                    <h2>"文書"</h2>
                    <div class="toolbar">
                        <button
                            class="btn btn-primary"
                            disabled=true
                            title="新規ファイル（この初版では利用できません）"
                            aria-label="新規ファイル（この初版では利用できません）"
                        >
                            "新規ファイル"
                        </button>
                        <button
                            class="btn btn-secondary"
                            disabled=true
                            title="フォルダーを開く（この初版では利用できません）"
                            aria-label="フォルダーを開く（この初版では利用できません）"
                        >
                            "フォルダーを開く"
                        </button>
                        <button
                            class="btn btn-secondary"
                            disabled=true
                            title="ファイルを開く（この初版では利用できません）"
                            aria-label="ファイルを開く（この初版では利用できません）"
                        >
                            "ファイルを開く"
                        </button>
                    </div>
                    <div class="file-tree">
                        <FileTree/>
                    </div>
                </section>
            </main>
        </div>
    }
}

/// Extract the `id` path parameter of the current route.
pub(crate) fn route_doc_id() -> Signal<String> {
    let params = use_params_map();
    Signal::derive(move || params.get().get("id").unwrap_or_default())
}

/// Editor page
#[component]
pub(crate) fn EditorPage() -> impl IntoView {
    let doc_id = route_doc_id();

    view! {
        <div class="app editor-page">
            <header class="app-header">
                <h1>"Editor: " {move || {
                    let id = doc_id.get();
                    if is_placeholder_doc_id(&id) || is_uuid_id(&id) { id } else { "invalid".to_string() }
                }}</h1>
                <nav>
                    <a href="/" title="ホームへ戻る" aria-label="ホームへ戻る">"← ホーム"</a>
                </nav>
            </header>
            <main id="main-content" class="app-main" tabindex="-1">
                <Editor doc_id=doc_id/>
            </main>
        </div>
    }
}

/// Reader page
#[component]
pub(crate) fn ReaderPage() -> impl IntoView {
    let doc_id = route_doc_id();

    view! {
        <div class="app reader-page">
            <header class="app-header">
                <h1>"Reader: " {move || doc_id.get()}</h1>
                <nav>
                    <a href="/" title="ホームへ戻る" aria-label="ホームへ戻る">"← ホーム"</a>
                </nav>
            </header>
            <main id="main-content" class="app-main" tabindex="-1">
                <Reader doc_id=doc_id/>
            </main>
        </div>
    }
}

/// Settings page
#[component]
pub(crate) fn SettingsPage() -> impl IntoView {
    view! {
        <div class="app settings-page">
            <header class="app-header">
                <h1>"Settings"</h1>
                <nav>
                    <a href="/" title="ホームへ戻る" aria-label="ホームへ戻る">"← ホーム"</a>
                </nav>
            </header>
            <main id="main-content" class="app-main" tabindex="-1">
                <SettingsForm/>
            </main>
        </div>
    }
}

/// About page
#[component]
pub(crate) fn AboutPage() -> impl IntoView {
    let app_update_checking = RwSignal::new(false);
    let app_update_status = RwSignal::new(String::new());
    let app_update_release_url = RwSignal::new(Option::<String>::None);
    let app_update_apk_url = RwSignal::new(Option::<String>::None);
    let app_update_browser_guide = RwSignal::new(false);
    let app_update_browser_only = !crate::app_update::is_tauri_runtime();

    view! {
        <div class="app about-page">
            <header class="app-header">
                <h1>"About"</h1>
                <nav>
                    <a href="/" title="ホームへ戻る" aria-label="ホームへ戻る">"← ホーム"</a>
                </nav>
            </header>
            <main id="main-content" class="app-main" tabindex="-1">
                <div class="about-content">
                    <h2>"openrustbooks"</h2>
                    <p>"Version: " {env!("CARGO_PKG_VERSION")}</p>
                    <p>"Rust で作られた文書リーダー / エディターです"</p>
                    <p>"EPUB reading: available"</p>
                    <p>"TXT / Markdown / PDF / ZIP: planned"</p>
                    <div class="about-app-update">
                        <button
                            id="about-app-update-check"
                            type="button"
                            class="btn btn-secondary"
                            disabled=move || app_update_checking.get()
                            on:click=move |_| {
                                crate::app_update::start_app_update_check(
                                    app_update_checking,
                                    app_update_status,
                                    app_update_release_url,
                                    app_update_apk_url,
                                    app_update_browser_guide,
                                );
                            }
                        >
                            {move || if app_update_checking.get() { "確認中…" } else { "アップデートを確認" }}
                        </button>
                        <p
                            id="about-app-update-status"
                            role="status"
                            aria-live="polite"
                            data-browser-guide=move || if app_update_browser_guide.get() { "true" } else { "false" }
                        >
                            {move || app_update_status.get()}
                        </p>
                        <Show when=move || app_update_browser_only>
                            <p>"ブラウザ単独環境ではアプリ内のアップデート確認は利用できません。GitHub Releases ページで最新版を確認してください。"</p>
                            <p>
                                <a
                                    href=crate::app_update::GITHUB_RELEASES_URL
                                    target="_blank"
                                    rel="noopener noreferrer"
                                >
                                    "GitHub Releases ページを開く"
                                </a>
                            </p>
                        </Show>
                        <Show when=move || !app_update_browser_only && app_update_release_url.get().is_some()>
                            <p>
                                <a
                                    href=move || app_update_release_url.get().unwrap_or_default()
                                    target="_blank"
                                    rel="noopener noreferrer"
                                >
                                    "GitHub Releases ページを開く"
                                </a>
                            </p>
                        </Show>
                        <Show when=move || app_update_apk_url.get().is_some()>
                            <p>
                                <a
                                    href=move || app_update_apk_url.get().unwrap_or_default()
                                    target="_blank"
                                    rel="noopener noreferrer"
                                >
                                    "Android APK をダウンロード"
                                </a>
                            </p>
                        </Show>
                    </div>
                    <p id="about-install-guide">{IOS_INSTALL_GUIDE}</p>
                    <hr/>
                    <p>"Built with: Tauri, Leptos, Rust"</p>
                    <p id="about-license">"License: AGPL-3.0-or-later"</p>
                    <p>
                        <a href="#about-license" title="ライセンス情報へ移動" aria-label="ライセンス情報へ移動">
                            "ライセンス情報を見る"
                        </a>
                        " / "
                        <a
                            href="https://www.gnu.org/licenses/agpl-3.0.html"
                            target="_blank"
                            rel="noopener noreferrer"
                            title="AGPL-3.0 の全文を新しいタブで開く"
                            aria-label="AGPL-3.0 の全文を新しいタブで開く"
                        >
                            "AGPL-3.0 全文"
                        </a>
                    </p>
                </div>
            </main>
        </div>
    }
}
/// Preview component for Markdown
#[component]
pub(crate) fn Preview(
    content: ReadSignal<String>,
    set_content: WriteSignal<String>,
) -> impl IntoView {
    let _ = set_content;
    view! {
        <div class="preview" inner_html=move || render_markdown_wasm(&content.get())/>
    }
}
