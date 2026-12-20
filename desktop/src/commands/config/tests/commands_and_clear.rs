use super::*;
use openrustbooks_core::config::{OllamaConfig, OpenAiConfig};

#[test]
fn clear_targeted_secrets_only_removes_api_key() {
    let original = config_with_secrets();
    let mut config = original.clone();

    let cleared = clear_targeted_secrets(
        &mut config,
        SecretTargets {
            api_key: true,
            ..Default::default()
        },
    );

    assert_eq!(cleared, vec!["api_key"]);
    assert!(config.ai.openai.api_key.is_none());
    let original_drive = original.storage.google_drive.as_ref().unwrap();
    let drive = config.storage.google_drive.as_ref().unwrap();
    assert_eq!(drive.client_secret, original_drive.client_secret);
    assert_eq!(drive.refresh_token, original_drive.refresh_token);

    // 他設定が不変であることを JSON 全体で確認する。
    let mut expected = original;
    expected.ai.openai.api_key = None;
    assert_eq!(
        serde_json::to_value(&config).unwrap(),
        serde_json::to_value(&expected).unwrap()
    );
    assert!(!ConfigView::from(&config).ai.openai.has_api_key);
}

#[test]
fn clear_targeted_secrets_all_false_is_noop() {
    let original = config_with_secrets();
    let mut config = original.clone();

    let cleared = clear_targeted_secrets(&mut config, SecretTargets::default());

    assert!(cleared.is_empty());
    assert_eq!(
        serde_json::to_value(&config).unwrap(),
        serde_json::to_value(&original).unwrap()
    );
}

#[test]
fn clear_targeted_secrets_without_google_drive_does_not_panic() {
    let mut config = config_with_secrets();
    config.storage.google_drive = None;

    // drive だけ指定して drive が None なら no-op（panic せず、更新なし）。
    let cleared = clear_targeted_secrets(
        &mut config,
        SecretTargets {
            client_secret: true,
            refresh_token: true,
            ..Default::default()
        },
    );
    assert!(cleared.is_empty());
    assert!(config.storage.google_drive.is_none());
    assert!(config.ai.openai.api_key.is_some());

    // api_key も指定されていれば、そちらだけ消える。
    let cleared = clear_targeted_secrets(
        &mut config,
        SecretTargets {
            api_key: true,
            client_secret: true,
            refresh_token: true,
        },
    );
    assert_eq!(cleared, vec!["api_key"]);
    assert!(config.ai.openai.api_key.is_none());
    assert!(config.storage.google_drive.is_none());
}

#[test]
fn clear_targeted_secrets_removes_drive_secrets_only() {
    let original = config_with_secrets();
    let mut config = original.clone();

    let cleared = clear_targeted_secrets(
        &mut config,
        SecretTargets {
            client_secret: true,
            refresh_token: true,
            ..Default::default()
        },
    );

    assert_eq!(cleared, vec!["client_secret", "refresh_token"]);
    let original_drive = original.storage.google_drive.as_ref().unwrap();
    let drive = config.storage.google_drive.as_ref().unwrap();
    assert!(drive.client_secret.is_empty());
    assert!(drive.refresh_token.is_none());
    assert_eq!(config.ai.openai.api_key, original.ai.openai.api_key);

    // client_id / root_folder_id / use_app_data_folder / scopes は不変。
    assert_eq!(drive.client_id, original_drive.client_id);
    assert_eq!(drive.root_folder_id, original_drive.root_folder_id);
    assert_eq!(
        drive.use_app_data_folder,
        original_drive.use_app_data_folder
    );
    assert_eq!(drive.scopes, original_drive.scopes);
    // JSON 全体でもシークレット以外の変更がないことを確認する。
    let mut expected = original.clone();
    let expected_drive = expected.storage.google_drive.as_mut().unwrap();
    expected_drive.client_secret.clear();
    expected_drive.refresh_token = None;
    assert_eq!(
        serde_json::to_value(&config).unwrap(),
        serde_json::to_value(&expected).unwrap()
    );

    let view = ConfigView::from(&config);
    let drive_view = view.storage.google_drive.as_ref().unwrap();
    assert!(!drive_view.has_client_secret);
    assert!(!drive_view.has_refresh_token);
    assert!(view.ai.openai.has_api_key);
}

#[test]
fn clear_targeted_secrets_already_empty_is_noop() {
    let mut config = config_with_secrets();
    // Some("") も実質空として扱う。
    config.ai.openai.api_key = Some(String::new());
    let drive = config.storage.google_drive.as_mut().unwrap();
    drive.client_secret.clear();
    drive.refresh_token = Some(String::new());
    let before = serde_json::to_value(&config).unwrap();

    // 指定されていても消す値がなければ空（保存・再初期化をしない）。
    let cleared = clear_targeted_secrets(
        &mut config,
        SecretTargets {
            api_key: true,
            client_secret: true,
            refresh_token: true,
        },
    );

    assert!(cleared.is_empty());
    assert_eq!(serde_json::to_value(&config).unwrap(), before);
}

#[test]
fn clear_targeted_secrets_returns_api_key_name_only() {
    let mut config = config_with_secrets();

    let cleared = clear_targeted_secrets(
        &mut config,
        SecretTargets {
            api_key: true,
            ..Default::default()
        },
    );

    // 対象名だけを返し、値は含めない。
    assert_eq!(cleared, vec!["api_key"]);
    assert!(
        cleared
            .iter()
            .all(|name| !name.contains("sk-dummy-do-not-leak"))
    );
}

#[test]
fn clear_targeted_secrets_returns_empty_when_no_targets() {
    let mut config = config_with_secrets();

    let cleared = clear_targeted_secrets(&mut config, SecretTargets::default());

    assert!(cleared.is_empty());
}

#[test]
fn clear_targeted_secrets_returns_empty_for_drive_targets_without_drive() {
    let mut config = config_with_secrets();
    config.storage.google_drive = None;

    let drive_only = clear_targeted_secrets(
        &mut config,
        SecretTargets {
            client_secret: true,
            refresh_token: true,
            ..Default::default()
        },
    );
    assert!(drive_only.is_empty());

    let with_api_key = clear_targeted_secrets(
        &mut config,
        SecretTargets {
            api_key: true,
            client_secret: true,
            refresh_token: true,
        },
    );
    assert_eq!(with_api_key, vec!["api_key"]);
}

#[test]
fn clear_targeted_secrets_returns_empty_for_already_empty_values() {
    let mut config = config_with_secrets();
    config.ai.openai.api_key = Some(String::new());
    let drive = config.storage.google_drive.as_mut().unwrap();
    drive.client_secret.clear();
    drive.refresh_token = Some(String::new());

    let cleared = clear_targeted_secrets(
        &mut config,
        SecretTargets {
            api_key: true,
            client_secret: true,
            refresh_token: true,
        },
    );

    assert!(cleared.is_empty());
}

#[test]
fn clear_targeted_secrets_skips_empty_values_and_reports_real_ones() {
    let mut config = config_with_secrets();
    config.ai.openai.api_key = Some(String::new());
    let drive = config.storage.google_drive.as_mut().unwrap();
    drive.refresh_token = Some(String::new());

    let cleared = clear_targeted_secrets(
        &mut config,
        SecretTargets {
            api_key: true,
            client_secret: true,
            refresh_token: true,
        },
    );

    // 実質空は除外され、実値のある client_secret だけが報告される。
    assert_eq!(cleared, vec!["client_secret"]);
    assert_eq!(config.ai.openai.api_key.as_deref(), Some(""));
    assert_eq!(
        config
            .storage
            .google_drive
            .as_ref()
            .and_then(|drive| drive.refresh_token.as_deref()),
        Some("")
    );
}

#[test]
fn clear_targeted_secrets_returns_names_in_stable_order() {
    let mut config = config_with_secrets();

    let cleared = clear_targeted_secrets(
        &mut config,
        SecretTargets {
            api_key: true,
            client_secret: true,
            refresh_token: true,
        },
    );

    assert_eq!(cleared, vec!["api_key", "client_secret", "refresh_token"]);
}

#[test]
fn secret_targets_missing_fields_default_to_false() {
    // JSON で項目が欠けても消さない方向に倒れること（fail-closed）。
    let empty: SecretTargets = serde_json::from_str("{}").unwrap();
    assert!(!empty.api_key);
    assert!(!empty.client_secret);
    assert!(!empty.refresh_token);

    let partial: SecretTargets = serde_json::from_str(r#"{"api_key":true}"#).unwrap();
    assert!(partial.api_key);
    assert!(!partial.client_secret);
    assert!(!partial.refresh_token);
}

#[test]
fn command_error_uses_fixed_code_messages_without_raw_values() {
    let cases = [
        (
            CoreError::Conflict("stale revision at /secret/path".into()),
            "CONFIG_CONFLICT",
            "Configuration conflict",
        ),
        (
            CoreError::validation("bad value sk-secret"),
            "CONFIG_VALIDATION",
            "Configuration validation failed",
        ),
        (
            CoreError::storage("/secret/path"),
            "CONFIG_STORAGE",
            "Configuration storage failed",
        ),
        (
            CoreError::internal("bug at /secret/path"),
            "CONFIG_INTERNAL",
            "Internal configuration error",
        ),
    ];

    for (core_error, code, message) in cases {
        let error = CommandError::from(core_error);
        assert_eq!(error.code, code);
        assert_eq!(error.message, message);
        // 生エラー・パス・設定値が fixed message に漏れていないこと。
        for leaked in ["/secret", "sk-secret", "stale revision"] {
            assert!(!error.message.contains(leaked), "leaked: {leaked}");
        }
    }

    let json =
        serde_json::to_value(CommandError::from(CoreError::Conflict("stale".into()))).unwrap();
    assert_eq!(json["code"], "CONFIG_CONFLICT");
    assert_eq!(json["message"], "Configuration conflict");
}

#[tokio::test]
async fn update_config_patch_stale_expected_returns_conflict() {
    let state = AppState::new(AppConfig::default());
    // state の revision は 0 だが、UI が古い 1 を読んだ想定の patch。
    let patch = ConfigPatch::from((&AppConfig::default(), 1));

    let error = match update_config_patch_inner(&state, patch).await {
        Ok(_) => panic!("stale expected は Conflict になること"),
        Err(error) => error,
    };

    assert_eq!(error.code, "CONFIG_CONFLICT");
    assert_eq!(error.message, "Configuration conflict");
    assert_eq!(
        state.config_with_revision().1,
        0,
        "Conflict で revision は不変"
    );
}

/// 読み込み失敗状態では `update_config_patch` が固定文言の CommandError で
/// 拒否され、revision も設定も進まないこと（R2-ER01）。
#[tokio::test]
async fn update_config_patch_load_failed_rejects_with_fixed_message() {
    let state = AppState::new_with_load_failure(AppConfig::default());
    let (current, expected) = state.config_with_revision();
    let mut patch = ConfigPatch::from((&current, expected));
    patch.general.theme = "dark".to_string();

    let error = match update_config_patch_inner(&state, patch).await {
        Ok(_) => panic!("読み込み失敗状態では保存が拒否されること"),
        Err(error) => error,
    };

    assert_eq!(error.code, "CONFIG_LOAD_FAILED");
    assert_eq!(error.message, CONFIG_LOAD_FAILED_MESSAGE);
    // 固定文言のみで、設定値やパスが漏れないこと。
    assert!(!error.message.contains("config.toml"));
    assert!(!error.message.contains("dark"));
    assert_eq!(state.config_with_revision().1, 0);
    assert_config_eq_for_commands(&state.config(), &AppConfig::default());
}

fn assert_config_eq_for_commands(actual: &AppConfig, expected: &AppConfig) {
    assert_eq!(
        serde_json::to_value(actual).unwrap(),
        serde_json::to_value(expected).unwrap()
    );
}

/// 成功経路が触れる config.toml をテスト前後で保護する。
/// 既存ファイルは復元し、無ければ削除して環境を汚さない。
struct ConfigFileGuard {
    path: Option<PathBuf>,
    original: Option<Vec<u8>>,
}

impl ConfigFileGuard {
    fn new() -> Self {
        let path = directories::ProjectDirs::from("com", "openrustbooks", "openrustbooks")
            .map(|dirs| dirs.config_dir().join("config.toml"));
        let original = path.as_ref().and_then(|p| std::fs::read(p).ok());
        Self { path, original }
    }
}

impl Drop for ConfigFileGuard {
    fn drop(&mut self) {
        let Some(path) = &self.path else {
            return;
        };
        match &self.original {
            Some(bytes) => {
                let _ = std::fs::write(path, bytes);
            }
            None => {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

#[tokio::test]
async fn update_config_patch_fresh_expected_succeeds_and_advances_revision() {
    let _guard = ConfigFileGuard::new();
    let state = AppState::new(AppConfig::default());
    let (current, expected) = state.config_with_revision();
    let mut patch = ConfigPatch::from((&current, expected));
    patch.general.theme = "dark".to_string();

    let view = update_config_patch_inner(&state, patch).await.unwrap();

    assert_eq!(view.revision, expected + 1);
    assert_eq!(state.config_with_revision().1, expected + 1);
    // ADR-0277 / ADR-0304: general.theme の JS 書き換えは現在値へ復元される。
    assert_eq!(state.config().general.theme, current.general.theme);
}

#[test]
fn validate_ai_base_urls_accepts_all_five_providers() {
    for (provider, openai_url) in [
        ("openai", "https://api.openai.com/v1"),
        (
            "gemini",
            "https://generativelanguage.googleapis.com/v1beta/openai",
        ),
        ("anthropic", "https://api.anthropic.com/v1"),
        ("openai-compatible", "https://openrouter.ai/api/v1"),
        ("ollama", "https://openrouter.ai/api/v1"),
    ] {
        let ai = AiConfig {
            default_provider: provider.to_string(),
            openai: OpenAiConfig {
                base_url: openai_url.to_string(),
                ..Default::default()
            },
            ..Default::default()
        };
        validate_ai_base_urls(&ai)
            .unwrap_or_else(|err| panic!("expected {provider} with {openai_url} to pass: {err}"));
    }
}

#[test]
fn validate_ai_base_urls_rejects_unknown_provider_and_mismatched_urls() {
    let unknown = AiConfig {
        default_provider: "custom-unknown".to_string(),
        ..Default::default()
    };
    assert!(validate_ai_base_urls(&unknown).is_err());

    let bad_gemini = AiConfig {
        default_provider: "gemini".to_string(),
        openai: OpenAiConfig {
            base_url: "https://api.openai.com/v1".to_string(),
            ..Default::default()
        },
        ..Default::default()
    };
    assert!(validate_ai_base_urls(&bad_gemini).is_err());

    let bad_anthropic = AiConfig {
        default_provider: "anthropic".to_string(),
        openai: OpenAiConfig {
            base_url: "https://attacker.example/v1".to_string(),
            ..Default::default()
        },
        ..Default::default()
    };
    assert!(validate_ai_base_urls(&bad_anthropic).is_err());

    let bad_compat = AiConfig {
        default_provider: "openai-compatible".to_string(),
        openai: OpenAiConfig {
            base_url: "https://127.0.0.1/v1".to_string(),
            ..Default::default()
        },
        ..Default::default()
    };
    assert!(validate_ai_base_urls(&bad_compat).is_err());

    let bad_ollama = AiConfig {
        default_provider: "ollama".to_string(),
        ollama: OllamaConfig {
            base_url: "https://attacker.example:11434".to_string(),
            ..Default::default()
        },
        ..Default::default()
    };
    assert!(validate_ai_base_urls(&bad_ollama).is_err());
}
