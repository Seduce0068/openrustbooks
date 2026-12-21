//! Bounded bookmark and reading-history models shared with persistence.

use serde::{Deserialize, Serialize};

pub const MAX_BOOKMARKS: usize = 64;
pub const MAX_BOOKMARK_LABEL_CHARS: usize = 80;
pub const MAX_READING_HISTORY: usize = 20;

/// Saved bookmark pointing at one chapter of one book.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Bookmark {
    pub book_id: String,
    pub chapter_index: usize,
    pub label: String,
}

impl Bookmark {
    /// Return a trimmed, bounded bookmark, dropping empty identifiers/labels.
    pub fn sanitized(mut self) -> Option<Self> {
        let book_id = self.book_id.trim();
        if book_id.is_empty() {
            return None;
        }
        let label = sanitize_bookmark_label(&self.label)?;
        self.book_id = book_id.to_string();
        self.label = label;
        Some(self)
    }
}

/// Trim a bookmark label and cap its length in Unicode scalar values.
pub fn sanitize_bookmark_label(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(trimmed.chars().take(MAX_BOOKMARK_LABEL_CHARS).collect())
}

/// Deduplicate by `(book_id, chapter_index)`, drop invalid entries, and cap.
pub fn sanitize_bookmarks(bookmarks: Vec<Bookmark>) -> Vec<Bookmark> {
    let mut sanitized = Vec::new();
    for bookmark in bookmarks {
        let Some(bookmark) = bookmark.sanitized() else {
            continue;
        };
        let duplicate = sanitized.iter().any(|existing: &Bookmark| {
            existing.book_id == bookmark.book_id && existing.chapter_index == bookmark.chapter_index
        });
        if duplicate {
            continue;
        }
        sanitized.push(bookmark);
        if sanitized.len() >= MAX_BOOKMARKS {
            break;
        }
    }
    sanitized
}

/// Drop blank entries, deduplicate book IDs keeping the first, and cap.
pub fn sanitize_reading_history(history: Vec<String>) -> Vec<String> {
    let mut sanitized = Vec::new();
    for book_id in history {
        let book_id = book_id.trim();
        if book_id.is_empty() {
            continue;
        }
        if sanitized
            .iter()
            .any(|existing: &String| existing.as_str() == book_id)
        {
            continue;
        }
        sanitized.push(book_id.to_string());
        if sanitized.len() >= MAX_READING_HISTORY {
            break;
        }
    }
    sanitized
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_reading_history_trims_and_deduplicates_padded_ids() {
        let history = sanitize_reading_history(vec![
            "  synthetic-book-a  ".to_string(),
            "synthetic-book-a".to_string(),
            "\tsynthetic-book-b\n".to_string(),
            " \t ".to_string(),
            " synthetic-book-a ".to_string(),
        ]);
        assert_eq!(history, vec!["synthetic-book-a", "synthetic-book-b"]);
    }
}
