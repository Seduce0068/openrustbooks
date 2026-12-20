use super::super::*;
use super::*;

/// 章と同じディレクトリの下にあるリソースのバイト列。
const PIC: &[u8] = b"\x89PNG\r\n\x1a\npic";

/// 章の所属ディレクトリの隣にあるリソースのバイト列。
const PIC_SIBLING: &[u8] = b"\x89PNG\r\n\x1a\nsibling";

/// `OEBPS/<name>` にリソースを持つ EPUB を組み立てる。
fn epub_with_resource(name: &str, data: &[u8]) -> Vec<u8> {
    let path = format!("OEBPS/{name}");
    build_epub(&[
        ("META-INF/container.xml", CONTAINER.as_bytes()),
        ("OEBPS/content.opf", OPF.as_bytes()),
        ("OEBPS/ch1.xhtml", CH1.as_bytes()),
        (path.as_str(), data),
    ])
}

/// 章が `OEBPS/text/` にあり、`OEBPS/text/images/pic.png` と
/// `OEBPS/images/pic.png` を持つ EPUB。
fn epub_with_subdir_chapter() -> Vec<u8> {
    let opf = OPF.replace("href=\"ch1.xhtml\"", "href=\"text/ch1.xhtml\"");
    build_epub(&[
        ("META-INF/container.xml", CONTAINER.as_bytes()),
        ("OEBPS/content.opf", opf.as_bytes()),
        ("OEBPS/text/ch1.xhtml", CH1.as_bytes()),
        ("OEBPS/text/images/pic.png", PIC),
        ("OEBPS/images/pic.png", PIC_SIBLING),
    ])
}

/// 章がルート直下にある EPUB（基準ディレクトリが空の場合の検証用）。
fn epub_with_root_chapter() -> Vec<u8> {
    let container = CONTAINER.replace("OEBPS/content.opf", "content.opf");
    build_epub(&[
        ("META-INF/container.xml", container.as_bytes()),
        ("content.opf", OPF.as_bytes()),
        ("ch1.xhtml", CH1.as_bytes()),
        ("pic.png", PIC),
    ])
}

#[test]
fn returns_chapter_html_verbatim() {
    let bytes = sample_epub();
    let book = EpubBook::open(&bytes).unwrap();

    // XML 宣言・タグ・属性をそのまま返す。
    assert_eq!(book.chapter_html(0).unwrap(), CH1);
}

#[test]
fn strips_single_leading_bom_from_chapter_html() {
    let mut with_bom = Vec::from(&b"\xEF\xBB\xBF"[..]);
    with_bom.extend_from_slice(CH1.as_bytes());
    let mut with_two = Vec::from(&b"\xEF\xBB\xBF\xEF\xBB\xBF"[..]);
    with_two.extend_from_slice(CH1.as_bytes());

    let book = EpubBook::open(&epub_with_chapter(&with_bom)).unwrap();
    assert_eq!(book.chapter_html(0).unwrap(), CH1);

    // BOM は 1 個だけ除き、2 個目は本文として残す。
    let book = EpubBook::open(&epub_with_chapter(&with_two)).unwrap();
    assert_eq!(book.chapter_html(0).unwrap(), format!("\u{FEFF}{CH1}"));
}

#[test]
fn rejects_chapter_html_with_invalid_utf8() {
    let bytes = epub_with_chapter(&[0xFF, 0xFE, 0x00]);
    let book = EpubBook::open(&bytes).unwrap();

    assert!(matches!(book.chapter_html(0), Err(CoreError::Archive(_))));
}

#[test]
fn rejects_out_of_range_chapter_html() {
    let bytes = sample_epub();
    let book = EpubBook::open(&bytes).unwrap();

    assert!(matches!(
        book.chapter_html(2),
        Err(CoreError::DocumentNotFound(_))
    ));
}

#[test]
fn reads_resource_next_to_chapter() {
    let bytes = epub_with_resource("pic.png", PIC);
    let book = EpubBook::open(&bytes).unwrap();

    // `OEBPS/ch1.xhtml` から見た `pic.png` は `OEBPS/pic.png`。
    assert_eq!(book.chapter_resource(0, "pic.png").unwrap(), PIC.to_vec());
}

#[test]
fn resolves_resource_in_sub_and_parent_directories() {
    let bytes = epub_with_subdir_chapter();
    let book = EpubBook::open(&bytes).unwrap();

    assert_eq!(book.chapters()[0].href, "OEBPS/text/ch1.xhtml");
    // 所属ディレクトリの下のサブディレクトリ。
    assert_eq!(
        book.chapter_resource(0, "images/pic.png").unwrap(),
        PIC.to_vec()
    );
    // 所属ディレクトリの親を経由した参照。
    assert_eq!(
        book.chapter_resource(0, "../images/pic.png").unwrap(),
        PIC_SIBLING.to_vec()
    );
}

#[test]
fn drops_resource_fragment() {
    let bytes = epub_with_resource("pic.png", PIC);
    let book = EpubBook::open(&bytes).unwrap();

    assert_eq!(
        book.chapter_resource(0, "pic.png#frag").unwrap(),
        PIC.to_vec()
    );
}

#[test]
fn reads_percent_encoded_resource() {
    let bytes = epub_with_resource("a b.png", PIC);
    let book = EpubBook::open(&bytes).unwrap();

    assert_eq!(book.chapter_resource(0, "a%20b.png").unwrap(), PIC.to_vec());
}

#[test]
fn rejects_resource_escaping_root() {
    let bytes = sample_epub();
    let book = EpubBook::open(&bytes).unwrap();

    assert!(matches!(
        resource_error(&book, 0, "../../evil.png"),
        CoreError::Validation(_)
    ));
}

#[test]
fn rejects_resource_with_scheme_or_absolute_path() {
    let bytes = sample_epub();
    let book = EpubBook::open(&bytes).unwrap();

    for href in ["https://example.com/x.png", "/x.png"] {
        assert!(matches!(
            resource_error(&book, 0, href),
            CoreError::Archive(_)
        ));
    }
}

#[test]
fn rejects_resource_without_path() {
    let bytes = sample_epub();
    let book = EpubBook::open(&bytes).unwrap();

    for href in ["", "   ", "#frag"] {
        assert!(matches!(
            resource_error(&book, 0, href),
            CoreError::Archive(_)
        ));
    }
}

#[test]
fn rejects_missing_resource() {
    let bytes = sample_epub();
    let book = EpubBook::open(&bytes).unwrap();

    assert!(matches!(
        resource_error(&book, 0, "missing.png"),
        CoreError::DocumentNotFound(_)
    ));
}

#[test]
fn rejects_out_of_range_chapter_resource() {
    let bytes = sample_epub();
    let book = EpubBook::open(&bytes).unwrap();

    assert!(matches!(
        resource_error(&book, 2, "pic.png"),
        CoreError::DocumentNotFound(_)
    ));
}

#[test]
fn resolves_resource_for_chapter_at_root() {
    let bytes = epub_with_root_chapter();
    let book = EpubBook::open(&bytes).unwrap();

    assert_eq!(book.chapters()[0].href, "ch1.xhtml");
    assert_eq!(book.chapter_resource(0, "pic.png").unwrap(), PIC.to_vec());
    // ルート直下の章からの親参照はルートを越える。
    assert!(matches!(
        resource_error(&book, 0, "../evil.png"),
        CoreError::Validation(_)
    ));
}

#[test]
fn rejects_encoded_or_backslash_resource_traversal() {
    let bytes = sample_epub();
    let book = EpubBook::open(&bytes).unwrap();

    // バックスラッシュ区切りの親参照は読み出しの検証で拒否する。
    assert!(matches!(
        resource_error(&book, 0, "..\\evil.png"),
        CoreError::Validation(_)
    ));
    // `%XX` 復号後の `..` も読めない（復号側の拒否は最初のエラーで報告する）。
    assert!(matches!(
        resource_error(&book, 0, "%2e%2e%2fevil.png"),
        CoreError::DocumentNotFound(_)
    ));
}
