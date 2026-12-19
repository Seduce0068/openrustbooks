//! Pure helpers for the GPUI viewer: book opening, chapter navigation and
//! display strings. Kept free of GPUI types so the behaviour is unit-testable
//! without a graphics window.

use openrustbooks_core::{EpubBook, EpubChapter, EpubMetadata, EpubTocEntry};
use std::collections::HashMap;
use std::sync::Arc;

/// Same upper bound as the core reader input gate.
pub const MAX_INPUT_BYTES: u64 = 256 * 1024 * 1024;

pub const UNTITLED: &str = "（無題）";
pub const UNKNOWN_AUTHOR: &str = "（著者不明）";
pub const NO_CHAPTERS: &str = "（章なし）";
pub const EMPTY_BOOK: &str = "表示できる章がありません。";
pub const OPEN_ERROR: &str = "EPUB を開けませんでした";
pub const CHAPTER_ERROR: &str = "章を読み込めませんでした";

/// Build a non-empty title for the header.
pub fn display_title(metadata: &EpubMetadata) -> String {
    metadata
        .title
        .as_deref()
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .unwrap_or(UNTITLED)
        .to_string()
}

/// Build a non-empty author line for the header.
pub fn display_authors(metadata: &EpubMetadata) -> String {
    let names: Vec<&str> = metadata
        .creators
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

/// Human-readable chapter position, e.g. `3 / 12`.
pub fn chapter_label(index: usize, total: usize) -> String {
    let display = if total == 0 {
        0
    } else {
        index.min(total - 1).saturating_add(1)
    };
    format!("{display} / {total}")
}

/// Clamp a chapter index to the available range.
pub fn next_index(index: usize, total: usize) -> usize {
    if total == 0 {
        0
    } else {
        index.saturating_add(1).min(total - 1)
    }
}

/// Clamp a chapter index to the available range.
pub fn previous_index(index: usize) -> usize {
    index.saturating_sub(1)
}

/// 1 項目分の目次（spine の章 index 付き）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TocItem {
    pub index: usize,
    pub title: Arc<str>,
    pub depth: usize,
}

fn chapter_href_index(chapters: &[EpubChapter]) -> HashMap<&str, usize> {
    let mut index_by_href = HashMap::with_capacity(chapters.len());
    for (index, chapter) in chapters.iter().enumerate() {
        index_by_href.entry(chapter.href.as_str()).or_insert(index);
    }
    index_by_href
}

/// 目次エントリを spine の chapter index へ対応付ける。
///
/// `href` が一致する章だけを残し、目次が空または一致しない場合は全章を
/// `第 N 章` で補完する（章一覧を常に開けるようにする）。
pub fn toc_items(
    entries: &[EpubTocEntry],
    chapters: &[EpubChapter],
    titles: &[String],
) -> Vec<TocItem> {
    let href_index = chapter_href_index(chapters);
    let mut items = Vec::new();
    for entry in entries {
        let Some(&index) = href_index.get(entry.href.as_str()) else {
            continue;
        };
        let title = if entry.title.trim().is_empty() {
            titles
                .get(index)
                .filter(|title| !title.trim().is_empty())
                .cloned()
                .unwrap_or_else(|| format!("第 {} 章", index.saturating_add(1)))
        } else {
            entry.title.trim().to_string()
        };
        items.push(TocItem {
            index,
            title: title.into(),
            depth: entry.depth,
        });
    }
    if items.is_empty() {
        for index in 0..chapters.len() {
            let title = titles
                .get(index)
                .filter(|title| !title.trim().is_empty())
                .map(|title| title.trim().to_string())
                .unwrap_or_else(|| format!("第 {} 章", index.saturating_add(1)));
            items.push(TocItem {
                index,
                title: title.into(),
                depth: 0,
            });
        }
    }
    items
}

/// An opened EPUB plus the currently displayed chapter.
pub struct OpenedBook {
    book: EpubBook,
    index: usize,
    toc: Vec<TocItem>,
    // 表示用の文字列は `Arc<str>` で保持する。GPUI の `SharedString` は
    // `From<Arc<str>>` を持つため、描画のたびに `String` を複製せずに
    // 参照カウントの複製だけで子要素へ渡せる（ADR-0366）。
    title: Arc<str>,
    authors: Arc<str>,
    chapter_title: Arc<str>,
    text: Arc<str>,
}

fn build_toc(book: &EpubBook) -> Vec<TocItem> {
    let chapters = book.chapters();
    if chapters.is_empty() {
        return Vec::new();
    }
    let entries = book.toc().unwrap_or_default();
    let href_index = chapter_href_index(chapters);
    let needs_titles = entries.is_empty()
        || entries.iter().any(|entry| entry.title.trim().is_empty())
        || !entries
            .iter()
            .any(|entry| href_index.contains_key(entry.href.as_str()));
    let titles: Vec<String> = if needs_titles {
        (0..chapters.len())
            .map(|index| {
                book.chapter_title(index)
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| format!("第 {} 章", index.saturating_add(1)))
            })
            .collect()
    } else {
        Vec::new()
    };
    toc_items(&entries, chapters, &titles)
}

impl OpenedBook {
    /// Open EPUB bytes with the core fail-closed reader and select the first chapter.
    pub fn open(bytes: Vec<u8>) -> Result<Self, &'static str> {
        if bytes.len() as u64 > MAX_INPUT_BYTES {
            return Err(OPEN_ERROR);
        }
        let book = EpubBook::open_owned(bytes).map_err(|_| OPEN_ERROR)?;
        let title = display_title(book.metadata());
        let authors = display_authors(book.metadata());
        let toc = build_toc(&book);
        let mut opened = Self {
            book,
            index: 0,
            toc,
            title: title.into(),
            authors: authors.into(),
            chapter_title: NO_CHAPTERS.into(),
            text: EMPTY_BOOK.into(),
        };
        if !opened.book.chapters().is_empty() {
            opened.load(0)?;
        }
        Ok(opened)
    }

    /// Load a chapter by spine index. Out-of-range indices leave the view unchanged.
    pub fn goto(&mut self, index: usize) -> Result<(), &'static str> {
        if index >= self.book.chapters().len() {
            return Ok(());
        }
        self.load(index)
    }

    fn load(&mut self, index: usize) -> Result<(), &'static str> {
        if index >= self.book.chapters().len() {
            return Err(CHAPTER_ERROR);
        }
        let title = self
            .book
            .chapter_title(index)
            .map_err(|_| CHAPTER_ERROR)?
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| format!("第 {} 章", index.saturating_add(1)));
        let text = self.book.chapter_text(index).map_err(|_| CHAPTER_ERROR)?;
        self.index = index;
        self.chapter_title = title.into();
        self.text = text.into();
        Ok(())
    }

    pub fn title(&self) -> &Arc<str> {
        &self.title
    }
    pub fn authors(&self) -> &Arc<str> {
        &self.authors
    }
    pub fn index(&self) -> usize {
        self.index
    }
    pub fn total(&self) -> usize {
        self.book.chapters().len()
    }
    pub fn toc(&self) -> &[TocItem] {
        &self.toc
    }
    pub fn chapter_title(&self) -> &Arc<str> {
        &self.chapter_title
    }
    pub fn text(&self) -> &Arc<str> {
        &self.text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metadata(title: Option<&str>, creators: &[&str]) -> EpubMetadata {
        EpubMetadata {
            title: title.map(str::to_string),
            creators: creators.iter().map(|name| name.to_string()).collect(),
            language: None,
            identifier: None,
            publisher: None,
            date: None,
            modified: None,
            version: None,
        }
    }

    #[test]
    fn title_and_authors_have_fixed_fallbacks() {
        assert_eq!(display_title(&metadata(None, &[])), UNTITLED);
        assert_eq!(display_title(&metadata(Some("  "), &[])), UNTITLED);
        assert_eq!(display_title(&metadata(Some(" 本 "), &[])), "本");
        assert_eq!(display_authors(&metadata(None, &[])), UNKNOWN_AUTHOR);
        assert_eq!(display_authors(&metadata(None, &["  A ", "", "B"])), "A、B");
    }

    #[test]
    fn chapter_position_is_clamped() {
        assert_eq!(chapter_label(0, 0), "0 / 0");
        assert_eq!(chapter_label(2, 12), "3 / 12");
        assert_eq!(next_index(0, 0), 0);
        assert_eq!(next_index(0, 3), 1);
        assert_eq!(next_index(2, 3), 2);
        assert_eq!(previous_index(0), 0);
        assert_eq!(previous_index(2), 1);
    }

    #[test]
    fn toc_items_map_to_spine_and_fallback_to_chapters() {
        let chapters = vec![
            EpubChapter {
                id: "ch1".into(),
                href: "OEBPS/ch1.xhtml".into(),
                media_type: "application/xhtml+xml".into(),
                linear: true,
            },
            EpubChapter {
                id: "ch2".into(),
                href: "OEBPS/ch2.xhtml".into(),
                media_type: "application/xhtml+xml".into(),
                linear: true,
            },
        ];
        let titles = vec!["第一章".to_string(), "第二章".to_string()];
        let entries = vec![
            EpubTocEntry {
                title: " 第一章 ".into(),
                href: "OEBPS/ch1.xhtml".into(),
                fragment: None,
                depth: 0,
            },
            EpubTocEntry {
                title: "外の章".into(),
                href: "OEBPS/other.xhtml".into(),
                fragment: None,
                depth: 1,
            },
            EpubTocEntry {
                title: "第二章".into(),
                href: "OEBPS/ch2.xhtml".into(),
                fragment: None,
                depth: 0,
            },
        ];
        let items = toc_items(&entries, &chapters, &titles);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].index, 0);
        assert_eq!(&*items[0].title, "第一章");
        assert_eq!(items[1].index, 1);

        let fallback = toc_items(&[], &chapters, &titles);
        assert_eq!(fallback.len(), 2);
        assert_eq!(&*fallback[0].title, "第一章");
        assert_eq!(&*fallback[1].title, "第二章");

        let unmatched = vec![EpubTocEntry {
            title: "外の章".into(),
            href: "OEBPS/other.xhtml".into(),
            fragment: None,
            depth: 0,
        }];
        let fallback_no_titles = toc_items(&unmatched, &chapters, &[]);
        assert_eq!(fallback_no_titles.len(), 2);
        assert_eq!(fallback_no_titles[0].index, 0);
        assert_eq!(&*fallback_no_titles[0].title, "第 1 章");
        assert_eq!(fallback_no_titles[1].index, 1);
        assert_eq!(&*fallback_no_titles[1].title, "第 2 章");
    }

    #[test]
    fn invalid_bytes_fail_closed_without_echoing_input() {
        let error = match OpenedBook::open(b"not a zip".to_vec()) {
            Ok(_) => panic!("不正なバイト列が受け入れられました"),
            Err(error) => error,
        };
        assert_eq!(error, OPEN_ERROR);
    }

    #[test]
    fn chapter_label_clamps_out_of_range_and_prevents_overflow() {
        assert_eq!(chapter_label(usize::MAX, 0), "0 / 0");
        assert_eq!(chapter_label(usize::MAX, 12), "12 / 12");
        assert_eq!(chapter_label(20, 12), "12 / 12");
        assert_eq!(
            chapter_label(usize::MAX, usize::MAX),
            format!("{} / {}", usize::MAX, usize::MAX)
        );
    }

    #[test]
    fn toc_items_preserves_first_match_for_duplicate_hrefs() {
        let chapters = vec![
            EpubChapter {
                id: "ch1".into(),
                href: "OEBPS/dup.xhtml".into(),
                media_type: "application/xhtml+xml".into(),
                linear: true,
            },
            EpubChapter {
                id: "ch2".into(),
                href: "OEBPS/dup.xhtml".into(),
                media_type: "application/xhtml+xml".into(),
                linear: true,
            },
        ];
        let entries = vec![EpubTocEntry {
            title: "先頭一致".into(),
            href: "OEBPS/dup.xhtml".into(),
            fragment: None,
            depth: 0,
        }];
        let items = toc_items(&entries, &chapters, &[]);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].index, 0);
        assert_eq!(&*items[0].title, "先頭一致");
    }
}
