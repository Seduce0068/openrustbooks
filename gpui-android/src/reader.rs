//! UI-independent reader session built on `openrustbooks-core` EPUB parsing.

use crate::MAX_INPUT_BYTES;
use crate::persistence::{LineHeight, ReaderSettings, Theme, WidthPreset};
use openrustbooks_core::{CoreError, CoreResult, DocumentId, EpubBook};

/// One spine chapter exposed by the reader model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReaderChapter {
    pub index: usize,
    pub title: String,
    pub depth: usize,
}

/// One case-insensitive text search hit inside a chapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    pub chapter_index: usize,
    pub chapter_title: String,
    /// Byte offset of the hit start in the chapter text.
    pub start: usize,
    /// Byte offset of the hit end in the chapter text.
    pub end: usize,
    pub matched_text: String,
    pub snippet: String,
}

/// Compute chapter-based reading progress in the inclusive 0-100% range.
///
/// A book with no chapters reports 0%, a single-chapter book reports 100% once
/// opened, and multi-chapter books map the first chapter to 0% and the last to
/// 100% so every chapter boundary is stable.
pub fn progress_percent_for(chapter_index: usize, chapter_count: usize) -> u8 {
    if chapter_count == 0 {
        return 0;
    }
    if chapter_count == 1 {
        return 100;
    }
    let clamped = chapter_index.min(chapter_count - 1);
    ((clamped * 100) / (chapter_count - 1)) as u8
}

/// Active EPUB reader session with chapter navigation and text extraction.
pub struct AndroidReaderSession {
    book_id: DocumentId,
    title: Option<String>,
    authors: Vec<String>,
    chapters: Vec<ReaderChapter>,
    book: EpubBook,
    chapter_index: usize,
    current_text: String,
    settings: ReaderSettings,
    search_hits: Vec<SearchHit>,
    search_cursor: Option<usize>,
}

impl AndroidReaderSession {
    /// Open an EPUB from its first chapter.
    pub fn open(book_id: DocumentId, bytes: &[u8]) -> CoreResult<Self> {
        Self::open_at(book_id, bytes, 0)
    }

    /// Open an EPUB at a saved chapter index.
    ///
    /// The input size gate runs before decompression, matching
    /// [`crate::summarize_epub`]. Invalid chapter indices fail before any
    /// session state is exposed.
    pub fn open_at(book_id: DocumentId, bytes: &[u8], start_chapter: usize) -> CoreResult<Self> {
        if bytes.len() as u64 > MAX_INPUT_BYTES {
            return Err(CoreError::validation(format!(
                "EPUB の入力サイズが上限を超えています: {MAX_INPUT_BYTES}"
            )));
        }
        let book = EpubBook::open(bytes)?;
        let metadata = book.metadata();
        let toc = book.toc()?;
        let chapters: Vec<ReaderChapter> = book
            .chapters()
            .iter()
            .enumerate()
            .map(|(index, chapter)| {
                let toc_entry = toc.iter().find(|entry| entry.href == chapter.href);
                let title = toc_entry
                    .map(|entry| entry.title.trim())
                    .filter(|title| !title.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("第{}章", index + 1));
                ReaderChapter {
                    index,
                    title,
                    depth: toc_entry.map_or(0, |entry| entry.depth),
                }
            })
            .collect();
        let chapter_count = chapters.len();
        if chapter_count == 0 {
            if start_chapter != 0 {
                return Err(CoreError::validation(format!(
                    "章 index が範囲外です: {start_chapter}"
                )));
            }
            return Ok(Self {
                book_id,
                title: metadata.title.clone(),
                authors: metadata.creators.clone(),
                chapters,
                book,
                chapter_index: 0,
                current_text: String::new(),
                settings: ReaderSettings::default(),
                search_hits: Vec::new(),
                search_cursor: None,
            });
        }
        if start_chapter >= chapter_count {
            return Err(CoreError::validation(format!(
                "章 index が範囲外です: {start_chapter}"
            )));
        }
        let current_text = book.chapter_text(start_chapter)?;
        Ok(Self {
            book_id,
            title: metadata.title.clone(),
            authors: metadata.creators.clone(),
            chapters,
            book,
            chapter_index: start_chapter,
            current_text,
            settings: ReaderSettings::default(),
            search_hits: Vec::new(),
            search_cursor: None,
        })
    }

    pub fn book_id(&self) -> &DocumentId {
        &self.book_id
    }

    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    pub fn authors(&self) -> &[String] {
        &self.authors
    }

    pub fn chapters(&self) -> &[ReaderChapter] {
        &self.chapters
    }

    pub fn chapter_count(&self) -> usize {
        self.chapters.len()
    }

    pub fn chapter_index(&self) -> usize {
        self.chapter_index
    }

    pub fn current_chapter(&self) -> Option<&ReaderChapter> {
        self.chapters.get(self.chapter_index)
    }

    pub fn current_text(&self) -> &str {
        &self.current_text
    }

    pub fn can_go_next(&self) -> bool {
        self.chapter_index
            .checked_add(1)
            .is_some_and(|next| next < self.chapter_count())
    }

    pub fn can_go_previous(&self) -> bool {
        self.chapter_index > 0 && !self.chapters.is_empty()
    }

    pub fn progress_percent(&self) -> u8 {
        progress_percent_for(self.chapter_index, self.chapter_count())
    }

    pub fn settings(&self) -> &ReaderSettings {
        &self.settings
    }

    pub fn set_settings(&mut self, settings: ReaderSettings) {
        self.settings = settings.sanitized();
    }

    pub fn theme(&self) -> Theme {
        self.settings.theme
    }

    pub fn set_theme(&mut self, theme: Theme) {
        self.settings.theme = theme;
    }

    pub fn cycle_theme(&mut self) -> Theme {
        self.settings.theme = self.settings.theme.next();
        self.settings.theme
    }

    pub fn font_size_step(&self) -> u8 {
        self.settings.font_size_step
    }

    pub fn font_size(&self) -> f32 {
        self.settings.font_size()
    }

    /// Increase the font size step, clamped at the persisted upper bound.
    pub fn increase_font_size(&mut self) -> u8 {
        self.settings.increase_font_size();
        self.settings.font_size_step
    }

    /// Decrease the font size step, clamped at the persisted lower bound.
    pub fn decrease_font_size(&mut self) -> u8 {
        self.settings.decrease_font_size();
        self.settings.font_size_step
    }

    pub fn line_height(&self) -> LineHeight {
        self.settings.line_height
    }

    pub fn set_line_height(&mut self, line_height: LineHeight) {
        self.settings.line_height = line_height;
    }

    pub fn cycle_line_height(&mut self) -> LineHeight {
        self.settings.line_height = self.settings.line_height.next();
        self.settings.line_height
    }

    pub fn width_preset(&self) -> WidthPreset {
        self.settings.width_preset
    }

    pub fn set_width_preset(&mut self, width_preset: WidthPreset) {
        self.settings.width_preset = width_preset;
    }

    pub fn cycle_width_preset(&mut self) -> WidthPreset {
        self.settings.width_preset = self.settings.width_preset.next();
        self.settings.width_preset
    }

    /// Search the active chapter case-insensitively and reset the hit cursor.
    ///
    /// An empty query clears previous hits and returns `0`.
    pub fn search_current_chapter(&mut self, query: &str) -> CoreResult<usize> {
        if query.is_empty() {
            self.clear_search();
            return Ok(0);
        }
        let hits = match self.chapters.get(self.chapter_index) {
            Some(chapter) => search_text(
                &self.current_text,
                query,
                self.chapter_index,
                &chapter.title,
            ),
            None => Vec::new(),
        };
        let count = hits.len();
        self.search_hits = hits;
        self.search_cursor = None;
        Ok(count)
    }

    /// Search every chapter case-insensitively and reset the hit cursor.
    ///
    /// Chapter extraction failures leave previous search results untouched.
    pub fn search_all_chapters(&mut self, query: &str) -> CoreResult<usize> {
        if query.is_empty() {
            self.clear_search();
            return Ok(0);
        }
        let mut hits = Vec::new();
        for (index, chapter) in self.chapters.iter().enumerate() {
            let text = self.book.chapter_text(index)?;
            hits.extend(search_text(&text, query, index, &chapter.title));
        }
        let count = hits.len();
        self.search_hits = hits;
        self.search_cursor = None;
        Ok(count)
    }

    pub fn search_hits(&self) -> &[SearchHit] {
        &self.search_hits
    }

    pub fn search_hit_count(&self) -> usize {
        self.search_hits.len()
    }

    pub fn search_cursor(&self) -> Option<usize> {
        self.search_cursor
    }

    pub fn current_search_hit(&self) -> Option<&SearchHit> {
        self.search_cursor
            .and_then(|cursor| self.search_hits.get(cursor))
    }

    /// Move to the next hit, wrapping to the first, and show its chapter.
    pub fn next_search_hit(&mut self) -> CoreResult<Option<SearchHit>> {
        self.step_search_hit(true)
    }

    /// Move to the previous hit, wrapping to the last, and show its chapter.
    pub fn previous_search_hit(&mut self) -> CoreResult<Option<SearchHit>> {
        self.step_search_hit(false)
    }

    fn clear_search(&mut self) {
        self.search_hits.clear();
        self.search_cursor = None;
    }

    fn step_search_hit(&mut self, forward: bool) -> CoreResult<Option<SearchHit>> {
        if self.search_hits.is_empty() {
            self.search_cursor = None;
            return Ok(None);
        }
        let len = self.search_hits.len();
        let next_index = match self.search_cursor {
            Some(current) if forward => (current + 1) % len,
            Some(current) => (current + len - 1) % len,
            None if forward => 0,
            None => len - 1,
        };
        let hit = self.search_hits[next_index].clone();
        let previous_cursor = self.search_cursor;
        if hit.chapter_index != self.chapter_index
            && let Err(error) = self.go_to_chapter(hit.chapter_index)
        {
            self.search_cursor = previous_cursor;
            return Err(error);
        }
        self.search_cursor = Some(next_index);
        Ok(Some(hit))
    }

    /// Jump to a chapter by zero-based index.
    ///
    /// The chapter text is extracted before the current position changes, so a
    /// extraction failure leaves the session at its previous chapter.
    pub fn go_to_chapter(&mut self, index: usize) -> CoreResult<()> {
        if index >= self.chapter_count() {
            return Err(CoreError::validation(format!(
                "章 index が範囲外です: {index}"
            )));
        }
        let text = self.book.chapter_text(index)?;
        self.chapter_index = index;
        self.current_text = text;
        Ok(())
    }

    /// Alias for [`Self::go_to_chapter`] used by chapter-number navigation UIs.
    pub fn jump_to_chapter(&mut self, index: usize) -> CoreResult<()> {
        self.go_to_chapter(index)
    }

    /// Move to the next chapter; returns `false` when already at the last one.
    pub fn next_chapter(&mut self) -> CoreResult<bool> {
        if !self.can_go_next() {
            return Ok(false);
        }
        self.go_to_chapter(self.chapter_index + 1)?;
        Ok(true)
    }

    /// Move to the previous chapter; returns `false` when already at the first.
    pub fn previous_chapter(&mut self) -> CoreResult<bool> {
        if !self.can_go_previous() {
            return Ok(false);
        }
        self.go_to_chapter(self.chapter_index - 1)?;
        Ok(true)
    }
}

fn search_text(
    text: &str,
    query: &str,
    chapter_index: usize,
    chapter_title: &str,
) -> Vec<SearchHit> {
    find_case_insensitive(text, query)
        .into_iter()
        .map(|(start, end)| {
            let matched_text = text.get(start..end).unwrap_or_default().to_string();
            SearchHit {
                chapter_index,
                chapter_title: chapter_title.to_string(),
                start,
                end,
                snippet: build_snippet(text, start, end),
                matched_text,
            }
        })
        .collect()
}

const SNIPPET_CONTEXT_CHARS: usize = 20;

fn build_snippet(text: &str, start: usize, end: usize) -> String {
    let before: String = text
        .get(..start)
        .unwrap_or_default()
        .chars()
        .rev()
        .take(SNIPPET_CONTEXT_CHARS)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let after: String = text
        .get(end..)
        .unwrap_or_default()
        .chars()
        .take(SNIPPET_CONTEXT_CHARS)
        .collect();
    format!(
        "{before}{}{after}",
        text.get(start..end).unwrap_or_default()
    )
    .split_whitespace()
    .collect::<Vec<_>>()
    .join(" ")
}

/// Find non-overlapping case-insensitive matches while preserving byte offsets
/// into the original `haystack` even when lowercasing changes byte lengths.
fn find_case_insensitive(haystack: &str, needle: &str) -> Vec<(usize, usize)> {
    if needle.is_empty() {
        return Vec::new();
    }
    let lower_needle: String = needle.chars().flat_map(char::to_lowercase).collect();
    if lower_needle.is_empty() {
        return Vec::new();
    }
    let mut lower_haystack = String::new();
    let mut boundaries: Vec<(usize, usize)> = Vec::new();
    for (original_offset, character) in haystack.char_indices() {
        boundaries.push((lower_haystack.len(), original_offset));
        lower_haystack.extend(character.to_lowercase());
    }
    boundaries.push((lower_haystack.len(), haystack.len()));

    lower_haystack
        .match_indices(&lower_needle)
        .filter_map(|(match_start, matched)| {
            let match_end = match_start + matched.len();
            let original_start = orig_start_for(boundaries.as_slice(), match_start);
            let original_end = orig_end_for(boundaries.as_slice(), match_end);
            if original_start < original_end
                && original_end <= haystack.len()
                && haystack.is_char_boundary(original_start)
                && haystack.is_char_boundary(original_end)
            {
                Some((original_start, original_end))
            } else {
                None
            }
        })
        .collect()
}

fn orig_start_for(boundaries: &[(usize, usize)], lower_offset: usize) -> usize {
    let index = boundaries.partition_point(|&(lower, _)| lower <= lower_offset);
    boundaries
        .get(index.saturating_sub(1))
        .map_or(lower_offset, |&(_, original)| original)
}

fn orig_end_for(boundaries: &[(usize, usize)], lower_offset: usize) -> usize {
    let index = boundaries.partition_point(|&(lower, _)| lower < lower_offset);
    boundaries
        .get(index)
        .map_or(lower_offset, |&(_, original)| original)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{sample_epub_bytes, search_epub_bytes, three_chapter_epub_bytes};

    fn id(value: &str) -> DocumentId {
        DocumentId::from_string(value.to_string())
    }

    #[test]
    fn session_lists_chapters_extracts_text_and_navigates() {
        let mut session = AndroidReaderSession::open(id("book-1"), &sample_epub_bytes())
            .expect("sample EPUB should open");

        assert_eq!(session.book_id().as_str(), "book-1");
        assert_eq!(session.title(), Some("テスト本"));
        assert_eq!(session.authors(), &["著者A".to_string()]);
        assert_eq!(session.chapter_count(), 2);
        assert_eq!(session.chapters()[0].title, "第一章");
        assert_eq!(session.chapters()[1].title, "第二章");
        assert_eq!(session.chapter_index(), 0);
        assert_eq!(session.current_chapter().unwrap().title, "第一章");
        assert!(session.current_text().contains("第一章の本文"));
        assert_eq!(session.progress_percent(), 0);
        assert!(!session.can_go_previous());
        assert!(session.can_go_next());

        assert!(session.next_chapter().expect("next chapter"));
        assert_eq!(session.chapter_index(), 1);
        assert!(session.current_text().contains("第二章の本文"));
        assert_eq!(session.progress_percent(), 100);
        assert!(!session.next_chapter().expect("at end is a no-op"));
        assert_eq!(session.chapter_index(), 1);

        assert!(session.previous_chapter().expect("previous chapter"));
        assert_eq!(session.chapter_index(), 0);
        assert!(!session.previous_chapter().expect("at start is a no-op"));
    }

    #[test]
    fn session_jumps_by_index_and_reports_progress_bounds() {
        let mut session = AndroidReaderSession::open(id("book-2"), &three_chapter_epub_bytes())
            .expect("three-chapter EPUB should open");

        assert_eq!(session.chapter_count(), 3);
        assert_eq!(session.progress_percent(), 0);
        session.jump_to_chapter(1).expect("middle chapter");
        assert_eq!(session.chapter_index(), 1);
        assert!(session.current_text().contains("第二章の本文"));
        assert_eq!(session.progress_percent(), 50);
        session.go_to_chapter(2).expect("last chapter");
        assert_eq!(session.progress_percent(), 100);

        let err = session.go_to_chapter(9).expect_err("out of range");
        assert!(matches!(err, CoreError::Validation(_)));
        assert_eq!(session.chapter_index(), 2);
        assert_eq!(session.progress_percent(), 100);
    }

    #[test]
    fn session_resumes_at_saved_chapter_and_rejects_invalid_input() {
        let session = AndroidReaderSession::open_at(id("book-3"), &sample_epub_bytes(), 1)
            .expect("saved chapter should resume");
        assert_eq!(session.chapter_index(), 1);
        assert!(session.current_text().contains("第二章の本文"));

        let err = match AndroidReaderSession::open_at(id("book-3"), &sample_epub_bytes(), 2) {
            Ok(_) => panic!("out-of-range start should fail"),
            Err(err) => err,
        };
        assert!(matches!(err, CoreError::Validation(_)));
        assert!(AndroidReaderSession::open(id("book-3"), b"broken").is_err());
    }

    #[test]
    fn progress_percent_covers_empty_single_and_multi_chapter_books() {
        assert_eq!(progress_percent_for(0, 0), 0);
        assert_eq!(progress_percent_for(0, 1), 100);
        assert_eq!(progress_percent_for(0, 2), 0);
        assert_eq!(progress_percent_for(1, 2), 100);
        assert_eq!(progress_percent_for(0, 3), 0);
        assert_eq!(progress_percent_for(1, 3), 50);
        assert_eq!(progress_percent_for(2, 3), 100);
        assert_eq!(progress_percent_for(99, 3), 100);
    }

    #[test]
    fn session_switches_theme_and_clamps_font_size() {
        let mut session = AndroidReaderSession::open(id("book-4"), &sample_epub_bytes())
            .expect("sample EPUB should open");

        assert_eq!(session.theme(), Theme::Dark);
        session.set_theme(Theme::Light);
        assert_eq!(session.theme(), Theme::Light);
        assert_eq!(session.cycle_theme(), Theme::Sepia);
        assert_eq!(session.cycle_theme(), Theme::Dark);
        session.set_theme(Theme::Sepia);

        for _ in 0..20 {
            session.increase_font_size();
        }
        assert_eq!(
            session.font_size_step(),
            crate::persistence::MAX_FONT_SIZE_STEP
        );
        assert_eq!(
            session.font_size(),
            crate::persistence::FONT_SIZES[crate::persistence::MAX_FONT_SIZE_STEP as usize]
        );
        for _ in 0..20 {
            session.decrease_font_size();
        }
        assert_eq!(
            session.font_size_step(),
            crate::persistence::MIN_FONT_SIZE_STEP
        );

        session.set_line_height(LineHeight::Relaxed);
        assert_eq!(session.line_height(), LineHeight::Relaxed);
        assert_eq!(session.cycle_width_preset(), WidthPreset::Wide);
        session.set_width_preset(WidthPreset::Narrow);
        assert_eq!(session.width_preset(), WidthPreset::Narrow);
        assert_eq!(session.settings().theme, Theme::Sepia);
    }

    #[test]
    fn search_current_chapter_is_case_insensitive_and_tracks_hits() {
        let mut session = AndroidReaderSession::open(id("book-5"), &search_epub_bytes())
            .expect("search EPUB should open");

        assert_eq!(session.search_current_chapter("ALPHA").unwrap(), 2);
        assert_eq!(session.search_hit_count(), 2);
        assert_eq!(session.search_cursor(), None);
        let hits = session.search_hits().to_vec();
        assert!(hits.iter().all(|hit| hit.chapter_index == 0));
        assert_eq!(hits[0].matched_text, "Alpha");
        assert_eq!(hits[1].matched_text, "alpha");
        assert!(hits[0].snippet.contains("beta"));

        let first = session.next_search_hit().unwrap().expect("first hit");
        assert_eq!(first.start, hits[0].start);
        assert_eq!(session.search_cursor(), Some(0));
        let second = session.next_search_hit().unwrap().expect("second hit");
        assert_eq!(second.start, hits[1].start);
        let wrapped = session.next_search_hit().unwrap().expect("wrapped hit");
        assert_eq!(wrapped.start, hits[0].start);
        let previous = session
            .previous_search_hit()
            .unwrap()
            .expect("previous hit");
        assert_eq!(previous.start, hits[1].start);
        assert_eq!(session.current_search_hit().unwrap().start, hits[1].start);

        assert_eq!(session.search_current_chapter("").unwrap(), 0);
        assert_eq!(session.search_hit_count(), 0);
        assert!(session.next_search_hit().unwrap().is_none());
    }

    #[test]
    fn search_all_chapters_counts_hits_and_navigates_across_chapters() {
        let mut session = AndroidReaderSession::open(id("book-6"), &search_epub_bytes())
            .expect("search EPUB should open");

        assert_eq!(session.search_all_chapters("alpha").unwrap(), 3);
        session.jump_to_chapter(1).expect("second chapter");
        assert_eq!(session.search_current_chapter("ärger").unwrap(), 2);
        assert_eq!(session.search_all_chapters("ÄRGER").unwrap(), 2);
        assert_eq!(session.search_all_chapters("alpha").unwrap(), 3);
        assert_eq!(session.search_hit_count(), 3);

        let first = session.next_search_hit().unwrap().expect("first hit");
        assert_eq!(first.chapter_index, 0);
        assert_eq!(session.chapter_index(), 0);
        let second = session.next_search_hit().unwrap().expect("second hit");
        assert_eq!(second.chapter_index, 0);
        let third = session.next_search_hit().unwrap().expect("third hit");
        assert_eq!(third.chapter_index, 1);
        assert_eq!(session.chapter_index(), 1);
        assert!(session.current_text().contains("ALPHA"));

        let previous = session
            .previous_search_hit()
            .unwrap()
            .expect("previous hit");
        assert_eq!(previous.chapter_index, 0);
        assert_eq!(session.chapter_index(), 0);
        let last = session.previous_search_hit().unwrap().expect("first hit");
        assert_eq!(last.chapter_index, 0);
        assert_eq!(session.chapter_index(), 0);
        let wrapped = session
            .previous_search_hit()
            .unwrap()
            .expect("wrapped previous hit");
        assert_eq!(wrapped.chapter_index, 1);
        assert_eq!(session.chapter_index(), 1);
    }

    #[test]
    fn case_insensitive_offsets_stay_valid_for_unicode_expansions() {
        let text = "Straße Ärger İstanbul";
        let matches = find_case_insensitive(text, "ÄRGER");
        assert_eq!(matches.len(), 1);
        assert_eq!(&text[matches[0].0..matches[0].1], "Ärger");

        let dotted = find_case_insensitive(text, "İSTANBUL");
        assert_eq!(dotted.len(), 1);
        assert_eq!(&text[dotted[0].0..dotted[0].1], "İstanbul");

        assert!(find_case_insensitive(text, "").is_empty());
        assert!(find_case_insensitive(text, "not-present").is_empty());
    }
}
