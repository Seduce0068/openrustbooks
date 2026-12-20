//! config module (split from web/src/lib.rs).

// Shared crate-level imports used by this module.
use crate::errors::CommandError;
use leptos::prelude::*;
use wasm_bindgen::prelude::*;

/// `get_config` (ConfigView) を Web 側で受け取る DTO。
///
/// desktop の `ConfigView` / 保存時は `ConfigPatch` と同じ公開フィールドだけを持つ。
/// 秘密情報・パスフィールドは開示されない（API Key は `has_api_key` フラグのみ）。
#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub(crate) struct SettingsView {
    /// `ConfigView.revision`。保存時に `ConfigPatch.expected` へコピーする。
    pub(crate) revision: u64,
    pub(crate) general: SettingsGeneralView,
    pub(crate) ai: SettingsAiView,
    pub(crate) lint: SettingsLintView,
    pub(crate) storage: StorageConfigView,
    pub(crate) editor: SettingsEditorView,
    pub(crate) reader: SettingsReaderView,
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub(crate) struct SettingsGeneralView {
    pub(crate) language: String,
    pub(crate) theme: String,
    pub(crate) check_updates: bool,
    pub(crate) log_level: String,
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub(crate) struct SettingsOpenAiView {
    pub(crate) base_url: String,
    /// `true` when an API key is configured; the value itself is never sent.
    pub(crate) has_api_key: bool,
    pub(crate) model: String,
    pub(crate) organization: Option<String>,
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub(crate) struct SettingsOllamaView {
    pub(crate) base_url: String,
    pub(crate) model: String,
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub(crate) struct SettingsAiView {
    pub(crate) enabled: bool,
    pub(crate) default_provider: String,
    pub(crate) openai: SettingsOpenAiView,
    pub(crate) ollama: SettingsOllamaView,
    pub(crate) max_tokens_per_request: usize,
    pub(crate) timeout_secs: u64,
    pub(crate) streaming: bool,
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub(crate) struct SettingsLintView {
    pub(crate) enabled: bool,
    pub(crate) enable_rules: Vec<String>,
    pub(crate) disable_rules: Vec<String>,
    pub(crate) auto_fix: bool,
    pub(crate) warnings_as_errors: bool,
}

/// desktop `StorageConfigView` と同形。path / recent_paths は持たない。
#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub(crate) struct StorageConfigView {
    pub(crate) local_roots: Vec<LocalRootView>,
    pub(crate) google_drive: Option<GoogleDriveConfigView>,
}

/// desktop `LocalRootView` と同形。`path` は持たない。
#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub(crate) struct LocalRootView {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) read_only: bool,
}

/// desktop `GoogleDriveConfigView` と同形。secret 値は持たない。
#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub(crate) struct GoogleDriveConfigView {
    pub(crate) client_id: String,
    pub(crate) has_client_secret: bool,
    pub(crate) has_refresh_token: bool,
    pub(crate) root_folder_id: Option<String>,
    pub(crate) use_app_data_folder: bool,
    pub(crate) scopes: Vec<String>,
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub(crate) struct SettingsEditorView {
    pub(crate) font_family: String,
    pub(crate) font_size: f32,
    pub(crate) line_height: f32,
    pub(crate) tab_size: usize,
    pub(crate) insert_spaces: bool,
    pub(crate) line_numbers: bool,
    pub(crate) word_wrap: bool,
    pub(crate) minimap: bool,
    pub(crate) vim_mode: bool,
    pub(crate) match_brackets: bool,
    pub(crate) auto_close_brackets: bool,
    pub(crate) indent_with_tabs: bool,
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub(crate) struct SettingsReaderView {
    pub(crate) font_family: String,
    pub(crate) font_size: f32,
    pub(crate) line_height: f32,
    pub(crate) theme: String,
    pub(crate) column_width: Option<u32>,
    pub(crate) scroll_mode: String,
    pub(crate) hyphenation: bool,
    pub(crate) vertical_writing: bool,
    pub(crate) show_page_numbers: bool,
    pub(crate) remember_position: bool,
}

/// Tauri IPC の共通呼び出し失敗種別。
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub(crate) enum TauriInvokeError {
    /// `window.__TAURI_INTERNALS__` / `window.__TAURI__.core` のどちらも無い。
    Unavailable,
    /// invoke 関数の同期呼び出しまたは Promise 変換に失敗した。
    Dispatch,
    /// Promise が reject した（reason は呼び出し側で固定変換する）。
    Rejected(JsValue),
}

/// `window.__TAURI_INTERNALS__.invoke` を優先し、
/// `window.__TAURI__.core.invoke` へフォールバックする共通ヘルパー。
#[cfg(target_arch = "wasm32")]
pub(crate) fn resolve_tauri_invoke() -> Option<(JsValue, js_sys::Function)> {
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

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn resolve_tauri_invoke() -> Option<(JsValue, js_sys::Function)> {
    None
}

/// Tauri IPC が利用可能か（ブラウザ単体・native test では false）。
pub(crate) fn is_tauri_runtime() -> bool {
    resolve_tauri_invoke().is_some()
}

/// Tauri command を共通経路で呼び出し、生の応答 JsValue を返す。
#[cfg(target_arch = "wasm32")]
pub(crate) async fn invoke_tauri_command(
    command: &str,
    args: &JsValue,
) -> Result<JsValue, TauriInvokeError> {
    let (receiver, invoke_fn) = resolve_tauri_invoke().ok_or(TauriInvokeError::Unavailable)?;
    let promise_val = invoke_fn
        .call2(&receiver, &JsValue::from_str(command), args)
        .map_err(|_| TauriInvokeError::Dispatch)?;
    let promise: js_sys::Promise = promise_val
        .dyn_into()
        .map_err(|_| TauriInvokeError::Dispatch)?;
    wasm_bindgen_futures::JsFuture::from(promise)
        .await
        .map_err(TauriInvokeError::Rejected)
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) async fn invoke_tauri_command(
    _command: &str,
    _args: &JsValue,
) -> Result<JsValue, TauriInvokeError> {
    Err(TauriInvokeError::Unavailable)
}

/// Tauri command（設定の読み取り・更新）呼び出し用。
/// reject から `code` のみを取り出して `CommandError` に変換する。
pub(crate) async fn invoke_update(command: &str, args: &JsValue) -> Result<JsValue, CommandError> {
    invoke_tauri_command(command, args)
        .await
        .map_err(|error| match error {
            TauriInvokeError::Unavailable | TauriInvokeError::Dispatch => CommandError {
                code: "desktop only".to_string(),
            },
            TauriInvokeError::Rejected(reason) => CommandError {
                code: command_error_code(&reason),
            },
        })
}

/// Tauri の command reject から固定 code を取り出す。
///
/// 実 WebView では `CommandError` が JSON 文字列として reject される場合があり、
/// その際は `Reflect::get(reason, "code")` が失敗する。
/// 文字列化された JSON も解釈して code を取り出し、既定は
/// `CONFIG_INTERNAL` とする（生 message は status へ出さない）。
pub(crate) fn command_error_code(reason: &JsValue) -> String {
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
pub(crate) async fn fetch_config() -> Result<SettingsView, CommandError> {
    let args: JsValue = js_sys::Object::new().into();
    let value = invoke_update("get_config", &args).await?;
    serde_wasm_bindgen::from_value(value).map_err(|_| internal_error())
}

/// get_config 失敗時の固定日本語文言。
///
/// `desktop only`（ブラウザ単体）は既存文言を維持し、それ以外（desktop の
/// IPC reject / deserialize 失敗）は生 message を出さず config.toml の確認を案内する。
pub(crate) fn config_fetch_status_message(code: &str) -> &'static str {
    match code {
        "desktop only" => "デスクトップ版のみ利用可能",
        _ => "設定を取得できませんでした。config.toml を確認してください。",
    }
}

/// 設定を保存する。`revision` を `expected` へコピーした `ConfigPatch` JSON を渡し、
/// 成功時は更新後の `ConfigView` を返す（ADR-0253 / 0269）。
pub(crate) async fn save_config(view: &SettingsView) -> Result<SettingsView, CommandError> {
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

pub(crate) fn internal_error() -> CommandError {
    CommandError {
        code: "CONFIG_INTERNAL".to_string(),
    }
}

/// API キー保存 command の呼び出し。秘密値は command 引数としてのみ渡し、
/// signal / status / ログへ保持しない（ADR-0315）。
pub(crate) async fn set_api_key(
    expected: u64,
    api_key: String,
) -> Result<SettingsView, CommandError> {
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
pub(crate) async fn clear_secrets() -> Result<SettingsView, CommandError> {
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
pub(crate) fn input_value(event: &web_sys::Event) -> Option<String> {
    event
        .target()
        .and_then(|target| target.dyn_into::<web_sys::HtmlInputElement>().ok())
        .map(|input| input.value())
}

/// API キー input の DOM 参照。値は signal へ入れず、呼び出し時に直接読む。
pub(crate) fn api_key_input_element() -> Option<web_sys::HtmlInputElement> {
    web_sys::window()?
        .document()?
        .get_element_by_id("settings-api-key")?
        .dyn_into::<web_sys::HtmlInputElement>()
        .ok()
}

/// 成功・失敗にかかわらず、呼び出し後に DOM の入力値を必ずクリアする。
pub(crate) fn clear_api_key_input() {
    if let Some(input) = api_key_input_element() {
        input.set_value("");
    }
}

/// 空入力のときに status へ出す固定文言。
///
/// desktop の `config_with_api_key` は空文字を未設定（`None`）として扱うため、
/// 空のまま保存すると設定済みキーが消える。空入力では command を呼ばず、この
/// 文言だけを出して no-op にする。
pub(crate) const API_KEY_EMPTY_MESSAGE: &str = "入力がありません。変更はありません。";

/// 入力値が空（trim 後）なら no-op の固定文言を返す。非空なら `None`（保存へ進む）。
///
/// `start_api_key_save` の分岐を DOM なしで単体 test できるように切り出している。
pub(crate) fn api_key_blank_status(value: &str) -> Option<&'static str> {
    value.trim().is_empty().then_some(API_KEY_EMPTY_MESSAGE)
}

/// API キー保存の共通入口（保存ボタン / Enter の双方から呼ぶ）。
///
/// 入力値は DOM から読んで command へ渡すだけであり、signal や status へは
/// 入れない。呼び出し後は成否にかかわらず DOM 値をクリアする。
pub(crate) fn start_api_key_save(
    editable: RwSignal<bool>,
    saving: RwSignal<bool>,
    revision: RwSignal<u64>,
    config: RwSignal<Option<SettingsView>>,
    status: RwSignal<String>,
) {
    if !editable.get_untracked() || saving.get_untracked() {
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
    let expected = revision.get_untracked();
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
pub(crate) fn start_api_key_clear(
    editable: RwSignal<bool>,
    saving: RwSignal<bool>,
    revision: RwSignal<u64>,
    config: RwSignal<Option<SettingsView>>,
    status: RwSignal<String>,
) {
    if !editable.get_untracked() || saving.get_untracked() {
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

/// 入力イベントから checkbox の checked を取り出す。
pub(crate) fn input_checked(event: &web_sys::Event) -> Option<bool> {
    event
        .target()
        .and_then(|target| target.dyn_into::<web_sys::HtmlInputElement>().ok())
        .map(|input| input.checked())
}

/// change イベントから select の value を取り出す。
pub(crate) fn select_value(event: &web_sys::Event) -> Option<String> {
    event
        .target()
        .and_then(|target| target.dyn_into::<web_sys::HtmlSelectElement>().ok())
        .map(|select| select.value())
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
