#[cfg(all(not(target_arch = "wasm32"), unix))]
use super::persistence::backup_failed_config_with;
#[cfg(not(target_arch = "wasm32"))]
use super::persistence::{
    MAX_CONFIG_FILE_BYTES, apply_env_max_retries, config_tmp_path, include_env_key, map_env_key,
    resolve_config_dir_path, validate_config_file, write_private_new,
};
use super::*;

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

#[test]
fn ai_disabled_by_default() {
    assert!(!AiConfig::default().enabled);
}

#[test]
fn toml_can_explicitly_enable_ai() {
    let config = AppConfig::default();
    assert!(!config.ai.enabled, "sanity: default must be disabled");

    let serialized = toml::to_string_pretty(&config).unwrap();
    let mut value: toml::Value = toml::from_str(&serialized).unwrap();
    value
        .get_mut("ai")
        .and_then(|v| v.as_table_mut())
        .expect("ai table")
        .insert("enabled".to_string(), toml::Value::Boolean(true));

    let restored: AppConfig = toml::from_str(&toml::to_string(&value).unwrap()).unwrap();
    assert!(restored.ai.enabled);
}

#[test]
fn ai_config_default_max_retries_is_three() {
    assert_eq!(AiConfig::default().max_retries, 3);
}

#[test]
fn toml_without_max_retries_uses_default() {
    let serialized = toml::to_string_pretty(&AppConfig::default()).unwrap();
    let mut value: toml::Value = toml::from_str(&serialized).unwrap();
    value
        .get_mut("ai")
        .and_then(|v| v.as_table_mut())
        .expect("ai table")
        .remove("max_retries");

    let stripped = toml::to_string(&value).unwrap();
    let restored: AppConfig = toml::from_str(&stripped).unwrap();
    assert_eq!(restored.ai.max_retries, 3);
}

#[test]
fn toml_restores_explicit_max_retries() {
    let serialized = toml::to_string_pretty(&AppConfig::default()).unwrap();
    let mut value: toml::Value = toml::from_str(&serialized).unwrap();
    value
        .get_mut("ai")
        .and_then(|v| v.as_table_mut())
        .expect("ai table")
        .insert("max_retries".to_string(), toml::Value::Integer(5));

    let restored: AppConfig = toml::from_str(&toml::to_string(&value).unwrap()).unwrap();
    assert_eq!(restored.ai.max_retries, 5);
}

/// 既存ユーザーの config.toml に残り得る全 dead キーを非既定値で含む TOML を作る。
#[test]
fn dead_keys_toml_fixture_is_representative() {
    let toml_text = config_toml_with_dead_keys();
    let config: AppConfig = toml::from_str(&toml_text).unwrap();

    assert!(config.general.telemetry);
    assert_eq!(config.ai.max_tokens_per_month, Some(1234));
    assert!(config.ai.prefer_local);
    assert_eq!(config.ai.ollama.keep_alive_minutes, 17);
    assert_eq!(
        config.ai.model_overrides.get("custom"),
        Some(&"alias".to_string())
    );
    assert_eq!(
        config.lint.config_file.as_deref(),
        Some(std::path::Path::new("/opt/lint.toml"))
    );
    assert_eq!(config.storage.default_backend, "custom");
    assert_eq!(config.storage.max_recent, 42);
    assert_eq!(config.editor.auto_save_delay, 999);
    assert!(config.storage.local_roots[0].watch);
}

/// 既存 config.toml の dead キーは読み込めて、保存後も値が残ること
/// （ADR-0228 / ADR-0217 の config.toml 値保持契約を維持）。
#[test]
fn dead_keys_in_toml_survive_load_and_save() {
    let config: AppConfig = toml::from_str(&config_toml_with_dead_keys()).unwrap();
    let saved = toml::to_string_pretty(&config).unwrap();
    let value: toml::Value = toml::from_str(&saved).unwrap();

    assert!(value["general"]["telemetry"].as_bool().unwrap());
    assert_eq!(value["ai"]["max_tokens_per_month"].as_integer(), Some(1234));
    assert!(value["ai"]["prefer_local"].as_bool().unwrap());
    assert_eq!(
        value["ai"]["ollama"]["keep_alive_minutes"].as_integer(),
        Some(17)
    );
    assert_eq!(
        value["ai"]["model_overrides"]["custom"].as_str(),
        Some("alias")
    );
    assert_eq!(
        value["lint"]["config_file"].as_str(),
        Some("/opt/lint.toml")
    );
    assert_eq!(value["storage"]["default_backend"].as_str(), Some("custom"));
    assert_eq!(value["storage"]["max_recent"].as_integer(), Some(42));
    assert_eq!(value["editor"]["auto_save_delay"].as_integer(), Some(999));
    assert!(
        value["storage"]["local_roots"][0]["watch"]
            .as_bool()
            .unwrap()
    );
}

/// 未知キーは serde の既定動作（未知フィールド無視）で読み込めること。
/// figment の Toml provider も同じ serde 経路なので死設定キーで失敗しない。
#[test]
fn unknown_toml_keys_are_tolerated() {
    let serialized = toml::to_string_pretty(&AppConfig::default()).unwrap();
    let mut value: toml::Value = toml::from_str(&serialized).unwrap();
    value
        .get_mut("general")
        .and_then(|v| v.as_table_mut())
        .expect("general table")
        .insert("future_flag".to_string(), toml::Value::Boolean(true));

    let restored: AppConfig = toml::from_str(&toml::to_string(&value).unwrap()).unwrap();
    assert_eq!(restored.general.language, "ja");
}

/// `AppConfig::load()` と同じ Figment 経路で dead キーが無視されること。
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn figment_extract_tolerates_dead_keys() {
    let config: AppConfig = figment_from_env_entries([], Some(&config_toml_with_dead_keys()))
        .extract()
        .unwrap();
    assert!(config.general.telemetry);
    assert!(config.ai.prefer_local);
    assert_eq!(config.storage.max_recent, 42);
}

fn config_toml_with_dead_keys() -> String {
    let serialized = toml::to_string_pretty(&AppConfig::default()).unwrap();
    let mut value: toml::Value = toml::from_str(&serialized).unwrap();

    value
        .get_mut("general")
        .and_then(|v| v.as_table_mut())
        .expect("general table")
        .insert("telemetry".to_string(), toml::Value::Boolean(true));

    let ai = value
        .get_mut("ai")
        .and_then(|v| v.as_table_mut())
        .expect("ai table");
    ai.insert(
        "max_tokens_per_month".to_string(),
        toml::Value::Integer(1234),
    );
    let mut overrides = toml::map::Map::new();
    overrides.insert(
        "custom".to_string(),
        toml::Value::String("alias".to_string()),
    );
    ai.insert("model_overrides".to_string(), toml::Value::Table(overrides));
    ai.insert("prefer_local".to_string(), toml::Value::Boolean(true));

    value
        .get_mut("ai")
        .and_then(|v| v.get_mut("ollama"))
        .and_then(|v| v.as_table_mut())
        .expect("ollama table")
        .insert("keep_alive_minutes".to_string(), toml::Value::Integer(17));

    value
        .get_mut("lint")
        .and_then(|v| v.as_table_mut())
        .expect("lint table")
        .insert(
            "config_file".to_string(),
            toml::Value::String("/opt/lint.toml".to_string()),
        );

    let storage = value
        .get_mut("storage")
        .and_then(|v| v.as_table_mut())
        .expect("storage table");
    storage.insert(
        "default_backend".to_string(),
        toml::Value::String("custom".to_string()),
    );
    storage.insert("max_recent".to_string(), toml::Value::Integer(42));
    let mut root = toml::map::Map::new();
    root.insert("id".to_string(), toml::Value::String("root-1".to_string()));
    root.insert("name".to_string(), toml::Value::String("Local".to_string()));
    root.insert(
        "path".to_string(),
        toml::Value::String("/data/local".to_string()),
    );
    root.insert("read_only".to_string(), toml::Value::Boolean(false));
    root.insert("watch".to_string(), toml::Value::Boolean(true));
    storage.insert(
        "local_roots".to_string(),
        toml::Value::Array(vec![toml::Value::Table(root)]),
    );

    value
        .get_mut("editor")
        .and_then(|v| v.as_table_mut())
        .expect("editor table")
        .insert("auto_save_delay".to_string(), toml::Value::Integer(999));

    toml::to_string(&value).unwrap()
}

/// 環境変数の (キー, 値) を `map_env_key` / `include_env_key` に通して
/// Figment を組み立てる。`AppConfig::load()` と同じ変換経路を
/// プロセス環境を汚さずに再現する（Rust 2024 では set_var が unsafe）。
#[cfg(not(target_arch = "wasm32"))]
fn figment_from_env_entries<I>(entries: I, toml_override: Option<&str>) -> figment::Figment
where
    I: IntoIterator<Item = (String, String)>,
{
    use figment::{
        Figment,
        providers::{Format, Serialized, Toml},
    };

    let mut figment = Figment::new().merge(Serialized::defaults(AppConfig::default()));
    if let Some(toml) = toml_override {
        figment = figment.merge(Toml::string(toml));
    }

    let mut overrides = serde_json::Map::new();
    for (key, value) in entries {
        let mapped = map_env_key(&key);
        let raw = if mapped == "ai.max_retries" {
            Some(value.as_str())
        } else {
            None
        };
        if !include_env_key(&mapped, raw) {
            continue;
        }
        insert_env_value(&mut overrides, &mapped, parse_env_value(&value));
    }
    figment.merge(Serialized::defaults(serde_json::Value::Object(overrides)))
}

#[cfg(not(target_arch = "wasm32"))]
fn insert_env_value(
    root: &mut serde_json::Map<String, serde_json::Value>,
    path: &str,
    value: serde_json::Value,
) {
    let parts: Vec<_> = path.split('.').collect();
    let (leaf, parents) = parts.split_last().expect("non-empty key path");
    let mut cursor = root;
    for part in parents {
        let entry = cursor
            .entry((*part).to_string())
            .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
        cursor = entry.as_object_mut().expect("dotted path must be object");
    }
    cursor.insert((*leaf).to_string(), value);
}

/// figment が env 値に行うパース（数値 / bool / 文字列）の最小再現。
#[cfg(not(target_arch = "wasm32"))]
fn parse_env_value(raw: &str) -> serde_json::Value {
    if let Ok(value) = raw.parse::<u64>() {
        serde_json::Value::Number(value.into())
    } else if raw == "true" || raw == "false" {
        serde_json::Value::Bool(raw == "true")
    } else {
        serde_json::Value::String(raw.to_string())
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn env_key_mapping_is_explicit() {
    assert_eq!(map_env_key("AI_MAX_RETRIES"), "ai.max_retries");
    // 既存の single-word env を壊さない（ADR-0122 の互換要件）。
    assert_eq!(map_env_key("GENERAL_LANGUAGE"), "general.language");
    // 死設定の telemetry は明示マップを外され、serde に無視される（ADR-0304）。
    assert_eq!(map_env_key("GENERAL_TELEMETRY"), "general_telemetry");
    // prefer_local も未配線のため明示マップせず、serde 側で無視させる。
    assert_eq!(map_env_key("AI_PREFER_LOCAL"), "ai_prefer_local");
    assert_eq!(map_env_key("AI_ENABLED"), "ai.enabled");
    assert_eq!(map_env_key("AI_OPENAI_MODEL"), "ai.openai.model");
    assert_eq!(map_env_key("READER_THEME"), "reader.theme");
    // 未知 env は小文字化のみ（serde 側で無視）。
    assert_eq!(map_env_key("AI_FOO_BAR"), "ai_foo_bar");
    // 秘密フィールドはマップしない（ADR-0098 の前提維持）。
    assert_eq!(map_env_key("AI_OPENAI_API_KEY"), "ai_openai_api_key");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn env_invalid_max_retries_is_filtered_out() {
    assert!(include_env_key("ai.max_retries", Some("7")));
    assert!(!include_env_key("ai.max_retries", Some("abc")));
    // 他キーは生値に関係なく通過（例: boolean の "abc" は serde が扱う）。
    assert!(include_env_key("ai.enabled", Some("abc")));
}

/// フィルタを外して不正値を figment に渡すと extract が失敗することを固定。
/// これが `include_env_key` による事前検証の根拠。
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn invalid_max_retries_would_fail_extract_without_filter() {
    use figment::{Figment, providers::Serialized};

    let invalid = Figment::new()
        .merge(Serialized::defaults(AppConfig::default()))
        .merge(Serialized::defaults(
            serde_json::json!({"ai": {"max_retries": "abc"}}),
        ))
        .extract::<AppConfig>();
    assert!(invalid.is_err(), "不正文字列は usize に変換できない");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn figment_extract_applies_mapped_max_retries() {
    let entries = [("AI_MAX_RETRIES".to_string(), "7".to_string())];
    let config: AppConfig = figment_from_env_entries(entries, None).extract().unwrap();
    assert_eq!(config.ai.max_retries, 7);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn figment_extract_keeps_toml_value_on_invalid_env() {
    let entries = [("AI_MAX_RETRIES".to_string(), "abc".to_string())];
    let config: AppConfig = figment_from_env_entries(entries, Some("[ai]\nmax_retries = 5\n"))
        .extract()
        .unwrap();
    assert_eq!(config.ai.max_retries, 5);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn figment_extract_keeps_default_on_invalid_env() {
    let entries = [("AI_MAX_RETRIES".to_string(), "abc".to_string())];
    let config: AppConfig = figment_from_env_entries(entries, None).extract().unwrap();
    assert_eq!(config.ai.max_retries, 3);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn figment_extract_preserves_single_word_env() {
    let entries = [
        ("AI_ENABLED".to_string(), "true".to_string()),
        ("GENERAL_LANGUAGE".to_string(), "en".to_string()),
    ];
    let config: AppConfig = figment_from_env_entries(entries, None).extract().unwrap();
    assert!(config.ai.enabled);
    assert_eq!(config.general.language, "en");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn apply_env_max_retries_overwrites_with_valid_value() {
    let mut config = AppConfig::default();
    apply_env_max_retries(&mut config, Some("7".to_string()));
    assert_eq!(config.ai.max_retries, 7);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn apply_env_max_retries_keeps_value_on_parse_failure() {
    let mut config = AppConfig::default();
    config.ai.max_retries = 5;
    apply_env_max_retries(&mut config, Some("abc".to_string()));
    assert_eq!(config.ai.max_retries, 5);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn apply_env_max_retries_keeps_value_when_absent() {
    let mut config = AppConfig::default();
    config.ai.max_retries = 5;
    apply_env_max_retries(&mut config, None);
    assert_eq!(config.ai.max_retries, 5);
}

#[test]
fn debug_output_masks_secret_values() {
    let debug = format!("{:?}", config_with_secrets());

    assert!(!debug.contains("sk-dummy-do-not-leak"));
    assert!(!debug.contains("dummy-client-secret"));
    assert!(!debug.contains("dummy-refresh-token"));
    assert!(debug.contains(REDACTED_SECRET));
}

#[test]
fn debug_output_masks_extra_header_values() {
    let mut config = config_with_secrets();
    config.ai.openai.extra_headers.insert(
        "X-Dummy-Header".to_string(),
        "dummy-header-value-do-not-leak".to_string(),
    );
    let debug = format!("{:?}", config.ai.openai);

    assert!(
        !debug.contains("dummy-header-value-do-not-leak"),
        "leaked header value"
    );
    // キー名は残り、値だけが sentinel になる。
    assert!(debug.contains(&format!("\"X-Dummy-Header\": \"{REDACTED_SECRET}\"")));
}

#[test]
fn toml_round_trip_keeps_extra_headers() {
    let mut config = AppConfig::default();
    config.ai.openai.extra_headers.insert(
        "X-Dummy-Header".to_string(),
        "dummy-header-value".to_string(),
    );

    // Debug マスクは表現だけに影響し、シリアライズ値は変えない。
    let serialized = toml::to_string_pretty(&config).unwrap();
    let restored: AppConfig = toml::from_str(&serialized).unwrap();
    assert_eq!(
        restored.ai.openai.extra_headers,
        config.ai.openai.extra_headers
    );
}

#[test]
fn config_without_optional_secret_fields_still_deserializes() {
    let config = config_with_secrets();
    let serialized = toml::to_string_pretty(&config).unwrap();
    let mut value: toml::Value = toml::from_str(&serialized).unwrap();

    value
        .get_mut("ai")
        .and_then(|v| v.get_mut("openai"))
        .and_then(|v| v.as_table_mut())
        .expect("openai table")
        .remove("api_key");
    value
        .get_mut("storage")
        .and_then(|v| v.get_mut("google_drive"))
        .and_then(|v| v.as_table_mut())
        .expect("google_drive table")
        .remove("refresh_token");

    let stripped = toml::to_string(&value).unwrap();
    let restored: AppConfig = toml::from_str(&stripped).unwrap();

    assert!(restored.ai.openai.api_key.is_none());
    assert_eq!(restored.ai.openai.base_url, config.ai.openai.base_url);
    let drive = restored.storage.google_drive.unwrap();
    assert!(drive.refresh_token.is_none());
    assert_eq!(drive.client_secret, "dummy-client-secret");
}

/// atomic save のテスト。ProjectDirs を使わず一時ディレクトリに保存する。
#[cfg(not(target_arch = "wasm32"))]
mod atomic_save_tests {
    use super::*;
    use std::fs;
    use std::path::Path;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT_DIR_ID: AtomicUsize = AtomicUsize::new(0);

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new() -> Self {
            let id = NEXT_DIR_ID.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "openrustbooks-config-test-{}-{}",
                std::process::id(),
                id
            ));
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }

        fn config_file(&self) -> PathBuf {
            self.path.join("config.toml")
        }

        fn tmp_files(&self) -> Vec<PathBuf> {
            fs::read_dir(&self.path)
                .unwrap()
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| {
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| name.ends_with(".tmp"))
                })
                .collect()
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    /// 一時ファイル名が呼び出しごとに異なり、`<filename>.<pid>.<counter>.tmp`
    /// の形式になること（ADR-0188 の config 版）。
    #[test]
    fn config_tmp_paths_are_unique() {
        let config_file = Path::new("/tmp/openrustbooks-config-test/config.toml");
        let first = config_tmp_path(config_file);
        let second = config_tmp_path(config_file);

        assert_ne!(first, second, "並行保存で同じ一時名を使わない");
        assert_eq!(first.parent(), config_file.parent());
        let first_name = first.file_name().unwrap().to_string_lossy();
        let second_name = second.file_name().unwrap().to_string_lossy();
        assert!(first_name.starts_with("config.toml."), "{first_name}");
        assert!(
            first_name.contains(&format!(".{}.", std::process::id())),
            "{first_name}"
        );
        assert!(first_name.ends_with(".tmp"), "{first_name}");
        assert!(second_name.starts_with("config.toml."), "{second_name}");
        assert!(second_name.ends_with(".tmp"), "{second_name}");
    }

    #[cfg(unix)]
    #[test]
    fn write_private_new_creates_0600_file() {
        use std::os::unix::fs::PermissionsExt;

        let dir = TempDir::new();
        let path = dir.path.join("fresh.tmp");
        write_private_new(&path, b"payload").unwrap();

        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(fs::read(&path).unwrap(), b"payload");
    }

    /// 既存の一時ファイルは create_new で上書きしないこと。
    #[test]
    fn write_private_new_does_not_overwrite_existing_file() {
        let dir = TempDir::new();
        let path = dir.path.join("occupied.tmp");
        fs::write(&path, b"original").unwrap();

        let error = write_private_new(&path, b"replacement").unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&path).unwrap(), b"original");
    }

    #[test]
    fn save_to_dir_writes_config_and_leaves_no_tmp() {
        let dir = TempDir::new();
        let config = AppConfig::default();

        config.save_to_dir(&dir.path).unwrap();

        let expected = toml::to_string_pretty(&config).unwrap();
        assert_eq!(fs::read_to_string(dir.config_file()).unwrap(), expected);
        assert!(
            dir.tmp_files().is_empty(),
            "保存後に一時ファイルが残っている: {:?}",
            dir.tmp_files()
        );
    }

    /// 既存 config.toml が新しい内容で置換されること。Unix では
    /// 一時ファイルの 0600 が rename 後も引き継がれることも確認する。
    #[test]
    fn save_to_dir_replaces_existing_config() {
        let dir = TempDir::new();
        fs::write(dir.config_file(), b"stale contents").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(dir.config_file(), fs::Permissions::from_mode(0o644)).unwrap();
        }

        let mut config = AppConfig::default();
        config.general.language = "en".to_string();
        config.save_to_dir(&dir.path).unwrap();

        let expected = toml::to_string_pretty(&config).unwrap();
        assert_eq!(fs::read_to_string(dir.config_file()).unwrap(), expected);
        assert!(dir.tmp_files().is_empty());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(dir.config_file())
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600, "rename 後も owner-only 権限が維持される");
        }
    }

    /// rename 失敗時に一時ファイルが best-effort で削除されること。
    #[test]
    fn failed_rename_removes_tmp_file() {
        let dir = TempDir::new();
        // rename 先をディレクトリにして確実に失敗させる。
        fs::create_dir(dir.config_file()).unwrap();

        assert!(AppConfig::default().save_to_dir(&dir.path).is_err());
        assert!(
            dir.tmp_files().is_empty(),
            "失敗時に一時ファイルが残っている: {:?}",
            dir.tmp_files()
        );
    }

    /// 同じディレクトリへの並行保存でも内容が混ざらず、一時ファイルが残らないこと。
    #[test]
    fn concurrent_saves_leave_no_tmp_and_keep_one_full_content() {
        let dir = TempDir::new();
        let mut config_a = AppConfig::default();
        config_a.general.language = "ja".to_string();
        let mut config_b = AppConfig::default();
        config_b.general.language = "en".to_string();

        std::thread::scope(|scope| {
            let a = scope.spawn(|| config_a.save_to_dir(&dir.path).unwrap());
            let b = scope.spawn(|| config_b.save_to_dir(&dir.path).unwrap());
            a.join().unwrap();
            b.join().unwrap();
        });

        let saved = fs::read_to_string(dir.config_file()).unwrap();
        let expected_a = toml::to_string_pretty(&config_a).unwrap();
        let expected_b = toml::to_string_pretty(&config_b).unwrap();
        assert!(
            saved == expected_a || saved == expected_b,
            "途中状態が混ざらないこと"
        );
        assert!(dir.tmp_files().is_empty());
    }
}

/// 不良 config.toml の退避ヘルパ（R2-ER01）。
#[cfg(not(target_arch = "wasm32"))]
mod backup_tests {
    use super::*;
    use std::fs;

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "openrustbooks-backup-test-{}-{label}",
                std::process::id()
            ));
            // 前回の失敗実行が残していても衝突しないよう、まず消してから作る。
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn backup_moves_original_and_uses_failed_suffix() {
        let dir = TempDir::new("moves-original");
        let config_file = dir.path.join("config.toml");
        // シークレットを含む想定の不良ファイル。退避後も内容が保たれること。
        let original = b"[ai.openai]\napi_key = \"sk-do-not-log\"\n";
        fs::write(&config_file, original).unwrap();

        let backup = backup_failed_config(&config_file)
            .unwrap()
            .expect("元ファイルがあるので退避先が返ること");

        assert!(!config_file.exists(), "元ファイルは残らないこと");
        assert!(backup.exists(), "退避先が存在すること");
        assert_eq!(fs::read(&backup).unwrap(), original, "内容が保持されること");
        let name = backup.file_name().unwrap().to_string_lossy();
        assert!(name.starts_with("config.toml.failed-"), "{name}");
        assert_eq!(backup.parent(), Some(dir.path.as_path()));
    }

    #[test]
    fn backup_is_noop_when_original_is_absent() {
        let dir = TempDir::new("absent");
        let config_file = dir.path.join("config.toml");

        assert!(backup_failed_config(&config_file).unwrap().is_none());
        assert_eq!(
            fs::read_dir(&dir.path).unwrap().count(),
            0,
            "退避先も作られないこと"
        );
    }

    #[test]
    fn backup_names_do_not_collide() {
        let dir = TempDir::new("collision");
        let first = dir.path.join("config.toml");
        let second = dir.path.join("config.toml");
        fs::write(&first, b"one").unwrap();

        let first_backup = backup_failed_config(&first).unwrap().unwrap();
        fs::write(&second, b"two").unwrap();
        let second_backup = backup_failed_config(&second).unwrap().unwrap();

        assert_ne!(
            first_backup, second_backup,
            "連続呼び出しでも別名になること"
        );
        assert_eq!(fs::read(&first_backup).unwrap(), b"one");
        assert_eq!(fs::read(&second_backup).unwrap(), b"two");
    }

    #[test]
    fn config_path_helpers_point_to_same_file() {
        let dir = config_dir_path().expect("native では config ディレクトリが解決できる");
        let file = config_file_path().expect("native では config ファイルが解決できる");
        assert_eq!(file, dir.join("config.toml"));
    }

    #[test]
    fn config_dir_override_takes_precedence() {
        let synthetic = PathBuf::from("/tmp/openrustbooks-config-override-test");
        assert_eq!(
            resolve_config_dir_path(Some(synthetic.clone())),
            Some(synthetic)
        );
        assert!(resolve_config_dir_path(None).is_some());
    }

    /// 退避先は元ファイルが 0644 でも 0600 に締められること（R4 high）。
    #[cfg(unix)]
    #[test]
    fn backup_restricts_permissions_to_owner_only() {
        use std::os::unix::fs::PermissionsExt;

        let dir = TempDir::new("permissions");
        let config_file = dir.path.join("config.toml");
        fs::write(&config_file, b"[general]\nlanguage = \"ja\"\n").unwrap();
        fs::set_permissions(&config_file, fs::Permissions::from_mode(0o644)).unwrap();

        let backup = backup_failed_config(&config_file).unwrap().unwrap();
        let mode = fs::metadata(&backup).unwrap().permissions().mode() & 0o777;

        assert_eq!(mode, 0o600, "退避先は owner-only であること");
        assert!(!config_file.exists());
    }

    /// `set_permissions` が失敗した場合に、元ファイルが元の場所へ戻り、
    /// 元ファイルへ 0600 が適用され、退避先が残らないこと（第2cycle R2-RC01 / R6）。
    ///
    /// 実環境で chmod を失敗させるには他人所有ファイルや特権が必要で CI では
    /// 再現しにくいため、注入口から失敗を模す（unsafe / 新規依存なし）。
    #[cfg(unix)]
    #[test]
    fn backup_rolls_back_when_permission_setup_fails() {
        use std::cell::Cell;
        use std::os::unix::fs::PermissionsExt;

        let dir = TempDir::new("rollback");
        let config_file = dir.path.join("config.toml");
        let original = b"[ai.openai]\napi_key = \"sk-do-not-log\"\n";
        fs::write(&config_file, original).unwrap();
        let calls = Cell::new(0);

        let result = backup_failed_config_with(
            &config_file,
            |path| {
                calls.set(calls.get() + 1);
                if path == config_file {
                    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
                } else {
                    Err(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        "simulated set_permissions failure",
                    ))
                }
            },
            |backup, original| fs::rename(backup, original),
        );

        let error = result.expect_err("権限設定失敗は fail-closed で Err になること");
        let message = error.to_string();
        assert_eq!(
            error.code(),
            "CONFIG_STORAGE",
            "固定の storage エラーであること"
        );
        assert!(
            !message.contains("config.toml"),
            "パスを出さないこと: {message}"
        );
        assert!(
            !message.contains("sk-do-not-log"),
            "設定値を出さないこと: {message}"
        );
        assert_eq!(calls.get(), 2, "退避先と元ファイルの両方へ適用を試みること");
        assert_eq!(
            fs::read(&config_file).unwrap(),
            original,
            "元ファイルが元の場所へ戻ること"
        );
        let mode = fs::metadata(&config_file).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "元ファイルにも owner-only が適用されること");
        assert_eq!(
            fs::read_dir(&dir.path).unwrap().count(),
            1,
            "退避先が残らないこと"
        );
    }

    /// ロールバックも失敗した場合、退避先を残したまま固定文言の storage
    /// エラーを返すこと（core::io の既存パターンに合わせ退避データを削除しない）。
    #[cfg(unix)]
    #[test]
    fn backup_returns_fixed_error_when_rollback_fails() {
        let dir = TempDir::new("rollback-fails");
        let config_file = dir.path.join("config.toml");
        let original = b"secret contents";
        fs::write(&config_file, original).unwrap();

        let result = backup_failed_config_with(
            &config_file,
            |_| {
                Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "simulated set_permissions failure",
                ))
            },
            |_, _| {
                Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "simulated rollback failure",
                ))
            },
        );

        let error = result.expect_err("ロールバック失敗も fail-closed で Err になること");
        let message = error.to_string();
        assert_eq!(error.code(), "CONFIG_STORAGE");
        assert!(!message.contains("config.toml"));
        assert!(!message.contains("secret contents"));
        assert_eq!(
            fs::read_dir(&dir.path).unwrap().count(),
            1,
            "退避先は残ること"
        );
        let backup = fs::read_dir(&dir.path)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert_eq!(
            fs::read(&backup).unwrap(),
            original,
            "退避内容が保持されること"
        );
    }

    /// 元ファイルへの 0600 適用も失敗した場合、元ファイルは保持され、
    /// 固定文言で報告されること。
    #[cfg(unix)]
    #[test]
    fn backup_keeps_original_when_restoring_permissions_fails() {
        let dir = TempDir::new("reperm-fails");
        let config_file = dir.path.join("config.toml");
        let original = b"[ai.openai]\napi_key = \"sk-do-not-log\"\n";
        fs::write(&config_file, original).unwrap();

        let result = backup_failed_config_with(
            &config_file,
            |_| {
                Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "simulated set_permissions failure",
                ))
            },
            |backup, original| fs::rename(backup, original),
        );

        let error = result.expect_err("権限設定失敗は fail-closed で Err になること");
        let message = error.to_string();
        assert_eq!(error.code(), "CONFIG_STORAGE");
        assert!(!message.contains("config.toml"));
        assert!(!message.contains("sk-do-not-log"));
        assert_eq!(
            fs::read(&config_file).unwrap(),
            original,
            "元ファイルが保持されること"
        );
        assert_eq!(
            fs::read_dir(&dir.path).unwrap().count(),
            1,
            "退避先が残らないこと"
        );
    }

    /// `AppConfig::load()` と同じ Figment 経路で、不正 TOML がエラーになることを固定。
    /// これが退避・保存拒否のトリガー（受け入れ条件）の根拠。
    #[test]
    fn invalid_toml_file_fails_the_load_path() {
        use figment::{
            Figment,
            providers::{Format, Serialized, Toml},
        };

        let dir = TempDir::new("invalid-toml");
        let config_file = dir.path.join("config.toml");
        fs::write(&config_file, b"[ai\nthis is not valid toml =").unwrap();

        let result = Figment::new()
            .merge(Serialized::defaults(AppConfig::default()))
            .merge(Toml::file(&config_file))
            .extract::<AppConfig>();

        assert!(result.is_err(), "不正 TOML は load 経路でエラーになること");
    }

    #[test]
    fn validate_config_file_handles_missing_regular_oversized_and_special_files() {
        let dir = TempDir::new("validate-config-file");
        let missing = dir.path.join("missing.toml");
        assert!(!validate_config_file(&missing).unwrap());

        let regular = dir.path.join("config.toml");
        fs::write(&regular, b"[general]\n").unwrap();
        assert!(validate_config_file(&regular).unwrap());

        let subdir = dir.path.join("subdir");
        fs::create_dir(&subdir).unwrap();
        assert!(matches!(
            validate_config_file(&subdir),
            Err(crate::CoreError::Validation(_))
        ));

        let oversized = dir.path.join("huge.toml");
        let file = fs::File::create(&oversized).unwrap();
        file.set_len(MAX_CONFIG_FILE_BYTES + 1).unwrap();
        assert!(matches!(
            validate_config_file(&oversized),
            Err(crate::CoreError::Validation(_))
        ));

        #[cfg(unix)]
        {
            let fifo = dir.path.join("config.fifo");
            if let Ok(status) = std::process::Command::new("mkfifo").arg(&fifo).status()
                && status.success()
            {
                assert!(matches!(
                    validate_config_file(&fifo),
                    Err(crate::CoreError::Validation(_))
                ));
            }
        }
    }
}
