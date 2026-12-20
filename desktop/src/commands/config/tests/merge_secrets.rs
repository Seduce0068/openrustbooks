use super::*;
use openrustbooks_core::config::{GoogleDriveConfig, LocalRootConfig};

#[test]
fn merge_secrets_preserves_max_retries() {
    let mut current = AppConfig::default();
    current.ai.max_retries = 5;
    let mut incoming = current.clone();
    incoming.ai.max_retries = 3;

    let merged = merge_secrets(&current, &incoming);

    // incoming が 3 でも current の 5 を保持すること。
    assert_eq!(merged.ai.max_retries, 5);
}

#[test]
fn merge_secrets_preserves_check_updates_value() {
    // ADR-0222 / ADR-0277: updater 未実装の死設定。UI は固定表示だが DTO 往復で
    // 値が届くため、JS が false へ書き換えても current の true を保持すること。
    let mut current = AppConfig::default();
    current.general.check_updates = true;
    let mut incoming = current.clone();
    incoming.general.check_updates = false;

    let merged = merge_secrets(&current, &incoming);

    assert!(merged.general.check_updates);
}

#[test]
fn merge_secrets_ignores_js_general_dead_setting_rewrites() {
    // ADR-0277 / ADR-0304: language / theme / log_level は DTO を往復するが
    // 表示・ログへ未配線。JS が値を書き換えても config.toml の現在値を保持する。
    let mut current = AppConfig::default();
    current.general.language = "en".to_string();
    current.general.theme = "light".to_string();
    current.general.log_level = "warn".to_string();

    let mut incoming = current.clone();
    incoming.general.language = "ja".to_string();
    incoming.general.theme = "dark".to_string();
    incoming.general.log_level = "trace".to_string();

    let merged = merge_secrets(&current, &incoming);

    assert_eq!(merged.general.language, "en");
    assert_eq!(merged.general.theme, "light");
    assert_eq!(merged.general.log_level, "warn");
}

#[test]
fn merge_secrets_restores_placeholder_values() {
    let current = config_with_secrets();
    let mut incoming = current.clone();
    incoming.ai.openai.api_key = Some(REDACTED_SECRET.to_string());
    let drive = incoming.storage.google_drive.as_mut().unwrap();
    drive.client_secret.clear();
    drive.refresh_token = Some(String::new());

    let merged = merge_secrets(&current, &incoming);

    assert_eq!(
        merged.ai.openai.api_key.as_deref(),
        Some("sk-dummy-do-not-leak")
    );
    let drive = merged.storage.google_drive.unwrap();
    assert_eq!(drive.client_secret, "dummy-client-secret");
    assert_eq!(drive.refresh_token.as_deref(), Some("dummy-refresh-token"));
}

#[test]
fn merge_secrets_preserves_extra_headers() {
    let mut current = config_with_secrets();
    current.ai.openai.extra_headers.insert(
        "X-Dummy-Header".to_string(),
        "dummy-header-value-do-not-leak".to_string(),
    );

    // GUI の往復では headers が空になるため、現在値が消えてはいけない。
    let empty_incoming = AppConfig::default();
    let merged = merge_secrets(&current, &empty_incoming);
    assert_eq!(
        merged.ai.openai.extra_headers,
        current.ai.openai.extra_headers
    );

    // マスク sentinel が返ってきた場合も実値を維持する。
    let mut masked = current.clone();
    masked
        .ai
        .openai
        .extra_headers
        .insert("X-Dummy-Header".to_string(), REDACTED_SECRET.to_string());
    let merged = merge_secrets(&current, &masked);
    assert_eq!(
        merged.ai.openai.extra_headers,
        current.ai.openai.extra_headers
    );
}

#[test]
fn merge_secrets_replaces_unmasked_extra_headers() {
    let mut current = config_with_secrets();
    current
        .ai
        .openai
        .extra_headers
        .insert("X-Old".to_string(), "old-value".to_string());
    let mut incoming = current.clone();
    incoming.ai.openai.extra_headers.clear();
    incoming
        .ai
        .openai
        .extra_headers
        .insert("X-New".to_string(), "new-value".to_string());

    let merged = merge_secrets(&current, &incoming);

    assert_eq!(
        merged.ai.openai.extra_headers,
        incoming.ai.openai.extra_headers
    );
}

/// `update_config` 相当の正規化＋マージで、JS が DTO 外に注入した値が保存されないこと。
#[test]
fn update_config_normalization_drops_js_injected_hidden_fields() {
    let mut current = config_with_paths();
    current.ai.openai.extra_headers.insert(
        "X-Real-Header".to_string(),
        "real-value-from-config-toml".to_string(),
    );

    // JS が完全な AppConfig に詰めて送ってきた想定の生入力。
    let mut raw = current.clone();
    raw.ai.openai.extra_headers.insert(
        "X-Js-Injected".to_string(),
        "attacker-controlled".to_string(),
    );
    raw.ai.openai.api_key = Some("attacker-key".to_string());
    raw.general.data_dir = Some(PathBuf::from("/js/injected/data"));
    raw.storage
        .recent_paths
        .push(PathBuf::from("/js/injected/book.epub"));

    // 正規化単体で DTO 外フィールドが落ちること。
    let normalized = normalize_to_dto_boundary(&raw, &current);
    assert!(normalized.ai.openai.extra_headers.is_empty());
    assert!(normalized.ai.openai.api_key.is_none());
    assert!(normalized.general.data_dir.is_none());
    assert!(normalized.storage.recent_paths.is_empty());
    // 公開フィールドは allow-list を通して保持されること。
    assert_eq!(normalized.general.theme, raw.general.theme);
    assert_eq!(normalized.ai.openai.base_url, raw.ai.openai.base_url);

    let merged = merge_secrets(&current, &normalized);

    // 注入ヘッダは保存されず、config.toml 側の実ヘッダだけが残る。
    assert_eq!(
        merged.ai.openai.extra_headers,
        current.ai.openai.extra_headers
    );
    assert!(!merged.ai.openai.extra_headers.contains_key("X-Js-Injected"));
    assert_eq!(merged.ai.openai.api_key, current.ai.openai.api_key);
    assert_eq!(merged.general.data_dir, current.general.data_dir);
    assert_eq!(merged.storage.recent_paths, current.storage.recent_paths);
}

/// マスク値キーは現在値を復元し、それ以外のキーは incoming を採用すること。
#[test]
fn merge_secrets_restores_masked_header_keys_and_keeps_other_updates() {
    let mut current = config_with_secrets();
    current
        .ai
        .openai
        .extra_headers
        .insert("X-Kept".to_string(), "current-value".to_string());
    current
        .ai
        .openai
        .extra_headers
        .insert("X-Old".to_string(), "old-value".to_string());

    let mut incoming = current.clone();
    incoming.ai.openai.extra_headers.clear();
    incoming
        .ai
        .openai
        .extra_headers
        .insert("X-Kept".to_string(), REDACTED_SECRET.to_string());
    incoming
        .ai
        .openai
        .extra_headers
        .insert("X-New".to_string(), "new-value".to_string());
    // 現在側に存在しないマスクキーは sentinel を保存しないため破棄される。
    incoming
        .ai
        .openai
        .extra_headers
        .insert("X-Unknown".to_string(), REDACTED_SECRET.to_string());

    let merged = merge_secrets(&current, &incoming);

    assert_eq!(merged.ai.openai.extra_headers.len(), 2);
    assert_eq!(
        merged
            .ai
            .openai
            .extra_headers
            .get("X-Kept")
            .map(String::as_str),
        Some("current-value")
    );
    assert_eq!(
        merged
            .ai
            .openai
            .extra_headers
            .get("X-New")
            .map(String::as_str),
        Some("new-value")
    );
    assert!(!merged.ai.openai.extra_headers.contains_key("X-Old"));
    assert!(!merged.ai.openai.extra_headers.contains_key("X-Unknown"));
}

#[test]
fn merge_secrets_keeps_explicitly_replaced_values() {
    let current = config_with_secrets();
    let mut incoming = current.clone();
    incoming.ai.openai.api_key = Some("sk-new-key".to_string());
    let drive = incoming.storage.google_drive.as_mut().unwrap();
    drive.client_secret = "new-client-secret".to_string();
    drive.refresh_token = Some("new-refresh-token".to_string());

    let merged = merge_secrets(&current, &incoming);

    assert_eq!(merged.ai.openai.api_key.as_deref(), Some("sk-new-key"));
    let drive = merged.storage.google_drive.unwrap();
    assert_eq!(drive.client_secret, "new-client-secret");
    assert_eq!(drive.refresh_token.as_deref(), Some("new-refresh-token"));
}

#[test]
fn merge_secrets_does_not_revive_removed_drive_config() {
    let current = config_with_secrets();
    let mut incoming = current.clone();
    incoming.storage.google_drive = None;

    let merged = merge_secrets(&current, &incoming);

    assert!(merged.storage.google_drive.is_none());
}

/// prefer_local は DTO 外: JS 側の値に関わらず config.toml の現在値を保持する。
#[test]
fn merge_secrets_preserves_prefer_local() {
    let mut current = AppConfig::default();
    current.ai.prefer_local = true;
    let mut incoming = AppConfig::default();
    incoming.ai.prefer_local = false;
    assert!(merge_secrets(&current, &incoming).ai.prefer_local);

    // 現在値が false なら JS 側で true が届いても true に昇格させない。
    current.ai.prefer_local = false;
    incoming.ai.prefer_local = true;
    assert!(!merge_secrets(&current, &incoming).ai.prefer_local);
}

#[test]
fn merge_secrets_preserves_hidden_fields() {
    let current = config_with_paths();
    // DTO 往復では除外フィールドが既定値／マスク値で返ってくる想定。
    let mut incoming = AppConfig::default();
    incoming.storage.google_drive = Some(GoogleDriveConfig {
        client_id: "dummy-client-id".to_string(),
        client_secret: String::new(),
        refresh_token: Some(REDACTED_SECRET.to_string()),
        root_folder_id: None,
        use_app_data_folder: true,
        scopes: vec![],
    });
    let merged = merge_secrets(&current, &incoming);

    assert_eq!(merged.general.data_dir, current.general.data_dir);
    assert_eq!(merged.general.cache_dir, current.general.cache_dir);
    assert_eq!(merged.lint.config_file, current.lint.config_file);
    assert_eq!(merged.lint.rule_config, current.lint.rule_config);
    assert_eq!(merged.storage.recent_paths, current.storage.recent_paths);
    assert_eq!(merged.ai.ollama.options, current.ai.ollama.options);
    assert_eq!(merged.ai.model_overrides, current.ai.model_overrides);

    // 既存のシークレット保持も壊れていないこと。
    assert_eq!(
        merged.ai.openai.api_key.as_deref(),
        current.ai.openai.api_key.as_deref()
    );
    let drive = merged.storage.google_drive.as_ref().unwrap();
    let current_drive = current.storage.google_drive.as_ref().unwrap();
    assert_eq!(drive.client_secret, current_drive.client_secret);
    assert_eq!(drive.refresh_token, current_drive.refresh_token);
}

#[test]
fn merge_secrets_restores_local_root_paths_by_id() {
    let current = config_with_paths();
    let mut incoming = current.clone();

    // id が一致すれば path が空でも現在値が復元される。
    incoming.storage.local_roots[0].path.clear();
    // 新規 id は現在値がないため空 PathBuf に統一する。
    incoming.storage.local_roots.push(LocalRootConfig {
        id: "root-new".to_string(),
        name: "New".to_string(),
        path: PathBuf::from("/incoming/new"),
        read_only: false,
        watch: false,
    });
    // id が空のルートもマージ対象外（空 PathBuf に統一）。
    incoming.storage.local_roots.push(LocalRootConfig {
        id: String::new(),
        name: "NoId".to_string(),
        path: PathBuf::from("/incoming/no-id"),
        read_only: false,
        watch: false,
    });

    let merged = merge_secrets(&current, &incoming);

    assert_eq!(
        merged.storage.local_roots[0].path,
        PathBuf::from("/secret/root-a")
    );
    assert_eq!(
        merged.storage.local_roots[1].path,
        PathBuf::from("/secret/root-b")
    );
    assert!(merged.storage.local_roots[2].path.as_os_str().is_empty());
    assert!(merged.storage.local_roots[3].path.as_os_str().is_empty());
}

#[test]
fn merge_secrets_skips_ambiguous_local_root_ids() {
    let mut current = config_with_paths();
    // 現在側で id が重複した場合は誤マージを避ける。
    current.storage.local_roots.push(LocalRootConfig {
        id: "root-a".to_string(),
        name: "Duplicate".to_string(),
        path: PathBuf::from("/secret/duplicate"),
        read_only: false,
        watch: false,
    });
    let mut incoming = current.clone();
    incoming.storage.local_roots[0].path.clear();

    let merged = merge_secrets(&current, &incoming);

    assert!(merged.storage.local_roots[0].path.as_os_str().is_empty());
}

/// R3-AU01: id 一意一致時は `read_only` / `watch` も現在値へ復元し、
/// incoming の false / true（昇格・監視変更）を無視すること。
#[test]
fn merge_secrets_restores_local_root_flags_by_id() {
    let current = config_with_paths();
    let current_root = &current.storage.local_roots[1];
    // root-b は read_only=true / watch=false。
    assert!(current_root.read_only);
    assert!(!current_root.watch);

    let mut incoming = current.clone();
    incoming.storage.local_roots[1].path.clear();
    // 攻撃者の送入: read_only を false へ、watch を true へ書き換える。
    incoming.storage.local_roots[1].read_only = false;
    incoming.storage.local_roots[1].watch = true;

    let merged = merge_secrets(&current, &incoming);

    let root = &merged.storage.local_roots[1];
    assert_eq!(root.path, current_root.path);
    assert!(root.read_only, "read_only は現在値 true を保持すること");
    assert!(!root.watch, "watch は現在値 false を保持すること");
}

/// R3-AU01: incoming 側で同一 id が重複した group は path を空にし、
/// flags を現在値へ復元しない（incoming の値をそのまま残す）こと。
#[test]
fn merge_secrets_ignores_duplicate_incoming_local_root_ids() {
    let current = config_with_paths();
    let current_root = &current.storage.local_roots[1]; // root-b: true / false

    let mut incoming = current.clone();
    // 重複 group の双方で path を空にし、flags を現在値と逆へ書き換える。
    incoming.storage.local_roots[1].path.clear();
    incoming.storage.local_roots[1].read_only = false;
    incoming.storage.local_roots[1].watch = true;
    let duplicate = incoming.storage.local_roots[1].clone();
    incoming.storage.local_roots.push(duplicate);

    let merged = merge_secrets(&current, &incoming);

    // 一意な root-a は従来どおり path / flags が現在値へ復元される。
    let unique = &merged.storage.local_roots[0];
    assert_eq!(unique.path, current.storage.local_roots[0].path);
    assert_eq!(unique.read_only, current.storage.local_roots[0].read_only);
    assert_eq!(unique.watch, current.storage.local_roots[0].watch);

    // 重複 group は path が空で、flags は incoming（現在値と逆）のまま。
    for index in [1, 2] {
        let root = &merged.storage.local_roots[index];
        assert!(
            root.path.as_os_str().is_empty(),
            "重複 id の path は空になること"
        );
        assert_eq!(
            root.read_only,
            incoming.storage.local_roots[index].read_only
        );
        assert_eq!(root.watch, incoming.storage.local_roots[index].watch);
        assert_ne!(root.read_only, current_root.read_only);
        assert_ne!(root.watch, current_root.watch);
    }
}

/// R4: 現在側に存在しない新規 id は、現在側の flags を継承しない。
#[test]
fn merge_secrets_does_not_inherit_flags_for_new_local_root_ids() {
    let current = config_with_paths();
    let mut incoming = current.clone();
    // 先頭を新規 id に置き換える。現在側 root-a は false / true。
    incoming.storage.local_roots[0].id = "new-root".to_string();
    incoming.storage.local_roots[0].name = "New".to_string();
    incoming.storage.local_roots[0].path = PathBuf::from("/incoming/new");
    incoming.storage.local_roots[0].read_only = false;
    incoming.storage.local_roots[0].watch = true;

    let merged = merge_secrets(&current, &incoming);
    let root = &merged.storage.local_roots[0];

    assert!(root.path.as_os_str().is_empty());
    assert!(!root.read_only, "新規 id は現在値を継承しないこと");
    assert!(root.watch, "新規 id は incoming の値を維持すること");
}

/// R4: 順序変更と name 変更は incoming のまま、path / flags は id に追随する。
#[test]
fn merge_secrets_preserves_local_root_order_and_name() {
    let current = config_with_paths();
    let mut incoming = current.clone();
    incoming.storage.local_roots.swap(0, 1);
    incoming.storage.local_roots[0].name = "Renamed B".to_string();
    incoming.storage.local_roots[1].name = "Renamed A".to_string();
    for root in &mut incoming.storage.local_roots {
        root.path.clear();
        root.read_only = false;
        root.watch = false;
    }

    let merged = merge_secrets(&current, &incoming);
    let roots = &merged.storage.local_roots;

    assert_eq!(roots[0].id, "root-b");
    assert_eq!(roots[0].name, "Renamed B");
    assert_eq!(roots[0].path, PathBuf::from("/secret/root-b"));
    assert!(roots[0].read_only);
    assert!(!roots[0].watch);
    assert_eq!(roots[1].id, "root-a");
    assert_eq!(roots[1].name, "Renamed A");
    assert_eq!(roots[1].path, PathBuf::from("/secret/root-a"));
    assert!(!roots[1].read_only);
    assert!(roots[1].watch);
}

/// 現在側で id が重複した場合は incoming 側が一意でも復元しない（既存ロジックの維持）。
#[test]
fn merge_secrets_skips_current_side_duplicate_local_root_flags() {
    let mut current = config_with_paths();
    current.storage.local_roots.push(LocalRootConfig {
        id: "root-a".to_string(),
        name: "Duplicate".to_string(),
        path: PathBuf::from("/secret/duplicate"),
        read_only: true,
        watch: false,
    });
    // incoming は root-a / root-b のみで id は一意。
    let mut incoming = config_with_paths();
    incoming.storage.local_roots[0].path.clear();
    // 現在値は false / true。復元されれば false / true に上書きされる。
    incoming.storage.local_roots[0].read_only = true;
    incoming.storage.local_roots[0].watch = false;

    let merged = merge_secrets(&current, &incoming);

    let root = &merged.storage.local_roots[0];
    assert!(
        root.path.as_os_str().is_empty(),
        "現在側重複では path を復元しないこと"
    );
    assert!(root.read_only, "現在側重複では flags を復元しないこと");
    assert!(!root.watch, "現在側重複では flags を復元しないこと");
}
