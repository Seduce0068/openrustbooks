use super::*;
use openrustbooks_core::config::LocalRootConfig;

/// API キー以外の設定（含む DTO 外フィールド）が不変であること。
#[test]
fn config_with_api_key_replaces_only_the_key() {
    let current = config_with_dead_values();
    let updated = config_with_api_key(&current, "sk-replacement-for-tests".to_string());

    let mut expected = serde_json::to_value(&current).unwrap();
    expected["ai"]["openai"]["api_key"] = serde_json::json!("sk-replacement-for-tests");
    assert_eq!(serde_json::to_value(&updated).unwrap(), expected);
}

/// 空文字は未設定として扱い、変更検知に反映されること。
#[test]
fn config_with_api_key_treats_empty_as_unset() {
    let current = config_with_secrets();
    let updated = config_with_api_key(&current, String::new());

    assert!(updated.ai.openai.api_key.is_none());
    assert!(ai_or_lint_changed(&current, &updated));
}

/// 返却 view に秘密値が出ないこと（value は has_api_key フラグのみ）。
#[test]
fn set_api_key_result_view_never_exposes_the_value() {
    let current = config_with_secrets();
    let config = config_with_api_key(&current, "sk-do-not-expose-in-view".to_string());
    let json = serde_json::to_string(&ConfigView::from_state(&config, 3)).unwrap();

    assert!(!json.contains("sk-do-not-expose-in-view"));
    assert!(json.contains("\"has_api_key\":true"));
    assert!(json.contains("\"revision\":3"));
}

#[test]
fn config_view_exposes_revision_for_cas_retry() {
    let view = ConfigView::from_state(&AppConfig::default(), 7);
    let json = serde_json::to_value(&view).unwrap();
    assert_eq!(json["revision"], 7);
}

/// ConfigView の JSON キー集合が web 側 DTO と同じであることを desktop 側でも検証する。
/// フィールド名の追加・削除・改名はシェルゲートとこの test の両方で検出される。
#[test]
fn config_view_json_key_set_matches_web_dto_contract() {
    use std::collections::BTreeSet;

    fn assert_keys(value: &serde_json::Value, expected: &[&str]) {
        let actual: BTreeSet<&str> = value
            .as_object()
            .expect("DTO は JSON オブジェクトであること")
            .keys()
            .map(String::as_str)
            .collect();
        let expected: BTreeSet<&str> = expected.iter().copied().collect();
        assert_eq!(actual, expected);
    }

    let mut config = AppConfig::default();
    config.storage.local_roots.push(LocalRootConfig {
        id: "root-1".to_string(),
        name: "library".to_string(),
        path: PathBuf::from("/dummy/path"),
        read_only: true,
        watch: false,
    });
    let json = serde_json::to_value(ConfigView::from_state(&config, 1)).unwrap();

    assert_keys(
        &json,
        &[
            "revision", "general", "ai", "lint", "storage", "editor", "reader",
        ],
    );
    assert_keys(
        &json["general"],
        &["language", "theme", "check_updates", "log_level"],
    );
    assert_keys(
        &json["ai"],
        &[
            "enabled",
            "default_provider",
            "openai",
            "ollama",
            "max_tokens_per_request",
            "timeout_secs",
            "streaming",
        ],
    );
    assert_keys(
        &json["ai"]["openai"],
        &["base_url", "has_api_key", "model", "organization"],
    );
    assert_keys(&json["ai"]["ollama"], &["base_url", "model"]);
    assert_keys(
        &json["lint"],
        &[
            "enabled",
            "enable_rules",
            "disable_rules",
            "auto_fix",
            "warnings_as_errors",
        ],
    );
    assert_keys(&json["storage"], &["local_roots", "google_drive"]);
    assert_keys(
        &json["storage"]["local_roots"][0],
        &["id", "name", "read_only"],
    );
    assert_keys(
        &json["editor"],
        &[
            "font_family",
            "font_size",
            "line_height",
            "tab_size",
            "insert_spaces",
            "line_numbers",
            "word_wrap",
            "minimap",
            "vim_mode",
            "match_brackets",
            "auto_close_brackets",
            "indent_with_tabs",
        ],
    );
    assert_keys(
        &json["reader"],
        &[
            "font_family",
            "font_size",
            "line_height",
            "theme",
            "column_width",
            "scroll_mode",
            "hyphenation",
            "vertical_writing",
            "show_page_numbers",
            "remember_position",
        ],
    );
}

#[test]
fn config_patch_requires_expected_and_ignores_revision_from_view_json() {
    let current = AppConfig::default();
    let mut json = serde_json::to_value(ConfigView::from_state(&current, 9)).unwrap();

    // ConfigView.revision は expected ではないため、そのままでは必須フィールド不足。
    let missing = serde_json::from_value::<ConfigPatch>(json.clone());
    assert!(missing.is_err(), "expected が欠けた DTO は拒否されること");

    // expected を明示すれば revision は extra フィールドとして無視される。
    json.as_object_mut()
        .unwrap()
        .insert("expected".to_string(), serde_json::json!(9));
    let patch: ConfigPatch = serde_json::from_value(json).unwrap();
    assert_eq!(patch.expected, 9);
    let merged = merge_secrets(&current, &patch.apply_to(&current));
    assert_eq!(
        serde_json::to_value(&merged).unwrap(),
        serde_json::to_value(&current).unwrap()
    );
}

#[test]
fn ai_or_lint_changed_detects_ai_updates() {
    let current = AppConfig::default();

    let mut enabled = current.clone();
    enabled.ai.enabled = true;
    assert!(ai_or_lint_changed(&current, &enabled));

    let mut provider = current.clone();
    provider.ai.default_provider = "ollama".to_string();
    assert!(ai_or_lint_changed(&current, &provider));
}

#[cfg(test)]
fn ai_or_lint_changed(current: &AppConfig, merged: &AppConfig) -> bool {
    json_differs(&current.ai, &merged.ai) || json_differs(&current.lint, &merged.lint)
}

#[test]
fn ai_changed_ignores_lint_only_updates() {
    let current = AppConfig::default();
    let mut lint_only = current.clone();
    lint_only.lint.warnings_as_errors = !current.lint.warnings_as_errors;
    assert!(!ai_changed(&current, &lint_only));
    assert!(ai_or_lint_changed(&current, &lint_only));

    let mut ai_updated = current.clone();
    ai_updated.ai.enabled = !current.ai.enabled;
    assert!(ai_changed(&current, &ai_updated));
}

#[test]
fn ai_or_lint_changed_detects_lint_updates() {
    let current = AppConfig::default();

    let mut toggled = current.clone();
    toggled.lint.enabled = false;
    assert!(ai_or_lint_changed(&current, &toggled));

    let mut rules = current.clone();
    rules.lint.disable_rules.push("MD999".to_string());
    assert!(ai_or_lint_changed(&current, &rules));
}

#[test]
fn ai_or_lint_changed_ignores_other_sections() {
    let current = AppConfig::default();
    let mut merged = current.clone();
    merged.general.theme = "dark".to_string();
    merged.editor.font_size = 20.0;
    merged.reader.theme = "sepia".to_string();
    merged.storage.max_recent = 42;

    assert!(!ai_or_lint_changed(&current, &merged));
    assert!(!ai_or_lint_changed(&current, &current));
}

#[test]
fn config_view_json_hides_secret_fields_and_values() {
    let view = ConfigView::from(&config_with_secrets());
    let json = serde_json::to_string(&view).unwrap();

    // Match JSON object keys, not substrings of the `has_*` flags.
    for forbidden in ["\"api_key\"", "\"client_secret\"", "\"refresh_token\""] {
        assert!(!json.contains(forbidden), "leaked field name: {forbidden}");
    }
    for secret in [
        "sk-dummy-do-not-leak",
        "dummy-client-secret",
        "dummy-refresh-token",
    ] {
        assert!(!json.contains(secret), "leaked secret value: {secret}");
    }

    assert!(json.contains("\"has_api_key\":true"));
    assert!(json.contains("\"has_client_secret\":true"));
    assert!(json.contains("\"has_refresh_token\":true"));
}

#[test]
fn config_view_json_hides_extra_headers() {
    let mut config = config_with_secrets();
    config.ai.openai.extra_headers.insert(
        "X-Dummy-Header".to_string(),
        "dummy-header-value-do-not-leak".to_string(),
    );
    let json = serde_json::to_string(&ConfigView::from(&config)).unwrap();

    // DTO にフィールドも値も出ないこと。
    assert!(!json.contains("\"extra_headers\""), "leaked field name");
    assert!(
        !json.contains("dummy-header-value-do-not-leak"),
        "leaked header value"
    );
}

#[test]
fn config_view_reports_unset_secrets_as_false() {
    let view = ConfigView::from(&AppConfig::default());
    let json = serde_json::to_string(&view).unwrap();

    assert!(json.contains("\"has_api_key\":false"));
    assert!(json.contains("\"google_drive\":null"));
}

#[test]
fn ai_config_view_json_excludes_max_retries() {
    let mut config = AppConfig::default();
    config.ai.max_retries = 5;
    let json = serde_json::to_value(AiConfigView::from(&config.ai)).unwrap();

    // max_retries は DTO に出さない（JS 往復で消えるため現在値は merge_secrets で保持）。
    assert!(json.get("max_retries").is_none());
}

#[test]
fn config_view_json_hides_path_bearing_fields() {
    let json = serde_json::to_string(&ConfigView::from(&config_with_paths())).unwrap();

    let value: serde_json::Value = serde_json::from_str(&json).unwrap();
    let mut keys = Vec::new();
    collect_json_keys(&value, &mut keys);
    for forbidden in [
        "data_dir",
        "cache_dir",
        "config_file",
        "rule_config",
        "recent_paths",
        "path",
        "options",
        "model_overrides",
    ] {
        assert!(
            !keys.iter().any(|key| key == forbidden),
            "leaked field name as key: {forbidden}"
        );
        assert!(
            !json.contains(&format!("\"{forbidden}\"")),
            "leaked field name in JSON: {forbidden}"
        );
    }

    for secret in [
        "/secret/data-dir",
        "/secret/cache-dir",
        "/secret/lint.toml",
        "/secret/recent/book.epub",
        "/secret/root-a",
        "/secret/root-b",
        "rule-secret-value",
        "ollama-secret-value",
        "override-secret-value",
    ] {
        assert!(!json.contains(secret), "leaked value: {secret}");
    }
}

#[test]
fn config_view_keeps_non_path_fields() {
    let json = serde_json::to_string(&ConfigView::from(&config_with_paths())).unwrap();

    for kept in [
        "\"language\"",
        "\"theme\"",
        "\"check_updates\"",
        "\"log_level\"",
        "\"enable_rules\"",
        "\"disable_rules\"",
        "\"auto_fix\"",
        "\"warnings_as_errors\"",
        "\"id\"",
        "\"name\"",
        "\"read_only\"",
        "\"model\"",
    ] {
        assert!(json.contains(kept), "missing field: {kept}");
    }
}

/// ADR-0304 の死設定 9 件と prefer_local（未配線）が ConfigView の JSON に
/// 一切出ないこと。
#[test]
fn config_view_json_excludes_dead_fields() {
    let json = serde_json::to_string(&ConfigView::from(&config_with_dead_values())).unwrap();
    let value: serde_json::Value = serde_json::from_str(&json).unwrap();
    let mut keys = Vec::new();
    collect_json_keys(&value, &mut keys);

    for forbidden in [
        "telemetry",
        "max_tokens_per_month",
        "prefer_local",
        "keep_alive_minutes",
        "model_overrides",
        "config_file",
        "default_backend",
        "max_recent",
        "auto_save_delay",
        "watch",
    ] {
        assert!(
            !keys.iter().any(|key| key == forbidden),
            "leaked dead field in ConfigView: {forbidden}"
        );
    }
}

/// prefer_local は未配線の死設定。ConfigView の JSON にキーとして現れないこと。
#[test]
fn config_view_json_excludes_prefer_local() {
    let json = serde_json::to_string(&ConfigView::from(&config_with_dead_values())).unwrap();
    assert!(
        !json.contains("prefer_local"),
        "ConfigView に prefer_local が露出しています"
    );
    let value: serde_json::Value = serde_json::from_str(&json).unwrap();
    let mut keys = Vec::new();
    collect_json_keys(&value, &mut keys);
    assert!(!keys.iter().any(|key| key == "prefer_local"));
}

/// ADR-0304: DTO 往復で dead 値がプレースホルダ化されても、
/// merge_secrets() が config.toml から読んだ現在値を復元し、
/// 保存される AppConfig の値が変わらないこと。
#[test]
fn config_patch_round_trip_preserves_dead_config_values() {
    let current = config_with_dead_values();
    let mut json = serde_json::to_value(ConfigView::from(&current)).unwrap();
    json.as_object_mut()
        .unwrap()
        .insert("expected".to_string(), serde_json::json!(0));
    let patch: ConfigPatch = serde_json::from_value(json).unwrap();

    let applied = patch.apply_to(&current);
    // apply_to 単体では dead 値がプレースホルダ／既定値になる。
    assert!(!applied.general.telemetry);
    assert_eq!(applied.ai.max_tokens_per_month, None);
    assert!(!applied.ai.prefer_local);
    assert_eq!(applied.ai.ollama.keep_alive_minutes, 0);
    assert!(applied.ai.model_overrides.is_empty());
    assert!(applied.lint.config_file.is_none());
    assert!(applied.storage.default_backend.is_empty());
    assert_eq!(applied.storage.max_recent, 0);
    assert_eq!(applied.editor.auto_save_delay, 0);
    for root in &applied.storage.local_roots {
        assert!(!root.watch);
    }

    let merged = merge_secrets(&current, &applied);
    // prefer_local を含む config.toml の現在値が復元されていること。
    assert!(merged.ai.prefer_local);
    // config.toml へ保存される値（AppConfig の serde 表現）が不変であること。
    assert_eq!(
        serde_json::to_value(&merged).unwrap(),
        serde_json::to_value(&current).unwrap()
    );
}

#[test]
fn config_patch_apply_to_emits_placeholders_for_hidden_fields() {
    let current = config_with_paths();
    let applied = ConfigPatch::from((&current, 0)).apply_to(&current);

    // DTO 外のフィールドはすべてプレースホルダ／既定値になる。
    assert!(!applied.general.telemetry);
    assert_eq!(applied.ai.max_tokens_per_month, None);
    assert!(!applied.ai.prefer_local);
    assert_eq!(applied.ai.ollama.keep_alive_minutes, 0);
    assert!(applied.storage.default_backend.is_empty());
    assert_eq!(applied.storage.max_recent, 0);
    assert_eq!(applied.editor.auto_save_delay, 0);
    assert!(applied.general.data_dir.is_none());
    assert!(applied.general.cache_dir.is_none());
    assert_eq!(applied.ai.max_retries, 0);
    assert!(applied.ai.model_overrides.is_empty());
    assert!(applied.ai.openai.api_key.is_none());
    assert!(applied.ai.openai.extra_headers.is_empty());
    assert!(applied.ai.ollama.options.is_empty());
    assert!(applied.lint.config_file.is_none());
    assert!(applied.lint.rule_config.is_empty());
    assert!(applied.storage.recent_paths.is_empty());
    for root in &applied.storage.local_roots {
        assert!(root.path.as_os_str().is_empty());
        assert!(!root.watch);
    }
    let drive = applied.storage.google_drive.as_ref().unwrap();
    assert!(drive.client_secret.is_empty());
    assert!(drive.refresh_token.is_none());
}

#[test]
fn config_patch_preserves_hidden_fields() {
    let current = config_with_paths();
    // apply_to は DTO 外を空にし、merge_secrets() が現在値を復元する。
    let applied = ConfigPatch::from((&current, 0)).apply_to(&current);
    let merged = merge_secrets(&current, &applied);

    // apply_to 単体では隠しフィールドが空／既定値になること。
    assert!(applied.general.data_dir.is_none());
    assert!(applied.ai.openai.api_key.is_none());
    assert!(applied.ai.model_overrides.is_empty());

    // update_config_patch 経路ではパス系 / secret 系 / マップ系が現在値のまま。
    assert_eq!(merged.general.data_dir, current.general.data_dir);
    assert_eq!(merged.general.cache_dir, current.general.cache_dir);
    assert_eq!(merged.lint.config_file, current.lint.config_file);
    assert_eq!(merged.lint.rule_config, current.lint.rule_config);
    assert_eq!(merged.storage.recent_paths, current.storage.recent_paths);
    assert_eq!(merged.ai.ollama.options, current.ai.ollama.options);
    assert_eq!(merged.ai.model_overrides, current.ai.model_overrides);
    assert_eq!(merged.ai.max_retries, current.ai.max_retries);
    assert_eq!(merged.ai.openai.api_key, current.ai.openai.api_key);
    assert_eq!(
        merged.ai.openai.extra_headers,
        current.ai.openai.extra_headers
    );
    let drive = merged.storage.google_drive.as_ref().unwrap();
    let current_drive = current.storage.google_drive.as_ref().unwrap();
    assert_eq!(drive.client_secret, current_drive.client_secret);
    assert_eq!(drive.refresh_token, current_drive.refresh_token);
    for (actual, expected) in merged
        .storage
        .local_roots
        .iter()
        .zip(&current.storage.local_roots)
    {
        assert_eq!(actual.path, expected.path);
    }
}

#[test]
fn config_patch_updates_public_fields() {
    let current = config_with_paths();
    let mut patch = ConfigPatch::from((&current, 0));
    patch.ai.enabled = true;
    patch.lint.enabled = false;
    patch.general.theme = "dark".to_string();
    patch.editor.font_size = 20.0;
    patch.reader.theme = "sepia".to_string();

    let merged = merge_secrets(&current, &patch.apply_to(&current));

    assert!(merged.ai.enabled);
    assert!(!merged.lint.enabled);
    // ADR-0277 / ADR-0304: general.theme の JS 書き換えは現在値へ復元される。
    assert_eq!(merged.general.theme, current.general.theme);
    assert_eq!(merged.editor.font_size, 20.0);
    assert_eq!(merged.reader.theme, "sepia");
    // 公開フィールドを変えても merge_secrets() で隠しフィールドは維持される。
    assert_eq!(merged.ai.openai.api_key, current.ai.openai.api_key);
    assert_eq!(merged.general.data_dir, current.general.data_dir);
    assert_eq!(
        merged.storage.local_roots[0].path,
        current.storage.local_roots[0].path
    );
}

#[test]
fn config_patch_from_view_json_restores_paths_by_id() {
    let current = config_with_paths();
    // Web が get_config の DTO に expected を添えて送り返すケースを模擬する。
    let mut json = serde_json::to_value(ConfigView::from(&current)).unwrap();
    json.as_object_mut()
        .unwrap()
        .insert("expected".to_string(), serde_json::json!(0));
    let mut patch: ConfigPatch = serde_json::from_value(json).unwrap();
    patch.storage.local_roots.push(LocalRootView {
        id: "root-new".to_string(),
        name: "New".to_string(),
        read_only: false,
    });
    patch.storage.local_roots.push(LocalRootView {
        id: String::new(),
        name: "NoId".to_string(),
        read_only: false,
    });

    let merged = merge_secrets(&current, &patch.apply_to(&current));

    assert_eq!(merged.ai.openai.api_key, current.ai.openai.api_key);
    assert_eq!(merged.general.data_dir, current.general.data_dir);
    assert_eq!(merged.storage.recent_paths, current.storage.recent_paths);
    assert_eq!(
        merged.storage.local_roots[0].path,
        PathBuf::from("/secret/root-a")
    );
    assert_eq!(
        merged.storage.local_roots[1].path,
        PathBuf::from("/secret/root-b")
    );
    // 不一致 / 空 id の新規ルートは incoming（空）のまま残る。
    assert!(merged.storage.local_roots[2].path.as_os_str().is_empty());
    assert!(merged.storage.local_roots[3].path.as_os_str().is_empty());
}

#[test]
fn config_patch_apply_to_leaves_local_root_paths_empty() {
    let current = config_with_paths();
    let patch = ConfigPatch::from((&current, 0));

    let applied = patch.apply_to(&current);

    // 既存 id でも apply_to は空 path を返す。復元は merge_secrets() の責務。
    for root in &applied.storage.local_roots {
        assert!(root.path.as_os_str().is_empty());
    }
    let merged = merge_secrets(&current, &applied);
    assert_eq!(
        merged.storage.local_roots[0].path,
        PathBuf::from("/secret/root-a")
    );
}
