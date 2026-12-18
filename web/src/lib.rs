//! openrustbooks-web: Web application (Wasm) for openrustbooks.
//!
//! This crate compiles to WebAssembly and provides the browser-based
//! version of the application using Leptos.

use leptos::prelude::*;
use leptos_router::components::{Route, Router, Routes};
use leptos_router::hooks::{use_navigate, use_params_map};
use leptos_router::path;
#[cfg(target_arch = "wasm32")]
use openrustbooks_core::WasmEpubBook;
use openrustbooks_core::init;
#[cfg(target_arch = "wasm32")]
use openrustbooks_core::sanitize::sanitize_epub_html;
use openrustbooks_core::wasm::render_markdown_wasm;
#[cfg(target_arch = "wasm32")]
use openrustbooks_core::wasm::sanitize_svg_wasm;
// Leptos の非公開 re-export ではなく、直接依存の send_wrapper クレートを使う（ADR-0166 / TD-M07）。
use send_wrapper::SendWrapper;
use wasm_bindgen::prelude::*;
// インポート JSON の構造制限は Value を組み立てずにストリーミングで走査する。
// wasm32 とネイティブの単体テストの両方で使うため、宣言側も同じ条件でゲートする。
#[cfg(any(target_arch = "wasm32", test))]
use serde::de::DeserializeSeed;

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
    view! {
        <Router>
            <Routes fallback=|| view! { <p class="not-found">"ページが見つかりません"</p> }>
                <Route path=path!("/") view=HomePage/>
                <Route path=path!("/editor/:id") view=EditorPage/>
                <Route path=path!("/reader/:id") view=ReaderPage/>
                <Route path=path!("/settings") view=SettingsPage/>
                <Route path=path!("/about") view=AboutPage/>
            </Routes>
        </Router>
    }
}

/// Web Install API が使えるブラウザでのみ表示するインストールボタン（REQ-011）。
///
/// `navigator.install()` は Progressive Enhancement であり、Safari を含む
/// 非対応ブラウザではボタンを hidden にする。その場合は About の固定文言で
/// 「共有 → ホーム画面に追加」を案内する（modern-web-guidance: install-web-app）。
const INSTALL_SUCCESS_MESSAGE: &str =
    "インストールが完了しました（または既にインストール済みです）。";
const INSTALL_ERROR_MESSAGE: &str = "インストールを開始できませんでした。";
const IOS_INSTALL_GUIDE: &str =
    "iOS は Safari の「共有」→「ホーム画面に追加」でインストールします。";

/// `typeof Navigator.prototype.install === "function"` と同じ判定を Rust 側で行う。
fn supports_web_install() -> bool {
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
fn InstallAppButton() -> impl IntoView {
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

/// ローカル変換パネルが生成する EPUB のダウンロード名を安全化する。
fn web_novel_filename(title: &str) -> String {
    let mut name = String::new();
    for (index, ch) in title.trim().chars().enumerate() {
        if index >= 80 {
            break;
        }
        let safe = if ch.is_control()
            || matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
        {
            '_'
        } else {
            ch
        };
        name.push(safe);
    }
    let trimmed = name.trim().trim_matches('.').trim();
    if trimmed.is_empty() {
        "local-novel.epub".to_string()
    } else {
        format!("{trimmed}.epub")
    }
}

/// JS イベント対象（input / textarea）の現在値を取り出す。
fn event_input_value(event: &web_sys::Event) -> String {
    event
        .target()
        .and_then(|target| {
            js_sys::Reflect::get(&target, &JsValue::from_str("value"))
                .ok()
                .and_then(|value| value.as_string())
        })
        .unwrap_or_default()
}

#[cfg(target_arch = "wasm32")]
fn build_local_epub(
    title: &str,
    author: &str,
    chapter_title: &str,
    body_text: &str,
    vertical: bool,
    auto_split: bool,
) -> Result<Vec<u8>, String> {
    openrustbooks_core::wasm::build_web_novel_epub3_auto_chapters_wasm(
        title,
        author,
        chapter_title,
        body_text,
        vertical,
        auto_split,
    )
    .map_err(|error| {
        error
            .as_string()
            .unwrap_or_else(|| "EPUB3 の生成に失敗しました".to_string())
    })
}

#[cfg(not(target_arch = "wasm32"))]
fn build_local_epub(
    title: &str,
    author: &str,
    chapter_title: &str,
    body_text: &str,
    vertical: bool,
    auto_split: bool,
) -> Result<Vec<u8>, String> {
    let _ = (
        title,
        author,
        chapter_title,
        body_text,
        vertical,
        auto_split,
    );
    Err("この環境では EPUB3 を生成できません".to_string())
}

fn local_file_import_text(filename: &str, raw: &str) -> String {
    let lower = filename.to_ascii_lowercase();
    if lower.ends_with(".html") || lower.ends_with(".htm") {
        openrustbooks_core::extract_text_from_local_html(raw)
    } else {
        raw.to_string()
    }
}

fn local_file_title(filename: &str) -> String {
    let base = filename.rsplit(['/', '\\']).next().unwrap_or(filename);
    let stem = base.rsplit_once('.').map_or(base, |(stem, _)| stem);
    stem.trim().to_string()
}

#[cfg(target_arch = "wasm32")]
fn read_selected_local_file(event: &web_sys::Event, callback: impl Fn(String, String) + 'static) {
    use wasm_bindgen::JsCast;
    use wasm_bindgen::closure::Closure;
    let callback: std::rc::Rc<dyn Fn(String, String)> = std::rc::Rc::new(callback);
    let input = event
        .target()
        .and_then(|target| target.dyn_into::<web_sys::HtmlInputElement>().ok());
    let Some(file) = input
        .and_then(|input| input.files())
        .and_then(|list| list.item(0))
    else {
        return;
    };
    let filename = file.name();
    let Ok(reader) = web_sys::FileReader::new() else {
        callback(filename, String::new());
        return;
    };
    let reader_for_load = reader.clone();
    let name_for_load = filename.clone();
    let callback_for_load = std::rc::Rc::clone(&callback);
    let onload = Closure::<dyn FnMut()>::new(move || {
        let raw = reader_for_load
            .result()
            .ok()
            .and_then(|value| value.as_string())
            .unwrap_or_default();
        callback_for_load(name_for_load.clone(), raw);
    });
    reader.set_onload(Some(onload.as_ref().unchecked_ref()));
    onload.forget();
    if reader.read_as_text(&file).is_err() {
        callback(filename, String::new());
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn read_selected_local_file(_event: &web_sys::Event, _callback: impl Fn(String, String) + 'static) {
}

#[cfg(target_arch = "wasm32")]
fn download_local_epub(filename: &str, bytes: &[u8]) -> bool {
    use wasm_bindgen::JsCast;
    use wasm_bindgen::closure::Closure;
    let Some(window) = web_sys::window() else {
        return false;
    };
    let parts = js_sys::Array::new();
    parts.push(&js_sys::Uint8Array::from(bytes));
    let options = web_sys::BlobPropertyBag::new();
    options.set_type("application/epub+zip");
    let Ok(blob) = web_sys::Blob::new_with_u8_array_sequence_and_options(parts.as_ref(), &options)
    else {
        return false;
    };
    let Ok(url) = web_sys::Url::create_object_url_with_blob(&blob) else {
        return false;
    };
    let Some(document) = window.document() else {
        let _ = web_sys::Url::revoke_object_url(&url);
        return false;
    };
    let Ok(anchor) = document.create_element("a") else {
        let _ = web_sys::Url::revoke_object_url(&url);
        return false;
    };
    let _ = anchor.set_attribute("href", &url);
    let _ = anchor.set_attribute("download", filename);
    if let Some(element) = anchor.dyn_ref::<web_sys::HtmlElement>() {
        element.click();
    }
    let url_for_cleanup = url.clone();
    let callback = Closure::once_into_js(move || {
        let _ = web_sys::Url::revoke_object_url(&url_for_cleanup);
    });
    let _ = window
        .set_timeout_with_callback_and_timeout_and_arguments_0(callback.unchecked_ref(), 1000);
    true
}

#[cfg(not(target_arch = "wasm32"))]
fn download_local_epub(filename: &str, bytes: &[u8]) -> bool {
    let _ = (filename, bytes);
    false
}

#[cfg(target_arch = "wasm32")]
thread_local! {
    static PENDING_LOCAL_EPUB: std::cell::RefCell<Option<(String, Vec<u8>)>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(target_arch = "wasm32")]
fn set_pending_local_epub(name: String, bytes: Vec<u8>) {
    PENDING_LOCAL_EPUB.with(|slot| {
        *slot.borrow_mut() = Some((name, bytes));
    });
}

#[cfg(target_arch = "wasm32")]
fn take_pending_local_epub() -> Option<(String, Vec<u8>)> {
    PENDING_LOCAL_EPUB.with(|slot| slot.borrow_mut().take())
}

#[cfg(not(target_arch = "wasm32"))]
fn set_pending_local_epub(_name: String, _bytes: Vec<u8>) {}

const WEB_NOVEL_READY_MESSAGE: &str =
    "EPUB3 を生成しました（ダウンロードまたは「すぐに開く」を選べます）。";
const WEB_NOVEL_ERROR_PREFIX: &str = "EPUB3 を生成できませんでした: ";
const WEB_NOVEL_DOWNLOADED_MESSAGE: &str = "EPUB3 のダウンロードを開始しました。";
const WEB_NOVEL_DOWNLOAD_ERROR: &str = "EPUB3 をダウンロードできませんでした。";

/// テキスト貼り付けからローカル EPUB3 を生成し、ダウンロード／即開くを行うパネル。
///
/// 外部通信・外部フォント参照は一切行わない（ADR-0371）。
#[component]
fn WebNovelConverter() -> impl IntoView {
    let navigate = use_navigate();
    let (title, set_title) = signal(String::new());
    let (author, set_author) = signal(String::new());
    let (chapter_title, set_chapter_title) = signal(String::new());
    let (body, set_body) = signal(String::new());
    let (vertical, set_vertical) = signal(false);
    let (auto_split, set_auto_split) = signal(false);
    let (generated, set_generated) = signal(None::<Vec<u8>>);
    let (generated_name, set_generated_name) = signal(String::new());
    let (status, set_status) = signal(String::new());

    let on_title_input = move |event: web_sys::Event| set_title.set(event_input_value(&event));
    let on_author_input = move |event: web_sys::Event| set_author.set(event_input_value(&event));
    let on_chapter_title_input =
        move |event: web_sys::Event| set_chapter_title.set(event_input_value(&event));
    let on_body_input = move |event: web_sys::Event| set_body.set(event_input_value(&event));
    let on_vertical_change = move |event: web_sys::Event| {
        let checked = event
            .target()
            .and_then(|target| target.dyn_into::<web_sys::HtmlInputElement>().ok())
            .is_some_and(|input| input.checked());
        set_vertical.set(checked);
    };
    let on_auto_split_change = move |event: web_sys::Event| {
        let checked = event
            .target()
            .and_then(|target| target.dyn_into::<web_sys::HtmlInputElement>().ok())
            .is_some_and(|input| input.checked());
        set_auto_split.set(checked);
    };
    let on_file_change = move |event: web_sys::Event| {
        read_selected_local_file(&event, move |filename, raw| {
            let text = local_file_import_text(&filename, &raw);
            set_body.set(text);
            if title.get_untracked().trim().is_empty() {
                let stem = local_file_title(&filename);
                if !stem.is_empty() {
                    set_title.set(stem);
                }
            }
            set_status.set(format!("ローカルファイル「{filename}」を読み込みました。"));
        });
    };
    let on_convert = move |_: web_sys::MouseEvent| match build_local_epub(
        &title.get(),
        &author.get(),
        &chapter_title.get(),
        &body.get(),
        vertical.get(),
        auto_split.get(),
    ) {
        Ok(bytes) => {
            set_generated_name.set(web_novel_filename(&title.get()));
            set_generated.set(Some(bytes));
            set_status.set(WEB_NOVEL_READY_MESSAGE.to_string());
        }
        Err(message) => {
            set_generated.set(None);
            set_generated_name.set(String::new());
            set_status.set(format!("{WEB_NOVEL_ERROR_PREFIX}{message}"));
        }
    };
    let on_download = move |_: web_sys::MouseEvent| {
        let Some(bytes) = generated.get() else {
            return;
        };
        let name = generated_name.get();
        if download_local_epub(&name, &bytes) {
            set_status.set(WEB_NOVEL_DOWNLOADED_MESSAGE.to_string());
        } else {
            set_status.set(WEB_NOVEL_DOWNLOAD_ERROR.to_string());
        }
    };
    let on_open = move |_: web_sys::MouseEvent| {
        let Some(bytes) = generated.get() else {
            return;
        };
        let name = generated_name.get();
        set_pending_local_epub(name, bytes);
        navigate("/reader/local", leptos_router::NavigateOptions::default());
    };

    view! {
        <details id="web-novel-converter" class="web-novel-converter">
            <summary>"ローカル変換（テキスト → EPUB3）"</summary>
            <p class="web-novel-hint">
                "入力したテキストはブラウザ内だけで変換されます（外部通信なし）。青空文庫ルビ記法（例: ｜漢字《かんじ》）は自動変換されます。"
            </p>
            <div class="web-novel-form">
                <label for="web-novel-title">
                    "書名（必須）"
                    <input id="web-novel-title" type="text" placeholder="例: 吾輩は猫である" aria-label="書名" prop:value=move || title.get() on:input=on_title_input />
                </label>
                <label for="web-novel-author">
                    "著者"
                    <input id="web-novel-author" type="text" placeholder="例: 夏目漱石" aria-label="著者" on:input=on_author_input />
                </label>
                <label for="web-novel-chapter-title">
                    "章タイトル（任意）"
                    <input id="web-novel-chapter-title" type="text" placeholder="例: 第一章" aria-label="章タイトル" on:input=on_chapter_title_input />
                </label>
                <label for="web-novel-file">
                    "ローカルファイル（.txt / .html / .htm、外部通信なし）"
                    <input id="web-novel-file" type="file" accept=".txt,.html,.htm,text/plain,text/html" aria-label="ローカルファイルを選択" on:change=on_file_change />
                </label>
                <label for="web-novel-body">
                    "本文（必須）"
                    <textarea id="web-novel-body" rows="8" placeholder="本文を貼り付け（青空文庫ルビ記法に対応）" aria-label="本文" prop:value=move || body.get() on:input=on_body_input></textarea>
                </label>
                <label class="web-novel-checkbox" for="web-novel-auto-split">
                    <input id="web-novel-auto-split" type="checkbox" aria-label="自動章分割" on:change=on_auto_split_change />
                    "自動章分割（第N章 / #・##・プロローグ・エピローグ行で分割）"
                </label>
                <label class="web-novel-checkbox" for="web-novel-vertical">
                    <input id="web-novel-vertical" type="checkbox" aria-label="縦書きで出力" on:change=on_vertical_change />
                    "縦書きで出力"
                </label>
                <div class="web-novel-actions">
                    <button id="web-novel-convert" type="button" class="btn btn-primary" title="入力内容から EPUB3 を生成" aria-label="EPUB3 を生成" on:click=on_convert>"EPUB3 を生成"</button>
                    <button id="web-novel-download" type="button" class="btn btn-secondary" title="生成した EPUB3 をダウンロード" aria-label="EPUB3 をダウンロード" disabled=move || generated.get().is_none() on:click=on_download>"ダウンロード"</button>
                    <button id="web-novel-open" type="button" class="btn btn-secondary" title="生成した EPUB3 をリーダーですぐに開く" aria-label="生成した EPUB3 をすぐに開く" disabled=move || generated.get().is_none() on:click=on_open>"すぐに開く"</button>
                </div>
                <p id="web-novel-status" class="web-novel-status" role="status" aria-live="polite">{move || status.get()}</p>
            </div>
        </details>
    }
}

/// Home page - document browser
#[component]
fn HomePage() -> impl IntoView {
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
            <main class="app-main">
                <InstallAppButton/>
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
fn route_doc_id() -> Signal<String> {
    let params = use_params_map();
    Signal::derive(move || params.get().get("id").unwrap_or_default())
}

/// Editor page
#[component]
fn EditorPage() -> impl IntoView {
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
            <main class="app-main">
                <Editor doc_id=doc_id/>
            </main>
        </div>
    }
}

/// Reader page
#[component]
fn ReaderPage() -> impl IntoView {
    let doc_id = route_doc_id();

    view! {
        <div class="app reader-page">
            <header class="app-header">
                <h1>"Reader: " {move || doc_id.get()}</h1>
                <nav>
                    <a href="/" title="ホームへ戻る" aria-label="ホームへ戻る">"← ホーム"</a>
                </nav>
            </header>
            <main class="app-main">
                <Reader doc_id=doc_id/>
            </main>
        </div>
    }
}

/// Settings page
#[component]
fn SettingsPage() -> impl IntoView {
    view! {
        <div class="app settings-page">
            <header class="app-header">
                <h1>"Settings"</h1>
                <nav>
                    <a href="/" title="ホームへ戻る" aria-label="ホームへ戻る">"← ホーム"</a>
                </nav>
            </header>
            <main class="app-main">
                <SettingsForm/>
            </main>
        </div>
    }
}

/// About page
#[component]
fn AboutPage() -> impl IntoView {
    view! {
        <div class="app about-page">
            <header class="app-header">
                <h1>"About"</h1>
                <nav>
                    <a href="/" title="ホームへ戻る" aria-label="ホームへ戻る">"← ホーム"</a>
                </nav>
            </header>
            <main class="app-main">
                <div class="about-content">
                    <h2>"openrustbooks"</h2>
                    <p>"Version: " {env!("CARGO_PKG_VERSION")}</p>
                    <p>"Rust で作られた文書リーダー / エディターです"</p>
                    <p>"EPUB reading: available"</p>
                    <p>"TXT / Markdown / PDF / ZIP: planned"</p>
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

/// `read_directory` の IPC 境界 DTO。desktop の `FileEntryView` と同じ
/// 6 フィールドだけを持ち、`path` は持たない（ADR-0350）。
///
/// 生 path / path 由来 id を DOM と status へ出さないため、未知フィールドは
/// 受け付けない。DOM へ表示するのは `name` と `is_dir` だけである。
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
struct FileEntryView {
    name: String,
    is_dir: bool,
    size: Option<u64>,
    /// desktop は `chrono::DateTime<Utc>` を RFC3339 文字列で送る。
    modified: Option<String>,
    format: Option<String>,
    mime_type: Option<String>,
}

/// 一覧取得失敗時に status へ出す固定日本語文言。
/// IPC の code / message や path は一切含めない。
const FILE_TREE_LOAD_ERROR_MESSAGE: &str = "ファイル一覧を取得できませんでした";

/// 失敗文言を一箇所へ固定するための helper（unit test からも参照する）。
fn file_tree_error_status_message() -> &'static str {
    FILE_TREE_LOAD_ERROR_MESSAGE
}

/// read_directory の引数を一箇所で組み立てる（path は既定 root の空文字固定）。
fn file_tree_request() -> serde_json::Value {
    serde_json::json!({
        "path": "",
        "options": {
            "include_hidden": false,
            "recursive": false,
            "max_entries": 200,
            "format_filter": null
        }
    })
}

/// `read_directory` を呼び出して mirror へ変換する。
///
/// 引数の `path` は空文字（既定 root）固定。IPC の生エラーは保持せず、
/// 呼び出し側は成否だけを見て固定文言を表示する。
async fn fetch_file_entries() -> Result<Vec<FileEntryView>, CommandError> {
    let args: JsValue =
        serde_wasm_bindgen::to_value(&file_tree_request()).map_err(|_| internal_error())?;
    let value = invoke_update("read_directory", &args).await?;
    serde_wasm_bindgen::from_value(value).map_err(|_| internal_error())
}

/// `open_document` の返り値 mirror。id は desktop が採番した不透明 UUID だけを取り、
/// format / title / size_bytes 等は受け取らない（本文・サイズは status / DOM へ出さない）。
#[derive(serde::Deserialize, Debug, Clone)]
struct OpenedDocumentView {
    id: String,
}

/// 文書を開けなかったときの固定日本語文言。IPC の code / message / path は出さない。
const FILE_TREE_OPEN_ERROR_MESSAGE: &str = "文書を開けませんでした";

/// id が UUID かを判定する。route へ差し込む前に検証し、path 由来の文字列を
/// `/editor/<id>` へ連結しない。
fn is_uuid_id(id: &str) -> bool {
    uuid::Uuid::parse_str(id).is_ok()
}

/// read_directory が返した名前 1 個が論理キーとして安全かを判定する。
/// 絶対パス・`/`・`\\`・`..`・`~`・制御文字を拒否する。
fn is_safe_logical_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains("..")
        && !name.starts_with('~')
        && !name.chars().any(char::is_control)
}

/// root 相対の論理キーを組み立てる。名前セグメントだけを `/` で連結し、
/// 危険なセグメントが 1 つでもあれば `None`（fail-closed）。
fn join_logical_names(parts: &[&str]) -> Option<String> {
    if parts.is_empty() || parts.iter().any(|part| !is_safe_logical_name(part)) {
        return None;
    }
    Some(parts.join("/"))
}

/// FileTree 1 行の論理キー。現在の一覧は既定 root 直下なので名前 1 セグメント。
fn file_tree_logical_key(name: &str) -> Option<String> {
    join_logical_names(&[name])
}

/// `open_document` を論理キーで呼び、成功した DocumentView.id（UUID）を返す。
async fn open_document_by_key(key: &str) -> Result<String, CommandError> {
    let args: JsValue = serde_wasm_bindgen::to_value(&serde_json::json!({ "path": key }))
        .map_err(|_| internal_error())?;
    let value = invoke_update("open_document", &args).await?;
    serde_wasm_bindgen::from_value::<OpenedDocumentView>(value)
        .map(|view| view.id)
        .map_err(|_| internal_error())
}

/// `get_document_content` を呼び、本文文字列だけを返す。
async fn fetch_document_content(id: &str) -> Result<String, CommandError> {
    let args: JsValue = serde_wasm_bindgen::to_value(&serde_json::json!({ "id": id }))
        .map_err(|_| internal_error())?;
    let value = invoke_update("get_document_content", &args).await?;
    serde_wasm_bindgen::from_value(value).map_err(|_| internal_error())
}

/// File tree component
///
/// `read_directory` の実 IPC 結果を mirror 経由で受け取り、`name` と
/// `is_dir` だけを DOM へ表示する。取得失敗時は固定文言を status へ出し、
/// 従来のプレースホルダへ戻す（生 path / path 由来 id は出さない）。
#[component]
fn FileTree() -> impl IntoView {
    let navigate = use_navigate();
    let entries = RwSignal::new(Vec::<FileEntryView>::new());
    let failed = RwSignal::new(false);
    let status = RwSignal::new(String::new());
    // open 実行中の連続クリックを抑止し、古い非同期結果が新しい遷移を
    // 上書きしないよう世代で無効化する。
    let opening = RwSignal::new(false);
    let open_generation = RwSignal::new(0_u32);

    // Leptos 0.8 に on_mount は無いため、Effect::new（初回のみ実行）で代替する。
    Effect::new(move |_| {
        wasm_bindgen_futures::spawn_local(async move {
            match fetch_file_entries().await {
                Ok(list) => {
                    entries.set(list);
                    failed.set(false);
                    status.set(String::new());
                }
                Err(_) => {
                    // error.code / message は保持せず、固定文言だけを出す。
                    entries.set(Vec::new());
                    failed.set(true);
                    status.set(file_tree_error_status_message().to_string());
                }
            }
        });
    });

    view! {
        <div class="file-tree-view">
            <ul class="file-tree-entries">
                {move || {
                    let items: Vec<AnyView> = if failed.get() {
                        vec![view! {
                            <li class="file-tree-placeholder">"ファイル一覧は未接続です"</li>
                        }
                        .into_view()
                        .into_any()]
                    } else if entries.get().is_empty() {
                        vec![view! {
                            <li class="file-tree-placeholder">"ファイル一覧は空です"</li>
                        }
                        .into_view()
                        .into_any()]
                    } else {
                        entries
                            .get()
                            .into_iter()
                            .map(|entry| {
                                let is_dir = entry.is_dir;
                                let name_for_click = entry.name.clone();
                                let name_for_label = entry.name.clone();
                                let navigate_for_row = navigate.clone();
                                let status_for_row = status;
                                let opening_for_row = opening;
                                let generation_for_row = open_generation;
                                view! {
                                    <li class="file-tree-entry" data-is-dir=if is_dir { "true" } else { "false" }>
                                        <button
                                            type="button"
                                            class="file-tree-button"
                                            aria-label=format!(
                                                "{} {}",
                                                if is_dir { "フォルダー" } else { "ファイル" },
                                                name_for_label,
                                            )
                                            on:click=move |_: web_sys::MouseEvent| {
                                                if is_dir {
                                                    return;
                                                }
                                                if !is_desktop_runtime() {
                                                    status_for_row.set(FILE_TREE_OPEN_ERROR_MESSAGE.to_string());
                                                    return;
                                                }
                                                if opening_for_row.get_untracked() {
                                                    return;
                                                }
                                                let Some(key) = file_tree_logical_key(&name_for_click) else {
                                                    status_for_row.set(FILE_TREE_OPEN_ERROR_MESSAGE.to_string());
                                                    return;
                                                };
                                                opening_for_row.set(true);
                                                let generation = generation_for_row
                                                    .get_untracked()
                                                    .wrapping_add(1);
                                                generation_for_row.set(generation);
                                                let navigate = navigate_for_row.clone();
                                                let status = status_for_row;
                                                let opening = opening_for_row;
                                                let generation_cell = generation_for_row;
                                                wasm_bindgen_futures::spawn_local(async move {
                                                    let result = open_document_by_key(&key).await;
                                                    // より新しい open が始まっていたら結果を捨てる。
                                                    if generation_cell.get_untracked() != generation {
                                                        return;
                                                    }
                                                    opening.set(false);
                                                    match result {
                                                        Ok(id) if is_uuid_id(&id) => {
                                                            navigate(
                                                                &format!("/editor/{id}"),
                                                                leptos_router::NavigateOptions::default(),
                                                            );
                                                        }
                                                        _ => status.set(FILE_TREE_OPEN_ERROR_MESSAGE.to_string()),
                                                    }
                                                });
                                            }
                                        >
                                            <span class="file-tree-name">{entry.name}</span>
                                            <span class="file-tree-kind">{if is_dir { "dir" } else { "file" }}</span>
                                        </button>
                                    </li>
                                }
                                .into_view()
                                .into_any()
                            })
                            .collect::<Vec<_>>()
                    };
                    items
                }}
            </ul>
            <p class="file-tree-status" role="status" aria-live="polite">{move || status.get()}</p>
        </div>
    }
}

#[cfg(test)]
mod file_tree_view_tests {
    use super::{
        FileEntryView, OpenedDocumentView, file_tree_error_status_message, file_tree_logical_key,
        file_tree_request, is_uuid_id, join_logical_names,
    };

    fn sample_json() -> serde_json::Value {
        serde_json::json!({
            "name": "notes.md",
            "is_dir": false,
            "size": 12,
            "modified": "2026-01-01T00:00:00Z",
            "format": "markdown",
            "mime_type": "text/markdown"
        })
    }

    #[test]
    fn mirror_has_desktop_fields_and_no_path() {
        let view: FileEntryView = serde_json::from_value(sample_json()).expect("valid view");
        assert_eq!(view.name, "notes.md");
        assert!(!view.is_dir);
        let value = serde_json::to_value(&view).expect("serialize mirror");
        let object = value.as_object().expect("object");
        for key in ["name", "is_dir", "size", "modified", "format", "mime_type"] {
            assert!(object.contains_key(key), "missing field: {key}");
        }
        assert_eq!(object.len(), 6);
        assert!(!object.contains_key("path"), "mirror must not carry path");
    }

    #[test]
    fn mirror_rejects_path_field() {
        let mut json = sample_json();
        json.as_object_mut()
            .expect("object")
            .insert("path".to_string(), serde_json::json!("should-not-be-kept"));
        assert!(serde_json::from_value::<FileEntryView>(json).is_err());
    }

    #[test]
    fn file_tree_request_uses_empty_root_path() {
        let request = file_tree_request();
        assert_eq!(request["path"].as_str(), Some(""));
        assert_eq!(request["options"]["max_entries"].as_u64(), Some(200));
        assert_eq!(request["options"]["recursive"].as_bool(), Some(false));
        assert!(!request.to_string().contains("/home"));
    }

    #[test]
    fn failure_status_message_is_fixed() {
        assert_eq!(
            file_tree_error_status_message(),
            "ファイル一覧を取得できませんでした"
        );
    }

    #[test]
    fn logical_key_uses_name_only_without_path_or_username() {
        let key = file_tree_logical_key("notes.md").expect("valid name");
        assert_eq!(key, "notes.md");
        assert!(!key.contains('/'), "{key}");
        assert!(!key.contains(".."), "{key}");
        assert!(!key.contains("alice"), "{key}");
        assert!(!key.starts_with('/'), "{key}");
        // 複数セグメントを渡した場合も区切りは `/` だけ、名前は 1 セグメントずつ。
        assert_eq!(
            join_logical_names(&["docs", "notes.md"]).as_deref(),
            Some("docs/notes.md")
        );
    }

    #[test]
    fn logical_key_rejects_absolute_path_parent_and_username() {
        for name in [
            "/home/alice/notes.md",
            "C:\\Users\\alice\\notes.md",
            "../notes.md",
            "..",
            ".",
            "docs/notes.md",
            "~notes.md",
            "a\u{0000}b",
        ] {
            assert!(
                file_tree_logical_key(name).is_none(),
                "危険な名前は論理キーにしない: {name}"
            );
        }
        assert!(join_logical_names(&[]).is_none());
        assert!(join_logical_names(&["docs", "..", "notes.md"]).is_none());
    }

    #[test]
    fn opened_document_view_uses_validated_uuid_id() {
        let json = serde_json::json!({
            "id": "3f4c9a2e-6b7d-4c81-9f0a-2b5d8e1c7a44",
            "format": "markdown",
            "title": "Node",
            "size_bytes": 12
        });
        let view: OpenedDocumentView = serde_json::from_value(json).expect("valid view");
        assert!(is_uuid_id(&view.id));
        assert!(!is_uuid_id("../../settings"));
        assert!(!is_uuid_id("/home/alice/notes.md"));
    }
}

/// AI コマンド結果の mirror DTO。既知 5 フィールド以外は受け付けず、
/// code / message / 生本文断片などを IPC 境界で捨てる（fail-closed）。
#[derive(serde::Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
struct AiResultView {
    content: String,
    /// desktop の DiffResult は構造を固定せず JSON として受け取る。
    diff: serde_json::Value,
    lint_passed: bool,
    /// 契約上 mirror するが画面には出さない。
    #[allow(dead_code)]
    attempts: usize,
    #[allow(dead_code)]
    tokens_used: usize,
}

/// 実行中の AI 操作。内容は signal とメモリだけに保持し、DOM 属性へは出さない。
#[derive(Clone)]
enum AiOperation {
    Generate {
        prompt: String,
    },
    Refine {
        content: String,
        instruction: String,
    },
}

const AI_GENERATE_STARTED_MESSAGE: &str = "AI 生成を開始しました";
const AI_REFINE_STARTED_MESSAGE: &str = "AI 推敲を開始しました";
const AI_PROMPT_REQUIRED_MESSAGE: &str = "生成する内容を入力してください";
const AI_INSTRUCTION_REQUIRED_MESSAGE: &str = "推敲の指示を入力してください";
const AI_SAVED_MESSAGE: &str = "AI の結果を反映しました";
const AI_DISCARDED_MESSAGE: &str = "AI の結果を破棄しました";
const AI_LINT_UNCONFIRMED_MESSAGE: &str = "静的検査に合格しませんでした。結果を確認してください。";
const AI_FAILED_MESSAGE: &str = "AI の処理に失敗しました。しばらくしてからもう一度お試しください。";

/// desktop ランタイム判定。invoke_update と同じ Reflect 経路で
/// __TAURI__.core.invoke の存在を確認する。ブラウザでは false 固定。
fn is_desktop_runtime() -> bool {
    let Some(window) = web_sys::window() else {
        return false;
    };
    let window: JsValue = window.into();
    let Ok(tauri) = js_sys::Reflect::get(&window, &JsValue::from_str("__TAURI__")) else {
        return false;
    };
    if tauri.is_undefined() || tauri.is_null() {
        return false;
    }
    let Ok(core) = js_sys::Reflect::get(&tauri, &JsValue::from_str("core")) else {
        return false;
    };
    if core.is_undefined() || core.is_null() {
        return false;
    }
    matches!(
        js_sys::Reflect::get(&core, &JsValue::from_str("invoke")),
        Ok(value) if value.is_function()
    )
}

/// AI command の引数を JSON から JsValue へ変換する。
fn ai_command_args(args: serde_json::Value) -> Result<JsValue, CommandError> {
    serde_wasm_bindgen::to_value(&args).map_err(|_| internal_error())
}

/// invoke_update を再利用し、結果を mirror DTO へ変換する薄いラッパ。
async fn ai_command_result(command: &str, args: &JsValue) -> Result<AiResultView, CommandError> {
    let value = invoke_update(command, args).await?;
    serde_wasm_bindgen::from_value(value).map_err(|_| internal_error())
}

/// generate_markdown(prompt, context, template) の呼び出し。
async fn invoke_generate_markdown(
    prompt: String,
    context: Option<String>,
    template: Option<String>,
) -> Result<AiResultView, CommandError> {
    let args = ai_command_args(serde_json::json!({
        "prompt": prompt,
        "context": context,
        "template": template,
    }))?;
    ai_command_result("generate_markdown", &args).await
}

/// refine_markdown(content, instruction, context) の呼び出し。
async fn invoke_refine_markdown(
    content: String,
    instruction: String,
    context: Option<String>,
) -> Result<AiResultView, CommandError> {
    let args = ai_command_args(serde_json::json!({
        "content": content,
        "instruction": instruction,
        "context": context,
    }))?;
    ai_command_result("refine_markdown", &args).await
}

/// 差分は行数だけをテキストで返す。内容（本文片・secret・path）は DOM へ出さない。
fn ai_diff_excerpt(diff: &serde_json::Value) -> String {
    let count = diff
        .get("hunks")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|hunk| hunk.get("lines").and_then(serde_json::Value::as_array))
        .flatten()
        .filter_map(|line| line.get("content").and_then(serde_json::Value::as_str))
        .count();
    format!("差分: {count} 行（全文は適用後にエディターで確認してください）")
}

/// AI 入力の値を DOM から直接読む（signal と属性へ本文を残さない）。
fn ai_input_text(id: &str) -> String {
    web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| document.get_element_by_id(id))
        .and_then(|element| element.dyn_into::<web_sys::HtmlInputElement>().ok())
        .map(|input| input.value().trim().to_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod ai_contract_tests {
    use super::{AiResultView, ai_diff_excerpt, async_result_is_current};

    #[test]
    fn async_result_is_discarded_after_document_or_generation_change() {
        assert!(async_result_is_current("doc-a", "doc-a", 3, 3));
        assert!(!async_result_is_current("doc-b", "doc-a", 3, 3));
        assert!(!async_result_is_current("doc-a", "doc-a", 4, 3));
    }

    fn sample_result() -> serde_json::Value {
        serde_json::json!({
            "content": "# 見出し",
            "diff": { "hunks": [{ "lines": [{ "content": "+ 先頭の行" }] }] },
            "lint_passed": false,
            "attempts": 2,
            "tokens_used": 42,
        })
    }

    #[test]
    fn mirror_accepts_only_the_five_fields() {
        let view: AiResultView = serde_json::from_value(sample_result()).expect("valid mirror");
        assert!(!view.lint_passed);
        assert_eq!(view.attempts, 2);
        assert_eq!(view.tokens_used, 42);
        let mut extra = sample_result();
        extra
            .as_object_mut()
            .expect("object")
            .insert("code".to_string(), serde_json::json!("SECRET"));
        assert!(serde_json::from_value::<AiResultView>(extra).is_err());
    }

    #[test]
    fn diff_excerpt_never_echoes_content() {
        let diff = serde_json::json!({
            "hunks": [{ "lines": [
                { "content": "+ sk-SECRET0123456789" },
                { "content": "  /home/user/private.txt" },
                { "content": "- 末尾の行" }
            ] }]
        });
        let text = ai_diff_excerpt(&diff);
        assert!(text.contains("3 行"), "{text}");
        assert!(!text.contains("sk-"), "{text}");
        assert!(!text.contains("/home"), "{text}");
        assert!(!text.contains("末尾"), "{text}");
        assert_eq!(
            ai_diff_excerpt(&serde_json::json!({})),
            "差分: 0 行（全文は適用後にエディターで確認してください）"
        );
    }
}

/// await の結果を現在の文書へ適用してよいか。
///
/// 非同期処理の開始時点と完了時点で文書 ID または自動保存世代が変わっていれば、
/// 結果は別文書を上書きし得るため破棄する。
fn async_result_is_current(
    doc_now: &str,
    doc_at_start: &str,
    generation_now: u32,
    generation_at_start: u32,
) -> bool {
    doc_now == doc_at_start && generation_now == generation_at_start
}

/// デバウンス中のタイマーハンドルと Closure をまとめて保持するスロット。
///
/// 解除時に両方を drop することで、`Closure::once_into_js` が
/// タイマー解除後に永久リークする問題を避ける。
type DebounceSlot = std::rc::Rc<std::cell::RefCell<Option<(i32, Closure<dyn FnMut()>)>>>;

/// 最小構成のエディタ（ADR-0127: CodeMirror は導入しない）。
///
/// `on:input` で textarea の値を `content` シグナルへ反映し、`<Preview/>`
/// が同じシグナルを読むためリアルタイムに更新される。`prop:value` は
/// 意図的に使わない: 同じ文字列を再代入するとブラウザがキャレットを
/// 末尾へ戻すため、textarea 自身を入力値の唯一の保持元とする（ADR-0161）。
/// そのため下書きの復元時は `textarea.set_value` と `set_content` の両方を行う。
/// 上限超の下書きを復元した場合は本文をそのまま戻し、固定文言の警告だけを
/// status へ出す（本文・サイズ値は出さない）。
/// Save はブラウザ内の localStorage へ下書きを保存し、失敗は ADR-0154 の
/// 共通通知で利用者へ伝える。入力後は 800ms のデバウンスでも自動保存し、
/// 保存が完了するまで status に未保存状態を出す（R6 TD-H05）。
/// 他のデスクトップ専用操作は disabled にする。
#[component]
fn Editor(doc_id: Signal<String>) -> impl IntoView {
    let (content, set_content) = signal(String::new());
    let (status, set_status) = signal(String::new());

    // AI 操作は desktop ランタイム（__TAURI__.core.invoke）でのみ有効。
    // 状態は signal とメモリだけに保持し、DOM 属性や status へ本文・code は出さない。
    let is_desktop = is_desktop_runtime();
    let (ai_busy, set_ai_busy) = signal(false);
    let (ai_pending, set_ai_pending) = signal(None::<AiOperation>);
    let (ai_result, set_ai_result) = signal(None::<AiResultView>);
    let (ai_diff_text, set_ai_diff_text) = signal(String::new());
    let ai_dialog_ref: NodeRef<leptos::html::Dialog> = NodeRef::new();
    let ai_discard_ref: NodeRef<leptos::html::Button> = NodeRef::new();

    // 自動保存のタイマー・世代・直前の保存本文は、AI 適用時の下書き保存と
    // 入力デバウンスの両方から使うため、ハンドラより先に定義する。
    // タイマーと Closure を同じスロットで保持し、解除時に必ず drop する
    // （Closure::once_into_js はタイマー解除後に永久リークする）。
    let autosave_slot: DebounceSlot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let autosave_generation = std::rc::Rc::new(std::cell::Cell::new(0_u32));
    let autosave_last_text = std::rc::Rc::new(std::cell::RefCell::new(None::<String>));
    // 未保存の変更があるか。beforeunload の離脱警告に使う。
    let is_dirty = std::rc::Rc::new(std::cell::Cell::new(false));
    // 静的検査の結果を表示中か。直後の自動保存の完了文言で上書きしないために使う。
    let lint_result_visible = std::rc::Rc::new(std::cell::Cell::new(false));

    let apply_ai_content: std::rc::Rc<dyn Fn(String)> = {
        let generation = std::rc::Rc::clone(&autosave_generation);
        let last_text = std::rc::Rc::clone(&autosave_last_text);
        let dirty = std::rc::Rc::clone(&is_dirty);
        std::rc::Rc::new(move |text: String| {
            set_content.set(text.clone());
            if let Some(window) = web_sys::window()
                && let Some(document) = window.document()
                && let Some(element) = document.get_element_by_id("editor-input")
                && let Ok(textarea) = element.dyn_into::<web_sys::HtmlTextAreaElement>()
            {
                textarea.set_value(&text);
            }
            // AI の適用で下書きが消えないよう、適用時点で下書きを保存する。
            // 保存できた場合だけ世代を進め、保留中の古い自動保存を無効化する。
            let id = doc_id.get();
            if text.len() <= EDITOR_DRAFT_MAX_BYTES && save_editor_draft(&id, &text) {
                *last_text.borrow_mut() = Some(text);
                generation.set(generation.get() + 1);
                dirty.set(false);
            }
        })
    };

    let apply_for_run = std::rc::Rc::clone(&apply_ai_content);
    let run_ai_generation = std::rc::Rc::clone(&autosave_generation);
    let run_ai: std::rc::Rc<dyn Fn(AiOperation)> =
        std::rc::Rc::new(move |operation: AiOperation| {
            if !is_desktop || ai_busy.get() {
                return;
            }
            // await 中に文書が切り替わった場合に別文書へ結果を書き込まないよう、
            // 開始時点の doc_id と自動保存世代を捕捉する。
            let doc_at_start = doc_id.get();
            let generation_at_start = run_ai_generation.get();
            set_ai_busy.set(true);
            set_ai_result.set(None);
            set_ai_diff_text.set(String::new());
            set_ai_pending.set(Some(operation.clone()));
            set_status.set(
                match &operation {
                    AiOperation::Generate { .. } => AI_GENERATE_STARTED_MESSAGE,
                    AiOperation::Refine { .. } => AI_REFINE_STARTED_MESSAGE,
                }
                .to_string(),
            );
            let apply = std::rc::Rc::clone(&apply_for_run);
            let generation_for_run = std::rc::Rc::clone(&run_ai_generation);
            wasm_bindgen_futures::spawn_local(async move {
                let result = match operation {
                    AiOperation::Generate { prompt } => {
                        invoke_generate_markdown(prompt, None, None).await
                    }
                    AiOperation::Refine {
                        content,
                        instruction,
                    } => invoke_refine_markdown(content, instruction, None).await,
                };
                set_ai_busy.set(false);
                // 文書切替・自動保存（AI 適用やディスク保存）が挟まった結果は、
                // 現在の文書を上書きし得るため破棄する。
                if !async_result_is_current(
                    &doc_id.get(),
                    &doc_at_start,
                    generation_for_run.get(),
                    generation_at_start,
                ) {
                    set_ai_pending.set(None);
                    set_ai_result.set(None);
                    set_ai_diff_text.set(String::new());
                    if let Some(dialog) = ai_dialog_ref.get() {
                        dialog.close();
                    }
                    return;
                }
                match result {
                    Ok(view) if view.lint_passed => {
                        set_ai_pending.set(None);
                        apply(view.content);
                        set_status.set(AI_SAVED_MESSAGE.to_string());
                    }
                    Ok(view) => {
                        set_ai_diff_text.set(ai_diff_excerpt(&view.diff));
                        set_ai_result.set(Some(view));
                        set_status.set(AI_LINT_UNCONFIRMED_MESSAGE.to_string());
                        if let Some(dialog) = ai_dialog_ref.get() {
                            let _ = dialog.show_modal();
                        }
                        if let Some(button) = ai_discard_ref.get() {
                            let _ = button.focus();
                        }
                    }
                    Err(_) => {
                        set_ai_pending.set(None);
                        set_status.set(AI_FAILED_MESSAGE.to_string());
                    }
                }
            });
        });

    let on_ai_generate = {
        let run = std::rc::Rc::clone(&run_ai);
        move |_: web_sys::MouseEvent| {
            let prompt = ai_input_text("editor-ai-prompt");
            if prompt.is_empty() {
                set_status.set(AI_PROMPT_REQUIRED_MESSAGE.to_string());
                return;
            }
            run(AiOperation::Generate { prompt });
        }
    };
    let on_ai_refine = {
        let run = std::rc::Rc::clone(&run_ai);
        move |_: web_sys::MouseEvent| {
            let instruction = ai_input_text("editor-ai-instruction");
            if instruction.is_empty() {
                set_status.set(AI_INSTRUCTION_REQUIRED_MESSAGE.to_string());
                return;
            }
            run(AiOperation::Refine {
                content: content.get(),
                instruction,
            });
        }
    };
    let on_ai_keep = {
        let apply = std::rc::Rc::clone(&apply_ai_content);
        move |_: web_sys::MouseEvent| {
            if let Some(view) = ai_result.get() {
                apply(view.content);
            }
            set_ai_result.set(None);
            set_ai_pending.set(None);
            set_ai_diff_text.set(String::new());
            set_status.set(AI_SAVED_MESSAGE.to_string());
            if let Some(dialog) = ai_dialog_ref.get() {
                dialog.close();
            }
        }
    };
    let on_ai_regenerate = {
        let run = std::rc::Rc::clone(&run_ai);
        move |_: web_sys::MouseEvent| {
            let operation = ai_pending.get();
            set_ai_result.set(None);
            if let Some(dialog) = ai_dialog_ref.get() {
                dialog.close();
            }
            if let Some(operation) = operation {
                run(operation);
            }
        }
    };
    let on_ai_discard = move |_: web_sys::MouseEvent| {
        set_ai_result.set(None);
        set_ai_pending.set(None);
        set_ai_diff_text.set(String::new());
        set_status.set(AI_DISCARDED_MESSAGE.to_string());
        if let Some(dialog) = ai_dialog_ref.get() {
            dialog.close();
        }
    };

    // 保存失敗（ADR-0154 / 0164）のうち Editor 向けだけを受け取り、
    // 利用者向けの status に表示する。Reader 向けイベントは受け取らない。
    // dispatch_event は同期なので、Save ハンドラの report_save_failure の
    // 直後にこのリスナーが走る。本文はイベントにも status にも載せない。
    if let Some(window) = web_sys::window() {
        let event_name = SaveErrorTarget::Editor.event_name();
        let on_save_error = Closure::wrap(Box::new(move |_event: web_sys::Event| {
            set_status.set(SAVE_ERROR_MESSAGE.to_string());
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

    // 未保存の変更がある間は、タブを閉じる・再読み込みする前に
    // ブラウザ標準の確認ダイアログを出す（beforeunload）。
    if let Some(window) = web_sys::window() {
        let dirty = std::rc::Rc::clone(&is_dirty);
        let on_before_unload = Closure::wrap(Box::new(move |event: web_sys::Event| {
            if !dirty.get() {
                return;
            }
            event.prevent_default();
            // 一部のブラウザは returnValue の設定を必要とする。
            let _ = js_sys::Reflect::set(
                event.unchecked_ref::<JsValue>(),
                &JsValue::from_str("returnValue"),
                &JsValue::from_str(""),
            );
        }) as Box<dyn FnMut(web_sys::Event)>);
        let _ = window.add_event_listener_with_callback(
            "beforeunload",
            on_before_unload.as_ref().unchecked_ref(),
        );
        let listener = SendWrapper::new(Some((window, on_before_unload)));
        on_cleanup(move || {
            if let Some((window, callback)) = listener.take() {
                let _ = window.remove_event_listener_with_callback(
                    "beforeunload",
                    callback.as_ref().unchecked_ref(),
                );
            }
        });
    }

    // 入力を EDITOR_AUTOSAVE_DELAY_MS だけデバウンスして自動保存する。
    // タイマーは doc_id 変更時と Owner 破棄時に必ず解除し、別ドキュメントへ
    // 本文を書き込まないようにする。世代カウンタで、解除直前にキューされた
    // 古いコールバックの発火も無効化する。
    {
        let slot = std::rc::Rc::clone(&autosave_slot);
        let generation = std::rc::Rc::clone(&autosave_generation);
        let last_text = std::rc::Rc::clone(&autosave_last_text);
        Effect::new(move |_| {
            let _ = doc_id.get(); // doc_id 変更を購読するためだけに読む
            if let Some(window) = web_sys::window()
                && let Some((handle, _)) = slot.borrow_mut().take()
            {
                window.clear_timeout_with_handle(handle);
            }
            generation.set(generation.get() + 1);
            // 別文書へ切り替えたら直前の自動保存本文も破棄する。残っていると
            // 同じ本文を入力したときに自動保存がスキップされる（lost update）。
            *last_text.borrow_mut() = None;
        });
    }

    {
        // on_cleanup は Send + Sync を要求するため、!Send な Rc を
        // SendWrapper で包んで保持する（既存のイベントリスナーと同じ方式）。
        let state = SendWrapper::new(std::rc::Rc::clone(&autosave_slot));
        on_cleanup(move || {
            if let Some(window) = web_sys::window()
                && let Some((handle, _)) = (**state).borrow_mut().take()
            {
                window.clear_timeout_with_handle(handle);
            }
        });
    }

    // view! 内の各ハンドラへ個別に clone を渡し、move による所有権競合を避ける。
    let save_click_slot = std::rc::Rc::clone(&autosave_slot);
    let save_click_last_text = std::rc::Rc::clone(&autosave_last_text);
    let save_click_dirty = std::rc::Rc::clone(&is_dirty);
    let input_slot = std::rc::Rc::clone(&autosave_slot);
    let input_generation = std::rc::Rc::clone(&autosave_generation);
    let input_last_text = std::rc::Rc::clone(&autosave_last_text);
    let input_dirty = std::rc::Rc::clone(&is_dirty);
    let input_lint_visible = std::rc::Rc::clone(&lint_result_visible);
    let lint_click_visible = std::rc::Rc::clone(&lint_result_visible);

    // ディスク保存（desktop 専用）。クリック時に runtime を再確認し、
    // 保留中の自動保存タイマーを止めて世代を進めることで、保存後に古い
    // コールバックが下書きを再作成しないようにする。
    let on_save_to_disk = {
        let slot = std::rc::Rc::clone(&autosave_slot);
        let generation = std::rc::Rc::clone(&autosave_generation);
        let last_text = std::rc::Rc::clone(&autosave_last_text);
        let dirty = std::rc::Rc::clone(&is_dirty);
        // 二重送信を防ぐ。in flight 中の再クリックは無視する。
        let saving = std::rc::Rc::new(std::cell::Cell::new(false));
        move |_: web_sys::MouseEvent| {
            if !is_desktop_runtime() || saving.get() {
                return;
            }
            let id = doc_id.get();
            let text = content.get();
            let Some(request) = save_document_request(&id, &text) else {
                set_status.set(SAVE_TO_DISK_ERROR_MESSAGE.to_string());
                return;
            };
            let Ok(args) = serde_wasm_bindgen::to_value(&request) else {
                set_status.set(SAVE_TO_DISK_ERROR_MESSAGE.to_string());
                return;
            };
            saving.set(true);
            if let Some(window) = web_sys::window()
                && let Some((handle, _)) = slot.borrow_mut().take()
            {
                window.clear_timeout_with_handle(handle);
            }
            generation.set(generation.get() + 1);
            let saved_generation = generation.get();
            let generation_cell = std::rc::Rc::clone(&generation);
            let id_for_save = id.clone();
            let text_for_save = text.clone();
            let last_text_for_save = std::rc::Rc::clone(&last_text);
            let dirty_for_save = std::rc::Rc::clone(&dirty);
            let saving_cell = std::rc::Rc::clone(&saving);
            wasm_bindgen_futures::spawn_local(async move {
                let result = invoke_update("save_document", &args).await;
                // 保存中に別文書へ遷移／本文が変わった場合は後始末をしない。
                if generation_cell.get() != saved_generation
                    || doc_id.get() != id_for_save
                    || content.get() != text_for_save
                {
                    saving_cell.set(false);
                    return;
                }
                match result {
                    Ok(_) => {
                        let cleared = remove_editor_draft(&id_for_save);
                        *last_text_for_save.borrow_mut() = Some(text_for_save);
                        dirty_for_save.set(false);
                        set_status.set(
                            if cleared {
                                SAVE_TO_DISK_SUCCESS_MESSAGE
                            } else {
                                SAVE_TO_DISK_DRAFT_CLEAR_FAILED_MESSAGE
                            }
                            .to_string(),
                        );
                    }
                    Err(_) => {
                        set_status.set(SAVE_TO_DISK_ERROR_MESSAGE.to_string());
                    }
                }
                saving_cell.set(false);
            });
        }
    };

    // 表示本文を textarea と content シグナルへ同時に入れる。prop:value を使わない
    // 契約を保つため textarea 自身へ set_value する（本文は DOM 属性へ出さない）。
    let apply_body: std::rc::Rc<dyn Fn(String)> = std::rc::Rc::new(move |text: String| {
        set_content.set(text.clone());
        if let Some(window) = web_sys::window()
            && let Some(document) = window.document()
            && let Some(element) = document.get_element_by_id("editor-input")
            && let Ok(textarea) = element.dyn_into::<web_sys::HtmlTextAreaElement>()
        {
            textarea.set_value(&text);
        }
    });

    // 下書きの復元と sample / e2e 以外の本文取得。IPC が遅れて届いても
    // 古い世代の結果は新しい doc_id の本文を上書きしない。
    let content_generation = std::rc::Rc::clone(&autosave_generation);
    Effect::new(move |_| {
        let id = doc_id.get();
        if let Some(draft) = load_editor_draft(&id) {
            apply_body(draft.clone());
            // 上限超の下書きでも本文はそのまま復元し、固定文言だけで警告する。
            // 本文・サイズ値は status / console へ出さない。
            if draft.len() > EDITOR_DRAFT_MAX_BYTES {
                set_status.set(EDITOR_DRAFT_TOO_LARGE_RESTORED_MESSAGE.to_string());
            }
        } else {
            // 下書きが無い文書へ切り替えたとき、前文書の本文が textarea に
            // 残らないよう即座に空へする。IPC 取得結果はこの後に上書きする。
            apply_body(String::new());
            set_status.set(String::new());
        }
        if is_placeholder_doc_id(&id) {
            return;
        }
        if !is_desktop_runtime() || !is_uuid_id(&id) {
            set_status.set("文書 ID が不正です".to_string());
            return;
        }
        let generation = content_generation.get();
        let generation_cell = std::rc::Rc::clone(&content_generation);
        let id_for_fetch = id.clone();
        let apply = std::rc::Rc::clone(&apply_body);
        // 取得開始時点の本文を控え、IPC 応答前にユーザーが入力していれば適用しない。
        let text_at_request = content.get();
        wasm_bindgen_futures::spawn_local(async move {
            let Ok(ipc_text) = fetch_document_content(&id_for_fetch).await else {
                // 失敗時は生エラーを status へ出さず、下書き復元の文言を維持する。
                return;
            };
            if generation_cell.get() != generation
                || doc_id.get() != id_for_fetch
                || content.get() != text_at_request
            {
                return;
            }
            let draft_notice = EDITOR_DRAFT_RESTORED_DIFFERENT_MESSAGE;
            let (text, notice) = match load_editor_draft(&id_for_fetch) {
                Some(draft) if draft != ipc_text => (draft, Some(draft_notice)),
                _ => (ipc_text, None),
            };
            apply(text);
            if let Some(notice) = notice {
                set_status.set(notice.to_string());
            }
        });
    });

    view! {
        <div class="editor-container" data-doc-id=move || {
            let id = doc_id.get();
            if is_placeholder_doc_id(&id) || is_uuid_id(&id) { id } else { "invalid".to_string() }
        }>
            <div class="editor-toolbar">
                <button
                    class="btn"
                    title="Save draft（ブラウザー内に下書きを保存 / browser local）"
                    aria-label="Save draft（下書きを保存）"
                    on:click=move |_| {
                        // 手動保存が保留中の自動保存に置き換わるためタイマーを解除する。
                        // これで「下書きを保存しました」が自動保存の文言へ上書きされない。
                        if let Some(window) = web_sys::window()
                            && let Some((handle, _)) = save_click_slot.borrow_mut().take()
                        {
                            window.clear_timeout_with_handle(handle);
                        }
                        let id = doc_id.get();
                        let text = content.get();
                        if save_editor_draft(&id, &text) {
                            // 手動保存した本文を自動保存の比較基準へ同期する。
                            // 保存済みのため、同一本文の自動保存はスキップされる。
                            *save_click_last_text.borrow_mut() = Some(text.clone());
                            save_click_dirty.set(false);
                            set_status.set("下書きを保存しました".to_string());
                        } else if text.len() > EDITOR_DRAFT_MAX_BYTES {
                            // 本文・サイズ値は status へ出さず、理由は固定文言だけで伝える。
                            set_status.set(EDITOR_DRAFT_TOO_LARGE_MESSAGE.to_string());
                        } else {
                            set_status.set(SAVE_ERROR_MESSAGE.to_string());
                        }
                    }
                >
                    "下書きを保存"
                </button>
                <button
                    class="btn"
                    disabled=move || !is_desktop || ai_busy.get()
                    title="AI 生成（desktop only, not implemented in the browser build）"
                    aria-label="AI 生成（デスクトップ版のみ・ブラウザー版では未実装）"
                    on:click=on_ai_generate
                >
                    "AI 生成"
                </button>
                <button
                    class="btn"
                    disabled=move || !is_desktop || ai_busy.get()
                    title="AI 推敲（desktop only, not implemented in the browser build）"
                    aria-label="AI 推敲（デスクトップ版のみ・ブラウザー版では未実装）"
                    on:click=on_ai_refine
                >
                    "AI 推敲"
                </button>
                <button
                    class="btn"
                    title="静的検査（ブラウザー内の Markdown を検査）"
                    aria-label="静的検査"
                    on:click=move |_| {
                        #[cfg(target_arch = "wasm32")]
                        let message = {
                            let source = content.get();
                            match openrustbooks_core::WasmMarkdownLinter::new(JsValue::NULL)
                                .and_then(|linter| linter.lint(source))
                            {
                                Ok(value) => match value.dyn_into::<js_sys::Array>() {
                                    Ok(issues) => {
                                        Some(format!("静的検査: {} 件", issues.length()))
                                    }
                                    Err(_) => Some("静的検査に失敗しました".to_string()),
                                },
                                Err(_) => Some("静的検査に失敗しました".to_string()),
                            }
                        };
                        #[cfg(not(target_arch = "wasm32"))]
                        let message: Option<String> = None;
                        if let Some(message) = message {
                            set_status.set(message);
                            // 直後の自動保存が同じ status を上書きしないよう記録する。
                            lint_click_visible.set(true);
                        }
                    }
                >
                    "静的検査"
                </button>
                <select
                    class="format-select"
                    disabled=true
                    title="書式選択（desktop only, not implemented in the browser build）"
                    aria-label="書式選択（デスクトップ版のみ・ブラウザー版では未実装）"
                >
                    <option value="markdown">"Markdown"</option>
                    <option value="txt">"プレーンテキスト"</option>
                </select>
            </div>
            // ディスク保存はツールバー外に置く（ツールバー子要素 5 個を不変に保つ）。
            // ブラウザでは disabled にし、title / aria に desktop only を明示する。
            <div class="save-to-disk">
                <button
                    id="save-to-disk"
                    class="btn"
                    disabled=move || !is_desktop
                    title="ディスクに保存（desktop only, not implemented in the browser build）"
                    aria-label="ディスクに保存（desktop only / デスクトップ版のみ・ブラウザー版では無効）"
                    on:click=on_save_to_disk
                >
                    "ディスクに保存"
                </button>
            </div>
            // AI の入力はツールバー外に置く（ツールバー子要素 5 個を不変に保つ）。
            <div class="ai-inputs">
                <label for="editor-ai-prompt">"生成プロンプト"</label>
                <input id="editor-ai-prompt" class="ai-input" type="text" aria-label="生成プロンプト" placeholder="生成する内容を入力" disabled=move || !is_desktop || ai_busy.get()/>
                <label for="editor-ai-instruction">"推敲指示"</label>
                <input id="editor-ai-instruction" class="ai-input" type="text" aria-label="推敲指示" placeholder="推敲の指示を入力" disabled=move || !is_desktop || ai_busy.get()/>
            </div>
            <p class="editor-status" role="status" aria-live="polite">{move || status.get()}</p>
            <textarea
                id="editor-input"
                class="editor-pane"
                aria-label="文書エディター"
                placeholder="ここに入力するとプレビューへ反映されます…"
                on:input=move |event: web_sys::Event| {
                    if let Some(textarea) = event
                        .target()
                        .and_then(|target| target.dyn_into::<web_sys::HtmlTextAreaElement>().ok())
                    {
                        set_content.set(textarea.value());
                        input_dirty.set(true);
                        // 新しい入力で静的検査の結果表示は古くなるため解除する。
                        input_lint_visible.set(false);
                        // 保存が完了するまでは未保存状態を伝える。aria-live="polite" の
                        // 既存領域なので、同じ文言の再 set は読み上げの無駄を避け
                        // スキップする（modern-web-guidance: accessibility）。
                        if status.get() != EDITOR_UNSAVED_MESSAGE {
                            set_status.set(EDITOR_UNSAVED_MESSAGE.to_string());
                        }

                        // 古いタイマーを解除してから作り直す（デバウンス）。
                        // 解除時は保持中の Closure も drop し、リークを防ぐ。
                        if let Some(window) = web_sys::window() {
                            if let Some((handle, _)) = input_slot.borrow_mut().take() {
                                window.clear_timeout_with_handle(handle);
                            }
                            let generation = input_generation.get();
                            let slot = std::rc::Rc::clone(&input_slot);
                            let generation_cell = std::rc::Rc::clone(&input_generation);
                            let last_text = std::rc::Rc::clone(&input_last_text);
                            let dirty = std::rc::Rc::clone(&input_dirty);
                            let lint_visible = std::rc::Rc::clone(&input_lint_visible);
                            let id = doc_id.get();
                            let callback = Closure::wrap(Box::new(move || {
                                // doc_id 変更 / cleanup で無効化された古い発火は捨てる。
                                if generation_cell.get() != generation || doc_id.get() != id {
                                    return;
                                }
                                let text = content.get();
                                // 同一本文の再試行は保存も通知もしない（失敗時の
                                // console.error 連発を防ぐ）。
                                if last_text.borrow().as_deref() == Some(text.as_str()) {
                                    return;
                                }
                                *last_text.borrow_mut() = Some(text.clone());
                                // 上限超は自動保存しない（setItem も共通通知も出さず、
                                // 手動 Save と同じ固定文言だけを表示する）。
                                if text.len() > EDITOR_DRAFT_MAX_BYTES {
                                    if status.get() != EDITOR_DRAFT_TOO_LARGE_MESSAGE {
                                        set_status.set(EDITOR_DRAFT_TOO_LARGE_MESSAGE.to_string());
                                    }
                                    return;
                                }
                                if save_editor_draft(&id, &text) {
                                    dirty.set(false);
                                    // 静的検査の結果を表示中は、その文言を上書きしない。
                                    if !lint_visible.get()
                                        && status.get() != EDITOR_AUTOSAVED_MESSAGE
                                    {
                                        set_status.set(EDITOR_AUTOSAVED_MESSAGE.to_string());
                                    }
                                }
                                // 失敗時は save_editor_draft の共通通知（イベント
                                // リスナーが SAVE_ERROR_MESSAGE を status へ出す）に任せ、
                                // 自動保存固有の成功文言は出さない。
                            })
                                as Box<dyn FnMut()>);
                            if let Ok(handle) = window
                                .set_timeout_with_callback_and_timeout_and_arguments_0(
                                    callback.as_ref().unchecked_ref(),
                                    EDITOR_AUTOSAVE_DELAY_MS,
                                )
                            {
                                *slot.borrow_mut() = Some((handle, callback));
                            }
                        }
                    }
                }
            ></textarea>
            <div class="preview-pane">
                <Preview content=content set_content=set_content/>
            </div>
            // lint 不合格のときだけ開く確認ダイアログ。本文・パス・code は属性へ出さない。
            <dialog
                id="editor-ai-dialog"
                class="ai-confirm-dialog"
                node_ref=ai_dialog_ref
                aria-labelledby="editor-ai-title"
                on:cancel=move |_: web_sys::Event| {
                    // Esc で閉じたときも確認待ちの状態を残さない。
                    set_ai_result.set(None);
                    set_ai_pending.set(None);
                    set_ai_diff_text.set(String::new());
                }
            >
                <h2 id="editor-ai-title">"AI の結果を確認してください"</h2>
                <p>"静的検査に合格しませんでした。差分の抜粋を確認してください。"</p>
                <p class="ai-diff-excerpt">{move || ai_diff_text.get()}</p>
                <div class="dialog-actions">
                    <button type="button" class="btn" on:click=on_ai_keep>"このまま保存"</button>
                    <button type="button" class="btn" on:click=on_ai_regenerate>"再生成"</button>
                    <button type="button" class="btn" node_ref=ai_discard_ref autofocus on:click=on_ai_discard>"破棄"</button>
                </div>
            </dialog>
        </div>
    }
}

/// core の `has_scheme` と同じ規則でスキーム付き URL かどうかを判定する。
///
/// RFC 3986 の scheme（先頭は英字、以後は英数か `+` `-` `.`）を `:` の前から
/// 検出する。`http://` などの前方一致だけでは `file:` / `data:` / `javascript:`
/// を見逃すため、判定を core と同じ規則に揃える。
#[cfg(any(target_arch = "wasm32", test))]
fn has_external_scheme(value: &str) -> bool {
    let Some((prefix, _)) = value.split_once(':') else {
        return false;
    };
    let mut chars = prefix.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_alphabetic()
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// `#fragment` の `%XX` を復号する。不正な並び・不正な UTF-8 なら `None`。
#[cfg(any(target_arch = "wasm32", test))]
fn decode_fragment(fragment: &str) -> Option<String> {
    let bytes = fragment.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut position = 0;
    while position < bytes.len() {
        if bytes[position] == b'%' {
            if position + 2 >= bytes.len() {
                return None;
            }
            let (Some(high), Some(low)) = (
                hex_digit(bytes[position + 1]),
                hex_digit(bytes[position + 2]),
            ) else {
                return None;
            };
            decoded.push(high * 16 + low);
            position += 3;
        } else {
            decoded.push(bytes[position]);
            position += 1;
        }
    }
    String::from_utf8(decoded).ok()
}

/// 16 進 1 桁を数値にする。
#[cfg(any(target_arch = "wasm32", test))]
fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// 章内のフラグメントへスクロールする。
#[cfg(target_arch = "wasm32")]
fn scroll_to_fragment(fragment: &str) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let Some(document) = window.document() else {
        return;
    };
    let Some(element) = document.get_element_by_id(fragment) else {
        return;
    };
    // 同じ id が本文外（ダイアログ等）にも存在し得るため、本文内の要素だけを対象にする。
    let Ok(Some(reader_html)) = document.query_selector(".reader-html") else {
        return;
    };
    if !reader_html.contains(Some(element.as_ref())) {
        return;
    }
    // scrollIntoView / offsetTop はレイアウト未確定のときに 0 を返すことが
    // あるため、getBoundingClientRect() で実座標を求めて scrollTop を設定する。
    if let Ok(Some(content)) = document.query_selector(".reader-content") {
        let content_rect = content.get_bounding_client_rect();
        let target_rect = element.get_bounding_client_rect();
        let current = content.scroll_top();
        let target = current + (target_rect.top() - content_rect.top()) as i32;
        content.set_scroll_top(target);
        return;
    }
    element.scroll_into_view();
}

/// 本文のスクロール位置を先頭に戻す。
#[cfg(target_arch = "wasm32")]
fn scroll_content_to_top() {
    let Some(window) = web_sys::window() else {
        return;
    };
    let Some(document) = window.document() else {
        return;
    };
    let Ok(Some(element)) = document.query_selector(".reader-content") else {
        return;
    };
    element.set_scroll_top(0);
}

/// 画像の読み込み待ちの上限（ミリ秒）。
#[cfg(target_arch = "wasm32")]
const IMAGE_SETTLE_MS: f64 = 2000.0;

/// `resolve_images()` が Blob URL を設定した `<img>` に付与する描画識別子。
/// error リスナーが現在の描画の画像かを判定するために使う（ADR-0225）。
#[cfg(target_arch = "wasm32")]
const IMAGE_RENDER_GENERATION_ATTRIBUTE: &str = "data-render-generation";
#[cfg(target_arch = "wasm32")]
const IMAGE_RENDER_CHAPTER_ATTRIBUTE: &str = "data-render-chapter";
/// 読み込み失敗の `error` を受け取った画像に付与する印。
#[cfg(target_arch = "wasm32")]
const IMAGE_ERROR_ATTRIBUTE: &str = "data-image-error";

/// error イベントの対象が現在の描画で生成された Blob URL 画像かどうか。
///
/// 章切替や Blob URL の revoke で古い画像の error が届いても、生成時の
/// generation / chapter が現在値と一致しなければ記録しない。
#[cfg(target_arch = "wasm32")]
fn is_current_render_image(
    image: &web_sys::HtmlImageElement,
    generation: u32,
    chapter_index: usize,
) -> bool {
    let matches_generation = image
        .get_attribute(IMAGE_RENDER_GENERATION_ATTRIBUTE)
        .and_then(|value| value.parse::<u32>().ok())
        == Some(generation);
    let matches_chapter = image
        .get_attribute(IMAGE_RENDER_CHAPTER_ATTRIBUTE)
        .and_then(|value| value.parse::<usize>().ok())
        == Some(chapter_index);
    matches_generation && matches_chapter
}

/// HTML 中の `<img>` のうち、`src` 属性を持つものだけを数える。
///
/// `resolve_images()` は解決できなかった画像から `src` を削除するため、
/// `<img` を単純に数えると実際より多く見積もり、位置復元が上限まで
/// 無駄に待つ。属性名の大文字小文字・`=` 前後の空白・クォートを許容して
/// タグ単位で走査する。属性値（クォート内）の文字は属性名として数えない。
#[cfg(any(target_arch = "wasm32", test))]
fn count_images_with_src(html: &str) -> usize {
    /// HTML の属性区切り空白（U+0009/000A/000C/000D/0020）。
    fn is_space(byte: u8) -> bool {
        matches!(byte, b'\t' | b'\n' | 0x0c | b'\r' | b' ')
    }

    let bytes = html.as_bytes();
    let mut count = 0_usize;
    let mut cursor = 0_usize;
    while cursor + 4 <= bytes.len() {
        if !bytes[cursor..cursor + 4].eq_ignore_ascii_case(b"<img") {
            cursor += 1;
            continue;
        }
        let name_end = cursor + 4;
        // `<image>` などの別タグを誤検出しない。
        if name_end >= bytes.len()
            || !(is_space(bytes[name_end]) || bytes[name_end] == b'/' || bytes[name_end] == b'>')
        {
            cursor = name_end;
            continue;
        }
        // タグ末尾を探す。クォート内の `>` は属性値の一部なので終端にしない。
        let mut end = name_end;
        let mut quote = None;
        while end < bytes.len() {
            let byte = bytes[end];
            if let Some(quoted) = quote {
                if byte == quoted {
                    quote = None;
                }
            } else if byte == b'"' || byte == b'\'' {
                quote = Some(byte);
            } else if byte == b'>' {
                break;
            }
            end += 1;
        }
        // 属性名 `src` を探す。直前が空白で、直後が区切りなら一致。
        // クォート内は属性値なので、そこに " src " があっても無視する。
        let mut position = name_end;
        let mut quote = None;
        let mut has_src = false;
        while position < end {
            let byte = bytes[position];
            if let Some(quoted) = quote {
                if byte == quoted {
                    quote = None;
                }
                position += 1;
                continue;
            }
            if byte == b'"' || byte == b'\'' {
                quote = Some(byte);
                position += 1;
                continue;
            }
            if is_space(byte)
                && position + 4 <= bytes.len()
                && bytes[position + 1..position + 4].eq_ignore_ascii_case(b"src")
            {
                let after = position + 4;
                if after >= end
                    || is_space(bytes[after])
                    || matches!(bytes[after], b'=' | b'/' | b'>')
                {
                    has_src = true;
                    break;
                }
            }
            position += 1;
        }
        if has_src {
            count += 1;
        }
        cursor = end.saturating_add(1).min(bytes.len());
    }
    count
}

#[cfg(test)]
mod image_count_tests {
    use super::count_images_with_src;

    #[test]
    fn ignores_src_text_inside_quoted_attributes() {
        // 回帰: alt/title の値に " src " があっても画像として数えない。
        assert_eq!(count_images_with_src(r#"<img alt="image src here">"#), 0);
        assert_eq!(count_images_with_src(r#"<img title='a src b'>"#), 0);
        assert_eq!(count_images_with_src(r#"<img alt="x src=y">"#), 0);
        // クォート内の ">" でタグが終わったと誤判定しないことも確認する。
        assert_eq!(count_images_with_src(r#"<img alt="a > b" src="x">"#), 1);
    }

    #[test]
    fn counts_only_images_with_a_src_attribute() {
        assert_eq!(count_images_with_src(r#"<img src="x">"#), 1);
        assert_eq!(count_images_with_src(r#"<IMG SRC = 'x'>"#), 1);
        assert_eq!(count_images_with_src(r#"<img alt="x">"#), 0);
        assert_eq!(count_images_with_src(r#"<img>"#), 0);
        assert_eq!(count_images_with_src(r#"<img data-src="x" srcdoc="y">"#), 0);
        // src なし画像が混在しても、src を持つものだけを数える。
        assert_eq!(
            count_images_with_src(r#"<img alt="image src here"><img src="x">"#),
            1
        );
    }
}

/// 本文の画像が DOM に現れ、すべて読み込みを終えたか判定する。
///
/// `expected` は設定した HTML のうち `src` を持つ `img` の数。本文の更新は
/// 非同期に DOM へ反映されるため、数が揃うまでは未確定として扱う。`src` が
/// 無い画像（解決できず除去したもの）は数えず、待たない。
///
/// 完了判定は `complete()` だけでは不十分。`complete()` は `src` 未設定・空・
/// broken・画像読み込み無効でも `true` を返すため、通常は自然サイズが未確定の
/// 画像を見逃さないよう `natural_width() > 0` も要求する（位置復元は自然サイズに
/// 依存）。ただし壊れた画像は `complete()` が `true` でも自然幅が 0 のままで、
/// 上限まで待たされるため、document の error リスナーが失敗を記録した画像だけ
/// 自然幅 0 を許容する（ADR-0225）。
#[cfg(target_arch = "wasm32")]
fn images_settled(expected: usize) -> bool {
    let Some(window) = web_sys::window() else {
        return true;
    };
    let Some(document) = window.document() else {
        return true;
    };
    let Ok(images) = document.query_selector_all(".reader-html img") else {
        return expected == 0;
    };
    let mut with_source = 0_usize;
    for index in 0..images.length() {
        let Some(node) = images.get(index) else {
            continue;
        };
        let Ok(image) = node.dyn_into::<web_sys::HtmlImageElement>() else {
            continue;
        };
        if image.get_attribute("src").is_none() {
            continue;
        }
        with_source += 1;
        // 通常画像は自然幅が確定するまで待つ。error 済みの画像だけを豁免する。
        let errored = image.get_attribute(IMAGE_ERROR_ATTRIBUTE).as_deref() == Some("1");
        if !image.complete() || (image.natural_width() == 0 && !errored) {
            return false;
        }
    }
    with_source >= expected
}

/// 本文の現在のスクロール位置を返す。
#[cfg(target_arch = "wasm32")]
fn content_scroll_top() -> i32 {
    let Some(window) = web_sys::window() else {
        return 0;
    };
    let Some(document) = window.document() else {
        return 0;
    };
    let Ok(Some(element)) = document.query_selector(".reader-content") else {
        return 0;
    };
    element.scroll_top()
}

/// 本文のスクロール位置を設定する。
#[cfg(target_arch = "wasm32")]
fn set_content_scroll_top(offset: i32) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let Some(document) = window.document() else {
        return;
    };
    let Ok(Some(element)) = document.query_selector(".reader-content") else {
        return;
    };
    element.set_scroll_top(offset);
}

/// 章位置と章内スクロール率から読書進捗（0〜100%）を計算する。
#[cfg(any(target_arch = "wasm32", test))]
fn reading_progress_percent(
    chapter_index: usize,
    chapter_count: usize,
    scroll_top: i32,
    scroll_height: i32,
    client_height: i32,
) -> u8 {
    if chapter_count == 0 || chapter_index >= chapter_count {
        return 0;
    }
    let scrollable = (scroll_height - client_height).max(0);
    let chapter_fraction = if scrollable > 0 {
        f64::from(scroll_top.clamp(0, scrollable)) / f64::from(scrollable)
    } else {
        0.0
    };
    let progress = ((chapter_index as f64 + chapter_fraction) / chapter_count as f64) * 100.0;
    if !progress.is_finite() {
        return 0;
    }
    progress.clamp(0.0, 100.0).floor() as u8
}

/// 縦書き本文の横スクロール量を 0.0〜1.0 の章内到達率へ正規化する。
#[cfg(any(target_arch = "wasm32", test))]
fn vertical_scroll_fraction(scroll_left: f64, scroll_width: f64, client_width: f64) -> f64 {
    if !scroll_left.is_finite() || !scroll_width.is_finite() || !client_width.is_finite() {
        return 0.0;
    }
    let scrollable = scroll_width - client_width;
    if scrollable <= 0.0 {
        return 0.0;
    }
    (scroll_left.abs() / scrollable).clamp(0.0, 1.0)
}

/// 縦書き本文の横スクロール量から章内の到達率（0〜100%）を計算する。
///
/// `writing-mode: vertical-rl` では右から左への読み進みが `scrollLeft` に
/// 現れ、環境によって負方向へ進むため絶対値で正規化する。
#[cfg(any(target_arch = "wasm32", test))]
fn vertical_reading_progress_percent(scroll_left: f64, scroll_width: f64, client_width: f64) -> u8 {
    let fraction = vertical_scroll_fraction(scroll_left, scroll_width, client_width);
    if !fraction.is_finite() {
        return 0;
    }
    (fraction * 100.0).floor() as u8
}

/// 章位置と横スクロール率から縦書きモードの読書進捗（0〜100%）を計算する。
#[cfg(any(target_arch = "wasm32", test))]
fn vertical_chapter_progress_percent(
    chapter_index: usize,
    chapter_count: usize,
    scroll_left: f64,
    scroll_width: f64,
    client_width: f64,
) -> u8 {
    if chapter_count == 0 || chapter_index >= chapter_count {
        return 0;
    }
    let chapter_fraction = f64::from(vertical_reading_progress_percent(
        scroll_left,
        scroll_width,
        client_width,
    )) / 100.0;
    let progress = ((chapter_index as f64 + chapter_fraction) / chapter_count as f64) * 100.0;
    if !progress.is_finite() {
        return 0;
    }
    progress.clamp(0.0, 100.0).floor() as u8
}

/// 本文領域のスクロール位置・内容高・表示高を取得する。
#[cfg(target_arch = "wasm32")]
fn content_scroll_metrics() -> (i32, i32, i32) {
    let Some(window) = web_sys::window() else {
        return (0, 0, 0);
    };
    let Some(document) = window.document() else {
        return (0, 0, 0);
    };
    let Ok(Some(element)) = document.query_selector(".reader-content") else {
        return (0, 0, 0);
    };
    (
        element.scroll_top(),
        element.scroll_height(),
        element.client_height(),
    )
}

/// 本文領域の横スクロール位置・内容幅・表示幅を取得する（縦書き用）。
#[cfg(target_arch = "wasm32")]
fn content_horizontal_scroll_metrics() -> (f64, f64, f64) {
    let Some(window) = web_sys::window() else {
        return (0.0, 0.0, 0.0);
    };
    let Some(document) = window.document() else {
        return (0.0, 0.0, 0.0);
    };
    let Ok(Some(element)) = document.query_selector(".reader-content") else {
        return (0.0, 0.0, 0.0);
    };
    (
        f64::from(element.scroll_left()),
        f64::from(element.scroll_width()),
        f64::from(element.client_width()),
    )
}

/// 現在の章位置とスクロール状態から進捗率を求める。
#[cfg(target_arch = "wasm32")]
fn current_reading_progress(chapter_index: usize, chapter_count: usize, vertical: bool) -> u8 {
    if vertical {
        let (scroll_left, scroll_width, client_width) = content_horizontal_scroll_metrics();
        return vertical_chapter_progress_percent(
            chapter_index,
            chapter_count,
            scroll_left,
            scroll_width,
            client_width,
        );
    }
    let (scroll_top, scroll_height, client_height) = content_scroll_metrics();
    reading_progress_percent(
        chapter_index,
        chapter_count,
        scroll_top,
        scroll_height,
        client_height,
    )
}

/// 次の描画フレームで位置を適用し、実際の位置を保存する。
///
/// 本文の更新は非同期に DOM へ反映されるため、更新直後に
/// `getElementById` やスクロール位置の設定を行うと対象が古いことがある。
/// スクロール位置はレイアウトが終わるまで反映されないことがあるため、
/// 数フレームまで再試行する。
/// 位置の適用に必要な状態。再試行の間で共有するため `Clone` を持つ。
#[cfg(target_arch = "wasm32")]
#[derive(Clone)]
struct PositionApplyCtx {
    chapter_index: usize,
    fragment: Option<String>,
    scroll_top: Option<i32>,
    expected_images: usize,
    position_key: SharedPositionKey,
    /// 位置の適用中フラグ。適用中のスクロール保存を抑制する。
    applying: std::rc::Rc<std::cell::Cell<bool>>,
    /// 位置の適用を完了した時刻。適用直後のスクロール保存を抑制する。
    last_apply_time: std::rc::Rc<std::cell::Cell<f64>>,
    /// 章描画の世代。古い適用コールバックが新しい章を壊さないようにする。
    generation: u32,
    /// 現在の世代を保持する共有カウンタ。
    current_generation: std::rc::Rc<std::cell::Cell<u32>>,
    /// 状態メッセージの更新用（巨大画像の警告に使う）。
    set_status: std::rc::Rc<dyn Fn(String)>,
    /// 巨大画像を縮小するか（既定オフ）。
    downscale_images: bool,
    /// 生成した Blob URL の管理リスト。
    object_urls: std::rc::Rc<std::cell::RefCell<Vec<String>>>,
    /// 縮小 JPEG の品質（パーセント）。
    jpeg_quality: usize,
}

/// エクスポートのダウンロード名をローカル時刻のタイムスタンプ付きで作る。
#[cfg(target_arch = "wasm32")]
fn export_filename() -> String {
    let date = js_sys::Date::new_0();
    let pad = |value: u32| -> String { format!("{value:02}") };
    // getTimezoneOffset は「UTC - 現地」の分（JST なら -540）なので符号を反転する。
    let offset_minutes = -(date.get_timezone_offset() as i32);
    let sign = if offset_minutes < 0 { '-' } else { '+' };
    let absolute = offset_minutes.unsigned_abs();
    format!(
        "openrustbooks-{:04}{}{}-{}{}{}{}{:02}{:02}.json",
        date.get_full_year(),
        pad(date.get_month() + 1),
        pad(date.get_date()),
        pad(date.get_hours()),
        pad(date.get_minutes()),
        pad(date.get_seconds()),
        sign,
        absolute / 60,
        absolute % 60,
    )
}

/// 縮小後の Blob URL を `src` に設定し、実際に読み込まれた後に完了シグナルを付与する。
///
/// `load` リスナーを `src` の差し替えより前に登録することで、差し替えた画像の
/// 読み込み完了を取りこぼさない。E2E は `data-downscaled="1"` を待つ。
#[cfg(target_arch = "wasm32")]
fn set_downscaled_src(image: &web_sys::HtmlImageElement, url: &str) {
    let target = image.clone();
    let on_load = Closure::once_into_js(move || {
        let _ = target.set_attribute("data-downscaled", "1");
    });
    let _ = image.add_event_listener_with_callback("load", on_load.unchecked_ref());
    let _ = image.set_attribute("src", url);
}

/// 巨大画像を Canvas で縮小し、Blob URL を差し替える。
///
/// CSS の `max-width: 100%` で表示幅が決まる画像（自然幅が本文領域より大きい
/// もの）だけを対象にする。狭い画像を縮小すると表示サイズが変わり、
/// スクロール位置補正が壊れるため除外する。
#[cfg(target_arch = "wasm32")]
async fn downscale_large_images(
    object_urls: std::rc::Rc<std::cell::RefCell<Vec<String>>>,
    jpeg_quality: usize,
    attempt: u32,
    generation: u32,
    current_generation: std::rc::Rc<std::cell::Cell<u32>>,
) {
    const DOWNSCALE_THRESHOLD: u32 = 4000;
    const MIN_MAX_DIMENSION: u32 = 2000;
    const NATURAL_SIZE_RETRY_LIMIT: u32 = 20;
    const NATURAL_SIZE_RETRY_MS: i32 = 100;
    // 章が切り替わった後の遅延処理は、古い DOM・URL リストへ触れない。
    if generation != current_generation.get() {
        return;
    }
    let Some(window) = web_sys::window() else {
        return;
    };
    let Some(document) = window.document() else {
        return;
    };
    let Ok(images) = document.query_selector_all(".reader-html img") else {
        return;
    };
    let Ok(Some(content)) = document.query_selector(".reader-content") else {
        return;
    };
    let content_width = content.client_width().max(0) as u32;
    let max_dimension = MIN_MAX_DIMENSION.max(content_width);
    // 自然サイズが未確定の巨大画像候補が一枚でもあれば、今回はスキップして
    // 呼び出し単位で高々一度だけ再スケジュールする。
    let mut needs_retry = false;

    for index in 0..images.length() {
        let Some(node) = images.get(index) else {
            continue;
        };
        let Ok(image) = node.dyn_into::<web_sys::HtmlImageElement>() else {
            continue;
        };
        // 縮小済みの画像は対象外（再試行時の二重縮小を防ぐ）。
        if image.get_attribute("data-downscaled").as_deref() == Some("1") {
            continue;
        }
        let width = image.natural_width();
        let height = image.natural_height();
        // 4000px 超の候補でも、自然サイズが未確定（読み込み中）なら縮小できない。
        // 永久スキップを避けるため、今回は見送って後で再スケジュールする。
        if width == 0 || height == 0 {
            needs_retry = true;
            continue;
        }
        if width <= DOWNSCALE_THRESHOLD && height <= DOWNSCALE_THRESHOLD {
            continue;
        }
        // 表示幅が自然幅に依存する画像は縮小しない（レイアウト変化を避ける）。
        if width <= content_width {
            continue;
        }
        let scale = max_dimension as f64 / width.max(height) as f64;
        let target_width = (width as f64 * scale).round().max(1.0) as u32;
        let target_height = (height as f64 * scale).round().max(1.0) as u32;
        let Ok(canvas) = document.create_element("canvas") else {
            continue;
        };
        let Ok(canvas) = canvas.dyn_into::<web_sys::HtmlCanvasElement>() else {
            continue;
        };
        canvas.set_width(target_width);
        canvas.set_height(target_height);
        let Ok(Some(context)) = canvas.get_context("2d") else {
            continue;
        };
        let Ok(context) = context.dyn_into::<web_sys::CanvasRenderingContext2d>() else {
            continue;
        };
        if context
            .draw_image_with_html_image_element_and_dw_and_dh(
                &image,
                0.0,
                0.0,
                target_width as f64,
                target_height as f64,
            )
            .is_err()
        {
            continue;
        }
        let old_url = image.get_attribute("src").unwrap_or_default();
        // 元画像の MIME は resolve_images が付けた属性から得る。blob URL の
        // fetch はハングし得るため使わない。属性が無い/不正なら PNG を既定とし、
        // JPEG / WebP は属性経由で同じ形式のまま再エンコードする。
        let mime = image
            .get_attribute("data-source-mime")
            .filter(|value| matches!(value.as_str(), "image/jpeg" | "image/png" | "image/webp"))
            .unwrap_or_else(|| "image/png".to_string());
        let urls = std::rc::Rc::clone(&object_urls);
        let target = image.clone();
        let generation_cell = std::rc::Rc::clone(&current_generation);
        let callback = Closure::once_into_js(move |blob: web_sys::Blob| {
            let Ok(url) = web_sys::Url::create_object_url_with_blob(&blob) else {
                return;
            };
            // 描画世代が変わっていたら、作った URL を即座に破棄して
            // 古い画像・URL リストへ触れない（リークと二重 revoke を防ぐ）。
            if generation_cell.get() != generation {
                let _ = web_sys::Url::revoke_object_url(&url);
                return;
            }
            set_downscaled_src(&target, &url);
            urls.borrow_mut().push(url);
            if !old_url.is_empty() {
                let _ = web_sys::Url::revoke_object_url(&old_url);
            }
        });
        let callback: js_sys::Function = callback.unchecked_into();
        if mime == "image/jpeg" {
            // JPEG は品質を明示してブラウザ依存の既定値を避ける。
            let options = js_sys::Object::new();
            if js_sys::Reflect::set(
                &options,
                &JsValue::from_str("quality"),
                &JsValue::from_f64(jpeg_quality as f64 / 100.0),
            )
            .is_ok()
            {
                let _ = canvas.to_blob_with_type_and_encoder_options(
                    &callback,
                    &mime,
                    &JsValue::from(options),
                );
            }
        } else {
            let _ = canvas.to_blob_with_type(&callback, &mime);
        }
    }

    if needs_retry && attempt < NATURAL_SIZE_RETRY_LIMIT {
        let urls = std::rc::Rc::clone(&object_urls);
        let current = std::rc::Rc::clone(&current_generation);
        let retry = Closure::once_into_js(move || {
            if current.get() != generation {
                return;
            }
            let urls = std::rc::Rc::clone(&urls);
            let current = std::rc::Rc::clone(&current);
            wasm_bindgen_futures::spawn_local(async move {
                downscale_large_images(urls, jpeg_quality, attempt + 1, generation, current).await;
            });
        });
        let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(
            retry.unchecked_ref(),
            NATURAL_SIZE_RETRY_MS,
        );
    }
}

/// 本文の巨大画像を検出する（閾値より大きい場合のみ警告）。
#[cfg(target_arch = "wasm32")]
fn find_large_image() -> Option<String> {
    const LARGE_IMAGE_THRESHOLD: u32 = 4000;
    let document = web_sys::window()?.document()?;
    let images = document.query_selector_all(".reader-html img").ok()?;
    for index in 0..images.length() {
        let Some(node) = images.get(index) else {
            continue;
        };
        let Ok(image) = node.dyn_into::<web_sys::HtmlImageElement>() else {
            continue;
        };
        let width = image.natural_width();
        let height = image.natural_height();
        if width > LARGE_IMAGE_THRESHOLD || height > LARGE_IMAGE_THRESHOLD {
            return Some(format!(
                "大きな画像を検出しました（{width}x{height}）。警告のみで縮小は実行されません。より小さい画像を使用してください。"
            ));
        }
    }
    None
}

/// OS/ブラウザで「動きを減らす」設定が有効かどうか。
///
/// E2E が emulation を動的に切り替えるため、起動時にキャッシュせず
/// 位置を適用するたびに毎回読み直す。
#[cfg(target_arch = "wasm32")]
fn prefers_reduced_motion() -> bool {
    let Some(window) = web_sys::window() else {
        return false;
    };
    match window.match_media("(prefers-reduced-motion: reduce)") {
        Ok(Some(query)) => query.matches(),
        Ok(None) | Err(_) => false,
    }
}

#[cfg(target_arch = "wasm32")]
fn apply_position_after_render(ctx: PositionApplyCtx) {
    let deadline = now_millis() + IMAGE_SETTLE_MS;
    apply_position_frame(ctx, 0, deadline);
}

#[cfg(target_arch = "wasm32")]
fn apply_position_frame(ctx: PositionApplyCtx, attempt: u32, deadline: f64) {
    // より新しい章の描画が始まっていたら、画像待ちループに入る前にも
    // 破棄する（古い描画のループが無駄に回り続けるのを防ぐ）。
    if ctx.generation != ctx.current_generation.get() {
        return;
    }
    let Some(window) = web_sys::window() else {
        return;
    };
    // 画像の読み込みで本文の高さが変わると、同じ scrollTop が別の内容を指す。
    // 画像が DOM に現れて確定するまで（上限付きで）位置の適用を待つ。
    if !images_settled(ctx.expected_images) && now_millis() < deadline {
        let next = ctx.clone();
        let callback = Closure::once_into_js(move || {
            apply_position_frame(next, attempt, deadline);
        });
        let _ = window
            .set_timeout_with_callback_and_timeout_and_arguments_0(callback.unchecked_ref(), 0);
        return;
    }
    let callback = Closure::once_into_js(move || {
        // より新しい章の描画が始まっていたら、古い適用は破棄する。
        // 連続した章移動で前の章の先頭リセットが新しい章に効くのを防ぐ。
        if ctx.generation != ctx.current_generation.get() {
            return;
        }
        match ctx.fragment.as_deref() {
            Some(fragment) => scroll_to_fragment(fragment),
            None => match ctx.scroll_top {
                Some(offset) if offset > 0 => set_content_scroll_top(offset),
                _ => scroll_content_to_top(),
            },
        }
        let actual = content_scroll_top();
        let wanted = ctx.scroll_top.unwrap_or(0);
        // 要求した位置に届いていない場合は再試行する。スクロール位置は
        // レイアウトが終わるまで反映されないことがあるため。
        // フラグメント移動でも、画像のレイアウト確定前に scrollIntoView が
        // 走ると 0 のままになるため再試行する。
        // Reduce では画像確定待ちの後に 1 回だけ適用し、この再試行ループを
        // 回さない（位置保存や後始末は従来どおり必ず通す）。
        let reduced_motion = prefers_reduced_motion();
        let fragment_not_applied = ctx.fragment.is_some() && actual == 0;
        if !reduced_motion && ctx.fragment.is_some() && fragment_not_applied && attempt < 12 {
            // 画像のレイアウトが確定する前に scrollTop を設定すると 0 のまま
            // になるため、1 フレーム相当の間隔を空けて再試行する。
            let next = ctx.clone();
            let retry = Closure::once_into_js(move || {
                apply_position_frame(next, attempt + 1, deadline);
            });
            if let Some(retry_window) = web_sys::window() {
                let _ = retry_window.set_timeout_with_callback_and_timeout_and_arguments_0(
                    retry.unchecked_ref(),
                    16,
                );
            }
            return;
        }
        if !reduced_motion && ctx.fragment.is_none() && actual != wanted && attempt < 3 {
            apply_position_frame(ctx.clone(), attempt + 1, deadline);
            return;
        }
        // フラグメント移動のときだけ、適用後の位置を保存する。
        // None の場合は render_chapter で既に保存済み。
        if ctx.fragment.is_some()
            && let Some(key) = ctx.position_key.borrow().as_ref()
        {
            save_position(
                key,
                &SavedPosition {
                    chapter_index: ctx.chapter_index,
                    fragment: ctx.fragment.clone(),
                    scroll_top: actual,
                    saved_at: 0.0,
                },
            );
        }
        // 巨大画像を検出しても表示は変えず、警告だけを出す。
        if let Some(message) = find_large_image() {
            (ctx.set_status)(message);
        }
        if ctx.downscale_images {
            let urls = std::rc::Rc::clone(&ctx.object_urls);
            let quality = ctx.jpeg_quality;
            let current = std::rc::Rc::clone(&ctx.current_generation);
            let generation = ctx.generation;
            wasm_bindgen_futures::spawn_local(async move {
                downscale_large_images(urls, quality, 0, generation, current).await;
            });
        }
        ctx.last_apply_time.set(now_millis());
        ctx.applying.set(false);
    });
    let _ =
        window.set_timeout_with_callback_and_timeout_and_arguments_0(callback.unchecked_ref(), 0);
}

/// 画像の拡張子から MIME タイプを推定する。
#[cfg(target_arch = "wasm32")]
fn mime_for_path(path: &str) -> &'static str {
    let path = path.split(['#', '?']).next().unwrap_or(path);
    let extension = path
        .rsplit_once('.')
        .map(|(_, extension)| extension)
        .unwrap_or("");
    match extension.to_ascii_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "bmp" => "image/bmp",
        "avif" => "image/avif",
        _ => "application/octet-stream",
    }
}

/// SVG からスクリプト実行と外部リソース参照の経路を除去したバイト列を返す。
///
/// 実装は core の [`sanitize_svg_wasm`] に一本化した（旧 DomParser 手動実装は
/// 削除）。fail-closed の契約も core 側が担う。
#[cfg(target_arch = "wasm32")]
fn sanitize_svg_bytes(bytes: &[u8]) -> Option<Vec<u8>> {
    sanitize_svg_wasm(bytes)
}

/// バイト列から Blob URL を作る。呼び出し側が寿命を管理する。
#[cfg(target_arch = "wasm32")]
fn object_url_for(bytes: &[u8], href: &str) -> Result<String, JsValue> {
    let mime = mime_for_path(href);
    // SVG は Blob URL を直接開かれるとアプリのオリジンで評価されるため、
    // スクリプトの経路を除去してから Blob にする。
    let payload = if mime == "image/svg+xml" {
        match sanitize_svg_bytes(bytes) {
            Some(safe) => safe,
            None => return Err(JsValue::from_str("Failed to sanitize SVG.")),
        }
    } else {
        bytes.to_vec()
    };
    let parts = js_sys::Array::new();
    parts.push(&js_sys::Uint8Array::from(payload.as_slice()));
    let options = web_sys::BlobPropertyBag::new();
    options.set_type(mime);
    let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(parts.as_ref(), &options)?;
    web_sys::Url::create_object_url_with_blob(&blob)
}

/// SVG ルート要素の `width` / `height` を自然寸法として読む。
///
/// 数値のみ許容し、0・上限超え・単位付き・viewBox のみの場合は `None`
/// （属性を付けない）。ADR-0136 の方針に従い、絶対サイズがブラウザ依存の
/// viewBox からは寸法を推測しない。
#[cfg(target_arch = "wasm32")]
fn svg_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    let text = String::from_utf8(bytes.to_vec()).ok()?;
    let parser = web_sys::DomParser::new().ok()?;
    let document = parser
        .parse_from_string(&text, web_sys::SupportedType::ImageSvgXml)
        .ok()?;
    let root = document.document_element()?;
    let width = parse_svg_dimension(&root.get_attribute("width")?)?;
    let height = parse_svg_dimension(&root.get_attribute("height")?)?;
    Some((width, height))
}

#[cfg(target_arch = "wasm32")]
fn parse_svg_dimension(value: &str) -> Option<u32> {
    let value = value.trim().parse::<u32>().ok()?;
    if value == 0 || value > openrustbooks_core::MAX_DIMENSION {
        return None;
    }
    Some(value)
}

/// 解決できた画像に自然寸法の `width` / `height` を付与する（ADR-0136）。
///
/// ラスター形式は core の pure 関数（`imagesize`）でヘッダーから取得する。
/// SVG は `imagesize` の対象外なのでルート要素の属性を読み、img 側の既存
/// 属性は上書きしない。取得できない場合は何も付けない（fail-closed）。
/// 付けた属性は縦横比の予約のみに使い、警告・縮小判定は naturalWidth に
/// 依存した既存ロジックのまま変更しない。
#[cfg(target_arch = "wasm32")]
fn apply_image_dimensions(image: &web_sys::HtmlImageElement, bytes: &[u8], mime: &str) {
    let dimensions = if mime == "image/svg+xml" {
        svg_dimensions(bytes)
    } else {
        openrustbooks_core::wasm::image_dimensions_wasm(bytes).and_then(|values| {
            match values.as_slice() {
                [width, height] => Some((*width, *height)),
                _ => None,
            }
        })
    };
    let Some((width, height)) = dimensions else {
        return;
    };
    let respect_existing = mime == "image/svg+xml";
    if !respect_existing || !image.has_attribute("width") {
        let _ = image.set_attribute("width", &width.to_string());
    }
    if !respect_existing || !image.has_attribute("height") {
        let _ = image.set_attribute("height", &height.to_string());
    }
}

/// `src` を削除した画像からは予約寸法も落とす（ゴーストボックス対策）。
#[cfg(target_arch = "wasm32")]
fn clear_image_dimensions(image: &web_sys::HtmlImageElement) {
    let _ = image.remove_attribute("width");
    let _ = image.remove_attribute("height");
}

/// サニタイズ済み HTML の画像を Blob URL に置き換える。
///
/// 解決できない画像は `src` を削除し、alt テキストだけを残す。Blob URL を設定
/// した画像には描画の世代・章を記録し、error リスナーが現在の描画だけに失敗の
/// 印を付けられるようにする（ADR-0225）。
#[cfg(target_arch = "wasm32")]
fn resolve_images(
    book: &WasmEpubBook,
    index: usize,
    generation: u32,
    html: &str,
) -> Result<(String, Vec<String>), JsValue> {
    let parser = web_sys::DomParser::new()?;
    let document = parser.parse_from_string(html, web_sys::SupportedType::TextHtml)?;
    let Some(body) = document.body() else {
        return Ok((html.to_string(), Vec::new()));
    };
    let images = body.query_selector_all("img[src]")?;
    let mut urls = Vec::new();
    for position in 0..images.length() {
        let Some(node) = images.get(position) else {
            continue;
        };
        let Ok(image) = node.dyn_into::<web_sys::HtmlImageElement>() else {
            continue;
        };
        let Some(src) = web_sys::Element::get_attribute(&image, "src") else {
            continue;
        };
        let mime = mime_for_path(&src);
        match book.chapter_resource(index, src.clone()) {
            Ok(bytes) => match object_url_for(&bytes, &src) {
                Ok(url) => {
                    // デコードを非同期にして本文の描画をブロックしない。
                    // `loading="lazy"` は付けない（位置補正が `complete` を
                    // 待つため、画面外の画像が永久に未完了になる）。
                    let _ = image.set_attribute("decoding", "async");
                    // 縮小時の MIME 判定は blob URL の fetch に依存せず、この属性から得る
                    // （fetch はハングし得るため）。
                    let _ = image.set_attribute("data-source-mime", mime);
                    // error リスナーが現在の描画の画像だけを記録できるように、
                    // Blob URL を設定した img に世代と章を埋め込む。
                    let _ = image
                        .set_attribute(IMAGE_RENDER_GENERATION_ATTRIBUTE, &generation.to_string());
                    let _ = image.set_attribute(IMAGE_RENDER_CHAPTER_ATTRIBUTE, &index.to_string());
                    apply_image_dimensions(&image, &bytes, mime);
                    image.set_attribute("src", &url)?;
                    urls.push(url);
                }
                Err(_) => {
                    image.remove_attribute("src").ok();
                    clear_image_dimensions(&image);
                }
            },
            Err(_) => {
                image.remove_attribute("src").ok();
                clear_image_dimensions(&image);
            }
        }
    }
    Ok((body.inner_html(), urls))
}

/// 読書位置を保存する localStorage のキーの接頭辞。
#[cfg(target_arch = "wasm32")]
const POSITION_KEY_PREFIX: &str = "openrustbooks:position:";

/// 保持する読書位置の最大件数。
#[cfg(target_arch = "wasm32")]
const POSITION_LIMIT: usize = 40;

/// 読書位置の寿命（日）。
#[cfg(target_arch = "wasm32")]
const POSITION_MAX_AGE_DAYS: f64 = 90.0;

/// 容量超過時に残す件数。
#[cfg(target_arch = "wasm32")]
const POSITION_MIN_KEEP: usize = 10;

/// 読書位置のキーを複数のコールバックで共有するための型。
#[cfg(target_arch = "wasm32")]
type SharedPositionKey = std::rc::Rc<std::cell::RefCell<Option<String>>>;

/// 章を描画するコールバックの型。(章インデックス, フラグメント, スクロール位置)。
#[cfg(target_arch = "wasm32")]
type RenderChapter = std::rc::Rc<dyn Fn(usize, Option<String>, Option<i32>)>;

/// localStorage に保存する読書位置。
#[cfg(target_arch = "wasm32")]
#[derive(serde::Deserialize, serde::Serialize, Clone)]
struct SavedPosition {
    #[serde(rename = "chapterIndex")]
    chapter_index: usize,
    fragment: Option<String>,
    /// 章内のスクロール位置（px）。旧形式の保存値には無いので 0 とする。
    #[serde(rename = "scrollTop", default)]
    scroll_top: i32,
    /// 保存した時刻（Unix ミリ秒）。旧形式の保存値には無いので 0 とする。
    #[serde(rename = "savedAt", default)]
    saved_at: f64,
}

/// EPUB ファイルから読書位置のキーを作る。
#[cfg(target_arch = "wasm32")]
fn position_key(file: &web_sys::File) -> String {
    format!(
        "{POSITION_KEY_PREFIX}{}:{}:{}",
        file.name(),
        file.size(),
        file.last_modified()
    )
}

/// 保存された読書位置を読む。localStorage が使えない場合は `None`。
#[cfg(target_arch = "wasm32")]
fn load_position(key: &str) -> Option<SavedPosition> {
    let storage = web_sys::window()?.local_storage().ok()??;
    let raw = storage.get_item(key).ok()??;
    serde_json::from_str(&raw).ok()
}

/// 現在時刻（Unix ミリ秒）を返す。
#[cfg(target_arch = "wasm32")]
fn now_millis() -> f64 {
    js_sys::Date::now()
}

/// 保存時刻をローカルタイムの `YYYY-MM-DD HH:MM` に整形する。
/// `saved_at` が 0（旧データ）の場合は空文字を返す。
#[cfg(target_arch = "wasm32")]
fn format_saved_at(saved_at: f64) -> String {
    if saved_at <= 0.0 {
        return String::new();
    }
    let date = js_sys::Date::new(&JsValue::from_f64(saved_at));
    let pad = |value: u32| -> String { format!("{value:02}") };
    let year = date.get_full_year();
    let month = pad(date.get_month() + 1);
    let day = pad(date.get_date());
    let hour = pad(date.get_hours());
    let minute = pad(date.get_minutes());
    format!("{year:04}-{month}-{day} {hour}:{minute}")
}

/// `openrustbooks:position:` のキーと保存時刻（Unix ミリ秒）を列挙する。
#[cfg(target_arch = "wasm32")]
fn list_positions(storage: &web_sys::Storage) -> Vec<(String, f64)> {
    let Ok(length) = storage.length() else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    for index in 0..length {
        let Ok(Some(key)) = storage.key(index) else {
            continue;
        };
        if !key.starts_with(POSITION_KEY_PREFIX) {
            continue;
        }
        let saved_at = storage
            .get_item(&key)
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str::<SavedPosition>(&raw).ok())
            .map(|position| position.saved_at)
            .unwrap_or(0.0);
        entries.push((key, saved_at));
    }
    entries
}

/// 保存時刻の新しい順に並べ替える（`savedAt` が 0 の旧形式は最も古い扱い）。
#[cfg(target_arch = "wasm32")]
fn sort_newest_first(entries: &mut [(String, f64)]) {
    entries.sort_by(|left, right| {
        let left_time = if left.1 > 0.0 {
            left.1
        } else {
            f64::NEG_INFINITY
        };
        let right_time = if right.1 > 0.0 {
            right.1
        } else {
            f64::NEG_INFINITY
        };
        right_time
            .partial_cmp(&left_time)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
}

/// 読書位置を掃除する。
///
/// 寿命（90 日）を過ぎたエントリを削除し、件数が上限（40）を超えていれば
/// 古い順に削除する。`keep` に渡したキー（現在開いている本）は必ず残す。
/// 読書位置以外のキーには触らない。
#[cfg(target_arch = "wasm32")]
fn prune_positions(storage: &web_sys::Storage, keep: &str) {
    let cutoff = now_millis() - POSITION_MAX_AGE_DAYS * 24.0 * 60.0 * 60.0 * 1000.0;
    for (key, saved_at) in list_positions(storage) {
        if key == keep {
            continue;
        }
        // `savedAt` が 0 の旧形式は寿命判定の対象にしない（件数上限で扱う）。
        if saved_at > 0.0 && saved_at < cutoff {
            let _ = storage.remove_item(&key);
        }
    }

    let remaining = list_positions(storage);
    if remaining.len() <= POSITION_LIMIT {
        return;
    }
    let has_current = remaining.iter().any(|(key, _)| key == keep);
    let budget = if has_current {
        POSITION_LIMIT.saturating_sub(1)
    } else {
        POSITION_LIMIT
    };
    let mut others: Vec<(String, f64)> = remaining
        .into_iter()
        .filter(|(key, _)| key != keep)
        .collect();
    sort_newest_first(&mut others);
    for (key, _) in others.into_iter().skip(budget) {
        let _ = storage.remove_item(&key);
    }
}

/// 保存失敗を利用者へ通知する共通メッセージ（機微情報は含めない）。
const SAVE_ERROR_MESSAGE: &str =
    "保存に失敗しました。ブラウザの設定または空き容量を確認してください。";

/// 保存失敗通知の送信先（ADR-0164 のリスナー競合を解消する）。
///
/// 送信先ごとにイベント名を分ける。リスナーは Owner 破棄時に解除するが、
/// 同じイベントを両画面が購読すると status が競合するため送信先で分ける。
/// イベントへ載せるのは送信先を表すイベント名だけで、本文・値・キー名は
/// 含めない（ADR-0154 の redaction 方針を維持）。
#[derive(Clone, Copy)]
enum SaveErrorTarget {
    /// Reader の保存失敗通知は wasm ビルドだけが発行する（native の Reader は stub）。
    #[cfg(target_arch = "wasm32")]
    Reader,
    Editor,
}

impl SaveErrorTarget {
    /// 各画面のリスナーが購読するイベント名。
    fn event_name(self) -> &'static str {
        match self {
            #[cfg(target_arch = "wasm32")]
            Self::Reader => "openrustbooks:save-error:reader",
            Self::Editor => "openrustbooks:save-error:editor",
        }
    }
}

/// Reader の操作失敗を console.error へ操作名だけの固定文言で通知する。
///
/// 生エラー（JsValue / CoreError の Debug や to_string）はパス・本文・URL を
/// 含み得るため渡さない（ADR-0098 / 0103 / 0154）。
#[cfg(target_arch = "wasm32")]
fn report_reader_error(operation: &str) {
    web_sys::console::error_1(&JsValue::from_str(&format!("openrustbooks: {operation}")));
}

/// ファイル読込失敗の status 固定文言。
#[cfg(target_arch = "wasm32")]
const FILE_READ_FAILED_MESSAGE: &str = "ファイルの読み込みに失敗しました。もう一度お試しください。";
/// EPUB オープン失敗の status 固定文言。
#[cfg(target_arch = "wasm32")]
const EPUB_OPEN_FAILED_MESSAGE: &str =
    "EPUB を開けませんでした。形式が未対応かファイルが破損している可能性があります。";
/// 章一覧の読込失敗の status 固定文言。
#[cfg(target_arch = "wasm32")]
const CHAPTER_LIST_FAILED_MESSAGE: &str = "章一覧を読み込めませんでした。";
/// 章描画の失敗の status 固定文言。
#[cfg(target_arch = "wasm32")]
const CHAPTER_RENDER_FAILED_MESSAGE: &str = "章を表示できませんでした。";
/// リンク解決の失敗の status 固定文言。
#[cfg(target_arch = "wasm32")]
const LINK_RESOLUTION_FAILED_MESSAGE: &str = "リンクを解決できませんでした。";
/// 目次の解析失敗の status 固定文言（生エラー・href は出さない）。
#[cfg(target_arch = "wasm32")]
const TOC_PARSE_FAILED_MESSAGE: &str = "目次を読み込めませんでした。";
/// ランドマークの解析失敗の status 固定文言。
#[cfg(target_arch = "wasm32")]
const LANDMARK_PARSE_FAILED_MESSAGE: &str = "ランドマークを読み込めませんでした。";
/// ページ一覧の解析失敗の status 固定文言。
#[cfg(target_arch = "wasm32")]
const PAGE_LIST_PARSE_FAILED_MESSAGE: &str = "ページ一覧を読み込めませんでした。";
/// 現在値保護でバックアップの表示設定を復元しなかった場合の status 固定文言。
/// 設定値・キー・パスは載せない。
#[cfg(target_arch = "wasm32")]
const SETTINGS_PRESERVED_MESSAGE: &str =
    "表示設定は現在の値を保持しました。バックアップの表示設定は復元されていません。";

/// localStorage の保存失敗をコンソールと status に通知する。
///
/// wasm では tracing の出力が確認しづらいため `console.error` を使う。
/// save 関数は `set_status` を直接持たないので、window へのカスタムイベントで
/// 送信先の画面へ伝え、そこで status を更新する。通常の `Event` を使い、
/// 本文・値・キー名はイベントにも固定文言にも載せない。
fn report_save_failure(context: &str, target: SaveErrorTarget) {
    web_sys::console::error_1(&JsValue::from_str(&format!(
        "openrustbooks: {context} の保存に失敗しました"
    )));
    if let Some(window) = web_sys::window()
        && let Ok(event) = web_sys::Event::new(target.event_name())
    {
        let _ = window.dispatch_event(&event);
    }
}

// 容量超過で削除した件数・残件数・再保存結果を Reader のリスナーへ渡す一時領域。
//
// `dispatch_event` は同期なので、ペイロードは thread_local に置き、リスナーが
// 読み取った時点でクリアする。イベント自体は常に素の `Event` のままで、
// キー名・ファイル名・生エラーは一切載せない（数値と成否だけを渡す）。
// `Event` 型をこの領域へ保持しないこと（ADR-0164 の event 分離を崩さない）。
#[cfg(target_arch = "wasm32")]
thread_local! {
    static POSITION_PRUNE_NOTICE: std::cell::Cell<Option<(usize, usize, bool)>> =
        std::cell::Cell::new(None);
}

/// リスナーが削除通知のペイロードを読み取り、同時にクリアする。
#[cfg(target_arch = "wasm32")]
fn take_position_prune_notice() -> Option<(usize, usize, bool)> {
    POSITION_PRUNE_NOTICE.take()
}

/// 削除通知のペイロードから利用者向け status 文言を作る（数値のみ）。
#[cfg(target_arch = "wasm32")]
fn position_prune_status(deleted: usize, remaining: usize, saved: bool) -> String {
    if saved {
        format!(
            "空き容量を確保するため古い読書位置を {deleted} 件削除しました（残り {remaining} 件）。バックアップはエクスポートから保存できます。"
        )
    } else {
        format!(
            "空き容量不足で読書位置を {deleted} 件削除しましたが保存できませんでした（残り {remaining} 件）。"
        )
    }
}

/// 容量超過による古い位置の削除結果を console と Reader の status へ通知する。
///
/// `SaveErrorTarget::Reader` と同じカスタムイベントで status へ届けるが、
/// 文言は保存失敗の固定文言とは別で、数値（削除件数・残件数・成否）だけを
/// thread_local 経由で渡す。`dispatch_event` 後にペイロードを必ずクリアし、
/// リスナーが居ない場合も次回通知へ持ち越さない。
#[cfg(target_arch = "wasm32")]
fn report_position_prune(deleted: usize, remaining: usize, saved: bool) {
    if saved {
        web_sys::console::log_1(&JsValue::from_str(&format!(
            "openrustbooks: 読書位置を {deleted} 件削除しました（残り {remaining} 件）"
        )));
    } else {
        web_sys::console::error_1(&JsValue::from_str(&format!(
            "openrustbooks: 空き容量不足で読書位置を {deleted} 件削除しましたが保存できませんでした（残り {remaining} 件）"
        )));
    }
    POSITION_PRUNE_NOTICE.set(Some((deleted, remaining, saved)));
    if let Some(window) = web_sys::window()
        && let Ok(event) = web_sys::Event::new(SaveErrorTarget::Reader.event_name())
    {
        let _ = window.dispatch_event(&event);
    }
    // dispatch_event は同期。リスナーが take 済みでも必ずクリアする。
    POSITION_PRUNE_NOTICE.set(None);
}

/// インポート JSON のサイズ上限（8 MiB）。
///
/// core::io::DEFAULT_MAX_READ_BYTES（256 MiB）は EPUB などのバイナリを
/// ストリーミングで読むための上限であり、そのまま JSON に流用すると
/// `serde_json::Value` の展開で元テキストに加えて数百 MB のツリーを確保し、
/// ブラウザタブのヒープを枯渇させ得る。したがって core の上限からは導出せず、
/// バックアップ JSON 専用の実用値として固定する（R3-SE01 / ADR-0317）。
#[cfg(any(target_arch = "wasm32", test))]
const IMPORT_JSON_MAX_BYTES: f64 = 8.0 * 1024.0 * 1024.0;

/// 上限超過のインポートを拒否する際の固定文言。
/// パス・サイズ値・ファイル名・キー・値は一切出さない（R3-IV01）。
#[cfg(any(target_arch = "wasm32", test))]
const IMPORT_JSON_TOO_LARGE_MESSAGE: &str = "ファイルが大きすぎます。";

/// 構造制限の固定上限。正規のエクスポートはトップレベル 5 キー、
/// positions / settings は高々数千件、深さは 4 程度なので、これらは
/// 十分に余裕のある拒否閾値である。上限値は利用者向け文言へ出さない。
#[cfg(any(target_arch = "wasm32", test))]
const IMPORT_JSON_MAX_TOP_LEVEL_KEYS: usize = 64;
#[cfg(any(target_arch = "wasm32", test))]
const IMPORT_JSON_MAX_SECTION_KEYS: usize = 10_000;
#[cfg(any(target_arch = "wasm32", test))]
const IMPORT_JSON_MAX_SETTINGS_KEYS: usize = 64;
#[cfg(any(target_arch = "wasm32", test))]
const IMPORT_JSON_MAX_STRING_BYTES: usize = 2 * 1024 * 1024;
#[cfg(any(target_arch = "wasm32", test))]
const IMPORT_JSON_MAX_DEPTH: usize = 16;
/// ノード総数の上限。バイト上限内でも `[null,...]` のような入力で
/// Value のノード数が膨らむため、全体の確保量もここで抑える。
#[cfg(any(target_arch = "wasm32", test))]
const IMPORT_JSON_MAX_NODES: usize = 20_000;

/// `file.text()` の前に呼ぶ fail-closed なサイズ検査。
#[cfg(any(target_arch = "wasm32", test))]
fn import_json_exceeds_limit(size: f64) -> bool {
    size > IMPORT_JSON_MAX_BYTES
}

/// 構造走査中のコンテナ種別。トップレベルの positions / settings だけを
/// 個別のキー上限で検査し、それ以外は一律のセクション上限を適用する。
#[cfg(any(target_arch = "wasm32", test))]
#[derive(Clone, Copy)]
enum ImportJsonSection {
    Root,
    Positions,
    Settings,
    Other,
}

/// `serde_json::Value` を組み立てる前に構造を走査するビジター。
///
/// 各ノードの確保をカウントし、キー数・文字列長・深さ・ノード総数が
/// 固定上限を超えた時点で打ち切る。エラー文言は内部で捨てられ、
/// 利用者には `IMPORT_JSON_TOO_LARGE_MESSAGE` だけが返る。
#[cfg(any(target_arch = "wasm32", test))]
struct ImportJsonStructureVisitor<'a> {
    depth: usize,
    section: ImportJsonSection,
    budget: &'a std::cell::Cell<usize>,
}

#[cfg(any(target_arch = "wasm32", test))]
impl<'a> ImportJsonStructureVisitor<'a> {
    /// 1 ノード分の予算を消費する。
    fn charge(&self) -> Result<(), String> {
        let used = self.budget.get();
        if used >= IMPORT_JSON_MAX_NODES {
            return Err("node budget exceeded".to_string());
        }
        self.budget.set(used + 1);
        Ok(())
    }

    /// キー・値の文字列長を検査する。
    fn check_string(value: &str) -> Result<(), String> {
        if value.len() > IMPORT_JSON_MAX_STRING_BYTES {
            return Err("string length exceeded".to_string());
        }
        Ok(())
    }
}

#[cfg(any(target_arch = "wasm32", test))]
impl<'de, 'a> serde::de::Visitor<'de> for ImportJsonStructureVisitor<'a> {
    type Value = ();

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a JSON value within import limits")
    }

    fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
    where
        A: serde::de::MapAccess<'de>,
    {
        if self.depth > IMPORT_JSON_MAX_DEPTH {
            return Err(serde::de::Error::custom("depth exceeded"));
        }
        self.charge().map_err(serde::de::Error::custom)?;
        let key_limit = match self.section {
            ImportJsonSection::Root => IMPORT_JSON_MAX_TOP_LEVEL_KEYS,
            ImportJsonSection::Settings => IMPORT_JSON_MAX_SETTINGS_KEYS,
            ImportJsonSection::Positions | ImportJsonSection::Other => IMPORT_JSON_MAX_SECTION_KEYS,
        };
        let mut count = 0_usize;
        while let Some(key) = map.next_key::<String>()? {
            count += 1;
            if count > key_limit {
                return Err(serde::de::Error::custom("key count exceeded"));
            }
            Self::check_string(&key).map_err(serde::de::Error::custom)?;
            let child_section = match self.section {
                ImportJsonSection::Root if key == "positions" => ImportJsonSection::Positions,
                ImportJsonSection::Root if key == "settings" => ImportJsonSection::Settings,
                _ => ImportJsonSection::Other,
            };
            map.next_value_seed(ImportJsonStructureSeed {
                depth: self.depth + 1,
                section: child_section,
                budget: self.budget,
            })?;
        }
        Ok(())
    }

    fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
    where
        A: serde::de::SeqAccess<'de>,
    {
        if self.depth > IMPORT_JSON_MAX_DEPTH {
            return Err(serde::de::Error::custom("depth exceeded"));
        }
        self.charge().map_err(serde::de::Error::custom)?;
        let mut count = 0_usize;
        while seq
            .next_element_seed(ImportJsonStructureSeed {
                depth: self.depth + 1,
                section: ImportJsonSection::Other,
                budget: self.budget,
            })?
            .is_some()
        {
            count += 1;
            if count > IMPORT_JSON_MAX_SECTION_KEYS {
                return Err(serde::de::Error::custom("element count exceeded"));
            }
        }
        Ok(())
    }

    fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        self.charge().map_err(E::custom)?;
        Self::check_string(value).map_err(E::custom)
    }

    fn visit_string<E>(self, value: String) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        self.visit_str(&value)
    }

    fn visit_u64<E>(self, _value: u64) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        self.charge().map_err(E::custom)
    }

    fn visit_i64<E>(self, _value: i64) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        self.charge().map_err(E::custom)
    }

    fn visit_f64<E>(self, _value: f64) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        self.charge().map_err(E::custom)
    }

    fn visit_bool<E>(self, _value: bool) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        self.charge().map_err(E::custom)
    }

    fn visit_none<E>(self) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        self.charge().map_err(E::custom)
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        self.charge().map_err(E::custom)
    }
}

/// 再帰的な構造走査のためのシード。
#[cfg(any(target_arch = "wasm32", test))]
struct ImportJsonStructureSeed<'a> {
    depth: usize,
    section: ImportJsonSection,
    budget: &'a std::cell::Cell<usize>,
}

#[cfg(any(target_arch = "wasm32", test))]
impl<'de, 'a> DeserializeSeed<'de> for ImportJsonStructureSeed<'a> {
    type Value = ();

    fn deserialize<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
    where
        D: serde::de::Deserializer<'de>,
    {
        deserializer.deserialize_any(ImportJsonStructureVisitor {
            depth: self.depth,
            section: self.section,
            budget: self.budget,
        })
    }
}

/// 構造走査の失敗種別。構文エラーは既存の「JSON の解析に失敗しました」へ、
/// 上限超過は `IMPORT_JSON_TOO_LARGE_MESSAGE` へ変換するため区別する。
#[cfg(any(target_arch = "wasm32", test))]
#[derive(Debug, PartialEq, Eq)]
enum ImportJsonStructureError {
    Syntax,
    Limit,
}

/// `serde_json::Value` 化の前に、構造が固定上限内かどうかを判定する。
/// Value を一切組み立てないため、拒否時のヒープ確保を抑えられる。
/// 上限超過は `Limit`、JSON として不正な構文は `Syntax` を返す。
#[cfg(any(target_arch = "wasm32", test))]
fn import_json_structure_allowed(raw: &str) -> Result<(), ImportJsonStructureError> {
    let budget = std::cell::Cell::new(0_usize);
    let mut deserializer = serde_json::Deserializer::from_str(raw);
    let result = ImportJsonStructureSeed {
        depth: 1,
        section: ImportJsonSection::Root,
        budget: &budget,
    }
    .deserialize(&mut deserializer);
    match result {
        Ok(()) => Ok(()),
        // 上限超過は `serde::de::Error::custom` 由来なので serde_json では
        // Category::Data になる。それ以外は構文エラーとして扱い、既存の
        // 解析エラー文言を維持する（E2E の文言・check 名は変更しない）。
        Err(error) => match error.classify() {
            serde_json::error::Category::Data => Err(ImportJsonStructureError::Limit),
            serde_json::error::Category::Syntax
            | serde_json::error::Category::Eof
            | serde_json::error::Category::Io => Err(ImportJsonStructureError::Syntax),
        },
    }
}

/// 下書きの最大サイズ（UTF-8 バイト数）。これを超える本文は保存しない。
const EDITOR_DRAFT_MAX_BYTES: usize = 1_048_576;

/// 下書きが上限を超えたときの固定文言。本文・サイズ値は載せない。
const EDITOR_DRAFT_TOO_LARGE_MESSAGE: &str = "下書きが大きすぎて保存できません";

/// 上限超の下書きを復元したときの固定文言。本文・サイズ値は載せない。
const EDITOR_DRAFT_TOO_LARGE_RESTORED_MESSAGE: &str =
    "保存済みの下書きが大きすぎます。編集して保存してください。";

/// 入力から自動保存までの固定遅延（ms）。Web 側から設定が渡されていないため
/// 固定値を使う（設定連携は将来の契約変更として ADR に記録する）。
/// 連続入力で status の aria-live 通知が溢れないようデバウンスする。
const EDITOR_AUTOSAVE_DELAY_MS: i32 = 800;

/// 入力直後に未保存状態を伝える文言。
const EDITOR_UNSAVED_MESSAGE: &str = "未保存の変更があります";

/// 自動保存に成功したことを伝える文言。
const EDITOR_AUTOSAVED_MESSAGE: &str = "下書きを自動保存しました";

/// IPC 本文と異なるローカル下書きを復元したときの固定文言。
/// 本文・サイズ・path は一切含まない。
const EDITOR_DRAFT_RESTORED_DIFFERENT_MESSAGE: &str =
    "ローカルの下書きを復元しました。保存済みの内容と異なります";

/// ディスク保存の成否を伝える固定日本語文言。IPC の code / message / path は出さない。
const SAVE_TO_DISK_SUCCESS_MESSAGE: &str = "文書を保存しました";
const SAVE_TO_DISK_ERROR_MESSAGE: &str = "文書を保存できませんでした";
/// 保存自体は成功したがローカル下書きを消せなかった場合の固定文言。
const SAVE_TO_DISK_DRAFT_CLEAR_FAILED_MESSAGE: &str =
    "文書を保存しましたが、ローカルの下書きを削除できませんでした";

/// sample / e2e の固定 id は IPC を持たないため get_document_content を呼ばない。
fn is_placeholder_doc_id(id: &str) -> bool {
    matches!(id, "sample" | "e2e")
}

/// `save_document` へ渡す引数を組み立てる。有効 UUID 以外は受け付けない。
/// placeholder は desktop に登録されていないため IPC へ渡さない（fail-closed）。
/// 引数は id と content の 2 つだけに固定する。
fn save_document_request(id: &str, content: &str) -> Option<serde_json::Value> {
    if !is_uuid_id(id) {
        return None;
    }
    Some(serde_json::json!({ "id": id, "content": content }))
}

/// エディタの下書きを保存する localStorage キーの接頭辞。
const EDITOR_DRAFT_KEY_PREFIX: &str = "openrustbooks:editor:";

/// ドキュメント ID から下書きキーを作る。
fn editor_draft_key(doc_id: &str) -> String {
    format!("{EDITOR_DRAFT_KEY_PREFIX}{doc_id}")
}

/// 下書き本文を読み込む。localStorage が使えない・キーが無い場合は `None`。
fn load_editor_draft(doc_id: &str) -> Option<String> {
    let storage = web_sys::window()?.local_storage().ok()??;
    storage.get_item(&editor_draft_key(doc_id)).ok()?
}

/// 下書き本文を保存する。本文は status / console に出さず、失敗時は
/// ADR-0154 の共通通知（カスタムイベント + console.error）だけを発行する。
fn save_editor_draft(doc_id: &str, content: &str) -> bool {
    // 上限超は set_item を一切呼ばずに失敗通知だけ出す（本文・サイズは渡さない）。
    if content.len() > EDITOR_DRAFT_MAX_BYTES {
        report_save_failure("下書き", SaveErrorTarget::Editor);
        return false;
    }
    let Some(window) = web_sys::window() else {
        report_save_failure("下書き", SaveErrorTarget::Editor);
        return false;
    };
    let Ok(Some(storage)) = window.local_storage() else {
        report_save_failure("下書き", SaveErrorTarget::Editor);
        return false;
    };
    if storage.set_item(&editor_draft_key(doc_id), content).is_ok() {
        true
    } else {
        report_save_failure("下書き", SaveErrorTarget::Editor);
        false
    }
}

/// ディスク保存の成功後に、その文書のローカル下書きだけを削除する。
/// localStorage が使えない場合も利用者へは何も出さない（固定文言のみ）。
fn remove_editor_draft(doc_id: &str) -> bool {
    let Some(window) = web_sys::window() else {
        return false;
    };
    let Ok(Some(storage)) = window.local_storage() else {
        return false;
    };
    storage.remove_item(&editor_draft_key(doc_id)).is_ok()
}

#[cfg(test)]
mod save_to_disk_tests {
    use super::{
        SAVE_TO_DISK_DRAFT_CLEAR_FAILED_MESSAGE, SAVE_TO_DISK_ERROR_MESSAGE,
        SAVE_TO_DISK_SUCCESS_MESSAGE, is_placeholder_doc_id, is_uuid_id, save_document_request,
    };

    const VALID_UUID: &str = "3f4c9a2e-6b7d-4c81-9f0a-2b5d8e1c7a44";

    #[test]
    fn request_accepts_only_valid_uuid() {
        for id in ["sample", "e2e"] {
            assert!(
                save_document_request(id, "本文").is_none(),
                "placeholder は却下: {id}"
            );
        }
        let id = VALID_UUID;
        let args = save_document_request(id, "本文").expect("UUID は許可");
        assert_eq!(args["id"].as_str(), Some(id));
        assert_eq!(args["content"].as_str(), Some("本文"));
        assert_eq!(args.as_object().map_or(0, |object| object.len()), 2);
        assert!(!args.to_string().contains("path"), "path は渡さない: {id}");
    }

    #[test]
    fn request_rejects_raw_path_and_arbitrary_id() {
        for id in [
            "/home/alice/notes.md",
            "C:\\Users\\alice\\notes.md",
            "../notes.md",
            "..",
            "/",
            "sample/../../etc/passwd",
            "file:///etc/passwd",
            "not-a-uuid",
            "",
        ] {
            assert!(
                save_document_request(id, "本文").is_none(),
                "path 由来 / 不正な id は拒否: {id}"
            );
            assert!(
                !is_placeholder_doc_id(id) && !is_uuid_id(id),
                "不正な id を検証で通さない: {id}"
            );
        }
    }

    #[test]
    fn status_messages_are_fixed_without_error_details() {
        assert_eq!(SAVE_TO_DISK_SUCCESS_MESSAGE, "文書を保存しました");
        assert_eq!(SAVE_TO_DISK_ERROR_MESSAGE, "文書を保存できませんでした");
        assert_eq!(
            SAVE_TO_DISK_DRAFT_CLEAR_FAILED_MESSAGE,
            "文書を保存しましたが、ローカルの下書きを削除できませんでした"
        );
        for message in [
            SAVE_TO_DISK_SUCCESS_MESSAGE,
            SAVE_TO_DISK_ERROR_MESSAGE,
            SAVE_TO_DISK_DRAFT_CLEAR_FAILED_MESSAGE,
        ] {
            assert!(!message.contains("code"));
            assert!(!message.contains("message"));
            assert!(!message.contains("/"));
        }
    }
}

/// 読書位置を保存する。localStorage が使えない場合は通知して諦める。
///
/// 保存のたびに古いエントリを掃除する。容量超過で失敗した場合は件数を
/// 減らして再試行し、削除件数・残件数・再保存結果を通知する。通常の
/// 掃除（90 日 / 40 件）の挙動は変更しない。
#[cfg(target_arch = "wasm32")]
fn save_position(key: &str, position: &SavedPosition) {
    let Some(window) = web_sys::window() else {
        report_save_failure("読書位置", SaveErrorTarget::Reader);
        return;
    };
    let Ok(Some(storage)) = window.local_storage() else {
        report_save_failure("読書位置", SaveErrorTarget::Reader);
        return;
    };
    let position = SavedPosition {
        saved_at: now_millis(),
        ..position.clone()
    };
    let Ok(raw) = serde_json::to_string(&position) else {
        return;
    };
    if storage.set_item(key, &raw).is_ok() {
        prune_positions(&storage, key);
        return;
    }

    // 容量超過。古い順に減らして再試行する。remove_item が成功した件数だけを
    // 数え、再試行の成否と残件数を利用者へ通知する（キー名・生エラーは渡さない）。
    let mut deleted = 0usize;
    let mut saved = false;
    for keep in [POSITION_MIN_KEEP, 1] {
        let mut entries: Vec<(String, f64)> = list_positions(&storage)
            .into_iter()
            .filter(|(entry_key, _)| entry_key != key)
            .collect();
        sort_newest_first(&mut entries);
        for (old_key, _) in entries.into_iter().skip(keep) {
            if storage.remove_item(&old_key).is_ok() {
                deleted += 1;
            }
        }
        if storage.set_item(key, &raw).is_ok() {
            saved = true;
            break;
        }
    }
    let remaining = list_positions(&storage).len();
    report_position_prune(deleted, remaining, saved);
}

/// 表示設定の localStorage キー。
#[cfg(target_arch = "wasm32")]
const SETTINGS_KEY: &str = "openrustbooks:settings";

/// 文字サイズの段階（rem）。
/// wasm の描画と、config → localStorage の変換テストの双方から使う。
#[cfg(any(target_arch = "wasm32", test))]
const FONT_SCALES: [f64; 5] = [1.0, 1.125, 1.25, 1.5, 1.75];

/// 行間の段階。
#[cfg(any(target_arch = "wasm32", test))]
const LINE_HEIGHTS: [f64; 3] = [1.5, 1.8, 2.1];

/// 本文フォントの種類。システムフォントのみを使い、外部フォントは参照しない。
#[cfg(any(target_arch = "wasm32", test))]
const READER_FONT_FAMILIES: [&str; 2] = ["sans", "serif"];

/// 本文幅の段階。
#[cfg(any(target_arch = "wasm32", test))]
const READER_WIDTHS: [&str; 3] = ["narrow", "standard", "wide"];

/// 既定の文字サイズの段階。
#[cfg(any(target_arch = "wasm32", test))]
const DEFAULT_FONT_SCALE: usize = 1;

/// 既定の行間の段階。
#[cfg(any(target_arch = "wasm32", test))]
const DEFAULT_LINE_HEIGHT: usize = 1;

/// 既定の本文フォント（ゴシック）。
#[cfg(any(target_arch = "wasm32", test))]
const DEFAULT_READER_FONT_FAMILY: usize = 0;

/// 既定の本文幅（標準）。
#[cfg(any(target_arch = "wasm32", test))]
const DEFAULT_READER_WIDTH: usize = 1;

/// リーダーの表示設定。
#[cfg(any(target_arch = "wasm32", test))]
#[derive(serde::Deserialize, serde::Serialize, Clone, Copy, PartialEq)]
struct ReaderSettings {
    #[serde(rename = "fontScale", default = "default_font_scale")]
    font_scale: usize,
    #[serde(rename = "lineHeight", default = "default_line_height")]
    line_height: usize,
    #[serde(default)]
    dark: bool,
    /// OS の prefers-color-scheme に追従するか。
    #[serde(rename = "followSystem", default)]
    follow_system: bool,
    /// 章移動のスワイプ閾値（px）。既定 50、範囲 30〜120。
    #[serde(rename = "swipeThreshold", default = "default_swipe_threshold")]
    swipe_threshold: usize,
    /// 縦移動をスクロールとみなす閾値（px）。既定 30、範囲 10〜80。
    #[serde(
        rename = "verticalScrollThreshold",
        default = "default_vertical_scroll_threshold"
    )]
    vertical_scroll_threshold: usize,
    /// 巨大画像を Canvas で縮小するか（既定オフ）。
    #[serde(rename = "downscaleImages", default)]
    downscale_images: bool,
    /// 縮小 JPEG の品質（パーセント）。既定 85、範囲 50〜100。
    #[serde(rename = "jpegQuality", default = "default_jpeg_quality")]
    jpeg_quality: usize,
    /// 本文フォント（0=ゴシック / 1=明朝）。
    #[serde(rename = "fontFamily", default = "default_reader_font_family")]
    font_family: usize,
    /// 本文幅（0=狭め / 1=標準 / 2=広め）。
    #[serde(rename = "readerWidth", default = "default_reader_width")]
    reader_width: usize,
    /// セピアテーマ。
    #[serde(default)]
    sepia: bool,
    /// 縦書き表示（日本語小説向け）。
    #[serde(default)]
    vertical: bool,
}

#[cfg(any(target_arch = "wasm32", test))]
fn default_jpeg_quality() -> usize {
    85
}

#[cfg(any(target_arch = "wasm32", test))]
fn default_swipe_threshold() -> usize {
    50
}

#[cfg(any(target_arch = "wasm32", test))]
fn default_vertical_scroll_threshold() -> usize {
    30
}

#[cfg(any(target_arch = "wasm32", test))]
fn default_font_scale() -> usize {
    DEFAULT_FONT_SCALE
}

#[cfg(any(target_arch = "wasm32", test))]
fn default_line_height() -> usize {
    DEFAULT_LINE_HEIGHT
}

#[cfg(any(target_arch = "wasm32", test))]
fn default_reader_font_family() -> usize {
    DEFAULT_READER_FONT_FAMILY
}

#[cfg(any(target_arch = "wasm32", test))]
fn default_reader_width() -> usize {
    DEFAULT_READER_WIDTH
}

#[cfg(any(target_arch = "wasm32", test))]
impl Default for ReaderSettings {
    fn default() -> Self {
        Self {
            font_scale: DEFAULT_FONT_SCALE,
            line_height: DEFAULT_LINE_HEIGHT,
            dark: false,
            follow_system: false,
            swipe_threshold: 50,
            vertical_scroll_threshold: 30,
            downscale_images: false,
            jpeg_quality: 85,
            font_family: DEFAULT_READER_FONT_FAMILY,
            reader_width: DEFAULT_READER_WIDTH,
            sepia: false,
            vertical: false,
        }
    }
}

// `normalized` は wasm の load_settings() からのみ使うため wasm 限定。
#[cfg(target_arch = "wasm32")]
impl ReaderSettings {
    /// 範囲外の値を既定へ戻す。
    fn normalized(self) -> Self {
        Self {
            font_scale: if self.font_scale < FONT_SCALES.len() {
                self.font_scale
            } else {
                DEFAULT_FONT_SCALE
            },
            line_height: if self.line_height < LINE_HEIGHTS.len() {
                self.line_height
            } else {
                DEFAULT_LINE_HEIGHT
            },
            dark: self.dark,
            follow_system: self.follow_system,
            swipe_threshold: self.swipe_threshold.clamp(30, 120),
            vertical_scroll_threshold: self.vertical_scroll_threshold.clamp(10, 80),
            downscale_images: self.downscale_images,
            jpeg_quality: self.jpeg_quality.clamp(50, 100),
            font_family: if self.font_family < READER_FONT_FAMILIES.len() {
                self.font_family
            } else {
                DEFAULT_READER_FONT_FAMILY
            },
            reader_width: if self.reader_width < READER_WIDTHS.len() {
                self.reader_width
            } else {
                DEFAULT_READER_WIDTH
            },
            sepia: self.sepia,
            vertical: self.vertical,
        }
    }
}

/// セレクトの値（`sans` / `serif`）を内部インデックスへ変換する。
#[cfg(any(target_arch = "wasm32", test))]
fn parse_reader_font_family(value: &str) -> Option<usize> {
    READER_FONT_FAMILIES
        .iter()
        .position(|family| *family == value)
}

/// セレクトの値（`narrow` / `standard` / `wide`）を内部インデックスへ変換する。
#[cfg(any(target_arch = "wasm32", test))]
fn parse_reader_width(value: &str) -> Option<usize> {
    READER_WIDTHS.iter().position(|width| *width == value)
}

/// 集中（没入）モードを切り替えた結果を返す。
#[cfg(any(target_arch = "wasm32", test))]
fn toggled_reader_focus_mode(current: bool) -> bool {
    !current
}

/// 集中モードボタンの `aria-pressed` 属性値を返す。
#[cfg(any(target_arch = "wasm32", test))]
fn reader_focus_mode_aria_pressed(enabled: bool) -> &'static str {
    if enabled { "true" } else { "false" }
}

/// モバイル向けタップゾーンを有効にする画面幅の上限（px）。
#[cfg(any(target_arch = "wasm32", test))]
const READER_MOBILE_MAX_WIDTH_PX: f64 = 768.0;
/// 本文領域の左右端からタップゾーンとする割合。
#[cfg(any(target_arch = "wasm32", test))]
const READER_TAP_ZONE_EDGE_RATIO: f64 = 0.2;

/// 本文タップの操作種別。
#[cfg(any(target_arch = "wasm32", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReaderTapZone {
    PrevChapter,
    NextChapter,
    ToggleFocus,
    Ignore,
}

/// 画面幅がモバイル域かタッチ入力がある場合にタップゾーンを有効にする。
#[cfg(any(target_arch = "wasm32", test))]
fn reader_tap_zones_active(viewport_width: f64, max_touch_points: i32) -> bool {
    (viewport_width.is_finite()
        && viewport_width > 0.0
        && viewport_width <= READER_MOBILE_MAX_WIDTH_PX)
        || max_touch_points > 0
}

/// 本文領域内の x 座標からタップゾーンを判定する。
#[cfg(any(target_arch = "wasm32", test))]
fn classify_reader_tap_zone(width: f64, x: f64, active: bool) -> ReaderTapZone {
    if !active || !width.is_finite() || width <= 0.0 || !x.is_finite() || x < 0.0 || x > width {
        return ReaderTapZone::Ignore;
    }
    let ratio = x / width;
    if ratio <= READER_TAP_ZONE_EDGE_RATIO {
        ReaderTapZone::PrevChapter
    } else if ratio >= 1.0 - READER_TAP_ZONE_EDGE_RATIO {
        ReaderTapZone::NextChapter
    } else {
        ReaderTapZone::ToggleFocus
    }
}

/// 章内検索の一致範囲（本文に対する UTF-8 バイト範囲）を非重複で返す。
///
/// ASCII の大文字小文字は無視する。空のクエリは一致なしとする。
#[cfg(any(target_arch = "wasm32", test))]
fn find_reader_search_ranges(text: &str, query: &str) -> Vec<(usize, usize)> {
    let query_chars: Vec<char> = query.chars().collect();
    if query_chars.is_empty() {
        return Vec::new();
    }
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut ranges = Vec::new();
    let mut index = 0;
    while index + query_chars.len() <= chars.len() {
        let matched = chars[index..index + query_chars.len()]
            .iter()
            .zip(query_chars.iter())
            .all(|((_, found), expected)| found.eq_ignore_ascii_case(expected));
        if matched {
            let start = chars[index].0;
            let end = chars
                .get(index + query_chars.len())
                .map(|(offset, _)| *offset)
                .unwrap_or(text.len());
            ranges.push((start, end));
            index += query_chars.len();
        } else {
            index += 1;
        }
    }
    ranges
}

/// 検索結果の前後移動先を折り返しで返す。
#[cfg(any(target_arch = "wasm32", test))]
fn wrapped_search_hit_index(current: Option<usize>, total: usize, forward: bool) -> Option<usize> {
    if total == 0 {
        return None;
    }
    Some(match (current, forward) {
        (Some(index), true) => (index % total + 1) % total,
        (Some(index), false) => (index % total + total - 1) % total,
        (None, true) => 0,
        (None, false) => total - 1,
    })
}

/// 検索件数表示の文言を返す。
#[cfg(any(target_arch = "wasm32", test))]
fn search_count_label(query: &str, active: Option<usize>, total: usize) -> String {
    if query.trim().is_empty() {
        return String::new();
    }
    if total == 0 {
        return String::from("0 / 0");
    }
    let position = active.unwrap_or(0).min(total - 1) + 1;
    format!("{position} / {total}")
}

#[cfg(target_arch = "wasm32")]
fn reader_selection_is_non_empty() -> bool {
    let Some(window) = web_sys::window() else {
        return false;
    };
    let Ok(Some(selection)) = window.get_selection() else {
        return false;
    };
    !selection.is_collapsed()
}

#[cfg(target_arch = "wasm32")]
fn clear_reader_search_highlights(document: &web_sys::Document) {
    let Ok(marks) = document.query_selector_all(".reader-search-hit") else {
        return;
    };
    let mut elements = Vec::with_capacity(marks.length() as usize);
    for index in 0..marks.length() {
        if let Some(node) = marks.item(index)
            && let Ok(element) = node.dyn_into::<web_sys::Element>()
        {
            elements.push(element);
        }
    }
    for mark in elements {
        let Some(parent) = mark.parent_node() else {
            continue;
        };
        let text = mark.text_content().unwrap_or_default();
        let text_node = document.create_text_node(&text);
        if parent
            .replace_child(text_node.as_ref(), mark.as_ref())
            .is_ok()
        {
            parent.normalize();
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn collect_reader_text_nodes(node: &web_sys::Node, out: &mut Vec<web_sys::Text>) {
    if node.node_type() == web_sys::Node::TEXT_NODE {
        let Some(text) = node.dyn_ref::<web_sys::Text>() else {
            return;
        };
        if text.data().is_empty() {
            return;
        }
        if let Some(parent) = node.parent_element() {
            let tag = parent.tag_name().to_ascii_uppercase();
            if matches!(tag.as_str(), "SCRIPT" | "STYLE" | "NOSCRIPT" | "TEXTAREA") {
                return;
            }
        }
        out.push(text.clone());
        return;
    }
    let children = node.child_nodes();
    for index in 0..children.length() {
        if let Some(child) = children.item(index) {
            collect_reader_text_nodes(&child, out);
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn highlight_reader_search_text_node(
    document: &web_sys::Document,
    text_node: &web_sys::Text,
    ranges: &[(usize, usize)],
) -> usize {
    if ranges.is_empty() {
        return 0;
    }
    let Some(parent) = text_node.parent_node() else {
        return 0;
    };
    let next_sibling = text_node.next_sibling();
    let content = text_node.data();
    let mut pieces: Vec<web_sys::Node> = Vec::new();
    let mut cursor = 0usize;
    let mut count = 0usize;
    for &(start, end) in ranges {
        if start < cursor || start >= end || end > content.len() {
            continue;
        }
        if start > cursor {
            let before = document.create_text_node(&content[cursor..start]);
            let before: web_sys::Node = before.unchecked_into();
            pieces.push(before);
        }
        let Ok(mark) = document.create_element("mark") else {
            continue;
        };
        let _ = mark.set_attribute("class", "reader-search-hit");
        let hit = document.create_text_node(&content[start..end]);
        if mark.append_child(hit.as_ref()).is_err() {
            continue;
        }
        let mark: web_sys::Node = mark.unchecked_into();
        pieces.push(mark);
        count += 1;
        cursor = end;
    }
    if count == 0 {
        return 0;
    }
    if cursor < content.len() {
        let after = document.create_text_node(&content[cursor..]);
        let after: web_sys::Node = after.unchecked_into();
        pieces.push(after);
    }
    if parent.remove_child(text_node.as_ref()).is_err() {
        return 0;
    }
    for piece in pieces {
        let _ = parent.insert_before(&piece, next_sibling.as_ref());
    }
    count
}

#[cfg(target_arch = "wasm32")]
fn apply_reader_search(query: &str) -> usize {
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return 0;
    };
    clear_reader_search_highlights(&document);
    let query = query.trim();
    if query.is_empty() {
        return 0;
    }
    let Ok(Some(root)) = document.query_selector(".reader-html") else {
        return 0;
    };
    let mut text_nodes = Vec::new();
    collect_reader_text_nodes(root.as_ref(), &mut text_nodes);
    let mut total = 0usize;
    for text_node in text_nodes {
        let text = text_node.data();
        let ranges = find_reader_search_ranges(&text, query);
        if ranges.is_empty() {
            continue;
        }
        total += highlight_reader_search_text_node(&document, &text_node, &ranges);
    }
    total
}

#[cfg(target_arch = "wasm32")]
fn activate_reader_search_hit(index: usize) {
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return;
    };
    let Ok(marks) = document.query_selector_all(".reader-search-hit") else {
        return;
    };
    let mut active_mark: Option<web_sys::Element> = None;
    for position in 0..marks.length() {
        let Some(node) = marks.item(position) else {
            continue;
        };
        let Ok(element) = node.dyn_into::<web_sys::Element>() else {
            continue;
        };
        let is_active = position as usize == index;
        let _ = element.set_attribute(
            "class",
            if is_active {
                "reader-search-hit reader-search-hit-active"
            } else {
                "reader-search-hit"
            },
        );
        if is_active {
            active_mark = Some(element);
        }
    }
    let Some(mark) = active_mark else {
        return;
    };
    let Ok(Some(content)) = document.query_selector(".reader-content") else {
        return;
    };
    let content_rect = content.get_bounding_client_rect();
    let mark_rect = mark.get_bounding_client_rect();
    let current = content.scroll_top();
    let target = current + (mark_rect.top() - content_rect.top()) as i32 - 24;
    content.set_scroll_top(target.max(0));
}

/// 表示設定を読み込む。localStorage が使えない・壊れている場合は既定。
#[cfg(target_arch = "wasm32")]
fn load_settings() -> ReaderSettings {
    let Some(window) = web_sys::window() else {
        return ReaderSettings::default();
    };
    let Ok(Some(storage)) = window.local_storage() else {
        return ReaderSettings::default();
    };
    let Ok(Some(raw)) = storage.get_item(SETTINGS_KEY) else {
        // 設定キーが無い初回起動に限り、OS がダークなら追従を有効にする。
        // 設定キーが存在する場合は後方互換のためデフォルトのまま。
        return ReaderSettings {
            follow_system: system_prefers_dark(),
            ..ReaderSettings::default()
        };
    };
    serde_json::from_str::<ReaderSettings>(&raw)
        .map(ReaderSettings::normalized)
        .unwrap_or_default()
}

/// 表示設定を保存する。成否を返し、全ての失敗経路で通知する（ADR-0165）。
#[cfg(target_arch = "wasm32")]
fn save_settings(settings: &ReaderSettings) -> bool {
    let Some(window) = web_sys::window() else {
        report_save_failure("表示設定", SaveErrorTarget::Reader);
        return false;
    };
    let Ok(Some(storage)) = window.local_storage() else {
        report_save_failure("表示設定", SaveErrorTarget::Reader);
        return false;
    };
    let Ok(raw) = serde_json::to_string(settings) else {
        report_save_failure("表示設定", SaveErrorTarget::Reader);
        return false;
    };
    if storage.set_item(SETTINGS_KEY, &raw).is_err() {
        report_save_failure("表示設定", SaveErrorTarget::Reader);
        return false;
    }
    true
}

/// CSS の 1rem を px に換算する係数（ブラウザ既定の 16px）。
#[cfg(any(target_arch = "wasm32", test))]
const REM_PX: f64 = 16.0;

/// Config の reader.font_size（px）を FONT_SCALES の段階へ変換する。
///
/// リーダーは rem 倍率の段階で描画するため、config の px 値に最も近い
/// 段階を選ぶ。不正値・範囲外は既定段階へフォールバックする。
#[cfg(any(target_arch = "wasm32", test))]
fn reader_font_size_to_scale(font_size: f32) -> usize {
    if !font_size.is_finite() || font_size <= 0.0 {
        return DEFAULT_FONT_SCALE;
    }
    let target = f64::from(font_size);
    FONT_SCALES
        .iter()
        .copied()
        .enumerate()
        .min_by(|(_, left), (_, right)| {
            let left_gap = (*left * REM_PX - target).abs();
            let right_gap = (*right * REM_PX - target).abs();
            left_gap.total_cmp(&right_gap)
        })
        .map(|(index, _)| index)
        .unwrap_or(DEFAULT_FONT_SCALE)
}

/// Config の reader.line_height（倍率）を LINE_HEIGHTS の段階へ変換する。
#[cfg(any(target_arch = "wasm32", test))]
fn reader_line_height_to_index(line_height: f32) -> usize {
    if !line_height.is_finite() || line_height <= 0.0 {
        return DEFAULT_LINE_HEIGHT;
    }
    let target = f64::from(line_height);
    LINE_HEIGHTS
        .iter()
        .copied()
        .enumerate()
        .min_by(|(_, left), (_, right)| {
            let left_gap = (*left - target).abs();
            let right_gap = (*right - target).abs();
            left_gap.total_cmp(&right_gap)
        })
        .map(|(index, _)| index)
        .unwrap_or(DEFAULT_LINE_HEIGHT)
}

/// config 由来の表示設定初期値をブラウザへ保存できなかった場合の固定文言。
/// 値・キー名・パスは出さない（設定保存自体は成功している点も伝える）。
#[cfg(target_arch = "wasm32")]
const READER_SETTINGS_INIT_FAILED_MESSAGE: &str =
    "設定は保存しましたが、初回の表示設定をブラウザへ反映できませんでした。";

/// 初回（localStorage に表示設定が無い場合）に限り、config の reader 値を
/// 初期値として適用する純粋ロジック。
///
/// `settings_exist` が true なら既存設定が権威のため None を返し、
/// font_scale / line_height を含むどのフィールドも変更しない。
/// `base` は適用元の設定（wasm では `load_settings()` の戻り値）。
#[cfg(any(target_arch = "wasm32", test))]
fn reader_settings_for_first_run(
    settings_exist: bool,
    reader: &SettingsReaderView,
    base: ReaderSettings,
) -> Option<ReaderSettings> {
    if settings_exist {
        return None;
    }
    let mut settings = base;
    settings.font_scale = reader_font_size_to_scale(reader.font_size);
    settings.line_height = reader_line_height_to_index(reader.line_height);
    Some(settings)
}

/// 設定保存成功時に config の reader 初期値をブラウザの表示設定へ書き込む（wasm のみ）。
///
/// - 既存の表示設定がある場合: 何もせず None を返す（ブラウザ設定が権威を維持）。
/// - 初回の場合: 適用して保存結果を Some(Ok/Err) で返す。
///   実際の反映はリロード / リーダー再オープン後に Reader が localStorage を
///   読む時点で行われる（即時の画面更新は行わない）。
#[cfg(target_arch = "wasm32")]
fn apply_reader_settings_from_config(reader: &SettingsReaderView) -> Option<Result<(), ()>> {
    let settings_exist = web_sys::window()
        .and_then(|window| window.local_storage().ok().flatten())
        .and_then(|storage| storage.get_item(SETTINGS_KEY).ok().flatten())
        .is_some();
    let settings = reader_settings_for_first_run(settings_exist, reader, load_settings())?;
    Some(if save_settings(&settings) {
        Ok(())
    } else {
        Err(())
    })
}

#[cfg(test)]
mod reader_settings_mapping_tests {
    use super::{
        DEFAULT_READER_FONT_FAMILY, DEFAULT_READER_WIDTH, ReaderSettings, SettingsReaderView,
        parse_reader_font_family, parse_reader_width, reader_font_size_to_scale,
        reader_line_height_to_index, reader_settings_for_first_run,
    };

    #[test]
    fn reader_font_size_maps_to_nearest_scale() {
        assert_eq!(reader_font_size_to_scale(16.0), 0);
        assert_eq!(reader_font_size_to_scale(18.0), 1);
        assert_eq!(reader_font_size_to_scale(20.0), 2);
        assert_eq!(reader_font_size_to_scale(24.0), 3);
        assert_eq!(reader_font_size_to_scale(28.0), 4);
    }

    #[test]
    fn reader_font_size_falls_back_on_invalid_values() {
        assert_eq!(reader_font_size_to_scale(0.0), 1);
        assert_eq!(reader_font_size_to_scale(-3.0), 1);
        assert_eq!(reader_font_size_to_scale(f32::NAN), 1);
    }

    #[test]
    fn reader_line_height_maps_to_nearest_step() {
        assert_eq!(reader_line_height_to_index(1.5), 0);
        assert_eq!(reader_line_height_to_index(1.8), 1);
        assert_eq!(reader_line_height_to_index(2.1), 2);
        // 1.75 は 1.8（差 0.05）の方が 1.5（差 0.25）より近い。
        assert_eq!(reader_line_height_to_index(1.75), 1);
    }

    #[test]
    fn reader_line_height_falls_back_on_invalid_values() {
        assert_eq!(reader_line_height_to_index(0.0), 1);
        assert_eq!(reader_line_height_to_index(f32::INFINITY), 1);
    }

    /// Config fixture の reader 部（desktop ConfigView と同形）。
    fn reader_view() -> SettingsReaderView {
        SettingsReaderView {
            font_family: "serif".to_string(),
            font_size: 16.0,
            line_height: 1.8,
            theme: "auto".to_string(),
            column_width: None,
            scroll_mode: "vertical".to_string(),
            hyphenation: false,
            vertical_writing: false,
            show_page_numbers: true,
            remember_position: true,
        }
    }

    #[test]
    fn first_run_applies_config_reader_defaults_and_keeps_other_fields() {
        let base = ReaderSettings::default();
        let applied = reader_settings_for_first_run(false, &reader_view(), base)
            .expect("初回は必ず適用される");
        assert_eq!(applied.font_scale, 0); // 16px
        assert_eq!(applied.line_height, 1); // 1.8
        assert_eq!(applied.dark, base.dark);
        assert_eq!(applied.follow_system, base.follow_system);
        assert_eq!(applied.swipe_threshold, base.swipe_threshold);
        assert_eq!(
            applied.vertical_scroll_threshold,
            base.vertical_scroll_threshold
        );
        assert_eq!(applied.downscale_images, base.downscale_images);
        assert_eq!(applied.jpeg_quality, base.jpeg_quality);
    }

    #[test]
    fn existing_local_settings_are_never_overwritten() {
        // 既存のブラウザ設定がある場合は config 値を一切適用しない。
        let base = ReaderSettings {
            font_scale: 3,
            line_height: 2,
            dark: true,
            follow_system: true,
            swipe_threshold: 90,
            vertical_scroll_threshold: 70,
            downscale_images: true,
            jpeg_quality: 60,
            font_family: 1,
            reader_width: 2,
            sepia: true,
            vertical: true,
        };
        assert!(reader_settings_for_first_run(true, &reader_view(), base).is_none());
    }

    #[test]
    fn reader_typography_options_parse_known_values_only() {
        assert_eq!(parse_reader_font_family("sans"), Some(0));
        assert_eq!(parse_reader_font_family("serif"), Some(1));
        assert_eq!(parse_reader_font_family(""), None);
        assert_eq!(parse_reader_font_family("external"), None);

        assert_eq!(parse_reader_width("narrow"), Some(0));
        assert_eq!(parse_reader_width("standard"), Some(1));
        assert_eq!(parse_reader_width("wide"), Some(2));
        assert_eq!(parse_reader_width("full"), None);
    }

    #[test]
    fn reader_settings_defaults_keep_existing_typography_and_sepia_off() {
        let settings = ReaderSettings::default();
        assert_eq!(settings.font_family, 0);
        assert_eq!(settings.reader_width, 1);
        assert!(!settings.sepia);
    }

    #[test]
    fn reader_settings_deserialize_legacy_payload_without_new_fields() {
        let legacy = r#"{"fontScale":2,"lineHeight":0,"dark":true}"#;
        let settings: ReaderSettings = serde_json::from_str(legacy).unwrap();
        assert_eq!(settings.font_scale, 2);
        assert_eq!(settings.line_height, 0);
        assert_eq!(settings.font_family, DEFAULT_READER_FONT_FAMILY);
        assert_eq!(settings.reader_width, DEFAULT_READER_WIDTH);
        assert!(!settings.sepia);
        assert!(!settings.vertical);
    }

    #[test]
    fn reader_settings_vertical_roundtrips_and_keeps_backward_compatibility() {
        let legacy: ReaderSettings =
            serde_json::from_str(r#"{"fontScale":2,"lineHeight":0,"dark":true}"#).unwrap();
        assert!(!legacy.vertical);

        let settings = ReaderSettings {
            vertical: true,
            ..ReaderSettings::default()
        };
        let raw = serde_json::to_string(&settings).unwrap();
        let restored: ReaderSettings = serde_json::from_str(&raw).unwrap();
        assert!(restored.vertical);
        assert_eq!(restored.font_scale, settings.font_scale);
    }
}

#[cfg(test)]
mod reader_focus_mode_tests {
    use super::{reader_focus_mode_aria_pressed, toggled_reader_focus_mode};

    #[test]
    fn focus_mode_toggle_flips_state() {
        assert!(toggled_reader_focus_mode(false));
        assert!(!toggled_reader_focus_mode(true));
    }

    #[test]
    fn focus_mode_aria_pressed_reflects_state() {
        assert_eq!(reader_focus_mode_aria_pressed(false), "false");
        assert_eq!(reader_focus_mode_aria_pressed(true), "true");
    }
}

#[cfg(test)]
mod reader_search_and_tap_tests {
    use super::{
        ReaderTapZone, classify_reader_tap_zone, find_reader_search_ranges,
        reader_tap_zones_active, search_count_label, wrapped_search_hit_index,
    };

    #[test]
    fn search_ranges_find_non_overlapping_ascii_case_insensitive_matches() {
        assert_eq!(
            find_reader_search_ranges("Hello hello HELLO", "hello"),
            vec![(0, 5), (6, 11), (12, 17)]
        );
        assert_eq!(
            find_reader_search_ranges("あいうあい", "あい"),
            vec![(0, 6), (9, 15)]
        );
        assert!(find_reader_search_ranges("あいう", "").is_empty());
        assert!(find_reader_search_ranges("あいう", "え").is_empty());
    }

    #[test]
    fn search_ranges_skip_overlapping_candidates() {
        assert_eq!(
            find_reader_search_ranges("aaaa", "aa"),
            vec![(0, 2), (2, 4)]
        );
        assert_eq!(find_reader_search_ranges("aaa", "aa"), vec![(0, 2)]);
    }

    #[test]
    fn search_hit_navigation_wraps_in_both_directions() {
        assert_eq!(wrapped_search_hit_index(None, 0, true), None);
        assert_eq!(wrapped_search_hit_index(None, 3, true), Some(0));
        assert_eq!(wrapped_search_hit_index(None, 3, false), Some(2));
        assert_eq!(wrapped_search_hit_index(Some(0), 3, false), Some(2));
        assert_eq!(wrapped_search_hit_index(Some(2), 3, true), Some(0));
        assert_eq!(wrapped_search_hit_index(Some(1), 3, true), Some(2));
        assert_eq!(wrapped_search_hit_index(Some(1), 3, false), Some(0));
    }

    #[test]
    fn search_count_label_reflects_query_and_wrapped_position() {
        assert_eq!(search_count_label("", Some(0), 3), "");
        assert_eq!(search_count_label("  ", None, 0), "");
        assert_eq!(search_count_label("x", None, 0), "0 / 0");
        assert_eq!(search_count_label("x", Some(1), 3), "2 / 3");
        assert_eq!(search_count_label("x", None, 2), "1 / 2");
    }

    #[test]
    fn tap_zones_require_mobile_width_or_touch_support() {
        assert!(reader_tap_zones_active(768.0, 0));
        assert!(reader_tap_zones_active(320.0, 0));
        assert!(!reader_tap_zones_active(769.0, 0));
        assert!(reader_tap_zones_active(1280.0, 1));
        assert!(!reader_tap_zones_active(f64::NAN, 0));
        assert!(!reader_tap_zones_active(0.0, 0));
    }

    #[test]
    fn tap_zone_classification_uses_twenty_percent_edges_and_center() {
        assert_eq!(
            classify_reader_tap_zone(1000.0, 0.0, true),
            ReaderTapZone::PrevChapter
        );
        assert_eq!(
            classify_reader_tap_zone(1000.0, 200.0, true),
            ReaderTapZone::PrevChapter
        );
        assert_eq!(
            classify_reader_tap_zone(1000.0, 201.0, true),
            ReaderTapZone::ToggleFocus
        );
        assert_eq!(
            classify_reader_tap_zone(1000.0, 500.0, true),
            ReaderTapZone::ToggleFocus
        );
        assert_eq!(
            classify_reader_tap_zone(1000.0, 799.0, true),
            ReaderTapZone::ToggleFocus
        );
        assert_eq!(
            classify_reader_tap_zone(1000.0, 800.0, true),
            ReaderTapZone::NextChapter
        );
        assert_eq!(
            classify_reader_tap_zone(1000.0, 1000.0, true),
            ReaderTapZone::NextChapter
        );
        assert_eq!(
            classify_reader_tap_zone(1000.0, 100.0, false),
            ReaderTapZone::Ignore
        );
        assert_eq!(
            classify_reader_tap_zone(1000.0, -1.0, true),
            ReaderTapZone::Ignore
        );
        assert_eq!(
            classify_reader_tap_zone(1000.0, 1001.0, true),
            ReaderTapZone::Ignore
        );
        assert_eq!(
            classify_reader_tap_zone(0.0, 0.0, true),
            ReaderTapZone::Ignore
        );
    }
}

#[cfg(test)]
mod reading_progress_tests {
    use super::{
        reading_progress_percent, vertical_chapter_progress_percent,
        vertical_reading_progress_percent,
    };

    #[test]
    fn progress_spans_zero_to_one_hundred_across_chapters() {
        assert_eq!(reading_progress_percent(0, 4, 0, 1000, 500), 0);
        assert_eq!(reading_progress_percent(1, 4, 0, 1000, 500), 25);
        assert_eq!(reading_progress_percent(3, 4, 500, 1000, 500), 100);
    }

    #[test]
    fn progress_includes_scroll_fraction_within_chapter() {
        assert_eq!(reading_progress_percent(0, 2, 250, 1000, 500), 25);
        assert_eq!(reading_progress_percent(1, 2, 250, 1000, 500), 75);
        assert_eq!(reading_progress_percent(2, 4, 250, 1000, 500), 62);
    }

    #[test]
    fn progress_handles_empty_unscrollable_and_out_of_range_inputs() {
        assert_eq!(reading_progress_percent(0, 0, 0, 1000, 500), 0);
        assert_eq!(reading_progress_percent(5, 4, 0, 1000, 500), 0);
        assert_eq!(reading_progress_percent(1, 4, 0, 400, 500), 25);
        assert_eq!(reading_progress_percent(1, 4, -100, 1000, 500), 25);
        assert_eq!(reading_progress_percent(3, 4, 9999, 1000, 500), 100);
    }

    #[test]
    fn vertical_progress_uses_horizontal_scroll_from_start_to_end() {
        assert_eq!(vertical_reading_progress_percent(0.0, 1000.0, 500.0), 0);
        assert_eq!(vertical_reading_progress_percent(250.0, 1000.0, 500.0), 50);
        assert_eq!(vertical_reading_progress_percent(500.0, 1000.0, 500.0), 100);
        assert_eq!(
            vertical_reading_progress_percent(9999.0, 1000.0, 500.0),
            100
        );
    }

    #[test]
    fn vertical_progress_treats_negative_scroll_left_as_reading_forward() {
        assert_eq!(vertical_reading_progress_percent(-250.0, 1000.0, 500.0), 50);
        assert_eq!(
            vertical_reading_progress_percent(-500.0, 1000.0, 500.0),
            100
        );
    }

    #[test]
    fn vertical_progress_handles_unscrollable_and_invalid_inputs() {
        assert_eq!(vertical_reading_progress_percent(0.0, 400.0, 500.0), 0);
        assert_eq!(vertical_reading_progress_percent(100.0, 400.0, 500.0), 0);
        assert_eq!(
            vertical_reading_progress_percent(f64::NAN, 1000.0, 500.0),
            0
        );
    }

    #[test]
    fn vertical_chapter_progress_combines_chapter_and_horizontal_fraction() {
        assert_eq!(
            vertical_chapter_progress_percent(0, 4, 0.0, 1000.0, 500.0),
            0
        );
        assert_eq!(
            vertical_chapter_progress_percent(1, 4, 0.0, 1000.0, 500.0),
            25
        );
        assert_eq!(
            vertical_chapter_progress_percent(1, 2, 250.0, 1000.0, 500.0),
            75
        );
        assert_eq!(
            vertical_chapter_progress_percent(1, 4, -250.0, 1000.0, 500.0),
            37
        );
        assert_eq!(
            vertical_chapter_progress_percent(3, 4, -500.0, 1000.0, 500.0),
            100
        );
        assert_eq!(
            vertical_chapter_progress_percent(0, 0, 0.0, 1000.0, 500.0),
            0
        );
        assert_eq!(
            vertical_chapter_progress_percent(5, 4, 0.0, 1000.0, 500.0),
            0
        );
    }
}

/// `<html>` に dark クラスを付け外しする。
#[cfg(target_arch = "wasm32")]
fn apply_dark_class(dark: bool) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let Some(document) = window.document() else {
        return;
    };
    let Some(element) = document.document_element() else {
        return;
    };
    if dark {
        let _ = element.class_list().add_1("dark");
    } else {
        let _ = element.class_list().remove_1("dark");
    }
}

/// OS の prefers-color-scheme: dark を検知する。
#[cfg(target_arch = "wasm32")]
fn system_prefers_dark() -> bool {
    let Some(window) = web_sys::window() else {
        return false;
    };
    let Ok(mq) = window.match_media("(prefers-color-scheme: dark)") else {
        return false;
    };
    match mq {
        Some(mq) => mq.matches(),
        None => false,
    }
}

/// 保存した読書位置をすべて削除し、(削除件数, 1 件でも失敗したか) を返す。
#[cfg(target_arch = "wasm32")]
fn clear_reading_positions() -> (usize, bool) {
    let Some(window) = web_sys::window() else {
        return (0, false);
    };
    let Ok(Some(storage)) = window.local_storage() else {
        return (0, false);
    };
    let Ok(length) = storage.length() else {
        return (0, false);
    };
    let mut keys = Vec::new();
    for index in 0..length {
        if let Ok(Some(key)) = storage.key(index)
            && key.starts_with(POSITION_KEY_PREFIX)
        {
            keys.push(key);
        }
    }
    let mut removed = 0;
    let mut failed = false;
    for key in keys {
        if storage.remove_item(&key).is_ok() {
            removed += 1;
        } else {
            failed = true;
        }
    }
    if failed {
        // 失敗が複数件でも通知は 1 回だけ。キー名・値・件数・生エラーは載せない。
        report_save_failure("全消去", SaveErrorTarget::Reader);
    }
    (removed, failed)
}

/// 読書位置を JSON としてダウンロードする。
#[cfg(target_arch = "wasm32")]
fn export_positions() -> usize {
    let Some(window) = web_sys::window() else {
        return 0;
    };
    let Ok(Some(storage)) = window.local_storage() else {
        return 0;
    };
    let Ok(length) = storage.length() else {
        return 0;
    };
    let mut positions = serde_json::Map::new();
    for index in 0..length {
        let Ok(Some(key)) = storage.key(index) else {
            continue;
        };
        if !key.starts_with(POSITION_KEY_PREFIX) {
            continue;
        }
        if let Ok(Some(value)) = storage.get_item(&key) {
            positions.insert(key, serde_json::Value::String(value));
        }
    }
    // エディタの下書きも含める。1 MiB 超の値は復元側で受け付けないため、
    // エクスポート側でも除外する（ADR-0167 の上限を維持）。
    let mut drafts = serde_json::Map::new();
    for index in 0..length {
        let Ok(Some(key)) = storage.key(index) else {
            continue;
        };
        if !key.starts_with(EDITOR_DRAFT_KEY_PREFIX) {
            continue;
        }
        if let Ok(Some(value)) = storage.get_item(&key)
            && value.len() <= EDITOR_DRAFT_MAX_BYTES
        {
            drafts.insert(key, serde_json::Value::String(value));
        }
    }
    let count = positions.len() + drafts.len();
    if count == 0 {
        // 保存済み位置・下書きが無い場合は空ファイルを出力しない
        // （呼び出し側が警告を表示する）。
        return 0;
    }

    // 表示設定も含める。
    let settings = storage
        .get_item(SETTINGS_KEY)
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok());

    // 移動履歴も含める。値は localStorage から取得した JSON をそのまま使う。
    let mut history = serde_json::Map::new();
    for index in 0..length {
        let Ok(Some(key)) = storage.key(index) else {
            continue;
        };
        if !key.starts_with(HISTORY_KEY_PREFIX) {
            continue;
        }
        if let Ok(Some(value)) = storage.get_item(&key) {
            // 値が SavedHistory として読めるものだけ含める。
            match serde_json::from_str::<SavedHistory>(&value) {
                Ok(_) => match serde_json::from_str::<serde_json::Value>(&value) {
                    Ok(json) => {
                        history.insert(key, json);
                    }
                    Err(_) => continue,
                },
                Err(_) => continue,
            }
        }
    }

    let mut root = serde_json::Map::new();
    root.insert(
        "version".to_string(),
        serde_json::Value::from(EXPORT_VERSION),
    );
    root.insert(
        "positions".to_string(),
        serde_json::Value::Object(positions),
    );
    root.insert(
        "settings".to_string(),
        settings.unwrap_or(serde_json::Value::Null),
    );
    root.insert("history".to_string(), serde_json::Value::Object(history));
    root.insert("drafts".to_string(), serde_json::Value::Object(drafts));

    let Ok(raw) = serde_json::to_string_pretty(&root) else {
        return 0;
    };
    // Blob を作ってダウンロードリンクをクリックする。
    let parts = js_sys::Array::new();
    parts.push(&JsValue::from_str(&raw));
    let options = web_sys::BlobPropertyBag::new();
    options.set_type("application/json");
    let Ok(blob) = web_sys::Blob::new_with_str_sequence_and_options(parts.as_ref(), &options)
    else {
        return 0;
    };
    let Ok(url) = web_sys::Url::create_object_url_with_blob(&blob) else {
        return 0;
    };
    let Some(document) = window.document() else {
        let _ = web_sys::Url::revoke_object_url(&url);
        return 0;
    };
    let Ok(anchor) = document.create_element("a") else {
        let _ = web_sys::Url::revoke_object_url(&url);
        return 0;
    };
    let _ = anchor.set_attribute("href", &url);
    let _ = anchor.set_attribute("download", &export_filename());
    if let Some(element) = anchor.dyn_ref::<web_sys::HtmlElement>() {
        element.click();
    }
    // 少し待ってから URL を解放する。
    let url_for_cleanup = url.clone();
    let callback = Closure::once_into_js(move || {
        let _ = web_sys::Url::revoke_object_url(&url_for_cleanup);
    });
    let _ = window
        .set_timeout_with_callback_and_timeout_and_arguments_0(callback.unchecked_ref(), 1000);
    count
}

/// JSON 文字列を検証して取り込む。(読書位置の件数, 履歴の件数) を返す。
///
/// 下書きは復元するが、上記の件数には含めない。
/// 位置／履歴／下書きの set_item が失敗した場合は `failed` に失敗件数を書き、
/// 呼び出し側が成功件数と失敗件数だけを固定文言で告知する（キー・値は出さない）。
/// バックアップに表示設定があるのに現在値保護で復元しなかった場合は
/// `settings_preserved` に true を書き、呼び出し側が固定文言で告知する。
/// 通知自体はこの関数が 1 回だけ発行する。
#[cfg(any(target_arch = "wasm32", test))]
fn imported_settings_present(settings: Option<&serde_json::Value>) -> bool {
    // `"settings": null` は「設定なし」として扱う（JSON に null が書かれても
    // 「取り込めるデータがありませんでした」を正しく返す）。
    matches!(settings, Some(value) if !value.is_null())
}

#[cfg(target_arch = "wasm32")]
fn import_positions(
    raw: &str,
    failed: &mut usize,
    settings_preserved: &mut bool,
) -> Result<(usize, usize), String> {
    // `Value` 展開の前に元テキスト長を再検査し、構造も固定上限で拒否する。
    // ハンドラ側の file.size() 検査に加えて、読み取り後の実長と構造を
    // ここでも確認することで TOCTOU とヒープ枯渇を防ぐ（R3-SE01）。
    // 拒否時は固定文言だけを返し、サイズ・キー・値・パスは出さない。
    if import_json_exceeds_limit(raw.len() as f64) {
        return Err(IMPORT_JSON_TOO_LARGE_MESSAGE.to_string());
    }
    // 構文エラーは既存の解析エラー文言へ、上限超過だけ固定文言へ変換する。
    // どちらもキー・値・サイズ・パスは出さない。
    match import_json_structure_allowed(raw) {
        Ok(()) => {}
        Err(ImportJsonStructureError::Syntax) => {
            return Err("JSON の解析に失敗しました".to_string());
        }
        Err(ImportJsonStructureError::Limit) => {
            return Err(IMPORT_JSON_TOO_LARGE_MESSAGE.to_string());
        }
    }
    let Ok(value) = serde_json::from_str::<serde_json::Value>(raw) else {
        return Err("JSON の解析に失敗しました".to_string());
    };
    let serde_json::Value::Object(map) = value else {
        return Err("JSON はオブジェクトである必要があります".to_string());
    };
    // 未知のバージョンは何も取り込まず拒否する（fail-closed）。
    // version が無い旧形式はそのまま受け付ける。
    if let Some(version) = map.get("version")
        && version.as_u64() != Some(EXPORT_VERSION as u64)
    {
        return Err("未対応のエクスポート形式です。".to_string());
    }
    let Some(window) = web_sys::window() else {
        return Err("window が取得できません".to_string());
    };
    let Ok(Some(storage)) = window.local_storage() else {
        return Err("localStorage が使えません".to_string());
    };
    // 新形式: { positions: {...}, settings: {...} }
    // 旧形式: { position_key: value, ... }
    let (positions, settings) = if map.contains_key("positions") || map.contains_key("settings") {
        let positions = match map.get("positions") {
            Some(serde_json::Value::Object(map)) => map.clone(),
            _ => serde_json::Map::new(),
        };
        let settings = map.get("settings").cloned();
        (positions, settings)
    } else {
        (map.clone(), None)
    };

    let mut imported = 0_usize;
    for (key, value) in &positions {
        if !key.starts_with(POSITION_KEY_PREFIX) {
            continue;
        }
        // 値は文字列でもオブジェクトでも受け付ける。
        let text = match value {
            serde_json::Value::String(text) => text.clone(),
            serde_json::Value::Object(_) => match serde_json::to_string(value) {
                Ok(text) => text,
                Err(_) => continue,
            },
            _ => continue,
        };
        // 値が SavedPosition として読めるか確認する。
        let Ok(incoming) = serde_json::from_str::<SavedPosition>(&text) else {
            continue;
        };
        // 既存の値が新しい場合は上書きしない（マージ）。
        if let Ok(Some(existing_raw)) = storage.get_item(key)
            && let Ok(existing) = serde_json::from_str::<SavedPosition>(&existing_raw)
            && existing.saved_at >= incoming.saved_at
        {
            continue;
        }
        if storage.set_item(key, &text).is_ok() {
            imported += 1;
        } else {
            *failed += 1;
        }
    }

    // 表示設定の取り込み。
    // 現在の設定が localStorage に存在する場合は維持する。ADR-0032 では
    // 設定を無条件上書きとしていたが、ADR-0151 の監査で古いバックアップに
    // よる現在設定の破壊リスクが指摘されたため、存在する値は守る。
    // 現在の設定が無い初回起動・クリア後のみインポート値で復元する。
    // 設定の明示的な復元オプションは今回は UI を用意しないため未配線。
    let settings_obj = settings.clone();
    let current_settings_exist = storage.get_item(SETTINGS_KEY).ok().flatten().is_some();
    if let Some(serde_json::Value::Object(settings)) = settings_obj {
        if current_settings_exist {
            // 現在値を守るため復元しない。設定値は status に出さず、
            // 呼び出し側が固定文言で理由を告知する。
            *settings_preserved = true;
        } else {
            let merged = ReaderSettings {
                font_scale: settings
                    .get("fontScale")
                    .and_then(|v| v.as_u64())
                    .map(|v| usize::try_from(v).unwrap_or_else(|_| load_settings().font_scale))
                    .unwrap_or_else(|| load_settings().font_scale),
                line_height: settings
                    .get("lineHeight")
                    .and_then(|v| v.as_u64())
                    .map(|v| usize::try_from(v).unwrap_or_else(|_| load_settings().line_height))
                    .unwrap_or_else(|| load_settings().line_height),
                dark: settings
                    .get("dark")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                follow_system: settings
                    .get("followSystem")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                swipe_threshold: settings
                    .get("swipeThreshold")
                    .and_then(|v| v.as_u64())
                    .map(|v| usize::try_from(v).unwrap_or_else(|_| load_settings().swipe_threshold))
                    .unwrap_or_else(|| load_settings().swipe_threshold),
                vertical_scroll_threshold: settings
                    .get("verticalScrollThreshold")
                    .and_then(|v| v.as_u64())
                    .map(|v| {
                        usize::try_from(v)
                            .unwrap_or_else(|_| load_settings().vertical_scroll_threshold)
                    })
                    .unwrap_or_else(|| load_settings().vertical_scroll_threshold),
                downscale_images: settings
                    .get("downscaleImages")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                jpeg_quality: settings
                    .get("jpegQuality")
                    .and_then(|v| v.as_u64())
                    .map(|v| usize::try_from(v).unwrap_or_else(|_| load_settings().jpeg_quality))
                    .unwrap_or_else(|| load_settings().jpeg_quality),
                font_family: settings
                    .get("fontFamily")
                    .and_then(|v| v.as_u64())
                    .map(|v| usize::try_from(v).unwrap_or_else(|_| load_settings().font_family))
                    .unwrap_or_else(|| load_settings().font_family),
                reader_width: settings
                    .get("readerWidth")
                    .and_then(|v| v.as_u64())
                    .map(|v| usize::try_from(v).unwrap_or_else(|_| load_settings().reader_width))
                    .unwrap_or_else(|| load_settings().reader_width),
                sepia: settings
                    .get("sepia")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                vertical: settings
                    .get("vertical")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
            }
            .normalized();
            save_settings(&merged);
        }
    }

    // 移動履歴の取り込み。値が SavedHistory として読めるものだけ書き込む。
    // 現在同じキーの履歴が存在する場合は維持する（設定と同様に ADR-0151 の
    // 古いバックアップによる破壊リスクへの防御）。履歴の savedAt による
    // マージは今回行わず、現在値の維持で防御する。
    let mut imported_history = 0_usize;
    if let Some(serde_json::Value::Object(history)) = map.get("history") {
        for (key, value) in history {
            if !key.starts_with(HISTORY_KEY_PREFIX) {
                continue;
            }
            // 現在の履歴が存在する場合は上書きしない。
            if storage.get_item(key).ok().flatten().is_some() {
                continue;
            }
            let text = match serde_json::to_string(value) {
                Ok(text) => text,
                Err(_) => continue,
            };
            if serde_json::from_str::<SavedHistory>(&text).is_err() {
                continue;
            }
            if storage.set_item(key, &text).is_ok() {
                imported_history += 1;
            } else {
                *failed += 1;
            }
        }
    }

    // エディタ下書きの取り込み。現在同じキーが存在する場合は維持し
    // （ADR-0157）、値が文字列で 1 MiB 以下のものだけ復元する（ADR-0167）。
    // 復元件数は位置・履歴の戻り値に含めず、set_item の失敗は failed
    // の件数にだけ反映する。下書きだけのバックアップを「データなし」と誤判定
    // しないよう、空判定用に成功件数だけ数える。
    let mut imported_drafts = 0_usize;
    if let Some(serde_json::Value::Object(drafts)) = map.get("drafts") {
        for (key, value) in drafts {
            if !key.starts_with(EDITOR_DRAFT_KEY_PREFIX) {
                continue;
            }
            let serde_json::Value::String(text) = value else {
                continue;
            };
            if text.len() > EDITOR_DRAFT_MAX_BYTES {
                continue;
            }
            if storage.get_item(key).ok().flatten().is_some() {
                continue;
            }
            if storage.set_item(key, text).is_ok() {
                imported_drafts += 1;
            } else {
                *failed += 1;
            }
        }
    }

    if *failed > 0 {
        // 位置・履歴・下書きの set_item 失敗は複数件でも 1 回だけ通知する。
        // キー名・値・生エラーは載せない（件数は呼び出し側の status 固定文言だけ）。
        report_save_failure("インポート", SaveErrorTarget::Reader);
    }

    if imported == 0
        && imported_history == 0
        && imported_drafts == 0
        && positions.is_empty()
        && !imported_settings_present(settings.as_ref())
    {
        return Err("取り込めるデータがありませんでした".to_string());
    }
    Ok((imported, imported_history))
}

/// 履歴を保存する localStorage のキーの接頭辞。
#[cfg(target_arch = "wasm32")]
const HISTORY_KEY_PREFIX: &str = "openrustbooks:history:";

/// エクスポート JSON の形式バージョン。未知のバージョンは受け付けない。
#[cfg(target_arch = "wasm32")]
const EXPORT_VERSION: u32 = 1;

/// 履歴の 1 エントリを JSON に変換するための構造体。
#[cfg(target_arch = "wasm32")]
#[derive(serde::Deserialize, serde::Serialize, Clone)]
struct SavedHistoryEntry {
    #[serde(rename = "chapterIndex")]
    chapter_index: usize,
    fragment: Option<String>,
    #[serde(rename = "scrollTop", default)]
    scroll_top: i32,
    /// 旧データは 0 として読む（後方互換）。
    #[serde(rename = "savedAt", default)]
    saved_at: f64,
}

/// 履歴全体を JSON に変換するための構造体。
#[cfg(target_arch = "wasm32")]
#[derive(serde::Deserialize, serde::Serialize, Clone)]
struct SavedHistory {
    entries: Vec<SavedHistoryEntry>,
    index: usize,
}

/// 履歴のキーを作る。
#[cfg(target_arch = "wasm32")]
fn history_key(file: &web_sys::File) -> String {
    format!(
        "{HISTORY_KEY_PREFIX}{}:{}:{}",
        file.name(),
        file.size(),
        file.last_modified()
    )
}

/// 保存された履歴を読む。localStorage が使えない・壊れている場合は `None`。
#[cfg(target_arch = "wasm32")]
fn load_history(key: &str, chapter_count: usize) -> Option<SavedHistory> {
    let storage = web_sys::window()?.local_storage().ok()??;
    let raw = storage.get_item(key).ok()??;
    let saved: SavedHistory = serde_json::from_str(&raw).ok()?;
    if saved.index >= saved.entries.len() {
        return None;
    }
    if saved
        .entries
        .iter()
        .any(|entry| entry.chapter_index >= chapter_count)
    {
        return None;
    }
    Some(saved)
}

/// 履歴を保存する。localStorage が使えない場合は通知して諦める。
#[cfg(target_arch = "wasm32")]
fn save_history(key: &str, history: &[HistoryEntry], index: usize) {
    let Some(window) = web_sys::window() else {
        report_save_failure("履歴", SaveErrorTarget::Reader);
        return;
    };
    let Ok(Some(storage)) = window.local_storage() else {
        report_save_failure("履歴", SaveErrorTarget::Reader);
        return;
    };
    let saved = SavedHistory {
        entries: history
            .iter()
            .map(|entry| SavedHistoryEntry {
                chapter_index: entry.chapter_index,
                fragment: entry.fragment.clone(),
                scroll_top: entry.scroll_top,
                saved_at: entry.saved_at,
            })
            .collect(),
        index,
    };
    if let Ok(raw) = serde_json::to_string(&saved) {
        if storage.set_item(key, &raw).is_err() {
            report_save_failure("履歴", SaveErrorTarget::Reader);
        }
    }
}

/// 移動履歴の 1 エントリ。
#[cfg(target_arch = "wasm32")]
#[derive(Clone)]
struct HistoryEntry {
    chapter_index: usize,
    fragment: Option<String>,
    scroll_top: i32,
    /// その位置を訪れた時刻（エポックミリ秒）。
    saved_at: f64,
}

/// Reader component
#[cfg(target_arch = "wasm32")]
#[component]
fn Reader(doc_id: Signal<String>) -> impl IntoView {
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
        Rc::new(move |index, fragment, scroll_top| {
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
                                saved_at: 0.0,
                            },
                        );
                    }
                    apply_position_after_render(PositionApplyCtx {
                        chapter_index: index,
                        fragment,
                        scroll_top,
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
            move |index: usize, fragment: Option<String>, scroll_top: i32| {
                let current_index = history_index.get();
                {
                    let mut entries = history.borrow_mut();
                    // 移動前の位置を現在エントリへ記録する。
                    if let Some(entry) = entries.get_mut(current_index)
                        && entry.chapter_index == current.get()
                    {
                        entry.fragment = None;
                        entry.scroll_top = content_scroll_top();
                    }
                    // 戻った後に新しい移動をしたら、進む方向は捨てる。
                    entries.truncate(current_index + 1);
                    entries.push(HistoryEntry {
                        chapter_index: index,
                        fragment,
                        scroll_top,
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
            push_history_entry(index, fragment.clone(), 0);
            render_chapter(index, fragment, None);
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
            }
            history_index.set(new_index);
            sync_history();
            if let Some(key) = history_key_state.borrow().as_ref() {
                save_history(key, &history.borrow(), history_index.get());
            }
            render_chapter(entry.chapter_index, entry.fragment, Some(entry.scroll_top));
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
                let (start_index, start_fragment, start_scroll) = saved
                    .map(|position| {
                        (
                            position.chapter_index,
                            position.fragment,
                            position.scroll_top,
                        )
                    })
                    .unwrap_or((0, None, 0));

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
                render_chapter(start_index, start_fragment, Some(start_scroll));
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
                        push_history_entry(current.get(), Some(fragment.clone()), 0);
                        *current_fragment.borrow_mut() = Some(fragment.clone());
                    }
                    scroll_to_fragment(&fragment);
                    // スクロール後の実位置を新しい履歴エントリへ反映する。
                    if let Some(entry) = history.borrow_mut().last_mut() {
                        entry.scroll_top = content_scroll_top();
                    }
                    if let Some(key) = position_key.borrow().as_ref() {
                        save_position(
                            key,
                            &SavedPosition {
                                chapter_index: current.get(),
                                fragment: Some(fragment),
                                scroll_top: content_scroll_top(),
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
    // スクロール位置は 200ms のデバウンスで保存する。
    let on_scroll = {
        let position_key = Rc::clone(&position_key_state);
        let scroll_save_slot = Rc::clone(&scroll_save_slot);
        let applying_position = Rc::clone(&applying_position);
        let last_apply_time = Rc::clone(&last_apply_time);
        move |_event: web_sys::Event| {
            set_progress.set(current_reading_progress(
                current.get(),
                chapters.get().len(),
                vertical.get(),
            ));
            if applying_position.get() {
                return;
            }
            // 位置適用直後は保存しない（スクロールが落ち着くのを待つ）。
            if now_millis() - last_apply_time.get() < 250.0 {
                return;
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
            let chapter_index = current.get();
            let callback = Closure::wrap(Box::new(move || {
                // 章が切り替わった後の遅延保存は書き込まない。
                if current.get() != chapter_index {
                    return;
                }
                let scroll_top = content_scroll_top();
                // 適用中のフラグメントを消さずに位置だけ更新する。
                let fragment = current_fragment.borrow().clone();
                if let Some(key) = position_key.borrow().as_ref() {
                    save_position(
                        key,
                        &SavedPosition {
                            chapter_index,
                            fragment,
                            scroll_top,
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
        });
    });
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
        Rc::new(move || {
            let next = !vertical.get();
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
    let on_reset_settings = move |_: web_sys::MouseEvent| {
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
fn Reader(doc_id: Signal<String>) -> impl IntoView {
    view! {
        <div class="reader-container" data-doc-id=move || doc_id.get()>
            <p>"EPUB reading is available in the browser build."</p>
        </div>
    }
}

/// Preview component for Markdown
#[component]
fn Preview(content: ReadSignal<String>, set_content: WriteSignal<String>) -> impl IntoView {
    let _ = set_content;
    view! {
        <div class="preview" inner_html=move || render_markdown_wasm(&content.get())/>
    }
}

/// `get_config` (ConfigView) を Web 側で受け取る DTO。
///
/// desktop の `ConfigView` / 保存時は `ConfigPatch` と同じ公開フィールドだけを持つ。
/// 秘密情報・パスフィールドは開示されない（API Key は `has_api_key` フラグのみ）。
#[derive(serde::Serialize, serde::Deserialize, Clone)]
struct SettingsView {
    /// `ConfigView.revision`。保存時に `ConfigPatch.expected` へコピーする。
    revision: u64,
    general: SettingsGeneralView,
    ai: SettingsAiView,
    lint: SettingsLintView,
    storage: StorageConfigView,
    editor: SettingsEditorView,
    reader: SettingsReaderView,
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
struct SettingsGeneralView {
    language: String,
    theme: String,
    check_updates: bool,
    log_level: String,
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
struct SettingsOpenAiView {
    base_url: String,
    /// `true` when an API key is configured; the value itself is never sent.
    has_api_key: bool,
    model: String,
    organization: Option<String>,
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
struct SettingsOllamaView {
    base_url: String,
    model: String,
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
struct SettingsAiView {
    enabled: bool,
    default_provider: String,
    openai: SettingsOpenAiView,
    ollama: SettingsOllamaView,
    max_tokens_per_request: usize,
    timeout_secs: u64,
    streaming: bool,
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
struct SettingsLintView {
    enabled: bool,
    enable_rules: Vec<String>,
    disable_rules: Vec<String>,
    auto_fix: bool,
    warnings_as_errors: bool,
}

/// desktop `StorageConfigView` と同形。path / recent_paths は持たない。
#[derive(serde::Serialize, serde::Deserialize, Clone)]
struct StorageConfigView {
    local_roots: Vec<LocalRootView>,
    google_drive: Option<GoogleDriveConfigView>,
}

/// desktop `LocalRootView` と同形。`path` は持たない。
#[derive(serde::Serialize, serde::Deserialize, Clone)]
struct LocalRootView {
    id: String,
    name: String,
    read_only: bool,
}

/// desktop `GoogleDriveConfigView` と同形。secret 値は持たない。
#[derive(serde::Serialize, serde::Deserialize, Clone)]
struct GoogleDriveConfigView {
    client_id: String,
    has_client_secret: bool,
    has_refresh_token: bool,
    root_folder_id: Option<String>,
    use_app_data_folder: bool,
    scopes: Vec<String>,
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
struct SettingsEditorView {
    font_family: String,
    font_size: f32,
    line_height: f32,
    tab_size: usize,
    insert_spaces: bool,
    line_numbers: bool,
    word_wrap: bool,
    minimap: bool,
    vim_mode: bool,
    match_brackets: bool,
    auto_close_brackets: bool,
    indent_with_tabs: bool,
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
struct SettingsReaderView {
    font_family: String,
    font_size: f32,
    line_height: f32,
    theme: String,
    column_width: Option<u32>,
    scroll_mode: String,
    hyphenation: bool,
    vertical_writing: bool,
    show_page_numbers: bool,
    remember_position: bool,
}

/// 設定コマンド共通のエラー。Promise reject が Object なら `code` だけを取り、
/// 生 `message`（設定値・パス・秘密情報を含み得る）は保持しない（ADR-0269 / 0226）。
#[derive(Debug, Clone, PartialEq, Eq)]
struct CommandError {
    code: String,
}

impl CommandError {
    /// code ごとの固定日本語文言。生 message は status へ出さない。
    fn status_message(&self) -> &'static str {
        match self.code.as_str() {
            "CONFIG_CONFLICT" => {
                "設定が他の更新と競合しました。再読み込みしてからもう一度お試しください。"
            }
            "CONFIG_VALIDATION" => "設定値が正しくありません。入力内容を確認してください。",
            "CONFIG_STORAGE" => {
                "設定の保存に失敗しました。しばらくしてからもう一度お試しください。"
            }
            "CONFIG_LOAD_FAILED" => {
                "設定ファイルを読み込めませんでした。読み込み失敗のため保存は無効です。config.toml を確認してください。"
            }
            "AI_PROVIDER" => {
                "AI 機能の処理に失敗しました。しばらくしてからもう一度お試しください。"
            }
            // 未知 code は code 文字列自体を出さず、安全な既定文言へ落とす（現状維持）。
            _ => "設定を保存できませんでした。",
        }
    }
}

#[cfg(test)]
mod command_error_tests {
    use super::CommandError;

    fn error(code: &str) -> CommandError {
        CommandError {
            code: code.to_string(),
        }
    }

    #[test]
    fn status_message_uses_fixed_text_for_known_codes() {
        assert_eq!(
            error("CONFIG_CONFLICT").status_message(),
            "設定が他の更新と競合しました。再読み込みしてからもう一度お試しください。"
        );
        assert_eq!(
            error("CONFIG_VALIDATION").status_message(),
            "設定値が正しくありません。入力内容を確認してください。"
        );
        assert_eq!(
            error("CONFIG_STORAGE").status_message(),
            "設定の保存に失敗しました。しばらくしてからもう一度お試しください。"
        );
        assert_eq!(
            error("CONFIG_LOAD_FAILED").status_message(),
            "設定ファイルを読み込めませんでした。読み込み失敗のため保存は無効です。config.toml を確認してください。"
        );
        assert_eq!(
            error("AI_PROVIDER").status_message(),
            "AI 機能の処理に失敗しました。しばらくしてからもう一度お試しください。"
        );
    }

    /// desktop が返し得る code はすべて固定文言を持ち、既定文言へ落ちないこと。
    #[test]
    fn all_desktop_codes_have_dedicated_messages() {
        let fallback = error("__unknown__").status_message();
        for code in [
            "CONFIG_CONFLICT",
            "CONFIG_VALIDATION",
            "CONFIG_STORAGE",
            "CONFIG_LOAD_FAILED",
            "AI_PROVIDER",
        ] {
            let message = error(code).status_message();
            assert_ne!(
                message, fallback,
                "desktop code {code} が既定文言へ落ちている"
            );
            assert!(!message.contains(code), "code {code} が文言へ漏れている");
        }
    }

    #[test]
    fn unknown_code_falls_back_to_safe_message_without_echoing_code() {
        let secret_code = "sk-leak-host-body";
        let message = error(secret_code).status_message();

        assert_eq!(message, "設定を保存できませんでした。");
        assert!(!message.contains(secret_code));
    }
}

#[cfg(test)]
mod settings_dto_contract_tests {
    use super::SettingsView;

    /// desktop `ConfigView::from_state` の JSON を模した最小 fixture。
    /// 全フィールドを埋め、未知フィールドは入れず、境界の往復を確認する。
    fn config_view_fixture() -> serde_json::Value {
        serde_json::json!({
            "revision": 7,
            "general": {
                "language": "ja",
                "theme": "dark",
                "check_updates": false,
                "log_level": "info"
            },
            "ai": {
                "enabled": false,
                "default_provider": "openai",
                "openai": {
                    "base_url": "https://api.openai.com/v1",
                    "has_api_key": false,
                    "model": "gpt-4o-mini",
                    "organization": null
                },
                "ollama": {
                    "base_url": "http://localhost:11434",
                    "model": "dummy-model"
                },
                "max_tokens_per_request": 4096,
                "timeout_secs": 60,
                "streaming": false
            },
            "lint": {
                "enabled": true,
                "enable_rules": ["MD013"],
                "disable_rules": [],
                "auto_fix": false,
                "warnings_as_errors": false
            },
            "storage": {
                "local_roots": [{ "id": "root-1", "name": "library", "read_only": true }],
                "google_drive": null
            },
            "editor": {
                "font_family": "monospace",
                "font_size": 14.0,
                "line_height": 1.5,
                "tab_size": 4,
                "insert_spaces": true,
                "line_numbers": true,
                "word_wrap": false,
                "minimap": false,
                "vim_mode": false,
                "match_brackets": true,
                "auto_close_brackets": true,
                "indent_with_tabs": false
            },
            "reader": {
                "font_family": "serif",
                "font_size": 16.0,
                // f32 で厳密に表現できる値を使い、JSON 往復の等値比較を安定させる。
                "line_height": 1.75,
                "theme": "auto",
                "column_width": null,
                "scroll_mode": "vertical",
                "hyphenation": false,
                "vertical_writing": false,
                "show_page_numbers": true,
                "remember_position": true
            }
        })
    }

    #[test]
    fn settings_view_deserializes_every_config_view_field() {
        let fixture = config_view_fixture();
        let view: SettingsView = serde_json::from_value(fixture.clone()).unwrap();

        assert_eq!(view.revision, 7);
        assert_eq!(view.general.language, "ja");
        assert_eq!(view.general.log_level, "info");
        assert!(!view.ai.enabled);
        assert_eq!(view.ai.openai.model, "gpt-4o-mini");
        assert!(view.ai.openai.organization.is_none());
        assert_eq!(view.ai.ollama.base_url, "http://localhost:11434");
        assert_eq!(view.ai.max_tokens_per_request, 4096);
        assert_eq!(view.lint.enable_rules, vec!["MD013".to_string()]);
        assert_eq!(view.storage.local_roots.len(), 1);
        assert!(view.storage.google_drive.is_none());
        assert_eq!(view.editor.tab_size, 4);
        assert_eq!(view.reader.theme, "auto");
        assert!(view.reader.column_width.is_none());
        assert!(view.reader.remember_position);

        // 既知フィールドが 1 つも落ちず、未知フィールドも増えない往復。
        assert_eq!(serde_json::to_value(&view).unwrap(), fixture);
    }

    #[test]
    fn settings_view_rejects_missing_nested_field() {
        let mut fixture = config_view_fixture();
        fixture["general"]
            .as_object_mut()
            .unwrap()
            .remove("log_level");

        assert!(serde_json::from_value::<SettingsView>(fixture).is_err());
    }
}

#[cfg(test)]
mod import_size_tests {
    use super::{
        IMPORT_JSON_MAX_BYTES, IMPORT_JSON_MAX_DEPTH, IMPORT_JSON_MAX_NODES,
        IMPORT_JSON_MAX_SECTION_KEYS, IMPORT_JSON_MAX_SETTINGS_KEYS, IMPORT_JSON_MAX_STRING_BYTES,
        IMPORT_JSON_MAX_TOP_LEVEL_KEYS, IMPORT_JSON_TOO_LARGE_MESSAGE, ImportJsonStructureError,
        import_json_exceeds_limit, import_json_structure_allowed, imported_settings_present,
    };

    #[test]
    fn null_settings_are_treated_as_absent() {
        assert!(!imported_settings_present(None));
        assert!(!imported_settings_present(Some(&serde_json::Value::Null)));
        assert!(imported_settings_present(Some(&serde_json::json!({
            "fontScale": 2
        }))));
    }

    /// 指定した数の null 値キーを持つ JSON オブジェクトを作る。
    fn object_with_keys(count: usize) -> String {
        let entries = (0..count)
            .map(|index| format!("\"k{index}\":null"))
            .collect::<Vec<_>>()
            .join(",");
        format!("{{{entries}}}")
    }

    #[test]
    fn import_size_limit_is_practical_and_not_derived_from_core() {
        assert_eq!(IMPORT_JSON_MAX_BYTES, 8.0 * 1024.0 * 1024.0);
        const { assert!(IMPORT_JSON_MAX_BYTES < 256.0 * 1024.0 * 1024.0) };
    }

    #[test]
    fn import_size_limit_accepts_boundary_and_rejects_one_byte_over() {
        assert!(!import_json_exceeds_limit(IMPORT_JSON_MAX_BYTES));
        assert!(import_json_exceeds_limit(IMPORT_JSON_MAX_BYTES + 1.0));
        assert!(!import_json_exceeds_limit(0.0));

        // raw.len() ベースの再チェックも境界で一致することを確認する。
        let at_limit = "x".repeat(IMPORT_JSON_MAX_BYTES as usize);
        assert!(!import_json_exceeds_limit(at_limit.len() as f64));
        let mut over_limit = at_limit;
        over_limit.push('x');
        assert!(import_json_exceeds_limit(over_limit.len() as f64));
    }

    #[test]
    fn import_size_error_is_fixed_without_path_size_or_file_name() {
        let message = IMPORT_JSON_TOO_LARGE_MESSAGE;
        assert_eq!(message, "ファイルが大きすぎます。");
        assert!(!message.contains("256"));
        assert!(!message.contains("MiB"));
        assert!(!message.contains('/'));
        assert!(!message.contains("backup.json"));
        // 構造制限の上限値も固定文言へ露出させない。
        for limit in [
            IMPORT_JSON_MAX_BYTES.to_string(),
            IMPORT_JSON_MAX_TOP_LEVEL_KEYS.to_string(),
            IMPORT_JSON_MAX_SECTION_KEYS.to_string(),
            IMPORT_JSON_MAX_SETTINGS_KEYS.to_string(),
            IMPORT_JSON_MAX_STRING_BYTES.to_string(),
            IMPORT_JSON_MAX_DEPTH.to_string(),
            IMPORT_JSON_MAX_NODES.to_string(),
        ] {
            assert!(!message.contains(&limit), "上限値 {limit} が露出しています");
        }
    }

    #[test]
    fn normal_export_payload_is_accepted_by_structure_check() {
        // 通常のエクスポート JSON（version / positions / settings / history / drafts）は
        // 構造制限を通過し、その後の既存 import フローへ渡される。
        let raw = r#"{
            "version": 1,
            "positions": {
                "openrustbooks:position:ch1": "{\"chapterIndex\":1,\"fragment\":\"p2\",\"scrollTop\":42,\"savedAt\":1700000000000.0}"
            },
            "settings": {"fontScale": 125, "lineHeight": 180, "dark": true, "followSystem": false, "swipeThreshold": 50, "verticalScrollThreshold": 60, "downscaleImages": false, "jpegQuality": 80},
            "history": {
                "openrustbooks:history:doc": "{\"entries\":[{\"chapterIndex\":1,\"fragment\":null,\"scrollTop\":0,\"savedAt\":1700000000000.0}],\"index\":0}"
            },
            "drafts": {"openrustbooks:editor:doc": "下書き本文"}
        }"#;
        assert!(import_json_structure_allowed(raw).is_ok());
    }

    #[test]
    fn structure_check_rejects_excessive_top_level_keys() {
        assert!(
            import_json_structure_allowed(&object_with_keys(IMPORT_JSON_MAX_TOP_LEVEL_KEYS))
                .is_ok()
        );
        assert_eq!(
            import_json_structure_allowed(&object_with_keys(IMPORT_JSON_MAX_TOP_LEVEL_KEYS + 1)),
            Err(ImportJsonStructureError::Limit)
        );
    }

    #[test]
    fn structure_check_rejects_excessive_positions_and_settings_keys() {
        for (section, limit) in [
            ("positions", IMPORT_JSON_MAX_SECTION_KEYS),
            ("settings", IMPORT_JSON_MAX_SETTINGS_KEYS),
        ] {
            let within = format!("{{\"{section}\":{}}}", object_with_keys(limit));
            assert!(
                import_json_structure_allowed(&within).is_ok(),
                "section={section}"
            );
            let over = format!("{{\"{section}\":{}}}", object_with_keys(limit + 1));
            assert_eq!(
                import_json_structure_allowed(&over),
                Err(ImportJsonStructureError::Limit),
                "section={section}"
            );
        }
    }

    #[test]
    fn structure_check_rejects_excessive_nesting_depth() {
        let within = format!(
            "{}null{}",
            "[".repeat(IMPORT_JSON_MAX_DEPTH),
            "]".repeat(IMPORT_JSON_MAX_DEPTH)
        );
        assert!(import_json_structure_allowed(&within).is_ok());
        let over = format!(
            "{}null{}",
            "[".repeat(IMPORT_JSON_MAX_DEPTH + 1),
            "]".repeat(IMPORT_JSON_MAX_DEPTH + 1)
        );
        assert_eq!(
            import_json_structure_allowed(&over),
            Err(ImportJsonStructureError::Limit)
        );
    }

    #[test]
    fn structure_check_rejects_excessive_string_length() {
        // 値の文字列が上限超え。JSON 全体は 8 MiB 以下なので構造制限で拒否される。
        let long_value = "x".repeat(IMPORT_JSON_MAX_STRING_BYTES + 1);
        let with_long_value =
            format!("{{\"positions\":{{\"openrustbooks:position:ch1\":\"{long_value}\"}}}}");
        assert_eq!(
            import_json_structure_allowed(&with_long_value),
            Err(ImportJsonStructureError::Limit)
        );

        // キーの文字列も同じ上限で拒否する。
        let long_key = "x".repeat(IMPORT_JSON_MAX_STRING_BYTES + 1);
        let with_long_key = format!("{{\"{long_key}\":null}}");
        assert_eq!(
            import_json_structure_allowed(&with_long_key),
            Err(ImportJsonStructureError::Limit)
        );
    }

    #[test]
    fn structure_check_rejects_excessive_total_nodes() {
        // 各セクションはキー上限内でも、合計のノード数が上限を超えれば拒否する。
        let section = object_with_keys(IMPORT_JSON_MAX_SECTION_KEYS);
        let raw = format!("{{\"positions\":{section},\"history\":{section},\"drafts\":{section}}}");
        assert_eq!(
            import_json_structure_allowed(&raw),
            Err(ImportJsonStructureError::Limit)
        );
    }

    #[test]
    fn structure_check_distinguishes_syntax_errors_from_limit_violations() {
        // 構文エラーは上限超過ではなく Syntax として扱い、既存の
        // 「JSON の解析に失敗しました」文言へ変換される契約を守る。
        for malformed in ["{", "{\"version\":", "{\"version\":1,}", "not json"] {
            assert_eq!(
                import_json_structure_allowed(malformed),
                Err(ImportJsonStructureError::Syntax),
                "malformed={malformed}"
            );
        }
        let over = object_with_keys(IMPORT_JSON_MAX_TOP_LEVEL_KEYS + 1);
        assert_eq!(
            import_json_structure_allowed(&over),
            Err(ImportJsonStructureError::Limit)
        );
    }
}

#[cfg(test)]
mod epub_link_safety_tests {
    use super::{decode_fragment, has_external_scheme};

    #[test]
    fn scheme_detection_matches_core_rules() {
        for value in [
            "https://example.com",
            "http://example.com",
            "mailto:test@example.com",
            "file:///etc/passwd",
            "data:text/html,x",
            "javascript:alert(1)",
            "ftp://example.com/x",
            "a+b-c.d:scheme",
        ] {
            assert!(
                has_external_scheme(value),
                "scheme を検出できません: {value}"
            );
        }
        for value in [
            "ch2.xhtml",
            "ch2.xhtml#part",
            "1abc:not-a-scheme",
            ":no-scheme",
        ] {
            assert!(
                !has_external_scheme(value),
                "相対参照をスキーム付きと誤判定しました: {value}"
            );
        }
    }

    #[test]
    fn fragment_decoding_matches_core_rules() {
        assert_eq!(decode_fragment("part").as_deref(), Some("part"));
        assert_eq!(
            decode_fragment("%E7%AC%AC1%E7%AF%80").as_deref(),
            Some("第1節")
        );
        for value in ["%zz", "%2", "%C3%28"] {
            assert_eq!(
                decode_fragment(value),
                None,
                "復号失敗を検出できません: {value}"
            );
        }
    }

    /// core の公開ヘルパーと web 側の同等実装が同じ規則であることを検証する。
    #[test]
    fn rules_agree_with_core() {
        for value in [
            "https://example.com",
            "http://example.com",
            "mailto:test@example.com",
            "file:///etc/passwd",
            "data:text/html,x",
            "javascript:alert(1)",
            "ftp://example.com/x",
            "a+b-c.d:scheme",
            "ch2.xhtml",
            "ch2.xhtml#part",
            "1abc:not-a-scheme",
            ":no-scheme",
        ] {
            assert_eq!(
                has_external_scheme(value),
                openrustbooks_core::epub::has_scheme(value),
                "スキーム判定が core と一致しません: {value}"
            );
        }
        for value in ["part", "%E7%AC%AC1%E7%AF%80", "100%", "%zz", "%2", "%C3%28"] {
            assert_eq!(
                decode_fragment(value),
                openrustbooks_core::epub::percent_decode(value, "cross-check").ok(),
                "復号結果が core と一致しません: {value}"
            );
        }
    }
}

/// Tauri command（設定の読み取り・更新）呼び出し用。
/// reject から `code` のみを取り出して `CommandError` に変換する。
async fn invoke_update(command: &str, args: &JsValue) -> Result<JsValue, CommandError> {
    let window = web_sys::window().ok_or_else(|| CommandError {
        code: "desktop only".to_string(),
    })?;
    let window: JsValue = window.into();
    let tauri = js_sys::Reflect::get(&window, &JsValue::from_str("__TAURI__")).map_err(|_| {
        CommandError {
            code: "desktop only".to_string(),
        }
    })?;
    if tauri.is_undefined() || tauri.is_null() {
        return Err(CommandError {
            code: "desktop only".to_string(),
        });
    }
    let core =
        js_sys::Reflect::get(&tauri, &JsValue::from_str("core")).map_err(|_| CommandError {
            code: "desktop only".to_string(),
        })?;
    if core.is_undefined() || core.is_null() {
        return Err(CommandError {
            code: "desktop only".to_string(),
        });
    }
    let invoke_fn =
        js_sys::Reflect::get(&core, &JsValue::from_str("invoke")).map_err(|_| CommandError {
            code: "desktop only".to_string(),
        })?;
    let invoke_fn: js_sys::Function = invoke_fn.dyn_into().map_err(|_| CommandError {
        code: "desktop only".to_string(),
    })?;
    let promise = invoke_fn
        .call2(&core, &JsValue::from_str(command), args)
        .map_err(|_| CommandError {
            code: "desktop only".to_string(),
        })?;
    let promise: js_sys::Promise = promise.dyn_into().map_err(|_| CommandError {
        code: "desktop only".to_string(),
    })?;
    wasm_bindgen_futures::JsFuture::from(promise)
        .await
        .map_err(|reason| CommandError {
            code: command_error_code(&reason),
        })
}

/// Tauri の command reject から固定 code を取り出す。
///
/// 実 WebView では `CommandError` が JSON 文字列として reject される場合があり、
/// その際は `Reflect::get(reason, "code")` が失敗する。
/// 文字列化された JSON も解釈して code を取り出し、既定は
/// `CONFIG_INTERNAL` とする（生 message は status へ出さない）。
fn command_error_code(reason: &JsValue) -> String {
    let direct = js_sys::Reflect::get(reason, &JsValue::from_str("code"))
        .ok()
        .and_then(|value| value.as_string());
    if let Some(code) = direct {
        return code;
    }
    let text = reason.as_string().or_else(|| {
        js_sys::JSON::stringify(reason)
            .ok()
            .and_then(|v| v.as_string())
    });
    if let Some(code) = text
        .as_deref()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok())
        .and_then(|value| {
            value
                .get("code")
                .and_then(|v| v.as_str())
                .map(str::to_string)
        })
    {
        return code;
    }
    "CONFIG_INTERNAL".to_string()
}

/// `get_config` を呼び出して DTO に変換する。
///
/// ブラウザ（__TAURI__ 不在）では `CommandError { code: "desktop only" }`、
/// IPC reject はその code、deserialize 失敗は `CONFIG_INTERNAL` を返す。
async fn fetch_config() -> Result<SettingsView, CommandError> {
    let args: JsValue = js_sys::Object::new().into();
    let value = invoke_update("get_config", &args).await?;
    serde_wasm_bindgen::from_value(value).map_err(|_| internal_error())
}

/// get_config 失敗時の固定日本語文言。
///
/// `desktop only`（ブラウザ単体）は既存文言を維持し、それ以外（desktop の
/// IPC reject / deserialize 失敗）は生 message を出さず config.toml の確認を案内する。
fn config_fetch_status_message(code: &str) -> &'static str {
    match code {
        "desktop only" => "デスクトップ版のみ利用可能",
        _ => "設定を取得できませんでした。config.toml を確認してください。",
    }
}

#[cfg(test)]
mod config_fetch_status_tests {
    use super::config_fetch_status_message;

    #[test]
    fn browser_code_keeps_existing_message() {
        assert_eq!(
            config_fetch_status_message("desktop only"),
            "デスクトップ版のみ利用可能"
        );
    }

    #[test]
    fn desktop_codes_use_fixed_failure_message_without_echoing_code() {
        let message = "設定を取得できませんでした。config.toml を確認してください。";
        for code in [
            "CONFIG_INTERNAL",
            "CONFIG_LOAD_FAILED",
            "CONFIG_STORAGE",
            "sk-leak-host-body",
        ] {
            assert_eq!(config_fetch_status_message(code), message);
            assert!(!message.contains(code), "code {code} が文言へ漏れている");
        }
    }
}

/// 設定を保存する。`revision` を `expected` へコピーした `ConfigPatch` JSON を渡し、
/// 成功時は更新後の `ConfigView` を返す（ADR-0253 / 0269）。
async fn save_config(view: &SettingsView) -> Result<SettingsView, CommandError> {
    let mut patch = serde_json::to_value(view).map_err(|_| CommandError {
        code: "CONFIG_INTERNAL".to_string(),
    })?;
    if let Some(object) = patch.as_object_mut() {
        object.insert("expected".to_string(), serde_json::json!(view.revision));
    } else {
        return Err(CommandError {
            code: "CONFIG_INTERNAL".to_string(),
        });
    }
    // Tauri command の引数名は `patch`。実 WebView では `patch` を flat に渡すと
    // "invalid args `patch`" で reject される（R6 WebView dogfood）。
    let args_object = js_sys::Object::new();
    js_sys::Reflect::set(
        &args_object,
        &JsValue::from_str("patch"),
        &serde_wasm_bindgen::to_value(&patch).map_err(|_| CommandError {
            code: "CONFIG_INTERNAL".to_string(),
        })?,
    )
    .map_err(|_| CommandError {
        code: "CONFIG_INTERNAL".to_string(),
    })?;
    let args: JsValue = args_object.into();
    let value = invoke_update("update_config_patch", &args).await?;
    serde_wasm_bindgen::from_value(value).map_err(|_| CommandError {
        code: "CONFIG_INTERNAL".to_string(),
    })
}

fn internal_error() -> CommandError {
    CommandError {
        code: "CONFIG_INTERNAL".to_string(),
    }
}

/// API キー保存 command の呼び出し。秘密値は command 引数としてのみ渡し、
/// signal / status / ログへ保持しない（ADR-0315）。
async fn set_api_key(expected: u64, api_key: String) -> Result<SettingsView, CommandError> {
    let args = js_sys::Object::new();
    js_sys::Reflect::set(
        &args,
        &JsValue::from_str("expected"),
        &JsValue::from_f64(expected as f64),
    )
    .map_err(|_| internal_error())?;
    js_sys::Reflect::set(
        &args,
        &JsValue::from_str("api_key"),
        &JsValue::from_str(&api_key),
    )
    .map_err(|_| internal_error())?;
    let args: JsValue = args.into();
    let value = invoke_update("set_openai_api_key", &args).await?;
    serde_wasm_bindgen::from_value(value).map_err(|_| internal_error())
}

/// 「秘密を削除」command の呼び出し。api_key のみを対象にする（fail-closed）。
async fn clear_secrets() -> Result<SettingsView, CommandError> {
    let targets = js_sys::Object::new();
    for (name, value) in [
        ("api_key", true),
        ("client_secret", false),
        ("refresh_token", false),
    ] {
        js_sys::Reflect::set(
            &targets,
            &JsValue::from_str(name),
            &JsValue::from_bool(value),
        )
        .map_err(|_| internal_error())?;
    }
    let targets: JsValue = targets.into();
    let args = js_sys::Object::new();
    js_sys::Reflect::set(&args, &JsValue::from_str("targets"), &targets)
        .map_err(|_| internal_error())?;
    let args: JsValue = args.into();
    let value = invoke_update("clear_secrets", &args).await?;
    serde_wasm_bindgen::from_value(value).map_err(|_| internal_error())
}

/// 入力イベントから HTMLInputElement の値を取り出す。
fn input_value(event: &web_sys::Event) -> Option<String> {
    event
        .target()
        .and_then(|target| target.dyn_into::<web_sys::HtmlInputElement>().ok())
        .map(|input| input.value())
}

/// API キー input の DOM 参照。値は signal へ入れず、呼び出し時に直接読む。
fn api_key_input_element() -> Option<web_sys::HtmlInputElement> {
    web_sys::window()?
        .document()?
        .get_element_by_id("settings-api-key")?
        .dyn_into::<web_sys::HtmlInputElement>()
        .ok()
}

/// 成功・失敗にかかわらず、呼び出し後に DOM の入力値を必ずクリアする。
fn clear_api_key_input() {
    if let Some(input) = api_key_input_element() {
        input.set_value("");
    }
}

/// 空入力のときに status へ出す固定文言。
///
/// desktop の `config_with_api_key` は空文字を未設定（`None`）として扱うため、
/// 空のまま保存すると設定済みキーが消える。空入力では command を呼ばず、この
/// 文言だけを出して no-op にする。
const API_KEY_EMPTY_MESSAGE: &str = "入力がありません。変更はありません。";

/// 入力値が空（trim 後）なら no-op の固定文言を返す。非空なら `None`（保存へ進む）。
///
/// `start_api_key_save` の分岐を DOM なしで単体 test できるように切り出している。
fn api_key_blank_status(value: &str) -> Option<&'static str> {
    value.trim().is_empty().then_some(API_KEY_EMPTY_MESSAGE)
}

/// API キー保存の共通入口（保存ボタン / Enter の双方から呼ぶ）。
///
/// 入力値は DOM から読んで command へ渡すだけであり、signal や status へは
/// 入れない。呼び出し後は成否にかかわらず DOM 値をクリアする。
fn start_api_key_save(
    editable: RwSignal<bool>,
    saving: RwSignal<bool>,
    revision: RwSignal<u64>,
    config: RwSignal<Option<SettingsView>>,
    status: RwSignal<String>,
) {
    if !editable.get() || saving.get() {
        return;
    }
    let Some(input) = api_key_input_element() else {
        return;
    };
    let api_key = input.value();
    // 空入力は command を呼ばない。saving を立てずに DOM をクリアし、固定文言だけを出す。
    // 空文字を送ると desktop 側で未設定として扱われ、設定済みキーが消えるため。
    if let Some(message) = api_key_blank_status(&api_key) {
        clear_api_key_input();
        status.set(message.to_string());
        return;
    }
    let expected = revision.get();
    saving.set(true);
    wasm_bindgen_futures::spawn_local(async move {
        let result = set_api_key(expected, api_key).await;
        clear_api_key_input();
        match result {
            Ok(updated) => {
                revision.set(updated.revision);
                config.update(|slot| {
                    if let Some(view) = slot {
                        view.ai.openai.has_api_key = updated.ai.openai.has_api_key;
                    }
                });
                status.set("API キーを保存しました。".to_string());
            }
            Err(error) => status.set(error.status_message().to_string()),
        }
        saving.set(false);
    });
}

/// API キー削除の共通入口。`clear_secrets` の api_key 対象のみを呼ぶ。
fn start_api_key_clear(
    editable: RwSignal<bool>,
    saving: RwSignal<bool>,
    revision: RwSignal<u64>,
    config: RwSignal<Option<SettingsView>>,
    status: RwSignal<String>,
) {
    if !editable.get() || saving.get() {
        return;
    }
    saving.set(true);
    wasm_bindgen_futures::spawn_local(async move {
        match clear_secrets().await {
            Ok(updated) => {
                revision.set(updated.revision);
                config.update(|slot| {
                    if let Some(view) = slot {
                        view.ai.openai.has_api_key = updated.ai.openai.has_api_key;
                    }
                });
                clear_api_key_input();
                status.set("API キーを削除しました。".to_string());
            }
            Err(error) => status.set(error.status_message().to_string()),
        }
        saving.set(false);
    });
}

#[cfg(test)]
mod api_key_empty_input_tests {
    use super::{API_KEY_EMPTY_MESSAGE, api_key_blank_status};

    /// 空・空白のみの入力は no-op 固定文言になり、保存 command へ進まないこと。
    #[test]
    fn blank_input_short_circuits_to_fixed_noop_message() {
        for value in ["", " ", "   ", "\t", "\n", " \t\r\n "] {
            assert_eq!(
                api_key_blank_status(value),
                Some(API_KEY_EMPTY_MESSAGE),
                "空白のみの入力 {value:?} が no-op 判定されない"
            );
        }
    }

    /// 非空の入力は no-op 判定されず、保存処理へ進むこと。
    #[test]
    fn non_blank_input_proceeds_to_save() {
        for value in ["dummy-value", " dummy-value ", "x"] {
            assert_eq!(api_key_blank_status(value), None);
        }
    }

    /// 固定文言が契約どおりで、秘密値らしき文字列を含まないこと。
    #[test]
    fn noop_message_is_fixed_text_without_secret() {
        assert_eq!(
            API_KEY_EMPTY_MESSAGE,
            "入力がありません。変更はありません。"
        );
        assert!(!API_KEY_EMPTY_MESSAGE.to_lowercase().contains("sk-"));
    }
}

/// 入力イベントから checkbox の checked を取り出す。
fn input_checked(event: &web_sys::Event) -> Option<bool> {
    event
        .target()
        .and_then(|target| target.dyn_into::<web_sys::HtmlInputElement>().ok())
        .map(|input| input.checked())
}

/// change イベントから select の value を取り出す。
fn select_value(event: &web_sys::Event) -> Option<String> {
    event
        .target()
        .and_then(|target| target.dyn_into::<web_sys::HtmlSelectElement>().ok())
        .map(|select| select.value())
}

/// Settings form component。
///
/// browser は fetch 失敗で readonly / disabled / 常時説明のまま（ADR-0193 / 0253）。
/// desktop は `get_config` の IPC 成功を権威に編集可能へ切り替え、
/// `ConfigPatch.expected` による CAS で保存する。
#[component]
fn SettingsForm() -> impl IntoView {
    let status = RwSignal::new(String::new());
    let config = RwSignal::new(Option::<SettingsView>::None);
    // fetch_config の失敗 code を保持し、on_save の config=None 分岐でも
    // ブラウザ（desktop only）と desktop の取得失敗を切り分ける。
    let fetch_error_code = RwSignal::new(Option::<String>::None);
    let editable = RwSignal::new(false);
    // 保存 in-flight 中の編集を防ぎ、成功レスポンスでローカル編集が
    // 上書きされる lost update を回避する（R6 レビュー / R2-BV01）。
    let saving = RwSignal::new(false);
    let revision = RwSignal::new(0u64);
    let max_tokens_error = RwSignal::new(String::new());
    let timeout_error = RwSignal::new(String::new());

    // Leptos 0.8 に on_mount は無いため、Effect::new（初回のみ実行）で代替する。
    Effect::new(move |_| {
        wasm_bindgen_futures::spawn_local(async move {
            match fetch_config().await {
                Ok(cfg) => {
                    revision.set(cfg.revision);
                    config.set(Some(cfg));
                    // __TAURI__ の存在ではなく IPC 成功を権威にする。
                    editable.set(true);
                }
                Err(error) => {
                    status.set(config_fetch_status_message(&error.code).to_string());
                    fetch_error_code.set(Some(error.code));
                }
            }
        });
    });

    // CONFIG_CONFLICT 後の復帰導線。現在の get_config を再実行し、
    // UI の view / revision / editable を最新化する（生 message は status へ出さない）。
    let on_reload = move |_event: web_sys::MouseEvent| {
        if saving.get() {
            return;
        }
        saving.set(true);
        wasm_bindgen_futures::spawn_local(async move {
            match fetch_config().await {
                Ok(cfg) => {
                    revision.set(cfg.revision);
                    config.set(Some(cfg));
                    editable.set(true);
                    fetch_error_code.set(None);
                    status.set("設定を再読み込みしました。".to_string());
                }
                Err(error) => {
                    status.set(config_fetch_status_message(&error.code).to_string());
                    fetch_error_code.set(Some(error.code));
                }
            }
            saving.set(false);
        });
    };

    let on_api_key_save = move |_event: web_sys::MouseEvent| {
        start_api_key_save(editable, saving, revision, config, status);
    };
    let on_api_key_keydown = move |event: web_sys::KeyboardEvent| {
        if event.key() == "Enter" {
            event.prevent_default();
            start_api_key_save(editable, saving, revision, config, status);
        }
    };
    let on_api_key_clear = move |_event: web_sys::MouseEvent| {
        start_api_key_clear(editable, saving, revision, config, status);
    };

    let on_save = move |_event: web_sys::MouseEvent| {
        // prop:disabled が反映される前の連続クリックもここで弾く。
        if saving.get() {
            return;
        }
        saving.set(true);
        let Some(view) = config.get() else {
            let code = fetch_error_code
                .get()
                .unwrap_or_else(|| "desktop only".to_string());
            status.set(config_fetch_status_message(&code).to_string());
            saving.set(false);
            return;
        };
        wasm_bindgen_futures::spawn_local(async move {
            match save_config(&view).await {
                Ok(updated) => {
                    // ADR-0217 / R2-RS01: 初回（localStorage に表示設定が無い場合）だけ
                    // config の reader.font_size / line_height を初期値として書き込む。
                    // 既存設定がある場合は一切触らず、以後はブラウザ設定が権威。
                    // 反映はリロード / リーダー再オープン後に Reader が localStorage を
                    // 読む時点で行われ、保存ボタン押下では即時に画面更新しない。
                    // 初期値の保存に失敗した場合は専用固定文言で告知する。
                    #[cfg(target_arch = "wasm32")]
                    let init_failed = matches!(
                        apply_reader_settings_from_config(&updated.reader),
                        Some(Err(()))
                    );
                    revision.set(updated.revision);
                    config.set(Some(updated));
                    #[cfg(target_arch = "wasm32")]
                    if init_failed {
                        status.set(READER_SETTINGS_INIT_FAILED_MESSAGE.to_string());
                    } else {
                        status.set("設定を保存しました。".to_string());
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    status.set("設定を保存しました。".to_string());
                }
                Err(error) => status.set(error.status_message().to_string()),
            }
            // Rust に finally は無いため、成功・失敗の両方をここで解除する。
            saving.set(false);
        });
    };

    view! {
        <form class="settings-form">
            // ADR-0128 / 0193: ブラウザ版は読み取り専用。readonly のときだけ説明を表示し、
            // fetch_config の成否を伝える status は常時併記する。
            // R6 A05: desktop（editable=true）では browser-only 説明を DOM から除く。
            <Show when=move || !editable.get()>
                <p class="settings-notice">"ブラウザ版は表示のみです。設定の変更・保存はデスクトップ版で行ってください。"</p>
            </Show>
            <p class="settings-notice" role="status" aria-live="polite">{move || status.get()}</p>
            <p class="settings-revision">
                "Revision: "
                <span id="settings-revision">{move || revision.get().to_string()}</span>
            </p>
            <section>
                <h3>"一般設定"</h3>
                <label for="settings-language">"言語"</label>
                <input id="settings-language" type="text" readonly=true prop:disabled=move || saving.get()
                    prop:value=move || config.get().map(|v| v.general.language).unwrap_or_default()/>
                <label for="settings-theme">"テーマ"</label>
                <input id="settings-theme" type="text" readonly=true prop:disabled=move || saving.get()
                    prop:value=move || config.get().map(|v| v.general.theme).unwrap_or_default()/>
                <label for="settings-log-level">"ログレベル"</label>
                <input id="settings-log-level" type="text" readonly=true prop:disabled=move || saving.get()
                    prop:value=move || config.get().map(|v| v.general.log_level).unwrap_or_default()/>
                // R2-DEAD-WEB: 3 設定は表示専用。言語・テーマ・ログレベルは未配線のため読み取り専用に固定する。
                <p class="settings-notice">"言語・テーマ・ログレベル: 未配線（表示言語・UI テーマ・ログ出力へは反映されません。設定画面には現在値を表示します）"</p>
                // ADR-0304: telemetry は未配線の死設定。DTO から除外したため
                // 入力を置かず、固定文言で正直に表示する。
                <p class="settings-notice">"テレメトリ: 未配線（送信機能は実装されていません）"</p>
                // ADR-0222 / R6 A05 / ADR-0282: updater は未実装（plugin 未登録）のため、
                // check_updates は editable トグルを置かず固定文言で正直に表示する。
                // 値は DTO 往復のため view に残すが、desktop の merge_secrets() が
                // 現在値を復元し JS 側の変更を無視する（ADR-0277）。
                <p class="settings-notice">"更新確認: 未配線（updater は実装されていません）"</p>
            </section>
            <section>
                <h3>"AI 設定"</h3>
                <label for="settings-ai-enabled">"AI 機能を有効にする"</label>
                <input id="settings-ai-enabled" type="checkbox" prop:disabled=move || !editable.get() || saving.get()
                    prop:checked=move || config.get().map(|v| v.ai.enabled).unwrap_or(false)
                    on:change=move |event| {
                        if saving.get() {
                            return;
                        }
                        if let Some(checked) = input_checked(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.ai.enabled = checked; }
                            });
                        }
                    }/>
                <label for="settings-provider">"プロバイダー"</label>
                <select id="settings-provider" prop:disabled=move || !editable.get() || saving.get()
                    prop:value=move || config.get().map(|v| v.ai.default_provider).unwrap_or_default()
                    on:change=move |event| {
                        if saving.get() {
                            return;
                        }
                        if let Some(value) = select_value(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.ai.default_provider = value; }
                            });
                        }
                    }>
                    <option value="openai">"OpenAI"</option>
                    <option value="ollama">"Ollama (Local)"</option>
                </select>
                <label for="settings-openai-base-url">"OpenAI ベース URL"</label>
                <input id="settings-openai-base-url" type="text" readonly=move || !editable.get() || saving.get() prop:disabled=move || saving.get()
                    prop:value=move || config.get().map(|v| v.ai.openai.base_url).unwrap_or_default()
                    on:input=move |event| {
                        if saving.get() {
                            return;
                        }
                        if let Some(value) = input_value(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.ai.openai.base_url = value; }
                            });
                        }
                    }/>
                <label for="settings-openai-model">"OpenAI モデル"</label>
                <input id="settings-openai-model" type="text" readonly=move || !editable.get() || saving.get() prop:disabled=move || saving.get()
                    prop:value=move || config.get().map(|v| v.ai.openai.model).unwrap_or_default()
                    on:input=move |event| {
                        if saving.get() {
                            return;
                        }
                        if let Some(value) = input_value(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.ai.openai.model = value; }
                            });
                        }
                    }/>
                // API キーの値は signal / DTO / status へ残さず、DOM から
                // 専用 command へ渡すだけにする。desktop のみ編集可能。
                <label for="settings-api-key">"API キー"</label>
                <input id="settings-api-key" type="password" placeholder="設定済みの場合は変更不要"
                    readonly=move || !editable.get() || saving.get()
                    prop:disabled=move || !editable.get() || saving.get()
                    on:keydown=on_api_key_keydown/>
                <button id="settings-api-key-save" type="button" class="btn btn-secondary"
                    prop:disabled=move || !editable.get() || saving.get()
                    on:click=on_api_key_save>"API キーを保存"</button>
                <button id="settings-api-key-clear" type="button" class="btn btn-secondary"
                    prop:disabled=move || !editable.get() || saving.get()
                    on:click=on_api_key_clear>"API キーを削除"</button>
                <span id="settings-api-key-state" class="api-key-state">
                    {move || if config.get().map(|v| v.ai.openai.has_api_key).unwrap_or(false) { "設定済み" } else { "未設定" }}
                </span>
                <label for="settings-organization">"組織"</label>
                <input id="settings-organization" type="text" readonly=move || !editable.get() || saving.get() prop:disabled=move || saving.get()
                    prop:value=move || config.get().and_then(|v| v.ai.openai.organization).unwrap_or_default()
                    on:input=move |event| {
                        if saving.get() {
                            return;
                        }
                        if let Some(value) = input_value(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot {
                                    view.ai.openai.organization = if value.is_empty() { None } else { Some(value) };
                                }
                            });
                        }
                    }/>
                <label for="settings-ollama-base-url">"Ollama ベース URL"</label>
                <input id="settings-ollama-base-url" type="text" readonly=move || !editable.get() || saving.get() prop:disabled=move || saving.get()
                    prop:value=move || config.get().map(|v| v.ai.ollama.base_url).unwrap_or_default()
                    on:input=move |event| {
                        if saving.get() {
                            return;
                        }
                        if let Some(value) = input_value(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.ai.ollama.base_url = value; }
                            });
                        }
                    }/>
                <label for="settings-ollama-model">"Ollama モデル"</label>
                <input id="settings-ollama-model" type="text" readonly=move || !editable.get() || saving.get() prop:disabled=move || saving.get()
                    prop:value=move || config.get().map(|v| v.ai.ollama.model).unwrap_or_default()
                    on:input=move |event| {
                        if saving.get() {
                            return;
                        }
                        if let Some(value) = input_value(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.ai.ollama.model = value; }
                            });
                        }
                    }/>
                // ADR-0304: keep_alive_minutes は未配線の死設定。DTO から除外した。
                <p class="settings-notice">"Ollama Keep Alive: 未配線"</p>
                <label for="settings-max-tokens">"最大トークン/要求"</label>
                <input id="settings-max-tokens" type="number" min="1" readonly=move || !editable.get() || saving.get() prop:disabled=move || saving.get()
                    aria-invalid=move || (!max_tokens_error.get().is_empty()).to_string()
                    aria-describedby="settings-max-tokens-error"
                    prop:value=move || config.get().map(|v| v.ai.max_tokens_per_request.to_string()).unwrap_or_default()
                    on:input=move |event| {
                        if saving.get() {
                            return;
                        }
                        if let Some(value) = input_value(&event) {
                            match value.parse::<usize>() {
                                Ok(parsed) if parsed > 0 => {
                                    max_tokens_error.set(String::new());
                                    config.update(|slot| {
                                        if let Some(view) = slot { view.ai.max_tokens_per_request = parsed; }
                                    });
                                }
                                _ => max_tokens_error.set("最大トークン数は 1 以上の整数で入力してください。".to_string()),
                            }
                        }
                    }/>
                <p id="settings-max-tokens-error" class="settings-error" role="alert">{move || max_tokens_error.get()}</p>
                // ADR-0228 / 0304: 月間上限は未配線。config.toml の値は保持するが
                // DTO からは除外したため、固定文言で正直に表示する。
                <p class="settings-notice">"月間上限: 未配線"</p>
                <label for="settings-timeout">"タイムアウト (秒)"</label>
                <input id="settings-timeout" type="number" min="1" readonly=move || !editable.get() || saving.get() prop:disabled=move || saving.get()
                    aria-invalid=move || (!timeout_error.get().is_empty()).to_string()
                    aria-describedby="settings-timeout-error"
                    prop:value=move || config.get().map(|v| v.ai.timeout_secs.to_string()).unwrap_or_default()
                    on:input=move |event| {
                        if saving.get() {
                            return;
                        }
                        if let Some(value) = input_value(&event) {
                            match value.parse::<u64>() {
                                Ok(parsed) if parsed > 0 => {
                                    timeout_error.set(String::new());
                                    config.update(|slot| {
                                        if let Some(view) = slot { view.ai.timeout_secs = parsed; }
                                    });
                                }
                                _ => timeout_error.set("タイムアウトは 1 以上の整数で入力してください。".to_string()),
                            }
                        }
                    }/>
                <p id="settings-timeout-error" class="settings-error" role="alert">{move || timeout_error.get()}</p>
                // prefer_local は provider 選択に未配線の死設定。DTO から除外したため
                // 操作できないようにし、固定文言で正直に表示する（ADR-0304 方式）。
                <p class="settings-notice">"ローカル優先: 未配線"</p>
                <label for="settings-streaming">"ストリーミング"</label>
                <input id="settings-streaming" type="checkbox" prop:disabled=move || !editable.get() || saving.get()
                    prop:checked=move || config.get().map(|v| v.ai.streaming).unwrap_or(false)
                    on:change=move |event| {
                        if saving.get() {
                            return;
                        }
                        if let Some(checked) = input_checked(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.ai.streaming = checked; }
                            });
                        }
                    }/>
            </section>
            <section>
                <h3>"Lint 設定"</h3>
                <label for="settings-lint-enabled">"Lint を有効にする"</label>
                <input id="settings-lint-enabled" type="checkbox" prop:disabled=move || !editable.get() || saving.get()
                    prop:checked=move || config.get().map(|v| v.lint.enabled).unwrap_or(false)
                    on:change=move |event| {
                        if saving.get() {
                            return;
                        }
                        if let Some(checked) = input_checked(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.lint.enabled = checked; }
                            });
                        }
                    }/>
                <label for="settings-lint-enable-rules">"有効なルール (カンマ区切り)"</label>
                <input id="settings-lint-enable-rules" type="text" readonly=move || !editable.get() || saving.get() prop:disabled=move || saving.get()
                    prop:value=move || config.get().map(|v| v.lint.enable_rules.join(", ")).unwrap_or_default()
                    on:input=move |event| {
                        if saving.get() {
                            return;
                        }
                        if let Some(value) = input_value(&event) {
                            let rules = split_rules(&value);
                            config.update(|slot| {
                                if let Some(view) = slot { view.lint.enable_rules = rules; }
                            });
                        }
                    }/>
                <label for="settings-lint-disable-rules">"無効なルール (カンマ区切り)"</label>
                <input id="settings-lint-disable-rules" type="text" readonly=move || !editable.get() || saving.get() prop:disabled=move || saving.get()
                    prop:value=move || config.get().map(|v| v.lint.disable_rules.join(", ")).unwrap_or_default()
                    on:input=move |event| {
                        if saving.get() {
                            return;
                        }
                        if let Some(value) = input_value(&event) {
                            let rules = split_rules(&value);
                            config.update(|slot| {
                                if let Some(view) = slot { view.lint.disable_rules = rules; }
                            });
                        }
                    }/>
                <label for="settings-auto-fix">"保存時に自動修正"</label>
                <input id="settings-auto-fix" type="checkbox" prop:disabled=move || !editable.get() || saving.get()
                    prop:checked=move || config.get().map(|v| v.lint.auto_fix).unwrap_or(false)
                    on:change=move |event| {
                        if saving.get() {
                            return;
                        }
                        if let Some(checked) = input_checked(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.lint.auto_fix = checked; }
                            });
                        }
                    }/>
                <label for="settings-warnings-as-errors">"警告をエラーとして扱う"</label>
                <input id="settings-warnings-as-errors" type="checkbox" prop:disabled=move || !editable.get() || saving.get()
                    prop:checked=move || config.get().map(|v| v.lint.warnings_as_errors).unwrap_or(false)
                    on:change=move |event| {
                        if saving.get() {
                            return;
                        }
                        if let Some(checked) = input_checked(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.lint.warnings_as_errors = checked; }
                            });
                        }
                    }/>
            </section>
            <section>
                <h3>"エディター設定"</h3>
                <p class="settings-notice">"エディタ設定: config.toml の設定値です。エディタの動作には未接続です。"</p>
                // ADR-0217 / R2-RS01: 下記のエディタ設定はすべて未配線（表示用）。
                // textarea の描画・動作へは反映されないことを明示し、
                // 「設定すれば効く」という誤解を防ぐ（id / 既存文言は不変更）。
                <p class="settings-notice">"タブ幅・折り返しを含むエディタ設定は未配線です。保存しても textarea の動作・描画には反映されません。"</p>
                <label for="settings-editor-font-family">"フォントファミリー"</label>
                <input id="settings-editor-font-family" type="text" readonly=move || !editable.get() || saving.get() prop:disabled=move || saving.get()
                    prop:value=move || config.get().map(|v| v.editor.font_family).unwrap_or_default()
                    on:input=move |event| {
                        if saving.get() {
                            return;
                        }
                        if let Some(value) = input_value(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.editor.font_family = value; }
                            });
                        }
                    }/>
                <label for="settings-editor-font-size">"フォントサイズ"</label>
                <input id="settings-editor-font-size" type="number" min="10" max="24" readonly=move || !editable.get() || saving.get() prop:disabled=move || saving.get()
                    prop:value=move || config.get().map(|v| v.editor.font_size.to_string()).unwrap_or_default()
                    on:input=move |event| {
                        if saving.get() {
                            return;
                        }
                        if let Some(parsed) = input_value(&event).and_then(|value| value.parse::<f32>().ok()) {

                            config.update(|slot| {

                                if let Some(view) = slot { view.editor.font_size = parsed; }

                            });

                        }
                    }/>
                <label for="settings-editor-line-height">"行の高さ"</label>
                <input id="settings-editor-line-height" type="number" step="0.1" readonly=move || !editable.get() || saving.get() prop:disabled=move || saving.get()
                    prop:value=move || config.get().map(|v| v.editor.line_height.to_string()).unwrap_or_default()
                    on:input=move |event| {
                        if saving.get() {
                            return;
                        }
                        if let Some(parsed) = input_value(&event).and_then(|value| value.parse::<f32>().ok()) {

                            config.update(|slot| {

                                if let Some(view) = slot { view.editor.line_height = parsed; }

                            });

                        }
                    }/>
                <label for="settings-editor-tab-size">"タブ幅"</label>
                <input id="settings-editor-tab-size" type="number" min="1" readonly=move || !editable.get() || saving.get() prop:disabled=move || saving.get()
                    prop:value=move || config.get().map(|v| v.editor.tab_size.to_string()).unwrap_or_default()
                    on:input=move |event| {
                        if saving.get() {
                            return;
                        }
                        if let Some(parsed) = input_value(&event).and_then(|value| value.parse::<usize>().ok()) {

                            config.update(|slot| {

                                if let Some(view) = slot { view.editor.tab_size = parsed; }

                            });

                        }
                    }/>
                // ADR-0179 / 0217 / 0304: auto_save_delay は未配線（実装は固定 800ms）。
                // DTO から除外したため固定文言で表示する。
                <p class="settings-notice">"自動保存間隔: 未配線（固定 800ms）"</p>
                <label for="settings-editor-line-numbers">"行番号を表示"</label>
                <input id="settings-editor-line-numbers" type="checkbox" prop:disabled=move || !editable.get() || saving.get()
                    prop:checked=move || config.get().map(|v| v.editor.line_numbers).unwrap_or(false)
                    on:change=move |event| {
                        if saving.get() {
                            return;
                        }
                        if let Some(checked) = input_checked(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.editor.line_numbers = checked; }
                            });
                        }
                    }/>
                <label for="settings-editor-word-wrap">"折り返し"</label>
                <input id="settings-editor-word-wrap" type="checkbox" prop:disabled=move || !editable.get() || saving.get()
                    prop:checked=move || config.get().map(|v| v.editor.word_wrap).unwrap_or(false)
                    on:change=move |event| {
                        if saving.get() {
                            return;
                        }
                        if let Some(checked) = input_checked(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.editor.word_wrap = checked; }
                            });
                        }
                    }/>
                <label for="settings-editor-minimap">"ミニマップ"</label>
                <input id="settings-editor-minimap" type="checkbox" prop:disabled=move || !editable.get() || saving.get()
                    prop:checked=move || config.get().map(|v| v.editor.minimap).unwrap_or(false)
                    on:change=move |event| {
                        if saving.get() {
                            return;
                        }
                        if let Some(checked) = input_checked(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.editor.minimap = checked; }
                            });
                        }
                    }/>
                <label for="settings-editor-insert-spaces">"スペースを挿入"</label>
                <input id="settings-editor-insert-spaces" type="checkbox" prop:disabled=move || !editable.get() || saving.get()
                    prop:checked=move || config.get().map(|v| v.editor.insert_spaces).unwrap_or(false)
                    on:change=move |event| {
                        if saving.get() {
                            return;
                        }
                        if let Some(checked) = input_checked(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.editor.insert_spaces = checked; }
                            });
                        }
                    }/>
                <label for="settings-editor-vim-mode">"Vim モード"</label>
                <input id="settings-editor-vim-mode" type="checkbox" prop:disabled=move || !editable.get() || saving.get()
                    prop:checked=move || config.get().map(|v| v.editor.vim_mode).unwrap_or(false)
                    on:change=move |event| {
                        if saving.get() {
                            return;
                        }
                        if let Some(checked) = input_checked(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.editor.vim_mode = checked; }
                            });
                        }
                    }/>
                <label for="settings-editor-match-brackets">"対応する括弧を強調"</label>
                <input id="settings-editor-match-brackets" type="checkbox" prop:disabled=move || !editable.get() || saving.get()
                    prop:checked=move || config.get().map(|v| v.editor.match_brackets).unwrap_or(false)
                    on:change=move |event| {
                        if saving.get() {
                            return;
                        }
                        if let Some(checked) = input_checked(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.editor.match_brackets = checked; }
                            });
                        }
                    }/>
                <label for="settings-editor-auto-close-brackets">"括弧を自動で閉じる"</label>
                <input id="settings-editor-auto-close-brackets" type="checkbox" prop:disabled=move || !editable.get() || saving.get()
                    prop:checked=move || config.get().map(|v| v.editor.auto_close_brackets).unwrap_or(false)
                    on:change=move |event| {
                        if saving.get() {
                            return;
                        }
                        if let Some(checked) = input_checked(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.editor.auto_close_brackets = checked; }
                            });
                        }
                    }/>
                <label for="settings-editor-indent-with-tabs">"タブでインデント"</label>
                <input id="settings-editor-indent-with-tabs" type="checkbox" prop:disabled=move || !editable.get() || saving.get()
                    prop:checked=move || config.get().map(|v| v.editor.indent_with_tabs).unwrap_or(false)
                    on:change=move |event| {
                        if saving.get() {
                            return;
                        }
                        if let Some(checked) = input_checked(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.editor.indent_with_tabs = checked; }
                            });
                        }
                    }/>
            </section>
            <section>
                <h3>"リーダー設定"</h3>
                <p class="settings-notice">"リーダー設定: config.toml の設定値です。実際の表示はブラウザに保存された表示設定が権威です（ADR-0211）。"</p>
                // ADR-0217 / R2-RS01（R4 指摘反映）: 即時反映を謳わず、
                // 初回のみ / 以後はブラウザ設定が権威 / リロード・開き直しで反映、
                // という契約に統一する。上の ADR-0211 注記とも矛盾させない。
                // font_size / line_height 以外のフィールドは未配線であることを明示する。
                <p class="settings-notice">"フォントサイズと行の高さは、ブラウザに表示設定が無い初回のみ config.toml から初期値として適用されます。以後はブラウザ設定が権威で、反映はリロード/開き直し後に行われます。それ以外のリーダー設定は未配線です。"</p>
                <label for="settings-reader-font-family">"フォントファミリー"</label>
                <input id="settings-reader-font-family" type="text" readonly=move || !editable.get() || saving.get() prop:disabled=move || saving.get()
                    prop:value=move || config.get().map(|v| v.reader.font_family).unwrap_or_default()
                    on:input=move |event| {
                        if saving.get() {
                            return;
                        }
                        if let Some(value) = input_value(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.reader.font_family = value; }
                            });
                        }
                    }/>
                <label for="settings-reader-font-size">"フォントサイズ"</label>
                <input id="settings-reader-font-size" type="number" min="10" max="48" readonly=move || !editable.get() || saving.get() prop:disabled=move || saving.get()
                    prop:value=move || config.get().map(|v| v.reader.font_size.to_string()).unwrap_or_default()
                    on:input=move |event| {
                        if saving.get() {
                            return;
                        }
                        if let Some(parsed) = input_value(&event).and_then(|value| value.parse::<f32>().ok()) {

                            config.update(|slot| {

                                if let Some(view) = slot { view.reader.font_size = parsed; }

                            });

                        }
                    }/>
                <label for="settings-reader-line-height">"行の高さ"</label>
                <input id="settings-reader-line-height" type="number" step="0.1" readonly=move || !editable.get() || saving.get() prop:disabled=move || saving.get()
                    prop:value=move || config.get().map(|v| v.reader.line_height.to_string()).unwrap_or_default()
                    on:input=move |event| {
                        if saving.get() {
                            return;
                        }
                        if let Some(parsed) = input_value(&event).and_then(|value| value.parse::<f32>().ok()) {

                            config.update(|slot| {

                                if let Some(view) = slot { view.reader.line_height = parsed; }

                            });

                        }
                    }/>
                <label for="settings-reader-theme">"テーマ"</label>
                <input id="settings-reader-theme" type="text" readonly=move || !editable.get() || saving.get() prop:disabled=move || saving.get()
                    prop:value=move || config.get().map(|v| v.reader.theme).unwrap_or_default()
                    on:input=move |event| {
                        if saving.get() {
                            return;
                        }
                        if let Some(value) = input_value(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.reader.theme = value; }
                            });
                        }
                    }/>
                <label for="settings-reader-column-width">"列幅"</label>
                <input id="settings-reader-column-width" type="number" min="1" readonly=move || !editable.get() || saving.get() prop:disabled=move || saving.get()
                    prop:value=move || config.get().and_then(|v| v.reader.column_width.map(|n| n.to_string())).unwrap_or_default()
                    on:input=move |event| {
                        if saving.get() {
                            return;
                        }
                        if let Some(value) = input_value(&event) {
                            let parsed = value.parse::<u32>().ok();
                            config.update(|slot| {
                                if let Some(view) = slot { view.reader.column_width = parsed; }
                            });
                        }
                    }/>
                <label for="settings-reader-scroll-mode">"スクロールモード"</label>
                <input id="settings-reader-scroll-mode" type="text" readonly=move || !editable.get() || saving.get() prop:disabled=move || saving.get()
                    prop:value=move || config.get().map(|v| v.reader.scroll_mode).unwrap_or_default()
                    on:input=move |event| {
                        if saving.get() {
                            return;
                        }
                        if let Some(value) = input_value(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.reader.scroll_mode = value; }
                            });
                        }
                    }/>
                <label for="settings-reader-hyphenation">"ハイフネーション"</label>
                <input id="settings-reader-hyphenation" type="checkbox" prop:disabled=move || !editable.get() || saving.get()
                    prop:checked=move || config.get().map(|v| v.reader.hyphenation).unwrap_or(false)
                    on:change=move |event| {
                        if saving.get() {
                            return;
                        }
                        if let Some(checked) = input_checked(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.reader.hyphenation = checked; }
                            });
                        }
                    }/>
                <label for="settings-reader-vertical-writing">"縦書き"</label>
                <input id="settings-reader-vertical-writing" type="checkbox" prop:disabled=move || !editable.get() || saving.get()
                    prop:checked=move || config.get().map(|v| v.reader.vertical_writing).unwrap_or(false)
                    on:change=move |event| {
                        if saving.get() {
                            return;
                        }
                        if let Some(checked) = input_checked(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.reader.vertical_writing = checked; }
                            });
                        }
                    }/>
                <label for="settings-reader-page-numbers">"ページ番号を表示"</label>
                <input id="settings-reader-page-numbers" type="checkbox" prop:disabled=move || !editable.get() || saving.get()
                    prop:checked=move || config.get().map(|v| v.reader.show_page_numbers).unwrap_or(false)
                    on:change=move |event| {
                        if saving.get() {
                            return;
                        }
                        if let Some(checked) = input_checked(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.reader.show_page_numbers = checked; }
                            });
                        }
                    }/>
                <label for="settings-reader-remember-position">"読書位置を記憶"</label>
                <input id="settings-reader-remember-position" type="checkbox" prop:disabled=move || !editable.get() || saving.get()
                    prop:checked=move || config.get().map(|v| v.reader.remember_position).unwrap_or(false)
                    on:change=move |event| {
                        if saving.get() {
                            return;
                        }
                        if let Some(checked) = input_checked(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.reader.remember_position = checked; }
                            });
                        }
                    }/>
            </section>
            <section>
                <h3>"保存先設定"</h3>
                <p class="settings-notice">"保存先設定は config.toml が権威です。path と秘密情報は画面へ表示しません。"</p>
                // ADR-0304: default_backend / max_recent は未配線の死設定。
                // DTO から除外したため固定文言で表示する。
                <p class="settings-notice">"保存先 backend: 未配線（config.toml が権威）"</p>
                <p class="settings-notice">"最近使用数: 未配線"</p>
            </section>
            <button id="settings-save" type="button" class="btn btn-primary" prop:disabled=move || !editable.get() || saving.get() on:click=on_save>
                {move || if editable.get() { "設定を保存" } else { "保存はデスクトップ版のみ" }}
            </button>
            <button id="settings-reload" type="button" class="btn" prop:disabled=move || !editable.get() || saving.get() on:click=on_reload>
                "設定を再読み込み"
            </button>
        </form>
    }
}

/// カンマ区切りのルール入力を trim して Vec へ分ける（空要素は除外）。
fn split_rules(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(|rule| rule.trim().to_string())
        .filter(|rule| !rule.is_empty())
        .collect()
}

#[cfg(test)]
mod web_novel_converter_tests {
    use super::{local_file_import_text, local_file_title, web_novel_filename};

    #[test]
    fn web_novel_filename_sanitizes_and_keeps_epub_extension() {
        assert_eq!(web_novel_filename("吾輩は猫である"), "吾輩は猫である.epub");
        assert_eq!(web_novel_filename("  "), "local-novel.epub");
        assert_eq!(
            web_novel_filename("../evil\\name:test?.*"),
            "_evil_name_test_._.epub"
        );
        assert_eq!(
            web_novel_filename(&"あ".repeat(100)).chars().count(),
            80 + 5
        );
    }

    #[test]
    fn local_file_import_extracts_html_and_keeps_plain_text() {
        let html = "<body><h1>第一章</h1><p>本文</p><script>alert(1)</script></body>";
        let text = local_file_import_text("novel.html", html);
        assert!(text.contains("第一章"));
        assert!(text.contains("本文"));
        assert!(!text.contains("alert"));

        assert_eq!(
            local_file_import_text("novel.TXT", "そのままの本文"),
            "そのままの本文"
        );
        assert_eq!(local_file_import_text("novel.htm", "<p>htm</p>"), "htm");
    }

    #[test]
    fn local_file_title_uses_file_stem() {
        assert_eq!(local_file_title("吾輩は猫である.txt"), "吾輩は猫である");
        assert_eq!(local_file_title("C:\\books\\novel.html"), "novel");
        assert_eq!(local_file_title("noext"), "noext");
    }
}
