use super::ai_section::apply_provider_change;
use super::desktop_config_ui_available;
use crate::config::{SettingsAiView, SettingsOllamaView, SettingsOpenAiView};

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

    ai.openai.base_url = "https://api.deepseek.com/v1".to_string();
    ai.openai.model = "deepseek-chat".to_string();
    apply_provider_change(&mut ai, "openai".to_string());
    assert_eq!(ai.default_provider, "openai");
    assert_eq!(ai.openai.base_url, "https://api.deepseek.com/v1");
    assert_eq!(ai.openai.model, "deepseek-chat");
}
