use super::*;

#[test]
fn parse_bookshelf_json_is_backward_compatible_with_minimal_legacy_items() {
    let raw = r#"[{"id":"book-1","title":"旧データ本"}]"#;
    let items = parse_bookshelf_json(raw);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, "book-1");
    assert_eq!(items[0].title, "旧データ本");
    assert!(!items[0].favorite);
    assert!(items[0].tags.is_empty());
    assert_eq!(items[0].progress_percent, 0);
    assert_eq!(items[0].last_opened_at, 0.0);
    assert_eq!(items[0].added_at, 0.0);
    assert!(items[0].stable_source_key.is_none());
}

#[test]
fn filter_and_sort_bookshelf_supports_query_favorite_tag_and_sort_orders() {
    let items = vec![
        BookshelfItem {
            id: "1".into(),
            title: "銀河鉄道".into(),
            author: "宮沢賢治".into(),
            filename: "ginga.epub".into(),
            position_key: String::new(),
            favorite: false,
            tags: vec!["文学".into()],
            progress_percent: 30,
            last_opened_at: 2000.0,
            added_at: 1000.0,
            chapter_count: 10,
            source_url: None,
            stable_source_key: None,
        },
        BookshelfItem {
            id: "2".into(),
            title: "吾輩は猫である".into(),
            author: "夏目漱石".into(),
            filename: "neko.epub".into(),
            position_key: String::new(),
            favorite: true,
            tags: vec!["文学".into(), "お気に入り棚".into()],
            progress_percent: 75,
            last_opened_at: 1000.0,
            added_at: 3000.0,
            chapter_count: 11,
            source_url: None,
            stable_source_key: None,
        },
    ];

    let recent = filter_and_sort_bookshelf(&items, "", false, None, BookshelfSortOrder::Recent);
    assert_eq!(recent[0].id, "1");

    let fav_first =
        filter_and_sort_bookshelf(&items, "", false, None, BookshelfSortOrder::FavoriteFirst);
    assert_eq!(fav_first[0].id, "2");

    let fav_only = filter_and_sort_bookshelf(&items, "", true, None, BookshelfSortOrder::Recent);
    assert_eq!(fav_only.len(), 1);
    assert_eq!(fav_only[0].id, "2");

    let by_author =
        filter_and_sort_bookshelf(&items, "夏目", false, None, BookshelfSortOrder::Recent);
    assert_eq!(by_author.len(), 1);
    assert_eq!(by_author[0].id, "2");

    let by_tag = filter_and_sort_bookshelf(
        &items,
        "",
        false,
        Some("お気に入り棚"),
        BookshelfSortOrder::Recent,
    );
    assert_eq!(by_tag.len(), 1);
    assert_eq!(by_tag[0].id, "2");

    let added = filter_and_sort_bookshelf(&items, "", false, None, BookshelfSortOrder::AddedDesc);
    assert_eq!(added[0].id, "2");
}

#[test]
fn bookshelf_pagination_splits_large_shelves_and_clamps_pages() {
    assert_eq!(BOOKSHELF_PAGE_SIZE, 48);
    assert_eq!(bookshelf_page_count(0), 1);
    assert_eq!(bookshelf_page_count(48), 1);
    assert_eq!(bookshelf_page_count(49), 2);
    assert_eq!(bookshelf_page_count(250), 6);
    assert_eq!(clamp_bookshelf_page(99, 250), 5);
    assert_eq!(clamp_bookshelf_page(2, 0), 0);
    assert_eq!(bookshelf_page_bounds(0, 250), 0..48);
    assert_eq!(bookshelf_page_bounds(5, 250), 240..250);
    assert_eq!(bookshelf_page_bounds(99, 250), 240..250);
    assert_eq!(bookshelf_page_bounds(0, 0), 0..0);
}

#[test]
fn upsert_bookshelf_item_preserves_favorite_and_tags_on_update() {
    let mut items = vec![BookshelfItem {
        id: "b1".into(),
        title: "テスト本".into(),
        author: "著者".into(),
        filename: "test.epub".into(),
        position_key: "openrustbooks:position:test.epub:100:1".into(),
        favorite: true,
        tags: vec!["SF".into()],
        progress_percent: 20,
        last_opened_at: 1000.0,
        added_at: 500.0,
        chapter_count: 5,
        source_url: None,
        stable_source_key: None,
    }];

    upsert_bookshelf_item(
        &mut items,
        BookshelfItem {
            id: "b2".into(),
            title: "テスト本（改題）".into(),
            author: String::new(),
            filename: "test.epub".into(),
            position_key: "openrustbooks:position:test.epub:100:1".into(),
            favorite: false,
            tags: vec!["長編".into()],
            progress_percent: 60,
            last_opened_at: 2000.0,
            added_at: 2000.0,
            chapter_count: 5,
            source_url: None,
            stable_source_key: None,
        },
    );

    assert_eq!(items.len(), 1);
    assert!(items[0].favorite);
    assert_eq!(items[0].tags, vec!["SF".to_string(), "長編".to_string()]);
    assert_eq!(items[0].progress_percent, 60);
    assert_eq!(items[0].added_at, 500.0);
    assert_eq!(items[0].last_opened_at, 2000.0);
}

#[test]
fn filename_from_position_key_extracts_name() {
    assert_eq!(
        filename_from_position_key("openrustbooks:position:my:book.epub:1234:1700000000"),
        Some("my:book.epub".to_string())
    );
    assert_eq!(filename_from_position_key("other:key"), None);
}

#[test]
fn tag_add_and_remove_work_and_deduplicate() {
    let mut item = normalize_bookshelf_item(BookshelfItem {
        id: "x".into(),
        title: "本".into(),
        author: String::new(),
        filename: String::new(),
        position_key: String::new(),
        favorite: false,
        tags: Vec::new(),
        progress_percent: 150,
        last_opened_at: f64::NAN,
        added_at: -1.0,
        chapter_count: 0,
        source_url: Some("javascript:alert(1)".into()),
        stable_source_key: None,
    });
    assert_eq!(item.progress_percent, 100);
    assert_eq!(item.last_opened_at, 0.0);
    assert_eq!(item.added_at, 0.0);
    assert!(item.source_url.is_none());

    assert!(add_tag_to_item(&mut item, "  異世界 "));
    assert!(!add_tag_to_item(&mut item, "異世界"));
    assert!(!add_tag_to_item(&mut item, "   "));
    assert!(remove_tag_from_item(&mut item, "異世界"));
    assert!(!remove_tag_from_item(&mut item, "異世界"));
}

#[test]
fn validate_web_novel_url_input_enforces_https_and_public_hosts() {
    assert!(validate_web_novel_url_input("https://ncode.syosetu.com/n1234ab/").is_ok());
    assert!(validate_web_novel_url_input("http://ncode.syosetu.com/n1234ab/").is_err());
    assert!(validate_web_novel_url_input("https://localhost/novel").is_err());
    assert!(validate_web_novel_url_input("https://127.0.0.1/novel").is_err());
    assert!(validate_web_novel_url_input("https://novel.pixiv.net/123").is_err());
    assert_eq!(
        bookmark_title_from_url("https://ncode.syosetu.com/n1234ab/"),
        "ncode.syosetu.com/n1234ab"
    );
}

#[test]
fn upsert_bookshelf_item_merges_by_source_url() {
    let mut items = vec![BookshelfItem {
        id: "web-1".into(),
        title: "ncode.syosetu.com/n1234ab".into(),
        author: String::new(),
        filename: String::new(),
        position_key: String::new(),
        favorite: true,
        tags: vec!["連載中".into()],
        progress_percent: 0,
        last_opened_at: 0.0,
        added_at: 100.0,
        chapter_count: 2,
        source_url: Some("https://ncode.syosetu.com/n1234ab/".into()),
        stable_source_key: None,
    }];

    upsert_bookshelf_item(
        &mut items,
        BookshelfItem {
            id: "web-2".into(),
            title: "正式タイトル".into(),
            author: "著者名".into(),
            filename: "正式タイトル.epub".into(),
            position_key: String::new(),
            favorite: false,
            tags: vec!["Web小説".into()],
            progress_percent: 0,
            last_opened_at: 0.0,
            added_at: 200.0,
            chapter_count: 5,
            source_url: Some("https://ncode.syosetu.com/n1234ab/".into()),
            stable_source_key: None,
        },
    );

    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, "web-1");
    assert_eq!(items[0].title, "正式タイトル");
    assert_eq!(items[0].chapter_count, 5);
    assert!(items[0].favorite);
    assert_eq!(
        items[0].tags,
        vec!["連載中".to_string(), "Web小説".to_string()]
    );
}

fn fictional_item(id: &str, title: &str) -> BookshelfItem {
    BookshelfItem {
        id: id.into(),
        title: title.into(),
        author: String::new(),
        filename: format!("{title}.epub"),
        position_key: String::new(),
        favorite: false,
        tags: Vec::new(),
        progress_percent: 0,
        last_opened_at: 0.0,
        added_at: 100.0,
        chapter_count: 1,
        source_url: None,
        stable_source_key: None,
    }
}

#[test]
fn upsert_bookshelf_item_keeps_same_url_items_with_different_stable_keys() {
    let mut first = fictional_item("book-1", "架空作品A");
    first.source_url = Some("https://example.invalid/shared".into());
    first.stable_source_key = Some("db:10".into());
    first.favorite = true;
    first.tags = vec!["SF".into()];
    let mut items = vec![first];

    let mut second = fictional_item("book-2", "架空作品B");
    second.source_url = Some("https://example.invalid/shared".into());
    second.stable_source_key = Some("db:20".into());
    assert_eq!(find_bookshelf_match_index(&items, &second), None);
    assert_eq!(
        upsert_bookshelf_item_with_outcome(&mut items, second),
        BookshelfUpsertOutcome::Inserted
    );
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].title, "架空作品A");
    assert_eq!(items[0].stable_source_key.as_deref(), Some("db:10"));
    assert_eq!(items[1].title, "架空作品B");
    assert_eq!(items[1].stable_source_key.as_deref(), Some("db:20"));

    let mut update = fictional_item("book-new-id", "架空作品A（改）");
    update.source_url = Some("https://example.invalid/shared".into());
    update.stable_source_key = Some("db:10".into());
    update.tags = vec!["長編".into()];
    assert_eq!(find_bookshelf_match_index(&items, &update), Some(0));
    assert_eq!(
        upsert_bookshelf_item_with_outcome(&mut items, update.clone()),
        BookshelfUpsertOutcome::Updated
    );
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].id, "book-1");
    assert_eq!(items[0].title, "架空作品A（改）");
    assert!(items[0].favorite);
    assert_eq!(items[0].tags, vec!["SF".to_string(), "長編".to_string()]);
    assert_eq!(
        upsert_bookshelf_item_with_outcome(&mut items, update),
        BookshelfUpsertOutcome::DuplicateOrSkipped
    );
    assert_eq!(items.len(), 2);
}

#[test]
fn upsert_bookshelf_item_adopts_stable_key_for_legacy_url_and_url_less_items() {
    let mut legacy_url = fictional_item("legacy-url", "架空作品C");
    legacy_url.source_url = Some("https://example.invalid/legacy".into());
    legacy_url.favorite = true;
    let mut items = vec![legacy_url];

    let mut incoming = fictional_item("new-id", "架空作品C（更新）");
    incoming.source_url = Some("https://example.invalid/legacy".into());
    incoming.stable_source_key = Some("url:https://example.invalid/legacy".into());
    assert_eq!(
        upsert_bookshelf_item_with_outcome(&mut items, incoming),
        BookshelfUpsertOutcome::Updated
    );
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, "legacy-url");
    assert_eq!(
        items[0].stable_source_key.as_deref(),
        Some("url:https://example.invalid/legacy")
    );
    assert!(items[0].favorite);

    let legacy_url_less = fictional_item("legacy-local", "架空作品D");
    let mut items = vec![legacy_url_less];
    let mut incoming_url_less = fictional_item("new-local", "架空作品D");
    incoming_url_less.stable_source_key = Some("csv:title:架空作品D|".into());
    assert_eq!(
        upsert_bookshelf_item_with_outcome(&mut items, incoming_url_less),
        BookshelfUpsertOutcome::Updated
    );
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, "legacy-local");
    assert_eq!(
        items[0].stable_source_key.as_deref(),
        Some("csv:title:架空作品D|")
    );
}

#[test]
fn bookshelf_position_key_is_stable_and_assigned_only_when_missing() {
    let mut item = fictional_item("book-1", "架空作品E");
    assert_eq!(
        bookshelf_position_key("book-1"),
        "openrustbooks:position:bookshelf:book-1"
    );
    assert!(assign_stable_position_key_if_missing(&mut item));
    assert_eq!(item.position_key, "openrustbooks:position:bookshelf:book-1");
    assert!(!assign_stable_position_key_if_missing(&mut item));
    assert_eq!(item.position_key, "openrustbooks:position:bookshelf:book-1");

    let mut legacy = fictional_item("book-2", "架空作品F");
    legacy.position_key = "openrustbooks:position:legacy.epub:10:20".into();
    assert!(!assign_stable_position_key_if_missing(&mut legacy));
    assert_eq!(
        legacy.position_key,
        "openrustbooks:position:legacy.epub:10:20"
    );
}

#[test]
fn stable_url_source_key_matches_normalized_url() {
    assert_eq!(
        stable_url_source_key(" https://example.invalid/novel/ "),
        Some("url:https://example.invalid/novel/".to_string())
    );
    assert_eq!(stable_url_source_key("   "), None);
}

#[test]
fn backup_import_limit_roundtrips_presets_and_custom_mib() {
    let cases = [
        (BackupImportLimit::Mib64, "64", Some(64 * MIB_BYTES), false),
        (
            BackupImportLimit::Mib256,
            "256",
            Some(256 * MIB_BYTES),
            true,
        ),
        (
            BackupImportLimit::Mib512,
            "512",
            Some(512 * MIB_BYTES),
            true,
        ),
        (
            BackupImportLimit::Gib1,
            "1024",
            Some(1024 * MIB_BYTES),
            true,
        ),
        (BackupImportLimit::Unlimited, "unlimited", None, true),
        (
            BackupImportLimit::Custom(128),
            "custom:128",
            Some(128 * MIB_BYTES),
            false,
        ),
        (
            BackupImportLimit::Custom(300),
            "custom:300",
            Some(300 * MIB_BYTES),
            true,
        ),
    ];

    for (limit, serialized, expected_bytes, expected_warning) in cases {
        assert_eq!(limit.to_storage_string(), serialized);
        assert_eq!(BackupImportLimit::from_storage_str(serialized), limit);
        assert_eq!(limit.max_bytes(), expected_bytes);
        assert_eq!(limit.needs_memory_warning(), expected_warning);
    }
}

#[test]
fn backup_import_limit_validates_custom_mib_and_falls_back_safely() {
    assert_eq!(BackupImportLimit::parse_custom_mib("1"), Some(1));
    assert_eq!(BackupImportLimit::parse_custom_mib(" 256 "), Some(256));
    assert_eq!(BackupImportLimit::parse_custom_mib("4096"), Some(4096));
    assert_eq!(BackupImportLimit::parse_custom_mib("0"), None);
    assert_eq!(BackupImportLimit::parse_custom_mib("4097"), None);
    assert_eq!(BackupImportLimit::parse_custom_mib("-10"), None);
    assert_eq!(BackupImportLimit::parse_custom_mib("abc"), None);

    assert_eq!(
        BackupImportLimit::from_storage_str("invalid"),
        BackupImportLimit::Mib64
    );
    assert_eq!(
        BackupImportLimit::from_storage_str("custom:0"),
        BackupImportLimit::Mib64
    );
    assert_eq!(
        BackupImportLimit::from_storage_str("custom:99999"),
        BackupImportLimit::Mib64
    );
}

#[test]
fn backup_import_limit_scales_effective_cache_limit_with_64_mib_floor() {
    assert_eq!(
        BackupImportLimit::Custom(16).effective_cache_limit_bytes(),
        MAX_CACHED_EPUB_TOTAL_BYTES
    );
    assert_eq!(
        BackupImportLimit::Mib64.effective_cache_limit_bytes(),
        64 * MIB_BYTES
    );
    assert_eq!(
        BackupImportLimit::Mib512.effective_cache_limit_bytes(),
        512 * MIB_BYTES
    );
    assert_eq!(
        BackupImportLimit::Unlimited.effective_cache_limit_bytes(),
        usize::MAX
    );
}
