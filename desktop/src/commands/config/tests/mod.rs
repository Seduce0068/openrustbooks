use super::*;
use openrustbooks_core::config::{GoogleDriveConfig, LocalRootConfig};

mod commands_and_clear;
mod merge_secrets;
mod views_patch;

fn config_with_secrets() -> AppConfig {
    let mut config = AppConfig::default();
    config.ai.openai.api_key = Some("sk-dummy-do-not-leak".to_string());
    config.storage.google_drive = Some(GoogleDriveConfig {
        client_id: "dummy-client-id".to_string(),
        client_secret: "dummy-client-secret".to_string(),
        refresh_token: Some("dummy-refresh-token".to_string()),
        root_folder_id: None,
        use_app_data_folder: true,
        scopes: vec!["scope".to_string()],
    });
    config
}

/// JSON オブジェクトのキーを再帰的に集める（値の部分文字列との誤検知を避ける）。
fn collect_json_keys(value: &serde_json::Value, out: &mut Vec<String>) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, child) in map {
                out.push(key.clone());
                collect_json_keys(child, out);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                collect_json_keys(item, out);
            }
        }
        _ => {}
    }
}

fn config_with_paths() -> AppConfig {
    let mut config = config_with_secrets();
    config.general.data_dir = Some(PathBuf::from("/secret/data-dir"));
    config.general.cache_dir = Some(PathBuf::from("/secret/cache-dir"));
    config.lint.config_file = Some(PathBuf::from("/secret/lint.toml"));
    config.lint.rule_config.insert(
        "secret-rule".to_string(),
        serde_json::json!({"token": "rule-secret-value"}),
    );
    config.storage.recent_paths = vec![PathBuf::from("/secret/recent/book.epub")];
    config.storage.local_roots = vec![
        LocalRootConfig {
            id: "root-a".to_string(),
            name: "A".to_string(),
            path: PathBuf::from("/secret/root-a"),
            read_only: false,
            watch: true,
        },
        LocalRootConfig {
            id: "root-b".to_string(),
            name: "B".to_string(),
            path: PathBuf::from("/secret/root-b"),
            read_only: true,
            watch: false,
        },
    ];
    config.ai.ollama.options.insert(
        "secret-opt".to_string(),
        serde_json::json!("ollama-secret-value"),
    );
    config.ai.model_overrides.insert(
        "secret-model".to_string(),
        "override-secret-value".to_string(),
    );
    config
}

/// 未配線の死設定を非既定値で持つ config.toml 相当の設定を作る。
fn config_with_dead_values() -> AppConfig {
    let mut config = config_with_paths();
    config.general.telemetry = true;
    config.ai.max_tokens_per_month = Some(1234);
    config.ai.prefer_local = true;
    config.ai.ollama.keep_alive_minutes = 17;
    config
        .ai
        .model_overrides
        .insert("custom".to_string(), "alias".to_string());
    config.lint.config_file = Some(PathBuf::from("/opt/lint.toml"));
    config.storage.default_backend = "custom".to_string();
    config.storage.max_recent = 42;
    config.editor.auto_save_delay = 999;
    config
}
