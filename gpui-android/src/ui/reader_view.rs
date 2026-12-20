//! UI-independent reader drawing model and snapshot.

use crate::persistence::ReaderSettings;
use crate::reader::AndroidReaderSession;
use crate::shelf::{UNKNOWN_AUTHOR, UNTITLED};
use crate::ui::theme_palette::ThemePalette;

pub const BACK_TO_BOOKSHELF_LABEL: &str = "本棚へ戻る";
pub const CYCLE_THEME_LABEL: &str = "テーマ切替";
pub const INCREASE_FONT_LABEL: &str = "文字を大きく";
pub const DECREASE_FONT_LABEL: &str = "文字を小さく";
pub const NEXT_CHAPTER_LABEL: &str = "次の章";
pub const PREVIOUS_CHAPTER_LABEL: &str = "前の章";
pub const SEARCH_CURRENT_LABEL: &str = "現在章を検索";
pub const SEARCH_ALL_LABEL: &str = "全章を検索";
pub const NEXT_HIT_LABEL: &str = "次のヒット";
pub const PREVIOUS_HIT_LABEL: &str = "前のヒット";
pub const CLEAR_SEARCH_LABEL: &str = "検索をクリア";
pub const FOCUS_SEARCH_LABEL: &str = "検索バーを入力";
pub const SEARCH_PLACEHOLDER: &str = "本文を検索";

/// One table-of-contents row rendered in the reader.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TocItemView {
    pub index: usize,
    pub title: String,
    pub depth: usize,
    pub current: bool,
}

/// Snapshot of everything the reader view needs to draw and act.
#[derive(Debug, Clone, PartialEq)]
pub struct ReaderView {
    pub book_id: String,
    pub book_title: String,
    pub authors: String,
    pub chapter_index: usize,
    pub chapter_count: usize,
    pub chapter_title: String,
    pub chapter_body: String,
    pub toc: Vec<TocItemView>,
    pub can_go_next: bool,
    pub can_go_previous: bool,
    pub position_label: String,
    pub progress_percent: u8,
    pub theme: crate::persistence::Theme,
    pub theme_label: &'static str,
    pub palette: ThemePalette,
    pub font_size_step: u8,
    pub font_size: f32,
    pub line_height: crate::persistence::LineHeight,
    pub line_height_label: &'static str,
    pub width_preset: crate::persistence::WidthPreset,
    pub width_label: &'static str,
    pub search_query: String,
    pub search_hit_count: usize,
    pub search_cursor: Option<usize>,
    pub search_hit_snippet: Option<String>,
    pub search_has_hits: bool,
    pub back_button_label: &'static str,
    pub cycle_theme_label: &'static str,
    pub increase_font_label: &'static str,
    pub decrease_font_label: &'static str,
    pub next_chapter_label: &'static str,
    pub previous_chapter_label: &'static str,
    pub search_current_label: &'static str,
    pub search_all_label: &'static str,
    pub next_hit_label: &'static str,
    pub previous_hit_label: &'static str,
    pub clear_search_label: &'static str,
    pub focus_search_label: &'static str,
    pub search_placeholder: &'static str,
}

impl ReaderView {
    pub fn from_reader(
        reader: &AndroidReaderSession,
        search_query: &str,
        settings: &ReaderSettings,
    ) -> Self {
        let chapter_count = reader.chapter_count();
        let chapter_index = reader.chapter_index();
        let chapter_title = reader
            .current_chapter()
            .map(|chapter| chapter.title.clone())
            .unwrap_or_default();
        let position_label = if chapter_count == 0 {
            "0 / 0".to_string()
        } else {
            let current = chapter_index.min(chapter_count - 1).saturating_add(1);
            format!("{current} / {chapter_count}")
        };
        let toc = reader
            .chapters()
            .iter()
            .map(|chapter| TocItemView {
                index: chapter.index,
                title: chapter.title.clone(),
                depth: chapter.depth,
                current: chapter.index == chapter_index,
            })
            .collect();
        let search_hit_count = reader.search_hit_count();
        let palette = ThemePalette::for_theme(settings.theme);
        Self {
            book_id: reader.book_id().as_str().to_string(),
            book_title: reader.title().unwrap_or(UNTITLED).to_string(),
            authors: if reader.authors().is_empty() {
                UNKNOWN_AUTHOR.to_string()
            } else {
                reader.authors().join("、")
            },
            chapter_index,
            chapter_count,
            chapter_title,
            chapter_body: reader.current_text().to_string(),
            toc,
            can_go_next: reader.can_go_next(),
            can_go_previous: reader.can_go_previous(),
            position_label,
            progress_percent: reader.progress_percent(),
            theme: settings.theme,
            theme_label: settings.theme.label(),
            palette,
            font_size_step: settings.font_size_step,
            font_size: settings.font_size(),
            line_height: settings.line_height,
            line_height_label: settings.line_height.label(),
            width_preset: settings.width_preset,
            width_label: settings.width_preset.label(),
            search_query: search_query.to_string(),
            search_hit_count,
            search_cursor: reader.search_cursor(),
            search_hit_snippet: reader.current_search_hit().map(|hit| hit.snippet.clone()),
            search_has_hits: search_hit_count > 0,
            back_button_label: BACK_TO_BOOKSHELF_LABEL,
            cycle_theme_label: CYCLE_THEME_LABEL,
            increase_font_label: INCREASE_FONT_LABEL,
            decrease_font_label: DECREASE_FONT_LABEL,
            next_chapter_label: NEXT_CHAPTER_LABEL,
            previous_chapter_label: PREVIOUS_CHAPTER_LABEL,
            search_current_label: SEARCH_CURRENT_LABEL,
            search_all_label: SEARCH_ALL_LABEL,
            next_hit_label: NEXT_HIT_LABEL,
            previous_hit_label: PREVIOUS_HIT_LABEL,
            clear_search_label: CLEAR_SEARCH_LABEL,
            focus_search_label: FOCUS_SEARCH_LABEL,
            search_placeholder: SEARCH_PLACEHOLDER,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::persistence::{ReaderSettings, Theme};
    use crate::test_support::sample_epub_bytes;
    use openrustbooks_core::DocumentId;

    #[test]
    fn reader_view_snapshot_exposes_reader_and_display_fields() {
        let mut session = AndroidReaderSession::open(
            DocumentId::from_string("reader-view-book".to_string()),
            &sample_epub_bytes(),
        )
        .expect("sample epub");
        session.set_theme(Theme::Sepia);
        let settings = ReaderSettings {
            theme: Theme::Sepia,
            ..ReaderSettings::default()
        };
        let view = ReaderView::from_reader(&session, "sample", &settings);
        assert_eq!(view.book_id, "reader-view-book");
        assert_eq!(view.book_title, "テスト本");
        assert_eq!(view.authors, "著者A");
        assert_eq!(view.chapter_count, 2);
        assert_eq!(view.chapter_index, 0);
        assert_eq!(view.chapter_title, "第一章");
        assert!(view.chapter_body.contains("第一章の本文"));
        assert_eq!(view.toc.len(), 2);
        assert!(view.toc[0].current);
        assert_eq!(view.position_label, "1 / 2");
        assert_eq!(view.progress_percent, 0);
        assert_eq!(view.theme, Theme::Sepia);
        assert_eq!(view.palette, ThemePalette::for_theme(Theme::Sepia));
        assert_eq!(view.search_query, "sample");
        assert!(!view.search_has_hits);
    }
}
