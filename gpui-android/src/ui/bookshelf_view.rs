//! UI-independent bookshelf drawing model.

use crate::shelf::Shelf;

pub const BOOKSHELF_TITLE: &str = "本棚";
pub const EMPTY_BOOKSHELF_TITLE: &str = "本棚は空です";
pub const EMPTY_BOOKSHELF_HINT: &str = "SAF から EPUB を選んで追加してください";
pub const SAF_IMPORT_LABEL: &str = "EPUB を取り込む";
pub const OPEN_BOOK_LABEL: &str = "開く";
pub const WEB_NOVEL_URL_PLACEHOLDER: &str = "Web 小説 URL（https://...）";
pub const WEB_NOVEL_REGISTER_LABEL: &str = "Web 小説を登録";
pub const WEB_NOVEL_UPDATE_LABEL: &str = "新着を確認";
pub const WEB_NOVEL_PREFIX: &str = "web-novel:";

/// Snapshot of Web novel URL input, registration, and update state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebNovelView {
    pub url_input: String,
    pub input_placeholder: &'static str,
    pub register_label: &'static str,
    pub update_label: &'static str,
    pub last_shared_url: Option<String>,
    pub last_registered_id: Option<String>,
    pub last_updated_id: Option<String>,
}

impl Default for WebNovelView {
    fn default() -> Self {
        Self {
            url_input: String::new(),
            input_placeholder: WEB_NOVEL_URL_PLACEHOLDER,
            register_label: WEB_NOVEL_REGISTER_LABEL,
            update_label: WEB_NOVEL_UPDATE_LABEL,
            last_shared_url: None,
            last_registered_id: None,
            last_updated_id: None,
        }
    }
}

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
    pub web_novel: WebNovelView,
}

impl BookshelfView {
    pub fn from_shelf(shelf: &Shelf) -> Self {
        Self::from_shelf_with_web_novel(shelf, WebNovelView::default())
    }

    pub fn from_shelf_with_web_novel(shelf: &Shelf, web_novel: WebNovelView) -> Self {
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
            web_novel,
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
        assert_eq!(empty.web_novel, WebNovelView::default());
        assert_eq!(empty.web_novel.input_placeholder, WEB_NOVEL_URL_PLACEHOLDER);
        assert_eq!(empty.web_novel.register_label, WEB_NOVEL_REGISTER_LABEL);
        assert_eq!(empty.web_novel.update_label, WEB_NOVEL_UPDATE_LABEL);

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

    #[test]
    fn bookshelf_view_exposes_web_novel_snapshot() {
        let web_novel = WebNovelView {
            url_input: "https://example.invalid/novel/001/".to_string(),
            last_shared_url: Some("https://example.invalid/novel/002/".to_string()),
            last_registered_id: Some("web-novel:https://example.invalid/novel/002/".to_string()),
            last_updated_id: Some("web-novel:https://example.invalid/novel/001/".to_string()),
            ..WebNovelView::default()
        };
        let view = BookshelfView::from_shelf_with_web_novel(&Shelf::new(), web_novel.clone());
        assert_eq!(view.web_novel, web_novel);
        assert_eq!(
            view.web_novel.last_shared_url.as_deref(),
            Some("https://example.invalid/novel/002/")
        );
    }
}
