//! UI-independent bookshelf drawing model.

use crate::shelf::Shelf;

pub const BOOKSHELF_TITLE: &str = "本棚";
pub const EMPTY_BOOKSHELF_TITLE: &str = "本棚は空です";
pub const EMPTY_BOOKSHELF_HINT: &str = "SAF から EPUB を選んで追加してください";
pub const SAF_IMPORT_LABEL: &str = "EPUB を取り込む";
pub const OPEN_BOOK_LABEL: &str = "開く";

/// One book row rendered on the bookshelf screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookshelfBookView {
    pub id: String,
    pub title: String,
    pub authors: String,
    pub chapter_count: usize,
    pub chapter_index: usize,
    pub position_label: String,
    pub progress_percent: u8,
}

/// Snapshot of everything the bookshelf view needs to draw and act.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookshelfView {
    pub title: &'static str,
    pub books: Vec<BookshelfBookView>,
    pub empty: bool,
    pub empty_title: &'static str,
    pub empty_hint: &'static str,
    pub import_button_label: &'static str,
    pub import_enabled: bool,
    pub open_button_label: &'static str,
    pub total_books: usize,
}

impl BookshelfView {
    pub fn from_shelf(shelf: &Shelf) -> Self {
        let books: Vec<BookshelfBookView> = shelf
            .books()
            .iter()
            .map(|book| BookshelfBookView {
                id: book.id.as_str().to_string(),
                title: book.display_title().to_string(),
                authors: book.display_authors(),
                chapter_count: book.chapter_count,
                chapter_index: book.chapter_index,
                position_label: book.position_label(),
                progress_percent: book.progress_percent(),
            })
            .collect();
        let total_books = books.len();
        Self {
            title: BOOKSHELF_TITLE,
            books,
            empty: shelf.is_empty(),
            empty_title: EMPTY_BOOKSHELF_TITLE,
            empty_hint: EMPTY_BOOKSHELF_HINT,
            import_button_label: SAF_IMPORT_LABEL,
            import_enabled: true,
            open_button_label: OPEN_BOOK_LABEL,
            total_books,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::sample_epub_bytes;
    use openrustbooks_core::DocumentId;

    #[test]
    fn bookshelf_view_maps_books_and_empty_state() {
        let empty = BookshelfView::from_shelf(&Shelf::new());
        assert!(empty.empty);
        assert_eq!(empty.total_books, 0);
        assert_eq!(empty.import_button_label, SAF_IMPORT_LABEL);
        assert_eq!(empty.empty_title, EMPTY_BOOKSHELF_TITLE);

        let mut shelf = Shelf::new();
        let id = DocumentId::from_string("bookshelf-view-book".to_string());
        shelf
            .import_epub(id.clone(), &sample_epub_bytes())
            .expect("sample epub");
        shelf.set_chapter_index(&id, 1).expect("chapter index");
        let view = BookshelfView::from_shelf(&shelf);
        assert!(!view.empty);
        assert_eq!(view.total_books, 1);
        assert_eq!(view.books[0].id, "bookshelf-view-book");
        assert_eq!(view.books[0].title, "テスト本");
        assert_eq!(view.books[0].authors, "著者A");
        assert_eq!(view.books[0].position_label, "2 / 2");
        assert_eq!(view.books[0].progress_percent, 100);
        assert_eq!(view.books[0].chapter_count, 2);
    }
}
