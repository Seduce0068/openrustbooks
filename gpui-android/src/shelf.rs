//! UI-independent shelf model for the GPUI Android reader.

use crate::book::{BookSummary, summarize_epub};
use crate::reader::progress_percent_for;
use openrustbooks_core::{CoreError, CoreResult, DocumentId};
use std::time::SystemTime;

pub const UNTITLED: &str = "（無題）";
pub const UNKNOWN_AUTHOR: &str = "（著者不明）";

/// One book tracked by the shelf, including its current chapter position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShelfBook {
    pub id: DocumentId,
    pub title: Option<String>,
    pub authors: Vec<String>,
    pub chapter_count: usize,
    pub chapter_index: usize,
    pub last_viewed_at: Option<SystemTime>,
    pub(crate) epub_bytes: Vec<u8>,
}

impl ShelfBook {
    fn from_summary(id: DocumentId, summary: BookSummary, epub_bytes: &[u8]) -> Self {
        Self {
            id,
            title: summary.title,
            authors: summary.authors,
            chapter_count: summary.chapter_count,
            chapter_index: 0,
            last_viewed_at: None,
            epub_bytes: epub_bytes.to_vec(),
        }
    }

    pub fn display_title(&self) -> &str {
        self.title
            .as_deref()
            .map(str::trim)
            .filter(|title| !title.is_empty())
            .unwrap_or(UNTITLED)
    }

    pub fn display_authors(&self) -> String {
        let names: Vec<&str> = self
            .authors
            .iter()
            .map(|name| name.trim())
            .filter(|name| !name.is_empty())
            .collect();
        if names.is_empty() {
            UNKNOWN_AUTHOR.to_string()
        } else {
            names.join("、")
        }
    }

    pub fn position_label(&self) -> String {
        if self.chapter_count == 0 {
            return "0 / 0".to_string();
        }
        let current = self
            .chapter_index
            .min(self.chapter_count - 1)
            .saturating_add(1);
        format!("{current} / {}", self.chapter_count)
    }

    pub fn progress_percent(&self) -> u8 {
        progress_percent_for(self.chapter_index, self.chapter_count)
    }
}

/// In-memory shelf with fail-closed EPUB import and chapter progress updates.
#[derive(Debug, Default)]
pub struct Shelf {
    books: Vec<ShelfBook>,
}

impl Shelf {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn books(&self) -> &[ShelfBook] {
        &self.books
    }

    pub fn len(&self) -> usize {
        self.books.len()
    }

    pub fn is_empty(&self) -> bool {
        self.books.is_empty()
    }

    pub fn get(&self, id: &DocumentId) -> Option<&ShelfBook> {
        self.books.iter().find(|book| &book.id == id)
    }

    /// Original EPUB bytes retained for opening the reader session.
    pub fn epub_bytes(&self, id: &DocumentId) -> CoreResult<&[u8]> {
        let book = self
            .get(id)
            .ok_or_else(|| CoreError::DocumentNotFound(id.as_str().to_string()))?;
        Ok(&book.epub_bytes)
    }

    pub fn import_epub(&mut self, id: DocumentId, bytes: &[u8]) -> CoreResult<()> {
        if self.get(&id).is_some() {
            return Err(CoreError::validation("同じ本棚 ID の本が既に存在します"));
        }
        let summary = summarize_epub(bytes)?;
        self.books.push(ShelfBook::from_summary(id, summary, bytes));
        Ok(())
    }

    /// Replace an existing book's EPUB bytes while preserving its reading progress.
    ///
    /// The new bytes are parsed before any mutation so an invalid EPUB fails
    /// closed without touching the current shelf entry.
    pub fn replace_epub(&mut self, id: DocumentId, bytes: &[u8]) -> CoreResult<()> {
        let Some(position) = self.books.iter().position(|book| book.id == id) else {
            return Err(CoreError::DocumentNotFound(id.as_str().to_string()));
        };
        let summary = summarize_epub(bytes)?;
        if summary.chapter_count == 0 {
            return Err(CoreError::validation(
                "章が 1 つもない EPUB は登録できません",
            ));
        }
        let (chapter_index, last_viewed_at) = {
            let existing = &self.books[position];
            (
                existing.chapter_index.min(summary.chapter_count - 1),
                existing.last_viewed_at,
            )
        };
        let mut replacement = ShelfBook::from_summary(id, summary, bytes);
        replacement.chapter_index = chapter_index;
        replacement.last_viewed_at = last_viewed_at;
        self.books[position] = replacement;
        Ok(())
    }

    pub fn remove(&mut self, id: &DocumentId) -> bool {
        let before = self.books.len();
        self.books.retain(|book| &book.id != id);
        self.books.len() != before
    }

    pub fn set_chapter_index(&mut self, id: &DocumentId, index: usize) -> CoreResult<()> {
        let book = self
            .books
            .iter_mut()
            .find(|book| &book.id == id)
            .ok_or_else(|| CoreError::DocumentNotFound(id.as_str().to_string()))?;
        if index >= book.chapter_count {
            return Err(CoreError::validation("章 index が範囲外です"));
        }
        book.chapter_index = index;
        book.last_viewed_at = Some(SystemTime::now());
        Ok(())
    }

    /// Restore a persisted chapter position without altering the saved time.
    pub fn restore_chapter_position(
        &mut self,
        id: &DocumentId,
        index: usize,
        last_viewed_at: Option<SystemTime>,
    ) -> CoreResult<()> {
        let book = self
            .books
            .iter_mut()
            .find(|book| &book.id == id)
            .ok_or_else(|| CoreError::DocumentNotFound(id.as_str().to_string()))?;
        if index >= book.chapter_count {
            return Err(CoreError::validation("章 index が範囲外です"));
        }
        book.chapter_index = index;
        book.last_viewed_at = last_viewed_at;
        Ok(())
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
    fn shelf_imports_epub_and_tracks_progress() {
        let mut shelf = Shelf::new();
        let book_id = id("shelf-book-1");
        shelf
            .import_epub(book_id.clone(), &sample_epub_bytes())
            .expect("sample EPUB should import");

        assert_eq!(shelf.len(), 1);
        let book = shelf.get(&book_id).expect("book should exist");
        assert_eq!(book.display_title(), "テスト本");
        assert_eq!(book.display_authors(), "著者A");
        assert_eq!(book.chapter_count, 2);
        assert_eq!(book.position_label(), "1 / 2");

        shelf
            .set_chapter_index(&book_id, 1)
            .expect("second chapter should be valid");
        assert_eq!(shelf.get(&book_id).unwrap().position_label(), "2 / 2");
        assert!(shelf.set_chapter_index(&book_id, 2).is_err());
        assert_eq!(shelf.get(&book_id).unwrap().position_label(), "2 / 2");
    }

    #[test]
    fn shelf_rejects_duplicates_and_invalid_epub_without_changes() {
        let mut shelf = Shelf::new();
        let book_id = id("shelf-book-1");

        assert!(shelf.import_epub(book_id.clone(), b"broken").is_err());
        assert!(shelf.is_empty());

        shelf
            .import_epub(book_id.clone(), &sample_epub_bytes())
            .expect("sample EPUB should import");
        assert!(
            shelf
                .import_epub(book_id.clone(), &sample_epub_bytes())
                .is_err()
        );
        assert!(shelf.import_epub(id("shelf-book-2"), b"broken").is_err());
        assert_eq!(shelf.len(), 1);
        assert!(shelf.remove(&book_id));
        assert!(shelf.is_empty());
    }

    #[test]
    fn shelf_replaces_epub_atomically_and_preserves_progress() {
        let mut shelf = Shelf::new();
        let book_id = id("shelf-replace");
        shelf
            .import_epub(book_id.clone(), &sample_epub_bytes())
            .expect("sample EPUB should import");
        shelf.set_chapter_index(&book_id, 1).expect("chapter index");

        assert!(shelf.replace_epub(book_id.clone(), b"broken").is_err());
        let book = shelf.get(&book_id).expect("book should remain");
        assert_eq!(book.chapter_count, 2);
        assert_eq!(book.chapter_index, 1);

        shelf
            .replace_epub(book_id.clone(), &three_chapter_epub_bytes())
            .expect("valid replacement");
        let book = shelf.get(&book_id).expect("book should exist");
        assert_eq!(book.chapter_count, 3);
        assert_eq!(book.chapter_index, 1);
        assert!(book.last_viewed_at.is_some());
    }

    #[test]
    fn shelf_restores_chapter_position_without_touching_time_on_invalid_index() {
        let mut shelf = Shelf::new();
        let book_id = id("shelf-book-restore");
        shelf
            .import_epub(book_id.clone(), &sample_epub_bytes())
            .expect("sample EPUB should import");
        let saved_time = SystemTime::UNIX_EPOCH;
        shelf
            .restore_chapter_position(&book_id, 1, Some(saved_time))
            .expect("saved chapter should restore");
        let book = shelf.get(&book_id).expect("book should exist");
        assert_eq!(book.chapter_index, 1);
        assert_eq!(book.last_viewed_at, Some(saved_time));

        assert!(shelf.restore_chapter_position(&book_id, 2, None).is_err());
        assert_eq!(shelf.get(&book_id).unwrap().chapter_index, 1);
    }
}
