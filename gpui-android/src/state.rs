//! Type-safe screen state connecting the shelf and reader models.

use crate::reader::AndroidReaderSession;
use crate::shelf::Shelf;
use openrustbooks_core::{CoreError, CoreResult, DocumentId};

/// Top-level screen in the GPUI Android host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Bookshelf,
    Reader,
}

/// Application state for shelf/reader transitions.
pub struct AppState {
    shelf: Shelf,
    screen: Screen,
    reader: Option<AndroidReaderSession>,
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

impl AppState {
    pub fn new() -> Self {
        Self {
            shelf: Shelf::new(),
            screen: Screen::Bookshelf,
            reader: None,
        }
    }

    pub fn shelf(&self) -> &Shelf {
        &self.shelf
    }

    pub fn screen(&self) -> Screen {
        self.screen
    }

    pub fn reader(&self) -> Option<&AndroidReaderSession> {
        self.reader.as_ref()
    }

    /// Register an EPUB on the shelf while remaining on the bookshelf screen.
    pub fn import_epub(&mut self, id: DocumentId, bytes: &[u8]) -> CoreResult<()> {
        if self.screen != Screen::Bookshelf {
            return Err(CoreError::validation("本棚画面でのみ EPUB を追加できます"));
        }
        self.shelf.import_epub(id, bytes)
    }

    /// Open a shelf book in the reader at its saved chapter.
    pub fn open_book(&mut self, id: &DocumentId) -> CoreResult<()> {
        if self.screen != Screen::Bookshelf {
            return Err(CoreError::validation("既にリーダーを開いています"));
        }
        let start_chapter = self
            .shelf
            .get(id)
            .ok_or_else(|| CoreError::DocumentNotFound(id.as_str().to_string()))?
            .chapter_index;
        let reader = {
            let bytes = self.shelf.epub_bytes(id)?;
            AndroidReaderSession::open_at(id.clone(), bytes, start_chapter)?
        };
        self.shelf.set_chapter_index(id, reader.chapter_index())?;
        self.reader = Some(reader);
        self.screen = Screen::Reader;
        Ok(())
    }

    /// Move forward and mirror the resulting progress onto the shelf.
    pub fn next_chapter(&mut self) -> CoreResult<bool> {
        let moved = self.active_reader_mut()?.next_chapter()?;
        if moved {
            self.sync_reader_to_shelf()?;
        }
        Ok(moved)
    }

    /// Move backward and mirror the resulting progress onto the shelf.
    pub fn previous_chapter(&mut self) -> CoreResult<bool> {
        let moved = self.active_reader_mut()?.previous_chapter()?;
        if moved {
            self.sync_reader_to_shelf()?;
        }
        Ok(moved)
    }

    /// Jump to a chapter and mirror the resulting progress onto the shelf.
    pub fn jump_to_chapter(&mut self, index: usize) -> CoreResult<()> {
        self.active_reader_mut()?.jump_to_chapter(index)?;
        self.sync_reader_to_shelf()
    }

    /// Return to the bookshelf after persisting the latest chapter position.
    pub fn return_to_bookshelf(&mut self) -> CoreResult<()> {
        if self.reader.is_some() {
            self.sync_reader_to_shelf()?;
        }
        self.reader = None;
        self.screen = Screen::Bookshelf;
        Ok(())
    }

    fn active_reader_mut(&mut self) -> CoreResult<&mut AndroidReaderSession> {
        if self.screen != Screen::Reader {
            return Err(CoreError::validation("リーダーが開かれていません"));
        }
        self.reader
            .as_mut()
            .ok_or_else(|| CoreError::validation("リーダーが開かれていません"))
    }

    fn sync_reader_to_shelf(&mut self) -> CoreResult<()> {
        let reader = self
            .reader
            .as_ref()
            .ok_or_else(|| CoreError::validation("リーダーが開かれていません"))?;
        let id = reader.book_id().clone();
        let index = reader.chapter_index();
        self.shelf.set_chapter_index(&id, index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::three_chapter_epub_bytes;

    fn id(value: &str) -> DocumentId {
        DocumentId::from_string(value.to_string())
    }

    #[test]
    fn bookshelf_to_reader_flow_updates_progress_and_returns() {
        let mut state = AppState::new();
        let book_id = id("flow-book");

        assert_eq!(state.screen(), Screen::Bookshelf);
        assert!(state.reader().is_none());
        state
            .import_epub(book_id.clone(), &three_chapter_epub_bytes())
            .expect("shelf import");
        assert_eq!(state.shelf().len(), 1);
        assert!(
            state
                .shelf()
                .get(&book_id)
                .expect("book exists")
                .last_viewed_at
                .is_none()
        );

        state.open_book(&book_id).expect("open book");
        assert_eq!(state.screen(), Screen::Reader);
        let reader = state.reader().expect("reader active");
        assert_eq!(reader.chapter_index(), 0);
        assert!(reader.current_text().contains("第一章の本文"));
        assert_eq!(reader.progress_percent(), 0);
        let shelf_book = state.shelf().get(&book_id).expect("book exists");
        assert_eq!(shelf_book.chapter_index, 0);
        assert_eq!(shelf_book.progress_percent(), 0);
        assert!(shelf_book.last_viewed_at.is_some());

        assert!(state.next_chapter().expect("next chapter"));
        let shelf_book = state.shelf().get(&book_id).expect("book exists");
        assert_eq!(shelf_book.chapter_index, 1);
        assert_eq!(shelf_book.progress_percent(), 50);
        assert_eq!(shelf_book.position_label(), "2 / 3");
        let reader = state.reader().expect("reader active");
        assert!(reader.current_text().contains("第二章の本文"));
        assert_eq!(reader.progress_percent(), 50);

        state.jump_to_chapter(2).expect("jump to last chapter");
        let shelf_book = state.shelf().get(&book_id).expect("book exists");
        assert_eq!(shelf_book.chapter_index, 2);
        assert_eq!(shelf_book.progress_percent(), 100);
        assert_eq!(shelf_book.position_label(), "3 / 3");
        assert!(
            state
                .reader()
                .unwrap()
                .current_text()
                .contains("第三章の本文")
        );

        assert!(!state.next_chapter().expect("already at end"));
        assert!(state.previous_chapter().expect("previous chapter"));
        assert_eq!(state.reader().unwrap().chapter_index(), 1);
        assert_eq!(state.shelf().get(&book_id).unwrap().progress_percent(), 50);
        assert!(state.jump_to_chapter(0).is_ok());
        assert!(state.jump_to_chapter(9).is_err());
        assert_eq!(state.reader().unwrap().chapter_index(), 0);

        assert!(state.next_chapter().expect("next chapter"));
        state.return_to_bookshelf().expect("return to shelf");
        assert_eq!(state.screen(), Screen::Bookshelf);
        assert!(state.reader().is_none());
        let shelf_book = state.shelf().get(&book_id).expect("book exists");
        assert_eq!(shelf_book.chapter_index, 1);
        assert_eq!(shelf_book.progress_percent(), 50);
        assert!(shelf_book.last_viewed_at.is_some());

        state.open_book(&book_id).expect("reopen at saved chapter");
        let reader = state.reader().expect("reader active");
        assert_eq!(reader.chapter_index(), 1);
        assert!(reader.current_text().contains("第二章の本文"));
    }

    #[test]
    fn state_rejects_invalid_screen_transitions_without_mutation() {
        let mut state = AppState::new();
        let book_id = id("state-book");
        assert!(state.next_chapter().is_err());
        assert!(state.previous_chapter().is_err());
        assert!(state.jump_to_chapter(0).is_err());

        let missing = id("missing");
        assert!(matches!(
            state.open_book(&missing).err(),
            Some(CoreError::DocumentNotFound(_))
        ));
        state.return_to_bookshelf().expect("idempotent return");
        assert_eq!(state.screen(), Screen::Bookshelf);

        state
            .import_epub(book_id.clone(), &three_chapter_epub_bytes())
            .expect("shelf import");
        state.open_book(&book_id).expect("open book");
        assert!(
            state
                .import_epub(id("second"), &three_chapter_epub_bytes())
                .is_err()
        );
        assert!(state.open_book(&book_id).is_err());
    }
}
