//! UI-independent reader session built on `openrustbooks-core` EPUB parsing.

use crate::MAX_INPUT_BYTES;
use openrustbooks_core::{CoreError, CoreResult, DocumentId, EpubBook};

/// One spine chapter exposed by the reader model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReaderChapter {
    pub index: usize,
    pub title: String,
    pub depth: usize,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{sample_epub_bytes, three_chapter_epub_bytes};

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
}
