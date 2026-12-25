//! Golden semantic UI snapshot tests for `openrustbooks-web`.

use crate::reader_settings::ReaderSettings;
use crate::storage_bookshelf::{BackupImportLimit, BookshelfItem, BookshelfSortOrder};
use crate::ui_snapshot::{
    WebAppSnapshotInput, assert_semantic_snapshot, capture_web_semantic_snapshot,
};

fn sample_bookshelf() -> Vec<BookshelfItem> {
    vec![
        BookshelfItem {
            id: "book-1".into(),
            title: "銀河鉄道の夜".into(),
            author: "宮沢賢治".into(),
            filename: "ginga.epub".into(),
            position_key: String::new(),
            favorite: false,
            tags: vec!["文学".into(), "短編".into(), "文学".into()],
            progress_percent: 42,
            last_opened_at: 2_000.0,
            added_at: 1_000.0,
            chapter_count: 9,
            source_url: Some("https://example.org/ginga".into()),
            stable_source_key: Some("url:https://example.org/ginga".into()),
        },
        BookshelfItem {
            id: "book-2".into(),
            title: "吾輩は猫である".into(),
            author: "夏目漱石".into(),
            filename: "neko.epub".into(),
            position_key: String::new(),
            favorite: true,
            tags: vec!["文学".into(), "お気に入り棚".into()],
            progress_percent: 120,
            last_opened_at: 1_500.0,
            added_at: 3_000.0,
            chapter_count: 11,
            source_url: Some("http://insecure.example.org/ignored".into()),
            stable_source_key: None,
        },
        BookshelfItem {
            id: "book-3".into(),
            title: "   ".into(),
            author: "Rust Team".into(),
            filename: "rust-guide.epub".into(),
            position_key: String::new(),
            favorite: true,
            tags: vec!["技術書".into()],
            progress_percent: 10,
            last_opened_at: 1_000.0,
            added_at: 2_500.0,
            chapter_count: 20,
            source_url: None,
            stable_source_key: None,
        },
    ]
}

#[test]
fn semantic_snapshot_bookshelf_recent_and_reader_defaults() {
    let input = WebAppSnapshotInput {
        items: sample_bookshelf(),
        query: String::new(),
        favorites_only: false,
        tag_filter: None,
        sort: BookshelfSortOrder::Recent,
        requested_page: 0,
        import_limit: BackupImportLimit::Mib64,
        reader: ReaderSettings::default(),
    };

    let yaml = capture_web_semantic_snapshot(&input);
    assert_semantic_snapshot("bookshelf_recent_reader_defaults", &yaml);
}

#[test]
fn semantic_snapshot_bookshelf_filtered_favorites_and_vertical_reader() {
    let reader = ReaderSettings {
        font_scale: 3,
        line_height: 2,
        font_family: 1,
        reader_width: 0,
        sepia: true,
        vertical: true,
        continuous_scroll: true,
        tap_zones_enabled: true,
        ..ReaderSettings::default()
    };

    let input = WebAppSnapshotInput {
        items: sample_bookshelf(),
        query: "猫".into(),
        favorites_only: true,
        tag_filter: Some("文学".into()),
        sort: BookshelfSortOrder::FavoriteFirst,
        requested_page: 5,
        import_limit: BackupImportLimit::Custom(512),
        reader,
    };

    let yaml = capture_web_semantic_snapshot(&input);
    assert_semantic_snapshot("bookshelf_filtered_vertical_reader", &yaml);
}

#[test]
fn semantic_snapshot_detects_filter_sort_and_reader_mode_regressions() {
    let base = WebAppSnapshotInput {
        items: sample_bookshelf(),
        query: String::new(),
        favorites_only: false,
        tag_filter: None,
        sort: BookshelfSortOrder::TitleAsc,
        requested_page: 0,
        import_limit: BackupImportLimit::Mib256,
        reader: ReaderSettings::default(),
    };
    let snap_base = capture_web_semantic_snapshot(&base);
    assert!(
        snap_base.contains("filtered_count: 3"),
        "all 3 sample books should be visible:\n{snap_base}"
    );
    assert!(
        snap_base.contains("progress_percent: 100"),
        "out-of-range progress_percent (120) must clamp to 100:\n{snap_base}"
    );

    let fav_only = WebAppSnapshotInput {
        favorites_only: true,
        ..base
    };
    let snap_fav = capture_web_semantic_snapshot(&fav_only);
    assert_ne!(snap_base, snap_fav);
    assert!(
        snap_fav.contains("filtered_count: 2"),
        "favorites_only must filter down to 2 items:\n{snap_fav}"
    );

    let vertical_reader = ReaderSettings {
        vertical: true,
        ..ReaderSettings::default()
    };
    let vertical_input = WebAppSnapshotInput {
        reader: vertical_reader,
        ..fav_only
    };
    let snap_vertical = capture_web_semantic_snapshot(&vertical_input);
    assert_ne!(snap_fav, snap_vertical);
    assert!(
        snap_vertical.contains("vertical: true"),
        "vertical mode change must surface in snapshot:\n{snap_vertical}"
    );
}
