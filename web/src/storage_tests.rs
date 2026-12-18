//! Unit tests for storage import validation, positions, and history (split from web/src/storage.rs).

mod import_size_tests {
    use crate::storage::{SavedPosition, imported_settings_present};
    use crate::storage_history::{SavedHistory, SavedHistoryEntry};
    use crate::storage_import_validation::{
        IMPORT_JSON_MAX_BYTES, IMPORT_JSON_MAX_DEPTH, IMPORT_JSON_MAX_NODES,
        IMPORT_JSON_MAX_SECTION_KEYS, IMPORT_JSON_MAX_SETTINGS_KEYS, IMPORT_JSON_MAX_STRING_BYTES,
        IMPORT_JSON_MAX_TOP_LEVEL_KEYS, IMPORT_JSON_TOO_LARGE_MESSAGE, ImportJsonStructureError,
        import_json_exceeds_limit, import_json_structure_allowed,
    };

    #[test]
    fn null_settings_are_treated_as_absent() {
        assert!(!imported_settings_present(None));
        assert!(!imported_settings_present(Some(&serde_json::Value::Null)));
        assert!(imported_settings_present(Some(&serde_json::json!({
            "fontScale": 2
        }))));
    }

    /// 指定した数の null 値キーを持つ JSON オブジェクトを作る。
    fn object_with_keys(count: usize) -> String {
        let entries = (0..count)
            .map(|index| format!("\"k{index}\":null"))
            .collect::<Vec<_>>()
            .join(",");
        format!("{{{entries}}}")
    }

    #[test]
    fn import_size_limit_is_practical_and_not_derived_from_core() {
        assert_eq!(IMPORT_JSON_MAX_BYTES, 8.0 * 1024.0 * 1024.0);
        const { assert!(IMPORT_JSON_MAX_BYTES < 256.0 * 1024.0 * 1024.0) };
    }

    #[test]
    fn import_size_limit_accepts_boundary_and_rejects_one_byte_over() {
        assert!(!import_json_exceeds_limit(IMPORT_JSON_MAX_BYTES));
        assert!(import_json_exceeds_limit(IMPORT_JSON_MAX_BYTES + 1.0));
        assert!(!import_json_exceeds_limit(0.0));
        assert!(import_json_exceeds_limit(-1.0));
        assert!(import_json_exceeds_limit(f64::NAN));
        assert!(import_json_exceeds_limit(f64::INFINITY));
        assert!(import_json_exceeds_limit(f64::NEG_INFINITY));

        // raw.len() ベースの再チェックも境界で一致することを確認する。
        let at_limit = "x".repeat(IMPORT_JSON_MAX_BYTES as usize);
        assert!(!import_json_exceeds_limit(at_limit.len() as f64));
        let mut over_limit = at_limit;
        over_limit.push('x');
        assert!(import_json_exceeds_limit(over_limit.len() as f64));
    }

    #[test]
    fn import_size_error_is_fixed_without_path_size_or_file_name() {
        let message = IMPORT_JSON_TOO_LARGE_MESSAGE;
        assert_eq!(message, "ファイルが大きすぎます。");
        assert!(!message.contains("256"));
        assert!(!message.contains("MiB"));
        assert!(!message.contains('/'));
        assert!(!message.contains("backup.json"));
        // 構造制限の上限値も固定文言へ露出させない。
        for limit in [
            IMPORT_JSON_MAX_BYTES.to_string(),
            IMPORT_JSON_MAX_TOP_LEVEL_KEYS.to_string(),
            IMPORT_JSON_MAX_SECTION_KEYS.to_string(),
            IMPORT_JSON_MAX_SETTINGS_KEYS.to_string(),
            IMPORT_JSON_MAX_STRING_BYTES.to_string(),
            IMPORT_JSON_MAX_DEPTH.to_string(),
            IMPORT_JSON_MAX_NODES.to_string(),
        ] {
            assert!(!message.contains(&limit), "上限値 {limit} が露出しています");
        }
    }

    #[test]
    fn normal_export_payload_is_accepted_by_structure_check() {
        // 通常のエクスポート JSON（version / positions / settings / history / drafts）は
        // 構造制限を通過し、その後の既存 import フローへ渡される。
        let raw = r#"{
            "version": 1,
            "positions": {
                "openrustbooks:position:ch1": "{\"chapterIndex\":1,\"fragment\":\"p2\",\"scrollTop\":42,\"savedAt\":1700000000000.0}"
            },
            "settings": {"fontScale": 125, "lineHeight": 180, "dark": true, "followSystem": false, "swipeThreshold": 50, "verticalScrollThreshold": 60, "downscaleImages": false, "jpegQuality": 80},
            "history": {
                "openrustbooks:history:doc": "{\"entries\":[{\"chapterIndex\":1,\"fragment\":null,\"scrollTop\":0,\"savedAt\":1700000000000.0}],\"index\":0}"
            },
            "drafts": {"openrustbooks:editor:doc": "下書き本文"}
        }"#;
        assert!(import_json_structure_allowed(raw).is_ok());
    }

    #[test]
    fn structure_check_rejects_excessive_top_level_keys() {
        assert!(
            import_json_structure_allowed(&object_with_keys(IMPORT_JSON_MAX_TOP_LEVEL_KEYS))
                .is_ok()
        );
        assert_eq!(
            import_json_structure_allowed(&object_with_keys(IMPORT_JSON_MAX_TOP_LEVEL_KEYS + 1)),
            Err(ImportJsonStructureError::Limit)
        );
    }

    #[test]
    fn structure_check_rejects_excessive_positions_and_settings_keys() {
        for (section, limit) in [
            ("positions", IMPORT_JSON_MAX_SECTION_KEYS),
            ("settings", IMPORT_JSON_MAX_SETTINGS_KEYS),
        ] {
            let within = format!("{{\"{section}\":{}}}", object_with_keys(limit));
            assert!(
                import_json_structure_allowed(&within).is_ok(),
                "section={section}"
            );
            let over = format!("{{\"{section}\":{}}}", object_with_keys(limit + 1));
            assert_eq!(
                import_json_structure_allowed(&over),
                Err(ImportJsonStructureError::Limit),
                "section={section}"
            );
        }
    }

    #[test]
    fn structure_check_rejects_excessive_nesting_depth() {
        let within = format!(
            "{}null{}",
            "[".repeat(IMPORT_JSON_MAX_DEPTH),
            "]".repeat(IMPORT_JSON_MAX_DEPTH)
        );
        assert!(import_json_structure_allowed(&within).is_ok());
        let over = format!(
            "{}null{}",
            "[".repeat(IMPORT_JSON_MAX_DEPTH + 1),
            "]".repeat(IMPORT_JSON_MAX_DEPTH + 1)
        );
        assert_eq!(
            import_json_structure_allowed(&over),
            Err(ImportJsonStructureError::Limit)
        );
    }

    #[test]
    fn structure_check_rejects_excessive_string_length() {
        // 値の文字列が上限超え。JSON 全体は 8 MiB 以下なので構造制限で拒否される。
        let long_value = "x".repeat(IMPORT_JSON_MAX_STRING_BYTES + 1);
        let with_long_value =
            format!("{{\"positions\":{{\"openrustbooks:position:ch1\":\"{long_value}\"}}}}");
        assert_eq!(
            import_json_structure_allowed(&with_long_value),
            Err(ImportJsonStructureError::Limit)
        );

        // キーの文字列も同じ上限で拒否する。
        let long_key = "x".repeat(IMPORT_JSON_MAX_STRING_BYTES + 1);
        let with_long_key = format!("{{\"{long_key}\":null}}");
        assert_eq!(
            import_json_structure_allowed(&with_long_key),
            Err(ImportJsonStructureError::Limit)
        );
    }

    #[test]
    fn structure_check_rejects_excessive_total_nodes() {
        // 各セクションはキー上限内でも、合計のノード数が上限を超えれば拒否する。
        let section = object_with_keys(IMPORT_JSON_MAX_SECTION_KEYS);
        let raw = format!("{{\"positions\":{section},\"history\":{section},\"drafts\":{section}}}");
        assert_eq!(
            import_json_structure_allowed(&raw),
            Err(ImportJsonStructureError::Limit)
        );
    }

    #[test]
    fn structure_check_distinguishes_syntax_errors_from_limit_violations() {
        // 構文エラーは上限超過ではなく Syntax として扱い、既存の
        // 「JSON の解析に失敗しました」文言へ変換される契約を守る。
        for malformed in ["{", "{\"version\":", "{\"version\":1,}", "not json"] {
            assert_eq!(
                import_json_structure_allowed(malformed),
                Err(ImportJsonStructureError::Syntax),
                "malformed={malformed}"
            );
        }
        let over = object_with_keys(IMPORT_JSON_MAX_TOP_LEVEL_KEYS + 1);
        assert_eq!(
            import_json_structure_allowed(&over),
            Err(ImportJsonStructureError::Limit)
        );
    }

    #[test]
    fn saved_position_scroll_left_is_optional_and_backward_compatible() {
        let legacy: SavedPosition = serde_json::from_str(
            r#"{"chapterIndex":2,"fragment":null,"scrollTop":120,"savedAt":1000.0}"#,
        )
        .unwrap();
        assert_eq!(legacy.chapter_index, 2);
        assert_eq!(legacy.scroll_top, 120);
        assert_eq!(legacy.scroll_left, None);

        let serialized_horizontal = serde_json::to_string(&legacy).unwrap();
        assert!(!serialized_horizontal.contains("scrollLeft"));

        let vertical = SavedPosition {
            chapter_index: 3,
            fragment: None,
            scroll_top: 0,
            scroll_left: Some(-420),
            saved_at: 2000.0,
        };
        let serialized_vertical = serde_json::to_string(&vertical).unwrap();
        assert!(serialized_vertical.contains(r#""scrollLeft":-420"#));
        let restored: SavedPosition = serde_json::from_str(&serialized_vertical).unwrap();
        assert_eq!(restored, vertical);
    }

    #[test]
    fn saved_history_scroll_left_roundtrips_and_accepts_legacy_payload() {
        let legacy: SavedHistory = serde_json::from_str(
            r#"{"entries":[{"chapterIndex":1,"fragment":null,"scrollTop":50,"savedAt":100.0}],"index":0}"#,
        )
        .unwrap();
        assert_eq!(legacy.entries[0].scroll_left, None);
        assert!(
            !serde_json::to_string(&legacy)
                .unwrap()
                .contains("scrollLeft")
        );

        let vertical = SavedHistory {
            entries: vec![SavedHistoryEntry {
                chapter_index: 1,
                fragment: None,
                scroll_top: 0,
                scroll_left: Some(-300),
                saved_at: 200.0,
            }],
            index: 0,
        };
        let raw = serde_json::to_string(&vertical).unwrap();
        assert!(raw.contains(r#""scrollLeft":-300"#));
        assert_eq!(
            serde_json::from_str::<SavedHistory>(&raw).unwrap(),
            vertical
        );
    }

    #[test]
    fn export_payload_with_scroll_left_passes_structure_check() {
        let raw = r#"{
            "version": 1,
            "positions": {
                "openrustbooks:position:ch1": "{\"chapterIndex\":1,\"fragment\":null,\"scrollTop\":0,\"scrollLeft\":-420,\"savedAt\":1700000000000.0}"
            },
            "settings": {"vertical": true, "continuousScroll": true},
            "history": {
                "openrustbooks:history:doc": {"entries":[{"chapterIndex":1,"fragment":null,"scrollTop":0,"scrollLeft":-420,"savedAt":1700000000000.0}],"index":0}
            },
            "drafts": {}
        }"#;
        assert!(import_json_structure_allowed(raw).is_ok());
    }
}
