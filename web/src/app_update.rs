//! アプリの手動アップデート確認 UI 向けロジック。

use leptos::prelude::*;
#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::*;

/// GitHub Releases のリポジトリページ。
pub(crate) const GITHUB_RELEASES_URL: &str = "https://github.com/Seduce0068/openrustbooks/releases";

/// 画面へリンクとして表示してよい URL の接頭辞。
pub(crate) const ALLOWED_RELEASE_URL_PREFIX: &str = "https://github.com/Seduce0068/openrustbooks/";

pub(crate) const UPDATE_CHECKING_MESSAGE: &str = "アップデートを確認しています…";
pub(crate) const UPDATE_CHECK_FAILED_MESSAGE: &str =
    "アップデートを確認できませんでした。ネットワーク接続を確認して再試行してください。";
pub(crate) const UPDATE_INVALID_RESPONSE_MESSAGE: &str =
    "アップデート情報の形式が不正です。しばらくしてから再試行してください。";
pub(crate) const BROWSER_UPDATE_GUIDE_MESSAGE: &str = "ブラウザ単独環境ではアプリ内のアップデート確認は利用できません。GitHub Releases ページで最新版を確認してください。";

/// `check_app_update` Tauri コマンドの応答 DTO。
#[derive(serde::Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AppUpdateCheckResponse {
    pub(crate) update_available: bool,
    #[allow(dead_code)]
    pub(crate) current_version: String,
    pub(crate) latest_version: String,
    pub(crate) release_url: String,
    pub(crate) apk_download_url: Option<String>,
}

/// 画面へ反映するアップデート確認結果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AppUpdateView {
    pub(crate) message: String,
    pub(crate) release_url: Option<String>,
    pub(crate) apk_download_url: Option<String>,
    pub(crate) browser_guide: bool,
}

/// GitHub リポジトリ配下の HTTPS URL のみ許可する。
pub(crate) fn is_allowed_release_url(url: &str) -> bool {
    url.starts_with(ALLOWED_RELEASE_URL_PREFIX)
        && !url.chars().any(|ch| ch.is_whitespace() || ch.is_control())
}

/// 表示用に先頭の `v` を 1 つだけ付ける（既に付いていれば維持する）。
pub(crate) fn format_version_with_v(version: &str) -> String {
    let trimmed = version.trim();
    let body = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    format!("v{body}")
}

pub(crate) fn latest_version_message(latest_version: &str) -> String {
    format!(
        "最新バージョン（{}）です",
        format_version_with_v(latest_version)
    )
}

pub(crate) fn available_version_message(latest_version: &str) -> String {
    format!(
        "新しいバージョン {} が利用可能です",
        format_version_with_v(latest_version)
    )
}

/// Tauri コマンドの応答を安全な表示用ビューへ変換する。
///
/// 許可接頭辞外の URL が混入した場合は fail-closed で不正レスポンスとして扱う。
pub(crate) fn build_app_update_view(
    response: &AppUpdateCheckResponse,
) -> Result<AppUpdateView, &'static str> {
    if !is_allowed_release_url(&response.release_url) {
        return Err(UPDATE_INVALID_RESPONSE_MESSAGE);
    }
    let apk_download_url = match response.apk_download_url.as_deref() {
        Some(url) if is_allowed_release_url(url) => Some(url.to_string()),
        Some(_) => return Err(UPDATE_INVALID_RESPONSE_MESSAGE),
        None => None,
    };
    let message = if response.update_available {
        available_version_message(&response.latest_version)
    } else {
        latest_version_message(&response.latest_version)
    };
    Ok(AppUpdateView {
        message,
        release_url: Some(response.release_url.clone()),
        apk_download_url,
        browser_guide: false,
    })
}

pub(crate) fn browser_app_update_view() -> AppUpdateView {
    AppUpdateView {
        message: BROWSER_UPDATE_GUIDE_MESSAGE.to_string(),
        release_url: Some(GITHUB_RELEASES_URL.to_string()),
        apk_download_url: None,
        browser_guide: true,
    }
}

#[cfg(target_arch = "wasm32")]
fn resolve_tauri_invoke() -> Option<(JsValue, js_sys::Function)> {
    use wasm_bindgen::JsCast;

    let window = web_sys::window()?;
    let window_js: JsValue = window.into();

    if let Ok(internals) =
        js_sys::Reflect::get(&window_js, &JsValue::from_str("__TAURI_INTERNALS__"))
        && !internals.is_undefined()
        && !internals.is_null()
        && let Ok(invoke_val) = js_sys::Reflect::get(&internals, &JsValue::from_str("invoke"))
        && let Ok(invoke_fn) = invoke_val.dyn_into::<js_sys::Function>()
    {
        return Some((internals, invoke_fn));
    }

    if let Ok(tauri) = js_sys::Reflect::get(&window_js, &JsValue::from_str("__TAURI__"))
        && !tauri.is_undefined()
        && !tauri.is_null()
        && let Ok(core) = js_sys::Reflect::get(&tauri, &JsValue::from_str("core"))
        && !core.is_undefined()
        && !core.is_null()
        && let Ok(invoke_val) = js_sys::Reflect::get(&core, &JsValue::from_str("invoke"))
        && let Ok(invoke_fn) = invoke_val.dyn_into::<js_sys::Function>()
    {
        return Some((core, invoke_fn));
    }

    None
}

pub(crate) fn is_tauri_runtime() -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        resolve_tauri_invoke().is_some()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        false
    }
}

#[cfg(target_arch = "wasm32")]
async fn invoke_check_app_update() -> Result<AppUpdateCheckResponse, String> {
    use wasm_bindgen::JsCast;

    let (receiver, invoke_fn) = resolve_tauri_invoke().ok_or_else(|| "desktop only".to_string())?;
    let args = js_sys::Object::new();
    let promise_val = invoke_fn
        .call2(
            &receiver,
            &JsValue::from_str("check_app_update"),
            &args.into(),
        )
        .map_err(|_| UPDATE_CHECK_FAILED_MESSAGE.to_string())?;
    let promise: js_sys::Promise = promise_val
        .dyn_into()
        .map_err(|_| UPDATE_INVALID_RESPONSE_MESSAGE.to_string())?;
    let result = wasm_bindgen_futures::JsFuture::from(promise)
        .await
        .map_err(|err| {
            err.as_string()
                .filter(|message| !message.trim().is_empty())
                .unwrap_or_else(|| UPDATE_CHECK_FAILED_MESSAGE.to_string())
        })?;
    serde_wasm_bindgen::from_value(result).map_err(|_| UPDATE_INVALID_RESPONSE_MESSAGE.to_string())
}

#[cfg(not(target_arch = "wasm32"))]
async fn invoke_check_app_update() -> Result<AppUpdateCheckResponse, String> {
    Err(UPDATE_CHECK_FAILED_MESSAGE.to_string())
}

#[allow(clippy::too_many_arguments)]
fn apply_app_update_view(
    view: AppUpdateView,
    status: RwSignal<String>,
    release_url: RwSignal<Option<String>>,
    apk_download_url: RwSignal<Option<String>>,
    browser_guide: RwSignal<bool>,
) {
    status.set(view.message);
    release_url.set(view.release_url);
    apk_download_url.set(view.apk_download_url);
    browser_guide.set(view.browser_guide);
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn start_app_update_check(
    checking: RwSignal<bool>,
    status: RwSignal<String>,
    release_url: RwSignal<Option<String>>,
    apk_download_url: RwSignal<Option<String>>,
    browser_guide: RwSignal<bool>,
) {
    if checking.get_untracked() {
        return;
    }
    if !is_tauri_runtime() {
        apply_app_update_view(
            browser_app_update_view(),
            status,
            release_url,
            apk_download_url,
            browser_guide,
        );
        return;
    }
    checking.set(true);
    status.set(UPDATE_CHECKING_MESSAGE.to_string());
    release_url.set(None);
    apk_download_url.set(None);
    browser_guide.set(false);
    wasm_bindgen_futures::spawn_local(async move {
        let view = match invoke_check_app_update().await {
            Ok(response) => {
                build_app_update_view(&response).unwrap_or_else(|message| AppUpdateView {
                    message: message.to_string(),
                    release_url: None,
                    apk_download_url: None,
                    browser_guide: false,
                })
            }
            Err(message) => AppUpdateView {
                message,
                release_url: None,
                apk_download_url: None,
                browser_guide: false,
            },
        };
        apply_app_update_view(view, status, release_url, apk_download_url, browser_guide);
        checking.set(false);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowed_release_url_only_accepts_repository_prefix() {
        assert!(is_allowed_release_url(
            "https://github.com/Seduce0068/openrustbooks/releases/tag/v0.5.0"
        ));
        assert!(is_allowed_release_url(
            "https://github.com/Seduce0068/openrustbooks/releases/download/v0.5.0/app-universal-release.apk"
        ));
        assert!(!is_allowed_release_url(
            "https://evil.example/releases/tag/v0.5.0"
        ));
        assert!(!is_allowed_release_url(
            "https://github.com/Seduce0068/openrustbooks-evil/releases"
        ));
        assert!(!is_allowed_release_url(
            "https://github.com/Seduce0068/openrustbooks/releases\nhttps://evil.example/"
        ));
    }

    #[test]
    fn version_message_formats_with_single_v_prefix() {
        assert_eq!(
            latest_version_message("0.5.0"),
            "最新バージョン（v0.5.0）です"
        );
        assert_eq!(
            latest_version_message("v0.5.0"),
            "最新バージョン（v0.5.0）です"
        );
        assert_eq!(
            available_version_message("v0.5.0"),
            "新しいバージョン v0.5.0 が利用可能です"
        );
        assert_eq!(format_version_with_v("V1.2.3"), "v1.2.3");
    }

    #[test]
    fn build_view_messages_and_links_are_safe() {
        let latest = AppUpdateCheckResponse {
            update_available: false,
            current_version: "0.4.2".to_string(),
            latest_version: "v0.4.2".to_string(),
            release_url: "https://github.com/Seduce0068/openrustbooks/releases/tag/v0.4.2"
                .to_string(),
            apk_download_url: None,
        };
        let view = build_app_update_view(&latest).unwrap();
        assert_eq!(view.message, "最新バージョン（v0.4.2）です");
        assert!(view.release_url.is_some());
        assert_eq!(view.apk_download_url, None);
        assert!(!view.browser_guide);

        let newer = AppUpdateCheckResponse {
            update_available: true,
            current_version: "0.4.2".to_string(),
            latest_version: "v0.5.0".to_string(),
            release_url: "https://github.com/Seduce0068/openrustbooks/releases/tag/v0.5.0".to_string(),
            apk_download_url: Some(
                "https://github.com/Seduce0068/openrustbooks/releases/download/v0.5.0/app-universal-release.apk"
                    .to_string(),
            ),
        };
        let view = build_app_update_view(&newer).unwrap();
        assert_eq!(view.message, "新しいバージョン v0.5.0 が利用可能です");
        assert!(view.apk_download_url.is_some());

        let mut unsafe_response = newer.clone();
        unsafe_response.release_url = "https://evil.example/release".to_string();
        assert!(build_app_update_view(&unsafe_response).is_err());

        let mut unsafe_apk = newer;
        unsafe_apk.apk_download_url = Some("javascript:alert(1)".to_string());
        assert!(build_app_update_view(&unsafe_apk).is_err());
    }

    #[test]
    fn browser_guide_links_to_releases() {
        let view = browser_app_update_view();
        assert!(view.browser_guide);
        assert_eq!(view.release_url.as_deref(), Some(GITHUB_RELEASES_URL));
        assert_eq!(view.apk_download_url, None);
        assert!(view.message.contains("GitHub Releases"));
    }
}
