//! Zero-dependency semantic UI snapshot harness for `openrustbooks-web`.
//!
//! Captures the ViewModel / AppState outputs of bookshelf filtering, sorting,
//! pagination, tag collection, backup import limits, and reader display
//! settings into deterministic YAML without launching a browser or adding crates.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use crate::reader_settings::{
    FONT_SCALES, LINE_HEIGHTS, READER_FONT_FAMILIES, READER_WIDTHS, ReaderSettings,
};
use crate::storage_bookshelf::{
    BackupImportLimit, BookshelfItem, BookshelfSortOrder, bookshelf_page_bounds,
    bookshelf_page_count, clamp_bookshelf_page, collect_all_tags, filter_and_sort_bookshelf,
    normalize_bookshelf_item,
};

pub(crate) struct WebAppSnapshotInput {
    pub(crate) items: Vec<BookshelfItem>,
    pub(crate) query: String,
    pub(crate) favorites_only: bool,
    pub(crate) tag_filter: Option<String>,
    pub(crate) sort: BookshelfSortOrder,
    pub(crate) requested_page: usize,
    pub(crate) import_limit: BackupImportLimit,
    pub(crate) reader: ReaderSettings,
}

fn sort_name(sort: BookshelfSortOrder) -> &'static str {
    match sort {
        BookshelfSortOrder::Recent => "recent",
        BookshelfSortOrder::FavoriteFirst => "favorite_first",
        BookshelfSortOrder::TitleAsc => "title_asc",
        BookshelfSortOrder::AddedDesc => "added_desc",
    }
}

fn yaml_quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub(crate) fn capture_web_semantic_snapshot(input: &WebAppSnapshotInput) -> String {
    let normalized: Vec<BookshelfItem> = input
        .items
        .iter()
        .cloned()
        .map(normalize_bookshelf_item)
        .collect();
    let all_tags = collect_all_tags(&normalized);
    let filtered = filter_and_sort_bookshelf(
        &normalized,
        &input.query,
        input.favorites_only,
        input.tag_filter.as_deref(),
        input.sort,
    );
    let page_count = bookshelf_page_count(filtered.len());
    let current_page = clamp_bookshelf_page(input.requested_page, filtered.len());
    let bounds = bookshelf_page_bounds(current_page, filtered.len());
    let page_items = &filtered[bounds.clone()];

    let reader = input.reader.normalized();
    let font_scale_rem = FONT_SCALES[reader.font_scale];
    let line_height_val = LINE_HEIGHTS[reader.line_height];
    let font_family_name = READER_FONT_FAMILIES[reader.font_family];
    let reader_width_name = READER_WIDTHS[reader.reader_width];

    let mut out = String::new();
    let _ = writeln!(out, "bookshelf:");
    let _ = writeln!(out, "  query: {}", yaml_quote(&input.query));
    let _ = writeln!(out, "  favorites_only: {}", input.favorites_only);
    let _ = writeln!(
        out,
        "  tag_filter: {}",
        input
            .tag_filter
            .as_deref()
            .map(yaml_quote)
            .unwrap_or_else(|| "null".to_string())
    );
    let _ = writeln!(out, "  sort: {}", sort_name(input.sort));
    let _ = writeln!(out, "  total_items: {}", normalized.len());
    let _ = writeln!(out, "  filtered_count: {}", filtered.len());
    let _ = writeln!(out, "  page_count: {page_count}");
    let _ = writeln!(out, "  current_page: {current_page}");
    let _ = writeln!(out, "  page_bounds: \"{}..{}\"", bounds.start, bounds.end);
    let _ = writeln!(
        out,
        "  import_limit_select: {}",
        yaml_quote(input.import_limit.select_value())
    );
    let _ = writeln!(
        out,
        "  import_limit_storage: {}",
        yaml_quote(&input.import_limit.to_storage_string())
    );
    let _ = writeln!(out, "  all_tags:");
    for tag in &all_tags {
        let _ = writeln!(out, "    - {}", yaml_quote(tag));
    }
    let _ = writeln!(out, "  visible_items:");
    for item in page_items {
        let _ = writeln!(out, "    - id: {}", yaml_quote(&item.id));
        let _ = writeln!(out, "      title: {}", yaml_quote(&item.title));
        let _ = writeln!(out, "      author: {}", yaml_quote(&item.author));
        let _ = writeln!(out, "      favorite: {}", item.favorite);
        let _ = writeln!(out, "      progress_percent: {}", item.progress_percent);
        let _ = writeln!(out, "      chapter_count: {}", item.chapter_count);
        let _ = writeln!(
            out,
            "      tags: [{}]",
            item.tags
                .iter()
                .map(|t| yaml_quote(t))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }

    let _ = writeln!(out, "reader_settings:");
    let _ = writeln!(out, "  font_scale_rem: {font_scale_rem}");
    let _ = writeln!(out, "  line_height: {line_height_val}");
    let _ = writeln!(out, "  font_family: {}", yaml_quote(font_family_name));
    let _ = writeln!(out, "  reader_width: {}", yaml_quote(reader_width_name));
    let _ = writeln!(out, "  dark: {}", reader.dark);
    let _ = writeln!(out, "  follow_system: {}", reader.follow_system);
    let _ = writeln!(out, "  sepia: {}", reader.sepia);
    let _ = writeln!(out, "  vertical: {}", reader.vertical);
    let _ = writeln!(out, "  continuous_scroll: {}", reader.continuous_scroll);
    let _ = writeln!(out, "  tap_zones_enabled: {}", reader.tap_zones_enabled);
    let _ = writeln!(out, "  downscale_images: {}", reader.downscale_images);
    let _ = writeln!(out, "  jpeg_quality: {}", reader.jpeg_quality);

    out
}

fn snapshot_path(name: &str) -> PathBuf {
    assert!(
        !name.is_empty()
            && name
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-'),
        "invalid snapshot name {name:?}: expected ASCII letters, digits, '_' or '-'"
    );
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("snapshots")
        .join(format!("{name}.snap.yaml"))
}

fn write_snapshot_atomically(path: &Path, actual: &str) {
    let Some(parent) = path.parent() else {
        panic!("golden snapshot path has no parent: {}", path.display());
    };
    if let Err(err) = fs::create_dir_all(parent) {
        panic!(
            "failed to create snapshot directory {} ({err})",
            parent.display()
        );
    }
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("snapshot.snap.yaml");
    let temp_path = parent.join(format!(".{file_name}.{}.tmp", std::process::id()));
    if let Err(err) = fs::write(&temp_path, actual) {
        panic!(
            "failed to write temporary golden snapshot {} for {} ({err})",
            temp_path.display(),
            path.display()
        );
    }
    if let Err(err) = fs::rename(&temp_path, path) {
        let _ = fs::remove_file(&temp_path);
        panic!(
            "failed to replace golden snapshot {} ({err})",
            path.display()
        );
    }
}

pub(crate) fn assert_semantic_snapshot(name: &str, actual: &str) {
    let path = snapshot_path(name);
    if std::env::var("UPDATE_SNAPSHOTS").ok().as_deref() == Some("1") {
        if std::env::var_os("CI").is_some() {
            panic!(
                "refusing to update golden snapshot {} with UPDATE_SNAPSHOTS=1 while CI is set; update snapshots locally",
                path.display()
            );
        }
        write_snapshot_atomically(&path, actual);
        return;
    }

    let expected = fs::read_to_string(&path).unwrap_or_else(|err| {
        panic!(
            "missing or unreadable golden snapshot {} ({err}); run with UPDATE_SNAPSHOTS=1 to generate",
            path.display()
        )
    });
    assert_eq!(
        actual,
        expected,
        "semantic UI snapshot mismatch for {name} at {} (run with UPDATE_SNAPSHOTS=1 to update)",
        path.display()
    );
}
