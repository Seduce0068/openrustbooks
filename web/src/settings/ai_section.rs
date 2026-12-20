//! AI settings section and remote provider defaults.

use crate::config::{
    SettingsAiView, SettingsView, input_checked, input_value, select_value, start_api_key_clear,
    start_api_key_save,
};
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

pub(super) fn apply_provider_change(ai: &mut SettingsAiView, next_provider: String) {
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

#[component]
pub(super) fn AiSettingsSection(
    config: RwSignal<Option<SettingsView>>,
    editable: RwSignal<bool>,
    saving: RwSignal<bool>,
    revision: RwSignal<u64>,
    status: RwSignal<String>,
    show_unwired: Signal<bool>,
) -> impl IntoView {
    let max_tokens_error = RwSignal::new(String::new());
    let timeout_error = RwSignal::new(String::new());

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

    view! {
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
    }
}
