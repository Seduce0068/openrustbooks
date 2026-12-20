//! converter module (split from web/src/lib.rs).

// Shared crate-level imports used by this module.
use leptos::prelude::*;
use leptos_router::hooks::use_navigate;
use wasm_bindgen::prelude::*;

/// ローカル変換パネルが生成する EPUB のダウンロード名を安全化する。
pub(crate) fn web_novel_filename(title: &str) -> String {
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
pub(crate) fn event_input_value(event: &web_sys::Event) -> String {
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
pub(crate) fn build_local_epub(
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
pub(crate) fn build_local_epub(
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

pub(crate) fn local_file_import_text(filename: &str, raw: &str) -> String {
    let lower = filename.to_ascii_lowercase();
    if lower.ends_with(".html") || lower.ends_with(".htm") {
        openrustbooks_core::extract_text_from_local_html(raw)
    } else {
        raw.to_string()
    }
}

pub(crate) fn local_file_title(filename: &str) -> String {
    let base = filename.rsplit(['/', '\\']).next().unwrap_or(filename);
    let stem = base.rsplit_once('.').map_or(base, |(stem, _)| stem);
    stem.trim().to_string()
}

/// ローカルテキスト／HTML 取り込みのサイズ上限（16 MiB、fail-closed）。
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub(crate) const LOCAL_NOVEL_FILE_MAX_BYTES: f64 = 16.0 * 1024.0 * 1024.0;
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub(crate) const LOCAL_NOVEL_FILE_TOO_LARGE_MESSAGE: &str = "ファイルが大きすぎます。";
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub(crate) const LOCAL_NOVEL_FILE_READ_ERROR_MESSAGE: &str =
    "ローカルファイルを読み込めませんでした。";

/// `FileReader::read_as_text` の前に呼ぶ fail-closed なサイズ検査。
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub(crate) fn local_file_exceeds_limit(size: f64) -> bool {
    !size.is_finite() || !(0.0..=LOCAL_NOVEL_FILE_MAX_BYTES).contains(&size)
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn read_selected_local_file(
    event: &web_sys::Event,
    callback: impl Fn(Result<(String, String), &'static str>) + 'static,
) {
    use wasm_bindgen::JsCast;
    use wasm_bindgen::closure::Closure;
    let callback: std::rc::Rc<dyn Fn(Result<(String, String), &'static str>)> =
        std::rc::Rc::new(callback);
    let Some(input) = event
        .target()
        .and_then(|target| target.dyn_into::<web_sys::HtmlInputElement>().ok())
    else {
        return;
    };
    let Some(file) = input.files().and_then(|list| list.item(0)) else {
        input.set_value("");
        return;
    };
    input.set_value("");
    if local_file_exceeds_limit(file.size()) {
        callback(Err(LOCAL_NOVEL_FILE_TOO_LARGE_MESSAGE));
        return;
    }
    let filename = file.name();
    let Ok(reader) = web_sys::FileReader::new() else {
        callback(Err(LOCAL_NOVEL_FILE_READ_ERROR_MESSAGE));
        return;
    };
    let reader_for_load = reader.clone();
    let name_for_load = filename.clone();
    let callback_for_load = std::rc::Rc::clone(&callback);
    let completed = std::rc::Rc::new(std::cell::Cell::new(false));
    let completed_for_load = std::rc::Rc::clone(&completed);
    let onload = Closure::once_into_js(move || {
        if completed_for_load.replace(true) {
            return;
        }
        let raw = reader_for_load
            .result()
            .ok()
            .and_then(|value| value.as_string())
            .unwrap_or_default();
        callback_for_load(Ok((name_for_load, raw)));
    });
    reader.set_onload(Some(onload.unchecked_ref()));
    let callback_for_error = std::rc::Rc::clone(&callback);
    let completed_for_error = std::rc::Rc::clone(&completed);
    let onerror = Closure::once_into_js(move || {
        if completed_for_error.replace(true) {
            return;
        }
        callback_for_error(Err(LOCAL_NOVEL_FILE_READ_ERROR_MESSAGE));
    });
    reader.set_onerror(Some(onerror.unchecked_ref()));
    if reader.read_as_text(&file).is_err() && !completed.replace(true) {
        callback(Err(LOCAL_NOVEL_FILE_READ_ERROR_MESSAGE));
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn read_selected_local_file(
    _event: &web_sys::Event,
    _callback: impl Fn(Result<(String, String), &'static str>) + 'static,
) {
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn download_local_epub(filename: &str, bytes: &[u8]) -> bool {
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
    let Some(body) = document.body() else {
        let _ = web_sys::Url::revoke_object_url(&url);
        return false;
    };
    if body.append_child(&anchor).is_err() {
        let _ = web_sys::Url::revoke_object_url(&url);
        return false;
    }
    if let Some(element) = anchor.dyn_ref::<web_sys::HtmlElement>() {
        element.click();
    }
    if let Some(parent) = anchor.parent_node() {
        let _ = parent.remove_child(&anchor);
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
pub(crate) fn download_local_epub(filename: &str, bytes: &[u8]) -> bool {
    let _ = (filename, bytes);
    false
}

#[cfg(target_arch = "wasm32")]
thread_local! {
    static PENDING_LOCAL_EPUB: std::cell::RefCell<Option<(String, Vec<u8>, Option<String>)>> =
        const { std::cell::RefCell::new(None) };
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn set_pending_local_epub(name: String, bytes: Vec<u8>) {
    set_pending_local_epub_with_position_key(name, bytes, None);
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn set_pending_local_epub_with_position_key(
    name: String,
    bytes: Vec<u8>,
    position_key: Option<String>,
) {
    PENDING_LOCAL_EPUB.with(|slot| {
        *slot.borrow_mut() = Some((name, bytes, position_key));
    });
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn take_pending_local_epub() -> Option<(String, Vec<u8>, Option<String>)> {
    PENDING_LOCAL_EPUB.with(|slot| slot.borrow_mut().take())
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn set_pending_local_epub(_name: String, _bytes: Vec<u8>) {}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn set_pending_local_epub_with_position_key(
    _name: String,
    _bytes: Vec<u8>,
    _position_key: Option<String>,
) {
}

pub(crate) const WEB_NOVEL_READY_MESSAGE: &str =
    "EPUB3 を生成しました（ダウンロードまたは「すぐに開く」を選べます）。";
pub(crate) const WEB_NOVEL_ERROR_PREFIX: &str = "EPUB3 を生成できませんでした: ";
pub(crate) const WEB_NOVEL_DOWNLOADED_MESSAGE: &str = "EPUB3 のダウンロードを開始しました。";
pub(crate) const WEB_NOVEL_DOWNLOAD_ERROR: &str = "EPUB3 をダウンロードできませんでした。";

/// テキスト貼り付けからローカル EPUB3 を生成し、ダウンロード／即開くを行うパネル。
///
/// 外部通信・外部フォント参照は一切行わない（ADR-0371）。
#[component]
pub(crate) fn WebNovelConverter() -> impl IntoView {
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
        read_selected_local_file(&event, move |result| match result {
            Ok((filename, raw)) => {
                let text = local_file_import_text(&filename, &raw);
                set_body.set(text);
                if title.get_untracked().trim().is_empty() {
                    let stem = local_file_title(&filename);
                    if !stem.is_empty() {
                        set_title.set(stem);
                    }
                }
                set_status.set(format!("ローカルファイル「{filename}」を読み込みました。"));
            }
            Err(message) => {
                set_status.set(message.to_string());
            }
        });
    };
    let on_convert = move |_: web_sys::MouseEvent| match build_local_epub(
        &title.get_untracked(),
        &author.get_untracked(),
        &chapter_title.get_untracked(),
        &body.get_untracked(),
        vertical.get_untracked(),
        auto_split.get_untracked(),
    ) {
        Ok(bytes) => {
            set_generated_name.set(web_novel_filename(&title.get_untracked()));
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
        let Some(bytes) = generated.get_untracked() else {
            return;
        };
        let name = generated_name.get_untracked();
        if download_local_epub(&name, &bytes) {
            set_status.set(WEB_NOVEL_DOWNLOADED_MESSAGE.to_string());
        } else {
            set_status.set(WEB_NOVEL_DOWNLOAD_ERROR.to_string());
        }
    };
    let on_open = move |_: web_sys::MouseEvent| {
        let Some(bytes) = generated.get_untracked() else {
            return;
        };
        let name = generated_name.get_untracked();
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
/// カンマ区切りのルール入力を trim して Vec へ分ける（空要素は除外）。
pub(crate) fn split_rules(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(|rule| rule.trim().to_string())
        .filter(|rule| !rule.is_empty())
        .collect()
}

#[cfg(test)]
mod web_novel_converter_tests {
    use super::{
        LOCAL_NOVEL_FILE_MAX_BYTES, local_file_exceeds_limit, local_file_import_text,
        local_file_title, web_novel_filename,
    };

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

    #[test]
    fn local_file_exceeds_limit_is_fail_closed() {
        assert!(!local_file_exceeds_limit(0.0));
        assert!(!local_file_exceeds_limit(LOCAL_NOVEL_FILE_MAX_BYTES));
        assert!(local_file_exceeds_limit(LOCAL_NOVEL_FILE_MAX_BYTES + 1.0));
        assert!(local_file_exceeds_limit(-1.0));
        assert!(local_file_exceeds_limit(f64::NAN));
        assert!(local_file_exceeds_limit(f64::INFINITY));
        assert!(local_file_exceeds_limit(f64::NEG_INFINITY));
    }
}
