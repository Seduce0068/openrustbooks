//! Zero-dependency semantic UI snapshot harness for `openrustbooks-web`.
//!
//! Captures the ViewModel / AppState outputs of bookshelf filtering, sorting,
//! pagination, tag collection, backup import limits, and reader display
//! settings into deterministic YAML without launching a browser or adding crates.

use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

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

    let font_scale_rem = FONT_SCALES
        .get(input.reader.font_scale)
        .copied()
        .unwrap_or(FONT_SCALES[0]);
    let line_height_val = LINE_HEIGHTS
        .get(input.reader.line_height)
        .copied()
        .unwrap_or(LINE_HEIGHTS[0]);
    let font_family_name = READER_FONT_FAMILIES
        .get(input.reader.font_family)
        .copied()
        .unwrap_or(READER_FONT_FAMILIES[0]);
    let reader_width_name = READER_WIDTHS
        .get(input.reader.reader_width)
        .copied()
        .unwrap_or(READER_WIDTHS[0]);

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
    let _ = writeln!(out, "  dark: {}", input.reader.dark);
    let _ = writeln!(out, "  follow_system: {}", input.reader.follow_system);
    let _ = writeln!(out, "  sepia: {}", input.reader.sepia);
    let _ = writeln!(out, "  vertical: {}", input.reader.vertical);
    let _ = writeln!(
        out,
        "  continuous_scroll: {}",
        input.reader.continuous_scroll
    );
    let _ = writeln!(
        out,
        "  tap_zones_enabled: {}",
        input.reader.tap_zones_enabled
    );
    let _ = writeln!(out, "  downscale_images: {}", input.reader.downscale_images);
    let _ = writeln!(out, "  jpeg_quality: {}", input.reader.jpeg_quality);

    out
}

fn snapshot_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("snapshots")
        .join(format!("{name}.snap.yaml"))
}

pub(crate) fn assert_semantic_snapshot(name: &str, actual: &str) {
    let path = snapshot_path(name);
    if std::env::var("UPDATE_SNAPSHOTS").ok().as_deref() == Some("1") {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create snapshot directory");
        }
        fs::write(&path, actual).expect("write golden snapshot");
        return;
    }

    let expected = fs::read_to_string(&path).unwrap_or_else(|err| {
        panic!(
            "missing golden snapshot {} ({err}); run with UPDATE_SNAPSHOTS=1 to generate",
            path.display()
        )
    });
    assert_eq!(
        actual, expected,
        "semantic UI snapshot mismatch for {name} (run with UPDATE_SNAPSHOTS=1 to update)"
    );
}
