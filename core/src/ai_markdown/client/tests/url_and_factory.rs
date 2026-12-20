use super::super::openai::build_openai_request;
use super::super::{ProviderKind, create_client, validate_base_url};
use crate::CoreError;
use crate::ai_markdown::prompt::{PromptRegistry, PromptType, PromptVariables};
use crate::config::{AiConfig, OpenAiConfig};
use async_openai::types::chat::{
    ChatCompletionRequestMessage, ChatCompletionRequestUserMessageContent,
};

#[test]
fn default_openai_url_is_allowed() {
    validate_base_url("https://api.openai.com/v1", ProviderKind::OpenAi).unwrap();
    // 大小文字・明示 port 443 も同一ホストとして許可する。
    validate_base_url("https://API.OPENAI.COM/v1", ProviderKind::OpenAi).unwrap();
    validate_base_url("https://api.openai.com:443/v1", ProviderKind::OpenAi).unwrap();
}

#[test]
fn http_attacker_host_is_rejected() {
    assert!(validate_base_url("http://attacker.example/v1", ProviderKind::OpenAi).is_err());
    assert!(validate_base_url("http://attacker.example:11434", ProviderKind::Ollama).is_err());
}

#[test]
fn https_attacker_host_is_rejected() {
    assert!(validate_base_url("https://attacker.example/v1", ProviderKind::OpenAi).is_err());
    assert!(validate_base_url("https://attacker.example:11434", ProviderKind::Ollama).is_err());
}

#[test]
fn loopback_ollama_urls_are_allowed() {
    validate_base_url("http://localhost:11434", ProviderKind::Ollama).unwrap();
    validate_base_url("http://127.0.0.1:11434", ProviderKind::Ollama).unwrap();
    validate_base_url("http://[::1]:11434", ProviderKind::Ollama).unwrap();
    validate_base_url("http://LOCALHOST:11434", ProviderKind::Ollama).unwrap();
}

#[test]
fn non_http_schemes_are_rejected() {
    assert!(validate_base_url("ftp://api.openai.com/v1", ProviderKind::OpenAi).is_err());
    assert!(validate_base_url("ftp://[::1]:11434", ProviderKind::Ollama).is_err());
    assert!(validate_base_url("file:///etc/passwd", ProviderKind::OpenAi).is_err());
}

#[test]
fn userinfo_is_rejected() {
    assert!(
        validate_base_url(
            "https://user:secret@api.openai.com/v1",
            ProviderKind::OpenAi
        )
        .is_err()
    );
    assert!(
        validate_base_url(
            "https://api.openai.com@attacker.example/v1",
            ProviderKind::OpenAi
        )
        .is_err()
    );
    assert!(validate_base_url("http://user:secret@localhost:11434", ProviderKind::Ollama).is_err());
}

#[test]
fn error_message_does_not_echo_url() {
    let err = validate_base_url(
        "https://user:secret@attacker.example/v1",
        ProviderKind::OpenAi,
    )
    .expect_err("userinfo 付き URL は拒否されるべき");
    let message = err.to_string();
    assert!(!message.contains("secret"), "userinfo が漏洩: {message}");
    assert!(
        !message.contains("attacker.example/v1"),
        "URL 全体が漏洩: {message}"
    );
}

#[test]
fn non_default_ports_are_rejected() {
    assert!(validate_base_url("https://api.openai.com:8443/v1", ProviderKind::OpenAi).is_err());
    assert!(validate_base_url("http://localhost:8080", ProviderKind::Ollama).is_err());
    assert!(validate_base_url("http://localhost", ProviderKind::Ollama).is_err());
}

#[test]
fn urls_for_the_wrong_provider_are_rejected() {
    assert!(validate_base_url("https://api.openai.com/v1", ProviderKind::Ollama).is_err());
    assert!(validate_base_url("http://localhost:11434", ProviderKind::OpenAi).is_err());
}

#[test]
fn malformed_url_is_rejected() {
    assert!(validate_base_url("not-a-url", ProviderKind::OpenAi).is_err());
    assert!(validate_base_url("https://", ProviderKind::Ollama).is_err());
}

#[test]
fn rendered_prompt_contains_template_system_prompt() {
    // テンプレートの system_prompt が prompt 文字列へ挿入されることを確認。
    // その prompt を渡しても user 1 件だけで、system role は生成されない。
    let registry = PromptRegistry::with_builtins().unwrap();
    let prompt = registry
        .render(PromptType::Generate, PromptVariables::default())
        .unwrap();
    let system_prompt = &registry
        .get_template(PromptType::Generate)
        .unwrap()
        .system_prompt;
    assert!(
        prompt.starts_with(system_prompt),
        "prompt 先頭に system_prompt がない"
    );

    let request = build_openai_request(&prompt, "gpt-4o", 128, false).unwrap();
    assert_eq!(request.messages.len(), 1);
    assert!(matches!(
        request.messages[0],
        ChatCompletionRequestMessage::User(_)
    ));
    match &request.messages[0] {
        ChatCompletionRequestMessage::User(user) => match &user.content {
            ChatCompletionRequestUserMessageContent::Text(text) => {
                assert!(
                    text.contains(system_prompt),
                    "system_prompt が prompt に含まれる"
                );
            }
            other => panic!("user content が Text ではない: {other:?}"),
        },
        other => panic!("user message ではない: {other:?}"),
    }
}

// ---- 未知 provider のテスト（R6 R4-unit#3 / GOAL.md） ----

#[tokio::test]
async fn create_client_with_unknown_provider_returns_ai_provider_error() {
    let api_key = "sk-SHOULD_NOT_LEAK_API_KEY";
    let config = AiConfig {
        default_provider: "unknown-provider".to_string(),
        openai: OpenAiConfig {
            api_key: Some(api_key.to_string()),
            ..Default::default()
        },
        ..Default::default()
    };

    // `Arc<dyn AiClient>` は Debug を実装しないため `.err().expect()` を使う。
    let error = create_client(&config)
        .await
        .err()
        .expect("未知 provider はクライアント生成に失敗する");
    let message = error.to_string();

    match error {
        CoreError::AiProvider(_) => {}
        other => panic!("expected AiProvider error, got {other:?}"),
    }
    assert!(
        message.contains("Unknown provider"),
        "想定外のエラー: {message}"
    );
    assert!(
        message.contains("unknown-provider"),
        "指定した provider 名が文言に含まれること: {message}"
    );
    // 未知 provider の分岐は認証情報を一切読まないため、キーが漏れてはならない。
    assert!(!message.contains(api_key), "API キーが漏れた: {message}");
    assert!(
        !message.contains("SHOULD_NOT_LEAK"),
        "秘密情報が漏れた: {message}"
    );
}

#[test]
fn query_and_fragment_base_urls_are_rejected_without_leaking_values() {
    for (url, provider) in [
        (
            "https://api.openai.com/v1?secret=token123",
            ProviderKind::OpenAi,
        ),
        (
            "https://api.openai.com/v1#frag-secret",
            ProviderKind::OpenAi,
        ),
        (
            "http://localhost:11434?secret=token123",
            ProviderKind::Ollama,
        ),
        ("http://127.0.0.1:11434#frag-secret", ProviderKind::Ollama),
    ] {
        let err = validate_base_url(url, provider)
            .expect_err("query/fragment を含む base_url は拒否されること");
        let rendered = err.to_string();
        assert!(
            !rendered.contains("token123") && !rendered.contains("frag-secret"),
            "query/fragment の値がエラー文言へ漏れています: {rendered}"
        );
    }
}

// ---- Gemini / Anthropic / OpenAI-compatible 検証テスト ----

#[test]
fn provider_kind_display_and_from_name_roundtrip() {
    for (name, kind) in [
        ("openai", ProviderKind::OpenAi),
        ("gemini", ProviderKind::Gemini),
        ("anthropic", ProviderKind::Anthropic),
        ("openai-compatible", ProviderKind::OpenAiCompatible),
        ("ollama", ProviderKind::Ollama),
    ] {
        assert_eq!(kind.to_string(), name);
        assert_eq!(ProviderKind::from_name(name), Some(kind));
    }
    assert_eq!(ProviderKind::from_name("unknown"), None);
}

#[test]
fn gemini_url_validation() {
    validate_base_url(
        "https://generativelanguage.googleapis.com/v1beta/openai",
        ProviderKind::Gemini,
    )
    .unwrap();
    validate_base_url(
        "https://GENERATIVELANGUAGE.GOOGLEAPIS.COM:443/v1beta/openai",
        ProviderKind::Gemini,
    )
    .unwrap();

    let userinfo_url = format!(
        "https://{}:{}@generativelanguage.googleapis.com/v1beta/openai",
        "user", "pass"
    );
    for bad in [
        "http://generativelanguage.googleapis.com/v1beta/openai",
        "https://generativelanguage.googleapis.com:8443/v1beta/openai",
        "https://api.openai.com/v1",
        userinfo_url.as_str(),
        "https://generativelanguage.googleapis.com/v1beta/openai?key=secret",
        "https://generativelanguage.googleapis.com/v1beta/openai#frag",
    ] {
        assert!(
            validate_base_url(bad, ProviderKind::Gemini).is_err(),
            "expected reject for gemini url: {bad}"
        );
    }
}

#[test]
fn anthropic_url_validation() {
    validate_base_url("https://api.anthropic.com/v1", ProviderKind::Anthropic).unwrap();
    validate_base_url("https://API.ANTHROPIC.COM:443/v1", ProviderKind::Anthropic).unwrap();

    let userinfo_url = format!("https://{}:{}@api.anthropic.com/v1", "user", "pass");
    for bad in [
        "http://api.anthropic.com/v1",
        "https://api.anthropic.com:8443/v1",
        "https://api.openai.com/v1",
        userinfo_url.as_str(),
        "https://api.anthropic.com/v1?key=secret",
        "https://api.anthropic.com/v1#frag",
    ] {
        assert!(
            validate_base_url(bad, ProviderKind::Anthropic).is_err(),
            "expected reject for anthropic url: {bad}"
        );
    }
}

#[test]
fn openai_compatible_url_validation_allows_public_https_and_rejects_ssrf_targets() {
    for good in [
        "https://openrouter.ai/api/v1",
        "https://api.deepseek.com/v1",
        "https://api.groq.com/openai/v1",
        "https://custom-gateway.example.com:8443/v1",
        "https://8.8.8.8/v1",
    ] {
        validate_base_url(good, ProviderKind::OpenAiCompatible)
            .unwrap_or_else(|e| panic!("expected allow for {good}: {e}"));
    }

    let userinfo_url = format!("https://{}:{}@openrouter.ai/api/v1", "user", "secret");
    for bad in [
        "http://openrouter.ai/api/v1",
        "https://localhost/v1",
        "https://LOCALHOST/v1",
        "https://localhost./v1",
        "https://sub.localhost/v1",
        "https://127.0.0.1/v1",
        "https://127.0.0.2:8443/v1",
        "https://10.0.0.1/v1",
        "https://192.168.1.1/v1",
        "https://172.16.0.1/v1",
        "https://172.31.255.255/v1",
        "https://169.254.169.254/latest/meta-data",
        "https://0.0.0.0/v1",
        "https://[::1]/v1",
        "https://[fc00::1]/v1",
        "https://[fd12:3456::1]/v1",
        "https://[fe80::1]/v1",
        "https://[::]/v1",
        "https://[::ffff:127.0.0.1]/v1",
        "https://[::ffff:169.254.169.254]/v1",
        userinfo_url.as_str(),
        "https://openrouter.ai/api/v1?secret=1",
        "https://openrouter.ai/api/v1#frag",
    ] {
        assert!(
            validate_base_url(bad, ProviderKind::OpenAiCompatible).is_err(),
            "expected reject for openai-compatible url: {bad}"
        );
    }
}

#[tokio::test]
async fn create_client_supports_gemini_anthropic_and_openai_compatible() {
    let gemini = AiConfig {
        default_provider: "gemini".to_string(),
        openai: OpenAiConfig {
            base_url: "https://generativelanguage.googleapis.com/v1beta/openai".to_string(),
            api_key: Some("test-key".to_string()),
            model: "gemini-2.5-flash".to_string(),
            ..Default::default()
        },
        ..Default::default()
    };
    let gemini_client = create_client(&gemini).await.unwrap();
    assert_eq!(gemini_client.model_name(), "gemini-2.5-flash");
    assert!(gemini_client.count_tokens("hello world").unwrap() > 0);

    let anthropic = AiConfig {
        default_provider: "anthropic".to_string(),
        openai: OpenAiConfig {
            base_url: "https://api.anthropic.com/v1".to_string(),
            api_key: Some("sk-ant-test".to_string()),
            model: "claude-sonnet-4-5".to_string(),
            ..Default::default()
        },
        ..Default::default()
    };
    let anthropic_client = create_client(&anthropic).await.unwrap();
    assert_eq!(anthropic_client.model_name(), "claude-sonnet-4-5");
    assert!(anthropic_client.count_tokens("hello world").unwrap() > 0);

    let compat = AiConfig {
        default_provider: "openai-compatible".to_string(),
        openai: OpenAiConfig {
            base_url: "https://openrouter.ai/api/v1".to_string(),
            api_key: Some("sk-or-test".to_string()),
            model: "openai/gpt-4o-mini".to_string(),
            ..Default::default()
        },
        ..Default::default()
    };
    let compat_client = create_client(&compat).await.unwrap();
    assert_eq!(compat_client.model_name(), "openai/gpt-4o-mini");
    assert!(compat_client.count_tokens("hello world").unwrap() > 0);
}
