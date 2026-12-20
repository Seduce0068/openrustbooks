//! EPUB summary parsing built on `openrustbooks-core`.

use crate::MAX_INPUT_BYTES;
use openrustbooks_core::{CoreError, CoreResult, EpubBook};

/// One table-of-contents entry in the UI-independent shelf/reader model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TocSummary {
    pub title: String,
    pub depth: usize,
}

/// Parsed book summary shared by the Android shelf and future GPUI views.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookSummary {
    pub title: Option<String>,
    pub authors: Vec<String>,
    pub chapter_count: usize,
    pub toc: Vec<TocSummary>,
    pub first_chapter_text: Option<String>,
}

/// Parse EPUB bytes through `openrustbooks-core` and keep only UI-facing data.
///
/// The input size limit is checked before decompression so oversized files
/// fail closed with [`CoreError::Validation`].
pub fn summarize_epub(bytes: &[u8]) -> CoreResult<BookSummary> {
    if bytes.len() as u64 > MAX_INPUT_BYTES {
        return Err(CoreError::validation(format!(
            "EPUB の入力サイズが上限を超えています: {MAX_INPUT_BYTES}"
        )));
    }
    let book = EpubBook::open(bytes)?;
    let metadata = book.metadata();
    let toc = book
        .toc()?
        .into_iter()
        .map(|entry| TocSummary {
            title: entry.title,
            depth: entry.depth,
        })
        .collect();
    let first_chapter_text = if book.chapters().is_empty() {
        None
    } else {
        Some(book.chapter_text(0)?)
    };
    Ok(BookSummary {
        title: metadata.title.clone(),
        authors: metadata.creators.clone(),
        chapter_count: book.chapters().len(),
        toc,
        first_chapter_text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::sample_epub_bytes;

    #[test]
    fn summarize_epub_reads_core_metadata_and_chapters() {
        let summary = summarize_epub(&sample_epub_bytes()).expect("sample EPUB should parse");

        assert_eq!(summary.title.as_deref(), Some("テスト本"));
        assert_eq!(summary.authors, vec!["著者A".to_string()]);
        assert_eq!(summary.chapter_count, 2);
        assert_eq!(summary.toc.len(), 2);
        assert_eq!(summary.toc[0].title, "第一章");
        assert_eq!(summary.toc[1].title, "第二章");
        assert!(
            summary
                .first_chapter_text
                .as_deref()
                .is_some_and(|text| text.contains("第一章の本文"))
        );
    }

    #[test]
    fn summarize_epub_rejects_invalid_bytes() {
        assert!(summarize_epub(b"not an epub").is_err());
    }
}
