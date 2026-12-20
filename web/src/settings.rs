//! settings module (split from web/src/lib.rs).

use crate::config::{
    SettingsAiView, SettingsView, config_fetch_status_message, fetch_config, input_checked,
    input_value, save_config, select_value, start_api_key_clear, start_api_key_save,
};
use crate::converter::split_rules;
#[cfg(target_arch = "wasm32")]
use crate::reader_settings::{
    READER_SETTINGS_INIT_FAILED_MESSAGE, apply_reader_settings_from_config,
};
// Shared crate-level imports used by this module.
use leptos::prelude::*;

/// Built-in default `(provider, base_url, model)` triples for remote AI providers.
const PROVIDER_DEFAULTS: &[(&str, &str, &str)] = &[
    ("openai", "https://api.openai.com/v1", "gpt-4o-mini"),
    (
        "gemini",
        "https://generativelanguage.googleapis.com/v1beta/openai",
        "gemini-2.5-flash",
    ),
    (
        "anthropic",
        "https://api.anthropic.com/v1",
        "claude-sonnet-4-5",
    ),
    (
        "openai-compatible",
        "https://openrouter.ai/api/v1",
        "openai/gpt-4o-mini",
    ),
];

fn default_provider_endpoint(provider: &str) -> Option<(&'static str, &'static str)> {
    PROVIDER_DEFAULTS
        .iter()
        .find(|(name, _, _)| *name == provider)
        .map(|(_, base_url, model)| (*base_url, *model))
}

fn is_empty_or_builtin_base_url(value: &str) -> bool {
    let trimmed = value.trim();
    trimmed.is_empty()
        || PROVIDER_DEFAULTS
            .iter()
            .any(|(_, base_url, _)| *base_url == trimmed)
}

fn is_empty_or_builtin_model(value: &str) -> bool {
    let trimmed = value.trim();
    trimmed.is_empty()
        || PROVIDER_DEFAULTS
            .iter()
            .any(|(_, _, model)| *model == trimmed)
}

fn apply_provider_change(ai: &mut SettingsAiView, next_provider: String) {
    if let Some((default_url, default_model)) = default_provider_endpoint(&next_provider) {
        if is_empty_or_builtin_base_url(&ai.openai.base_url) {
            ai.openai.base_url = default_url.to_string();
        }
        if is_empty_or_builtin_model(&ai.openai.model) {
            ai.openai.model = default_model.to_string();
        }
    }
    ai.default_provider = next_provider;
}

/// デスクトップ `config.toml` 向けの未配線・未接続項目を画面へ出すか。
///
/// ブラウザ単体（IPC 失敗）と Android WebView では機能する設定に絞り、
/// デスクトップの Tauri 実行時のみ既存の正直表示を維持する。
fn desktop_config_ui_available(editable: bool, user_agent: Option<&str>) -> bool {
    if !editable {
        return false;
    }
    !user_agent.is_some_and(|ua| ua.to_ascii_lowercase().contains("android"))
}

fn current_desktop_config_ui_available(editable: bool) -> bool {
    #[cfg(target_arch = "wasm32")]
    let user_agent = web_sys::window().and_then(|window| window.navigator().user_agent().ok());
    #[cfg(not(target_arch = "wasm32"))]
    let user_agent: Option<String> = None;
    desktop_config_ui_available(editable, user_agent.as_deref())
}

/// Settings form component。
///
/// browser は fetch 失敗で readonly / disabled / 常時説明のまま（ADR-0193 / 0253）。
/// desktop は `get_config` の IPC 成功を権威に編集可能へ切り替え、
/// `ConfigPatch.expected` による CAS で保存する。
#[component]
pub(crate) fn SettingsForm() -> impl IntoView {
    let status = RwSignal::new(String::new());
    let config = RwSignal::new(Option::<SettingsView>::None);
    // fetch_config の失敗 code を保持し、on_save の config=None 分岐でも
    // ブラウザ（desktop only）と desktop の取得失敗を切り分ける。
    let fetch_error_code = RwSignal::new(Option::<String>::None);
    let editable = RwSignal::new(false);
    let show_unwired = Signal::derive(move || current_desktop_config_ui_available(editable.get()));
    // 保存 in-flight 中の編集を防ぎ、成功レスポンスでローカル編集が
    // 上書きされる lost update を回避する（R6 レビュー / R2-BV01）。
    let saving = RwSignal::new(false);
    let revision = RwSignal::new(0u64);
    let max_tokens_error = RwSignal::new(String::new());
    let timeout_error = RwSignal::new(String::new());
    let app_update_checking = RwSignal::new(false);
    let app_update_status = RwSignal::new(String::new());
    let app_update_release_url = RwSignal::new(Option::<String>::None);
    let app_update_apk_url = RwSignal::new(Option::<String>::None);
    let app_update_browser_guide = RwSignal::new(false);
    let app_update_browser_only = !crate::app_update::is_tauri_runtime();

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
        if saving.get_untracked() {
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
        if saving.get_untracked() {
            return;
        }
        saving.set(true);
        let Some(view) = config.get_untracked() else {
            let code = fetch_error_code
                .get_untracked()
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
                <Show when=move || show_unwired.get()>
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
                </Show>
                // ADR-0304: telemetry は未配線の死設定。DTO から除外したため
                // 入力を置かず、固定文言で正直に表示する。
                <p class="settings-notice">"テレメトリ: なし（外部へのデータ送信機能は搭載していません）"</p>
                // ADR-0222 / R6 A05 / ADR-0282: updater は未実装（plugin 未登録）のため、
                // check_updates は editable トグルを置かず固定文言で正直に表示する。
                // 値は DTO 往復のため view に残すが、desktop の merge_secrets() が
                // 現在値を復元し JS 側の変更を無視する（ADR-0277）。
                <p class="settings-notice">"更新: GitHub Releases で配布（Android は Obtainium 対応／アプリ内自動更新は未実装。手動でのアップデート確認は下のボタンから行えます）"</p>
                <button
                    id="settings-app-update-check"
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
                    id="settings-app-update-status"
                    class="settings-notice"
                    role="status"
                    aria-live="polite"
                    data-browser-guide=move || if app_update_browser_guide.get() { "true" } else { "false" }
                >
                    {move || app_update_status.get()}
                </p>
                <Show when=move || app_update_browser_only && !app_update_browser_guide.get()>
                    <p class="settings-notice">"ブラウザ単独環境ではアプリ内のアップデート確認は利用できません。GitHub Releases ページで最新版を確認してください。"</p>
                </Show>
                <Show when=move || app_update_browser_only>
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
            </section>
            <section>
                <h3>"AI 設定"</h3>
                <label for="settings-ai-enabled">"AI 機能を有効にする"</label>
                <input id="settings-ai-enabled" type="checkbox" prop:disabled=move || !editable.get() || saving.get()
                    prop:checked=move || config.get().map(|v| v.ai.enabled).unwrap_or(false)
                    on:change=move |event| {
                        if saving.get_untracked() {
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
                        if saving.get_untracked() {
                            return;
                        }
                        if let Some(value) = select_value(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot {
                                    apply_provider_change(&mut view.ai, value);
                                }
                            });
                        }
                    }>
                    <option value="openai">"OpenAI"</option>
                    <option value="gemini">"Google Gemini"</option>
                    <option value="anthropic">"Anthropic (Claude)"</option>
                    <option value="openai-compatible">"OpenAI 互換 (OpenRouter / DeepSeek 等)"</option>
                    <option value="ollama">"Ollama (Local)"</option>
                </select>
                <label for="settings-openai-base-url">"API ベース URL"</label>
                <input id="settings-openai-base-url" type="text" readonly=move || !editable.get() || saving.get() prop:disabled=move || saving.get()
                    prop:value=move || config.get().map(|v| v.ai.openai.base_url).unwrap_or_default()
                    on:input=move |event| {
                        if saving.get_untracked() {
                            return;
                        }
                        if let Some(value) = input_value(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.ai.openai.base_url = value; }
                            });
                        }
                    }/>
                <label for="settings-openai-model">"API モデル"</label>
                <input id="settings-openai-model" type="text" readonly=move || !editable.get() || saving.get() prop:disabled=move || saving.get()
                    prop:value=move || config.get().map(|v| v.ai.openai.model).unwrap_or_default()
                    on:input=move |event| {
                        if saving.get_untracked() {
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
                        if saving.get_untracked() {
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
                        if saving.get_untracked() {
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
                        if saving.get_untracked() {
                            return;
                        }
                        if let Some(value) = input_value(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.ai.ollama.model = value; }
                            });
                        }
                    }/>
                // ADR-0304: keep_alive_minutes は未配線の死設定。DTO から除外した。
                <Show when=move || show_unwired.get()>
                    <p class="settings-notice">"Ollama Keep Alive: 未配線"</p>
                </Show>
                <label for="settings-max-tokens">"最大トークン/要求"</label>
                <input id="settings-max-tokens" type="number" min="1" readonly=move || !editable.get() || saving.get() prop:disabled=move || saving.get()
                    aria-invalid=move || (!max_tokens_error.get().is_empty()).to_string()
                    aria-describedby="settings-max-tokens-error"
                    prop:value=move || config.get().map(|v| v.ai.max_tokens_per_request.to_string()).unwrap_or_default()
                    on:input=move |event| {
                        if saving.get_untracked() {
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
                <Show when=move || show_unwired.get()>
                    <p class="settings-notice">"月間上限: 未配線"</p>
                </Show>
                <label for="settings-timeout">"タイムアウト (秒)"</label>
                <input id="settings-timeout" type="number" min="1" readonly=move || !editable.get() || saving.get() prop:disabled=move || saving.get()
                    aria-invalid=move || (!timeout_error.get().is_empty()).to_string()
                    aria-describedby="settings-timeout-error"
                    prop:value=move || config.get().map(|v| v.ai.timeout_secs.to_string()).unwrap_or_default()
                    on:input=move |event| {
                        if saving.get_untracked() {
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
                <Show when=move || show_unwired.get()>
                    <p class="settings-notice">"ローカル優先: 未配線"</p>
                </Show>
                <label for="settings-streaming">"ストリーミング"</label>
                <input id="settings-streaming" type="checkbox" prop:disabled=move || !editable.get() || saving.get()
                    prop:checked=move || config.get().map(|v| v.ai.streaming).unwrap_or(false)
                    on:change=move |event| {
                        if saving.get_untracked() {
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
                        if saving.get_untracked() {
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
                        if saving.get_untracked() {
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
                        if saving.get_untracked() {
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
                        if saving.get_untracked() {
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
                        if saving.get_untracked() {
                            return;
                        }
                        if let Some(checked) = input_checked(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.lint.warnings_as_errors = checked; }
                            });
                        }
                    }/>
            </section>
            <Show when=move || show_unwired.get()>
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
                        if saving.get_untracked() {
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
                        if saving.get_untracked() {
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
                        if saving.get_untracked() {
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
                        if saving.get_untracked() {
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
                        if saving.get_untracked() {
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
                        if saving.get_untracked() {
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
                        if saving.get_untracked() {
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
                        if saving.get_untracked() {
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
                        if saving.get_untracked() {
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
                        if saving.get_untracked() {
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
                        if saving.get_untracked() {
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
                        if saving.get_untracked() {
                            return;
                        }
                        if let Some(checked) = input_checked(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.editor.indent_with_tabs = checked; }
                            });
                        }
                    }/>
            </section>
            </Show>
            <section>
                <h3>"リーダー設定"</h3>
                <p class="settings-notice">"リーダー設定: config.toml の設定値です。実際の表示はブラウザに保存された表示設定が権威です（ADR-0211）。"</p>
                // ADR-0217 / R2-RS01（R4 指摘反映）: 即時反映を謳わず、
                // 初回のみ / 以後はブラウザ設定が権威 / リロード・開き直しで反映、
                // という契約に統一する。上の ADR-0211 注記とも矛盾させない。
                // font_size / line_height 以外のフィールドは未配線であることを明示する。
                <p class="settings-notice">"フォントサイズと行の高さは、ブラウザに表示設定が無い初回のみ config.toml から初期値として適用されます。以後はブラウザ設定が権威で、反映はリロード/開き直し後に行われます。"</p>
                <Show when=move || show_unwired.get()>
                    <p class="settings-notice">"それ以外のリーダー設定は未配線です。"</p>
                    <label for="settings-reader-font-family">"フォントファミリー"</label>
                    <input id="settings-reader-font-family" type="text" readonly=move || !editable.get() || saving.get() prop:disabled=move || saving.get()
                        prop:value=move || config.get().map(|v| v.reader.font_family).unwrap_or_default()
                        on:input=move |event| {
                            if saving.get_untracked() {
                                return;
                            }
                            if let Some(value) = input_value(&event) {
                                config.update(|slot| {
                                    if let Some(view) = slot { view.reader.font_family = value; }
                                });
                            }
                        }/>
                </Show>
                <label for="settings-reader-font-size">"フォントサイズ"</label>
                <input id="settings-reader-font-size" type="number" min="10" max="48" readonly=move || !editable.get() || saving.get() prop:disabled=move || saving.get()
                    prop:value=move || config.get().map(|v| v.reader.font_size.to_string()).unwrap_or_default()
                    on:input=move |event| {
                        if saving.get_untracked() {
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
                        if saving.get_untracked() {
                            return;
                        }
                        if let Some(parsed) = input_value(&event).and_then(|value| value.parse::<f32>().ok()) {

                            config.update(|slot| {

                                if let Some(view) = slot { view.reader.line_height = parsed; }

                            });

                        }
                    }/>
                <Show when=move || show_unwired.get()>
                <label for="settings-reader-theme">"テーマ"</label>
                <input id="settings-reader-theme" type="text" readonly=move || !editable.get() || saving.get() prop:disabled=move || saving.get()
                    prop:value=move || config.get().map(|v| v.reader.theme).unwrap_or_default()
                    on:input=move |event| {
                        if saving.get_untracked() {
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
                        if saving.get_untracked() {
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
                        if saving.get_untracked() {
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
                        if saving.get_untracked() {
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
                        if saving.get_untracked() {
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
                        if saving.get_untracked() {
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
                        if saving.get_untracked() {
                            return;
                        }
                        if let Some(checked) = input_checked(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.reader.remember_position = checked; }
                            });
                        }
                    }/>
                </Show>
            </section>
            <Show when=move || show_unwired.get()>
            <section>
                <h3>"保存先設定"</h3>
                <p class="settings-notice">"保存先設定は config.toml が権威です。path と秘密情報は画面へ表示しません。"</p>
                // ADR-0304: default_backend / max_recent は未配線の死設定。
                // DTO から除外したため固定文言で表示する。
                <p class="settings-notice">"保存先 backend: 未配線（config.toml が権威）"</p>
                <p class="settings-notice">"最近使用数: 未配線"</p>
            </section>
            </Show>
            <button id="settings-save" type="button" class="btn btn-primary" prop:disabled=move || !editable.get() || saving.get() on:click=on_save>
                {move || if editable.get() { "設定を保存" } else { "保存はデスクトップ版のみ" }}
            </button>
            <button id="settings-reload" type="button" class="btn" prop:disabled=move || !editable.get() || saving.get() on:click=on_reload>
                "設定を再読み込み"
            </button>
        </form>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{SettingsOllamaView, SettingsOpenAiView};

    fn sample_ai() -> SettingsAiView {
        SettingsAiView {
            enabled: true,
            default_provider: "openai".to_string(),
            openai: SettingsOpenAiView {
                base_url: "https://api.openai.com/v1".to_string(),
                has_api_key: false,
                model: "gpt-4o-mini".to_string(),
                organization: None,
            },
            ollama: SettingsOllamaView {
                base_url: "http://localhost:11434".to_string(),
                model: "llama3.1:8b".to_string(),
            },
            max_tokens_per_request: 4096,
            timeout_secs: 60,
            streaming: true,
        }
    }

    #[test]
    fn unwind_settings_are_hidden_for_browser_and_android() {
        assert!(!desktop_config_ui_available(false, None));
        assert!(!desktop_config_ui_available(
            true,
            Some("Mozilla/5.0 (Linux; Android 14; Mobile) AppleWebKit/537.36")
        ));
        assert!(desktop_config_ui_available(
            true,
            Some("Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36")
        ));
        assert!(desktop_config_ui_available(true, None));
    }

    #[test]
    fn provider_change_autofills_builtin_defaults_and_preserves_custom_values() {
        let mut ai = sample_ai();
        apply_provider_change(&mut ai, "gemini".to_string());
        assert_eq!(ai.default_provider, "gemini");
        assert_eq!(
            ai.openai.base_url,
            "https://generativelanguage.googleapis.com/v1beta/openai"
        );
        assert_eq!(ai.openai.model, "gemini-2.5-flash");

        apply_provider_change(&mut ai, "anthropic".to_string());
        assert_eq!(ai.default_provider, "anthropic");
        assert_eq!(ai.openai.base_url, "https://api.anthropic.com/v1");
        assert_eq!(ai.openai.model, "claude-sonnet-4-5");

        apply_provider_change(&mut ai, "openai-compatible".to_string());
        assert_eq!(ai.default_provider, "openai-compatible");
        assert_eq!(ai.openai.base_url, "https://openrouter.ai/api/v1");
        assert_eq!(ai.openai.model, "openai/gpt-4o-mini");

        // Custom values should not be overwritten on provider change.
        ai.openai.base_url = "https://api.deepseek.com/v1".to_string();
        ai.openai.model = "deepseek-chat".to_string();
        apply_provider_change(&mut ai, "openai".to_string());
        assert_eq!(ai.default_provider, "openai");
        assert_eq!(ai.openai.base_url, "https://api.deepseek.com/v1");
        assert_eq!(ai.openai.model, "deepseek-chat");
    }
}
