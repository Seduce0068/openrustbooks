use super::super::*;
use super::*;

#[test]
fn resolves_links_to_another_chapter() {
    let book = EpubBook::open(&sample_epub()).unwrap();

    assert_eq!(
        book.resolve_chapter_link(0, "ch2.xhtml").unwrap(),
        Some(ChapterLink {
            chapter_index: 1,
            fragment: None,
        })
    );
    // 同じ章を指すリンクも解決する。
    assert_eq!(
        book.resolve_chapter_link(0, "ch1.xhtml").unwrap(),
        Some(ChapterLink {
            chapter_index: 0,
            fragment: None,
        })
    );
}

#[test]
fn resolves_links_with_fragments() {
    let book = EpubBook::open(&sample_epub()).unwrap();

    assert_eq!(
        book.resolve_chapter_link(0, "ch2.xhtml#part").unwrap(),
        Some(ChapterLink {
            chapter_index: 1,
            fragment: Some(String::from("part")),
        })
    );
    // フラグメントだけのリンクは同じ章を指す。
    assert_eq!(
        book.resolve_chapter_link(0, " #part ").unwrap(),
        Some(ChapterLink {
            chapter_index: 0,
            fragment: Some(String::from("part")),
        })
    );
}

#[test]
fn resolves_parent_directory_links_from_a_subdirectory_chapter() {
    let opf = OPF
        .replace("href=\"ch1.xhtml\"", "href=\"text/ch1.xhtml\"")
        .replace("href=\"ch2.xhtml\"", "href=\"text/ch2.xhtml\"");
    let bytes = build_epub(&[
        ("META-INF/container.xml", CONTAINER.as_bytes()),
        ("OEBPS/content.opf", opf.as_bytes()),
        ("OEBPS/text/ch1.xhtml", CH1.as_bytes()),
        ("OEBPS/text/ch2.xhtml", CH2.as_bytes()),
    ]);
    let book = EpubBook::open(&bytes).unwrap();
    assert_eq!(book.chapters()[1].href, "OEBPS/text/ch2.xhtml");

    assert_eq!(
        book.resolve_chapter_link(0, "../text/ch2.xhtml").unwrap(),
        Some(ChapterLink {
            chapter_index: 1,
            fragment: None,
        })
    );
}

#[test]
fn resolves_percent_encoded_chapter_links() {
    // 章の実体は空白入りの名前で、リンクは `%20` で書かれている。
    let opf = OPF.replace("href=\"ch2.xhtml\"", "href=\"ch 2.xhtml\"");
    let bytes = build_epub(&[
        ("META-INF/container.xml", CONTAINER.as_bytes()),
        ("OEBPS/content.opf", opf.as_bytes()),
        ("OEBPS/ch1.xhtml", CH1.as_bytes()),
        ("OEBPS/ch 2.xhtml", CH2.as_bytes()),
    ]);
    let book = EpubBook::open(&bytes).unwrap();
    assert_eq!(book.chapters()[1].href, "OEBPS/ch 2.xhtml");

    assert_eq!(
        book.resolve_chapter_link(0, "ch%202.xhtml").unwrap(),
        Some(ChapterLink {
            chapter_index: 1,
            fragment: None,
        })
    );
}

#[test]
fn rejects_links_outside_the_book() {
    let book = EpubBook::open(&sample_epub()).unwrap();

    for href in [
        "",
        "#",
        "https://example.com/ch2.xhtml",
        "/ch2.xhtml",
        "../../evil.xhtml",
        "other.xhtml",
        "ch2.xhtml?query",
    ] {
        assert_eq!(
            book.resolve_chapter_link(0, href).unwrap(),
            None,
            "unexpected link: {href:?}"
        );
    }
}

/// http(s) 以外のスキームも core と同じ規則で拒否する。
#[test]
fn rejects_non_http_external_schemes_in_chapter_links() {
    let book = EpubBook::open(&sample_epub()).unwrap();
    for href in [
        "file:///etc/passwd",
        "data:text/html,<p>x</p>",
        "javascript:alert(1)",
        "ftp://example.com/ch2.xhtml",
        "mailto:test@example.com",
    ] {
        assert_eq!(
            book.resolve_chapter_link(0, href).unwrap(),
            None,
            "unexpected link: {href:?}"
        );
    }
}

/// fragment は percent decode してから `ChapterLink` に格納する。
#[test]
fn decodes_percent_encoded_chapter_link_fragment() {
    let book = EpubBook::open(&sample_epub()).unwrap();
    assert_eq!(
        book.resolve_chapter_link(0, "ch2.xhtml#%E7%AC%AC1%E7%AF%80")
            .unwrap(),
        Some(ChapterLink {
            chapter_index: 1,
            fragment: Some("第1節".to_string()),
        })
    );
    assert_eq!(
        book.resolve_chapter_link(0, "#%E7%AC%AC1%E7%AF%80")
            .unwrap(),
        Some(ChapterLink {
            chapter_index: 0,
            fragment: Some("第1節".to_string()),
        })
    );
}

/// 復号失敗は Validation として報告し、未復号文字列を位置指定子に使わない。
#[test]
fn rejects_malformed_percent_encoded_chapter_link() {
    let book = EpubBook::open(&sample_epub()).unwrap();
    for href in ["ch2.xhtml#%zz", "#%2", "ch%zz2.xhtml", "ch2.xhtml#%C3%28"] {
        assert!(
            matches!(
                book.resolve_chapter_link(0, href),
                Err(CoreError::Validation(_))
            ),
            "Validation を期待したが {href:?} だった"
        );
    }
}

/// 章リソースの `%XX` 復号失敗も Validation として報告する。
#[test]
fn rejects_malformed_percent_encoded_resource() {
    let book = EpubBook::open(&sample_epub()).unwrap();
    for href in ["%zz.png", "%2.png", "%C3%28.png"] {
        assert!(
            matches!(resource_error(&book, 0, href), CoreError::Validation(_)),
            "Validation を期待したが {href:?} だった"
        );
    }
}

#[test]
fn reports_out_of_range_index_for_chapter_links() {
    let book = EpubBook::open(&sample_epub()).unwrap();

    assert!(matches!(
        book.resolve_chapter_link(9, "ch2.xhtml"),
        Err(CoreError::DocumentNotFound(_))
    ));
}

#[test]
fn malformed_chapter_xhtml_is_passed_through() {
    // 章本文は XML 検証せずそのまま返す（表示側のサニタイズに委ねる）。
    let malformed = "<p>unclosed";
    let bytes = epub_with_chapter(malformed.as_bytes());
    let book = EpubBook::open(&bytes).unwrap();

    assert_eq!(book.chapter_html(0).unwrap(), malformed);
}

#[test]
fn malformed_opf_is_rejected() {
    // OPF は XML として解析し、構文エラーは fail-closed で拒否する。
    let bytes = epub_with_chapter_and_opf(CH1, "<package><metadata>");
    assert!(EpubBook::open(&bytes).is_err());
}

#[test]
fn remote_resources_property_does_not_break_navigation() {
    // `remote-resources` は解釈せず無視するが、nav と章本文は従来どおり読める。
    // リモート資源への実際のアクセスは表示側のサニタイズで塞がれる。
    let opf = opf_with_nav_properties("nav remote-resources");
    let bytes = epub_with_toc(Some(NAV_NESTED), None, &opf);
    let book = EpubBook::open(&bytes).unwrap();

    assert!(!book.toc().unwrap().is_empty());
    assert!(book.chapter_html(0).unwrap().contains("<h1>T</h1>"));
}

/// `count` 個の `<item>` を持つ OPF（`id` は `item0` から一意）。
fn opf_with_manifest_items(count: usize) -> String {
    let mut opf = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
         <package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"pub-id\">\
         <metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:title>t</dc:title></metadata><manifest>",
    );
    for index in 0..count {
        opf.push_str(&format!(
            "<item id=\"item{index}\" href=\"ch1.xhtml\" media-type=\"application/xhtml+xml\"/>"
        ));
    }
    opf.push_str("</manifest><spine><itemref idref=\"item0\"/></spine></package>");
    opf
}

/// `count` 個の `<itemref>` を持つ OPF（manifest は 1 件）。
fn opf_with_spine_refs(count: usize) -> String {
    let mut opf = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
         <package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"pub-id\">\
         <metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:title>t</dc:title></metadata>\
         <manifest><item id=\"spine-target-secret\" href=\"ch1.xhtml\" media-type=\"application/xhtml+xml\"/></manifest><spine>",
    );
    for _ in 0..count {
        opf.push_str("<itemref idref=\"spine-target-secret\"/>");
    }
    opf.push_str("</spine></package>");
    opf
}

/// `count` 個の `<dc:creator>` を並べた OPF（`collected` を増やす）。
fn opf_with_creators(count: usize) -> String {
    let mut opf = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
         <package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"pub-id\">\
         <metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\">",
    );
    for index in 0..count {
        opf.push_str(&format!("<dc:creator>creator{index}</dc:creator>"));
    }
    opf.push_str(OPF_LIMIT_TAIL);
    opf
}

/// `count` 個の `<dc:creator>` を入れ子にした OPF（`captures` を増やす）。
fn opf_with_nested_creators(count: usize) -> String {
    let mut opf = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
         <package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"pub-id\">\
         <metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\">",
    );
    for _ in 0..count {
        opf.push_str("<dc:creator id=\"capture-overflow-marker\">");
    }
    opf.push_str("inner");
    for _ in 0..count {
        opf.push_str("</dc:creator>");
    }
    opf.push_str(OPF_LIMIT_TAIL);
    opf
}

/// 上限テスト用 OPF の共通末尾（manifest 1 件と spine 1 件）。
const OPF_LIMIT_TAIL: &str = "</metadata>\
    <manifest><item id=\"ch1\" href=\"ch1.xhtml\" media-type=\"application/xhtml+xml\"/></manifest>\
    <spine><itemref idref=\"ch1\"/></spine></package>";

#[test]
fn enforces_manifest_item_limit() {
    let ok = epub_with_opf(&opf_with_manifest_items(MAX_STRUCTURE_ENTRIES));
    let book = EpubBook::open(&ok).unwrap();
    assert_eq!(book.metadata().title.as_deref(), Some("t"));

    let over = epub_with_opf(&opf_with_manifest_items(MAX_STRUCTURE_ENTRIES + 1));
    match open_error(&over) {
        CoreError::Validation(message) => {
            assert!(message.contains("manifest の item"), "{message}");
            // 超過分の id（item10000）はエラー文言に出さない。
            assert!(!message.contains("item10000"), "{message}");
        }
        other => panic!("CoreError::Validation を期待したが {other:?}"),
    }
}

#[test]
fn enforces_spine_itemref_limit() {
    let ok = epub_with_opf(&opf_with_spine_refs(MAX_STRUCTURE_ENTRIES));
    let book = EpubBook::open(&ok).unwrap();
    assert_eq!(book.chapters().len(), MAX_STRUCTURE_ENTRIES);

    let over = epub_with_opf(&opf_with_spine_refs(MAX_STRUCTURE_ENTRIES + 1));
    match open_error(&over) {
        CoreError::Validation(message) => {
            assert!(message.contains("spine の itemref"), "{message}");
            // 超過分の idref 値はエラー文言に出さない。
            assert!(!message.contains("spine-target-secret"), "{message}");
        }
        other => panic!("CoreError::Validation を期待したが {other:?}"),
    }
}

#[test]
fn enforces_metadata_collected_limit() {
    let ok = epub_with_opf(&opf_with_creators(MAX_STRUCTURE_ENTRIES));
    let book = EpubBook::open(&ok).unwrap();
    assert_eq!(book.metadata().creators.len(), MAX_STRUCTURE_ENTRIES);

    let over = epub_with_opf(&opf_with_creators(MAX_STRUCTURE_ENTRIES + 1));
    match open_error(&over) {
        CoreError::Validation(message) => {
            assert!(message.contains("メタデータの collected"), "{message}");
            assert!(!message.contains("creator10000"), "{message}");
        }
        other => panic!("CoreError::Validation を期待したが {other:?}"),
    }
}

#[test]
fn enforces_metadata_capture_limit() {
    let ok = epub_with_opf(&opf_with_nested_creators(MAX_STRUCTURE_ENTRIES));
    let book = EpubBook::open(&ok).unwrap();
    assert_eq!(book.metadata().creators, vec!["inner"]);

    let over = epub_with_opf(&opf_with_nested_creators(MAX_STRUCTURE_ENTRIES + 1));
    match open_error(&over) {
        CoreError::Validation(message) => {
            assert!(message.contains("メタデータの capture"), "{message}");
            // 超過分の id とテキストはエラー文言に出さない。
            assert!(!message.contains("capture-overflow-marker"), "{message}");
            assert!(!message.contains("inner"), "{message}");
        }
        other => panic!("CoreError::Validation を期待したが {other:?}"),
    }
}

#[test]
fn enforces_ncx_navpoint_limit() {
    let within = vec!["ch1.xhtml"; MAX_STRUCTURE_ENTRIES];
    let ok = epub_with_toc(None, Some(&ncx_with_sources(&within)), OPF_NCX);
    let book = EpubBook::open(&ok).unwrap();
    assert_eq!(book.toc().unwrap().len(), MAX_STRUCTURE_ENTRIES);

    let over_sources = vec!["ch1.xhtml"; MAX_STRUCTURE_ENTRIES + 1];
    let over = epub_with_toc(None, Some(&ncx_with_sources(&over_sources)), OPF_NCX);
    match toc_error(&over) {
        CoreError::Validation(message) => {
            assert!(message.contains("NCX の navPoint"), "{message}");
            // 超過分の id（n10000）はエラー文言に出さない。
            assert!(!message.contains("n10000"), "{message}");
        }
        other => panic!("CoreError::Validation を期待したが {other:?}"),
    }
}

#[test]
fn structure_limits_do_not_break_normal_epub() {
    let bytes = epub_with_toc(Some(NAV_NESTED), None, OPF);
    let book = EpubBook::open(&bytes).unwrap();

    assert_eq!(book.metadata().title.as_deref(), Some("サンプル本"));
    assert_eq!(book.chapters().len(), 2);
    assert_eq!(book.toc().unwrap().len(), 2);
}

#[test]
fn rejects_backslash_and_nul_in_opf_container_and_chapter_links() {
    // container.xml の full-path にバックスラッシュを含む場合は拒否する。
    let bad_container = r#"<?xml version="1.0"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS\content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>"#;
    let epub_bad_container = epub_with_container(bad_container);
    assert!(matches!(
        EpubBook::open(&epub_bad_container),
        Err(CoreError::Archive(_))
    ));

    // OPF manifest の href にバックスラッシュや NUL を含む場合は開く時点で拒否する。
    for bad_href in ["..\\secret.xhtml", "sub\\ch1.xhtml", "ch1\0.xhtml"] {
        let bad_opf = OPF.replace("ch1.xhtml", bad_href);
        let epub_bad_opf = epub_with_opf(&bad_opf);
        assert!(
            matches!(
                EpubBook::open(&epub_bad_opf),
                Err(CoreError::Validation(_) | CoreError::Archive(_))
            ),
            "bad manifest href must be rejected: {bad_href:?}"
        );
    }

    // 本文リンク解決でもバックスラッシュを含む相対リンクは None を返す（fail-closed）。
    let bytes = sample_epub();
    let book = EpubBook::open(&bytes).unwrap();
    assert_eq!(book.resolve_chapter_link(0, "..\\ch2.xhtml").unwrap(), None);
    assert_eq!(
        book.resolve_chapter_link(0, "sub\\ch2.xhtml").unwrap(),
        None
    );
}
