use super::super::*;
use super::*;

#[test]
fn open_owned_matches_open() {
    let bytes = sample_epub();
    let borrowed = EpubBook::open(&bytes).unwrap();
    let owned = EpubBook::open_owned(bytes).unwrap();
    assert_eq!(owned.metadata(), borrowed.metadata());
    assert_eq!(owned.chapters(), borrowed.chapters());
    assert_eq!(
        owned.chapter_html(0).unwrap(),
        borrowed.chapter_html(0).unwrap()
    );
}

#[test]
fn open_owned_with_limits_enforces_limits() {
    let bytes = sample_epub();
    let limits = ArchiveLimits {
        max_entries: 1,
        ..ArchiveLimits::default()
    };

    // 所有経路でもリミットが効き、上限超過は Validation になる。
    assert!(matches!(
        EpubBook::open_owned_with_limits(bytes, limits),
        Err(CoreError::Validation(_))
    ));
}

#[test]
fn open_owned_with_default_limits_matches_open_owned() {
    let bytes = sample_epub();
    let expected = EpubBook::open_owned(bytes.clone()).unwrap();
    let actual = EpubBook::open_owned_with_limits(bytes, ArchiveLimits::default()).unwrap();

    // 既定リミットでは旧 API と同じメタデータ・章になる。
    assert_eq!(actual.metadata(), expected.metadata());
    assert_eq!(actual.chapters(), expected.chapters());
    assert_eq!(
        actual.chapter_html(0).unwrap(),
        expected.chapter_html(0).unwrap()
    );
}

#[test]
fn reads_epub3_metadata() {
    let bytes = sample_epub();
    let book = EpubBook::open(&bytes).unwrap();
    let metadata = book.metadata();

    assert_eq!(metadata.title.as_deref(), Some("サンプル本"));
    assert_eq!(
        metadata.creators,
        vec!["Alice".to_string(), "Bob".to_string()]
    );
    assert_eq!(metadata.language.as_deref(), Some("ja"));
    // `unique-identifier` と一致する `id` を優先する。
    assert_eq!(
        metadata.identifier.as_deref(),
        Some("urn:isbn:9784000000000")
    );
    assert_eq!(metadata.publisher.as_deref(), Some("Example Press"));
    assert_eq!(metadata.date.as_deref(), Some("2024-05-01"));
    assert_eq!(metadata.modified.as_deref(), Some("2024-05-02T10:00:00Z"));
    assert_eq!(metadata.version.as_deref(), Some("3.0"));
}

#[test]
fn lists_spine_chapters_in_order() {
    let bytes = sample_epub();
    let book = EpubBook::open(&bytes).unwrap();
    let chapters = book.chapters();

    assert_eq!(chapters.len(), 2);

    assert_eq!(chapters[0].id, "ch1");
    assert_eq!(chapters[0].href, "OEBPS/ch1.xhtml");
    assert_eq!(chapters[0].media_type, "application/xhtml+xml");
    assert!(chapters[0].linear);

    assert_eq!(chapters[1].id, "ch2");
    assert_eq!(chapters[1].href, "OEBPS/ch2.xhtml");
    assert_eq!(chapters[1].media_type, "application/xhtml+xml");
    assert!(!chapters[1].linear);
}

#[test]
fn extracts_normalized_chapter_text() {
    let bytes = sample_epub();
    let book = EpubBook::open(&bytes).unwrap();

    assert_eq!(book.chapter_text(0).unwrap(), CH1_TEXT);
}

#[test]
fn skips_head_script_and_style_content() {
    let bytes = sample_epub();
    let book = EpubBook::open(&bytes).unwrap();
    let text = book.chapter_text(0).unwrap();

    assert!(!text.contains("Head Title"));
    assert!(!text.contains("script-marker"));
    assert!(!text.contains("color: red"));
}

#[test]
fn returns_chapter_bytes() {
    let bytes = sample_epub();
    let book = EpubBook::open(&bytes).unwrap();

    assert_eq!(book.chapter_bytes(1).unwrap(), CH2.as_bytes().to_vec());
}

#[test]
fn rejects_out_of_range_chapter() {
    let bytes = sample_epub();
    let book = EpubBook::open(&bytes).unwrap();

    assert!(matches!(
        book.chapter_bytes(2),
        Err(CoreError::DocumentNotFound(_))
    ));
    assert!(matches!(
        book.chapter_text(9),
        Err(CoreError::DocumentNotFound(_))
    ));
}

#[test]
fn rejects_plain_zip() {
    let bytes = write_zip(&[("a.txt", b"plain")]);
    assert!(matches!(
        EpubBook::open(&bytes),
        Err(CoreError::UnsupportedFormat(_))
    ));
}

#[test]
fn rejects_duplicate_mimetype_entries() {
    let bytes = build_epub_with_duplicate_mimetype();
    // UnsupportedFormat ではなく、重複検出による Validation になること。
    assert!(matches!(
        open_error(&bytes),
        CoreError::Validation(message) if message.contains("mimetype")
    ));
}

#[test]
fn rejects_broken_container_or_package() {
    // container.xml 欠落。
    let missing_container = build_epub(&[("OEBPS/content.opf", OPF.as_bytes())]);
    // rootfile 要素なし。
    let no_rootfile =
        epub_with_container(r#"<?xml version="1.0"?><container><rootfiles/></container>"#);
    // OPF 欠落（full-path の先にエントリが無い）。
    let missing_opf = build_epub(&[("META-INF/container.xml", CONTAINER.as_bytes())]);
    // container.xml が壊れた XML（終了タグの不一致）。
    let broken_container = epub_with_container("<container><rootfiles></container>");
    // OPF が壊れた XML（終了タグの不一致）。
    let broken_opf = epub_with_opf("<package><metadata></package>");
    // OPF が途中で切れている。
    let truncated_opf = epub_with_opf("<package><metadata>");

    for bytes in [
        missing_container,
        no_rootfile,
        missing_opf,
        broken_container,
        broken_opf,
        truncated_opf,
    ] {
        assert!(matches!(open_error(&bytes), CoreError::Archive(_)));
    }
}

#[test]
fn rejects_spine_idref_missing_from_manifest() {
    let bytes = epub_with_opf(&OPF.replace("idref=\"ch1\"", "idref=\"missing\""));
    assert!(matches!(open_error(&bytes), CoreError::Archive(_)));
}

#[test]
fn rejects_manifest_item_without_id() {
    // `<item id="ch1" .../>` から id だけを外した OPF。
    let opf = OPF.replace(
        r#"<item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>"#,
        r#"<item href="ch1.xhtml" media-type="application/xhtml+xml"/>"#,
    );
    let bytes = epub_with_opf(&opf);

    assert_fixed_archive_error(open_error(&bytes), "manifest の item に id がありません");
}

#[test]
fn rejects_manifest_item_without_href() {
    // 既存 fixture の `<item id="ch1" .../>` から href だけを外した OPF。
    let opf = OPF.replace(
        r#"<item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>"#,
        r#"<item id="ch1" media-type="application/xhtml+xml"/>"#,
    );
    let bytes = epub_with_opf(&opf);

    assert_fixed_archive_error(open_error(&bytes), "manifest の item に href がありません");
}

/// manifest の id 重複は、先着を黙って残さず Validation で拒否する。
#[test]
fn rejects_duplicate_manifest_ids() {
    let opf = OPF.replace(
        r#"<item id="ch2" href="ch2.xhtml" media-type="application/xhtml+xml"/>"#,
        r#"<item id="ch1" href="ch2.xhtml" media-type="application/xhtml+xml"/>"#,
    );
    match open_error(&epub_with_opf(&opf)) {
        CoreError::Validation(message) => {
            assert_eq!(message, "manifest の item の id が重複しています");
            // ADR-0212 の redaction 契約: id 値をエラー文言に出さない。
            assert!(!message.contains("ch1"));
        }
        other => panic!("Validation を期待したが {other:?} だった"),
    }
}

/// 不正な `%XX` の href は生名で開けても、復号フォールバック時に Validation になる。
///
/// リテラル `%` を含む実文件名を受容するため、OPF 解析時点では拒否しない。
#[test]
fn rejects_manifest_href_with_malformed_percent_encoding_on_read() {
    let opf = OPF.replace("href=\"ch2.xhtml\"", "href=\"ch%zz2.xhtml\"");
    let book = EpubBook::open(&epub_with_opf(&opf)).unwrap();
    assert!(matches!(
        book.chapter_bytes(1),
        Err(CoreError::Validation(_))
    ));
}

#[test]
fn rejects_href_escaping_root() {
    let bytes = epub_with_opf(&OPF.replace("href=\"ch1.xhtml\"", "href=\"../../evil.xhtml\""));
    assert!(matches!(open_error(&bytes), CoreError::Validation(_)));
}

#[test]
fn resolves_href_relative_to_opf_directory() {
    let container = CONTAINER.replace("OEBPS/content.opf", "OEBPS/sub/content.opf");
    let opf = OPF
        .replace("href=\"ch1.xhtml\"", "href=\"../ch1.xhtml\"")
        .replace("href=\"ch2.xhtml\"", "href=\"../ch2.xhtml\"");
    let bytes = build_epub(&[
        ("META-INF/container.xml", container.as_bytes()),
        ("OEBPS/sub/content.opf", opf.as_bytes()),
        ("OEBPS/ch1.xhtml", CH1.as_bytes()),
    ]);

    let book = EpubBook::open(&bytes).unwrap();
    assert_eq!(book.chapters()[0].href, "OEBPS/ch1.xhtml");
    assert_eq!(book.chapter_text(0).unwrap(), CH1_TEXT);
}

#[test]
fn strips_href_fragment() {
    let bytes = epub_with_opf(&OPF.replace("href=\"ch1.xhtml\"", "href=\"ch1.xhtml#s1\""));
    let book = EpubBook::open(&bytes).unwrap();

    assert_eq!(book.chapters()[0].href, "OEBPS/ch1.xhtml");
}

#[test]
fn parses_prefixed_opf() {
    let bytes = build_epub(&[
        ("META-INF/container.xml", CONTAINER.as_bytes()),
        ("OEBPS/content.opf", OPF_PREFIXED.as_bytes()),
        ("OEBPS/ch1.xhtml", CH1.as_bytes()),
        ("OEBPS/ch2.xhtml", CH2.as_bytes()),
    ]);

    let book = EpubBook::open(&bytes).unwrap();
    assert_eq!(book.metadata().title.as_deref(), Some("サンプル本"));
    assert_eq!(
        book.metadata().creators,
        vec!["Alice".to_string(), "Bob".to_string()]
    );
    assert_eq!(book.metadata().version.as_deref(), Some("3.0"));
    assert_eq!(
        book.metadata().identifier.as_deref(),
        Some("urn:isbn:9784000000000")
    );
    assert_eq!(
        book.metadata().modified.as_deref(),
        Some("2024-05-02T10:00:00Z")
    );

    let chapters = book.chapters();
    assert_eq!(chapters.len(), 2);
    assert_eq!(chapters[0].href, "OEBPS/ch1.xhtml");
    assert!(chapters[0].linear);
    assert_eq!(chapters[1].href, "OEBPS/ch2.xhtml");
    assert!(!chapters[1].linear);
}

#[test]
fn reads_percent_encoded_href() {
    let opf = OPF
        .replace("href=\"ch1.xhtml\"", "href=\"ch%201.xhtml\"")
        .replace("href=\"ch2.xhtml\"", "href=\"ch%202.xhtml\"");
    let bytes = build_epub(&[
        ("META-INF/container.xml", CONTAINER.as_bytes()),
        ("OEBPS/content.opf", opf.as_bytes()),
        ("OEBPS/ch 1.xhtml", CH1.as_bytes()),
    ]);

    let book = EpubBook::open(&bytes).unwrap();
    assert_eq!(book.chapters()[0].href, "OEBPS/ch%201.xhtml");
    assert_eq!(book.chapter_text(0).unwrap(), CH1_TEXT);
    // 復号できない名前は元のエラーのまま。
    assert!(matches!(
        book.chapter_bytes(1),
        Err(CoreError::DocumentNotFound(_))
    ));
}

/// リテラル `%` を含む実文件名は、復号フォールバックより先に生名で読める。
#[test]
fn reads_chapter_with_literal_percent_in_name() {
    let opf = OPF.replace("href=\"ch2.xhtml\"", "href=\"100%.xhtml\"");
    let bytes = build_epub(&[
        ("META-INF/container.xml", CONTAINER.as_bytes()),
        ("OEBPS/content.opf", opf.as_bytes()),
        ("OEBPS/ch1.xhtml", CH1.as_bytes()),
        ("OEBPS/100%.xhtml", CH2.as_bytes()),
    ]);
    let book = EpubBook::open(&bytes).unwrap();

    assert_eq!(book.chapters()[1].href, "OEBPS/100%.xhtml");
    assert!(book.chapter_text(1).unwrap().contains("第二章"));
    assert_eq!(
        book.resolve_chapter_link(0, "100%.xhtml").unwrap(),
        Some(ChapterLink {
            chapter_index: 1,
            fragment: None,
        })
    );
}

#[test]
fn resolves_href_for_opf_at_root() {
    let container = CONTAINER.replace("OEBPS/content.opf", "content.opf");
    let opf = OPF.replace("href=\"ch1.xhtml\"", "href=\"./text/ch1.xhtml\"");
    let bytes = build_epub(&[
        ("META-INF/container.xml", container.as_bytes()),
        ("content.opf", opf.as_bytes()),
        ("text/ch1.xhtml", CH1.as_bytes()),
    ]);

    let book = EpubBook::open(&bytes).unwrap();
    // OPF がルート直下なら、`./` を挟まずそのまま解決する。
    assert_eq!(book.chapters()[0].href, "text/ch1.xhtml");
    assert_eq!(book.chapter_text(0).unwrap(), CH1_TEXT);
}

#[test]
fn breaks_lines_at_block_elements_and_br() {
    let chapter = concat!(
        "<html><body>",
        "<div>one<br/>two</div>",
        "<ul><li>three</li><li>four</li></ul>",
        "<table><tr><td>five</td><td>six</td></tr></table>",
        "</body></html>"
    );
    let bytes = build_epub(&[
        ("META-INF/container.xml", CONTAINER.as_bytes()),
        ("OEBPS/content.opf", OPF.as_bytes()),
        ("OEBPS/ch1.xhtml", chapter.as_bytes()),
    ]);

    let book = EpubBook::open(&bytes).unwrap();
    assert_eq!(
        book.chapter_text(0).unwrap(),
        "one\ntwo\nthree\nfour\nfive\nsix"
    );
}

#[test]
fn classifies_chapter_decode_and_parse_errors() {
    let mut bom_chapter = Vec::from(&b"\xEF\xBB\xBF"[..]);
    bom_chapter.extend_from_slice(CH1.as_bytes());

    // BOM 付きの章は BOM を除去して読む。
    let with_bom = build_epub(&[
        ("META-INF/container.xml", CONTAINER.as_bytes()),
        ("OEBPS/content.opf", OPF.as_bytes()),
        ("OEBPS/ch1.xhtml", &bom_chapter),
    ]);
    let book = EpubBook::open(&with_bom).unwrap();
    assert_eq!(book.chapter_text(0).unwrap(), CH1_TEXT);

    // 不正な UTF-8。
    let invalid_utf8 = build_epub(&[
        ("META-INF/container.xml", CONTAINER.as_bytes()),
        ("OEBPS/content.opf", OPF.as_bytes()),
        ("OEBPS/ch1.xhtml", &[0xFF, 0xFE, 0x00]),
    ]);
    let book = EpubBook::open(&invalid_utf8).unwrap();
    assert!(matches!(book.chapter_text(0), Err(CoreError::Archive(_))));

    // XML として壊れた章。
    let broken_xml = build_epub(&[
        ("META-INF/container.xml", CONTAINER.as_bytes()),
        ("OEBPS/content.opf", OPF.as_bytes()),
        ("OEBPS/ch1.xhtml", b"<html><body><p>x</body></html>"),
    ]);
    let book = EpubBook::open(&broken_xml).unwrap();
    assert!(matches!(book.chapter_text(0), Err(CoreError::Archive(_))));
}

#[test]
fn enforces_archive_limits() {
    let bytes = sample_epub();
    let limits = ArchiveLimits {
        max_entries: 2,
        ..ArchiveLimits::default()
    };

    assert!(matches!(
        EpubBook::with_limits(&bytes, limits),
        Err(CoreError::Validation(_))
    ));
    assert!(EpubBook::open(&bytes).is_ok());
}

#[test]
fn epub_book_is_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<EpubBook>();
}
