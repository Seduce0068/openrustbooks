use super::super::*;
use super::*;

#[test]
fn reads_epub3_nav_in_document_order() {
    let bytes = epub_with_nav(NAV_NESTED);
    let book = EpubBook::open(&bytes).unwrap();

    assert_eq!(
        book.toc().unwrap(),
        vec![
            entry("第一章 & はじめに", "OEBPS/ch1.xhtml", 0),
            entry_with_fragment("第二章 1 節", "OEBPS/ch2.xhtml", "s1", 1),
        ]
    );
}

#[test]
fn skips_nav_items_without_anchor() {
    let bytes = epub_with_nav(NAV_SPAN_ONLY);
    let book = EpubBook::open(&bytes).unwrap();

    // `<span>` だけの `<li>` はエントリにしない。
    assert_eq!(
        book.toc().unwrap(),
        vec![entry("実項目", "OEBPS/ch1.xhtml", 0)]
    );
}

#[test]
fn drops_fragment_from_nav_href() {
    let bytes = epub_with_nav(NAV_NESTED);
    let book = EpubBook::open(&bytes).unwrap();
    let toc = book.toc().unwrap();

    // `<a href="ch2.xhtml#s1">` はフラグメントを落として章と同じパスになる。
    assert_eq!(toc[1].href, "OEBPS/ch2.xhtml");
    assert_eq!(toc[1].href, book.chapters()[1].href);
    // フラグメント自体は `fragment` に保持する。
    assert_eq!(toc[1].fragment.as_deref(), Some("s1"));
    assert_eq!(toc[0].fragment, None);
}

#[test]
fn keeps_nav_fragment_alongside_resolved_href() {
    let bytes = epub_with_nav(NAV_FRAGMENT_MIXED);
    let book = EpubBook::open(&bytes).unwrap();
    let toc = book.toc().unwrap();

    assert_eq!(toc.len(), 2);
    // フラグメント付きでも `href` は章と同じ値になる。
    assert_eq!(toc[0].href, "OEBPS/ch1.xhtml");
    assert_eq!(toc[0].href, book.chapters()[0].href);
    assert_eq!(toc[0].fragment.as_deref(), Some("s1"));
    assert_eq!(toc[0].depth, 0);
    // フラグメント無しは `None`。
    assert_eq!(toc[1].href, "OEBPS/ch2.xhtml");
    assert_eq!(toc[1].fragment, None);
    assert_eq!(toc[1].depth, 1);
}

#[test]
fn treats_empty_nav_fragment_as_none() {
    // `#` の後ろが空なら `None`。
    let bytes = epub_with_nav(&nav_with_hrefs(&[Some("ch1.xhtml#")]));
    let book = EpubBook::open(&bytes).unwrap();

    assert_eq!(
        book.toc().unwrap(),
        vec![entry("項目", "OEBPS/ch1.xhtml", 0)]
    );
}

#[test]
fn keeps_nav_fragment_verbatim() {
    let bytes = epub_with_nav(&nav_with_hrefs(&[
        Some("ch1.xhtml#%E3%81%82"),
        Some("ch2.xhtml#a#b"),
    ]));
    let book = EpubBook::open(&bytes).unwrap();
    let toc = book.toc().unwrap();

    // パーセントエンコードは split_fragment で復号してから保持する。
    // （テスト名は ADR-0007 由来の履歴名。実際の保持値は復号済み。）
    assert_eq!(toc[0].fragment.as_deref(), Some("あ"));
    // 2 個目以降の `#` は区切りにしない。
    assert_eq!(toc[1].fragment.as_deref(), Some("a#b"));
}

/// nav / NCX の不正な `%XX` は目次解析時に Validation で拒否する。
#[test]
fn rejects_nav_and_ncx_fragments_with_malformed_percent_encoding() {
    let nav = nav_with_hrefs(&[Some("ch1.xhtml#%zz")]);
    assert!(matches!(
        toc_error(&epub_with_nav(&nav)),
        CoreError::Validation(_)
    ));

    let ncx = ncx_with_sources(&["ch1.xhtml#%2"]);
    let bytes = epub_with_toc(None, Some(&ncx), OPF_NCX);
    assert!(matches!(toc_error(&bytes), CoreError::Validation(_)));
}

#[test]
fn decodes_nav_fragment_entities_and_trims_spaces() {
    let bytes = epub_with_nav(&nav_with_hrefs(&[
        Some("ch1.xhtml#a&amp;b"),
        Some("ch2.xhtml# s1 "),
    ]));
    let book = EpubBook::open(&bytes).unwrap();
    let toc = book.toc().unwrap();

    // 属性の復号で戻った `&` をそのまま保持する。
    assert_eq!(toc[0].fragment.as_deref(), Some("a&b"));
    // 前後の空白は落とす。
    assert_eq!(toc[1].fragment.as_deref(), Some("s1"));
}

#[test]
fn skips_nav_anchor_without_path() {
    let bytes = epub_with_nav(&nav_with_hrefs(&[Some("#s1"), Some("ch1.xhtml")]));
    let book = EpubBook::open(&bytes).unwrap();

    // フラグメントだけの `<a>` は読み飛ばし、残りのエントリは残す。
    assert_eq!(
        book.toc().unwrap(),
        vec![entry("項目", "OEBPS/ch1.xhtml", 0)]
    );
}

#[test]
fn skips_nav_anchor_without_href() {
    let bytes = epub_with_nav(&nav_with_hrefs(&[
        None,
        Some(""),
        Some("  "),
        Some("ch1.xhtml"),
    ]));
    let book = EpubBook::open(&bytes).unwrap();

    // `href` が無い・空・空白だけの `<a>` はエントリにしない。
    assert_eq!(
        book.toc().unwrap(),
        vec![entry("項目", "OEBPS/ch1.xhtml", 0)]
    );
}

#[test]
fn keeps_depth_after_empty_path_anchor() {
    let bytes = epub_with_nav(NAV_WITH_EMPTY_PATHS);
    let book = EpubBook::open(&bytes).unwrap();

    // パス部が空の `<a>` を挟んでも深さの規則は変わらない。
    assert_eq!(
        book.toc().unwrap(),
        vec![
            entry("第一章", "OEBPS/ch1.xhtml", 1),
            entry_with_fragment("第二章", "OEBPS/ch2.xhtml", "s1", 0),
        ]
    );
}

#[test]
fn prefers_nav_marked_as_toc() {
    let bytes = epub_with_nav(NAV_LANDMARKS_FIRST);
    let book = EpubBook::open(&bytes).unwrap();

    // `landmarks` の nav ではなく `toc` の nav を使う。
    assert_eq!(
        book.toc().unwrap(),
        vec![entry("目次の項目", "OEBPS/ch2.xhtml", 0)]
    );
}

#[test]
fn falls_back_to_first_nav_without_type() {
    let bytes = epub_with_nav(NAV_WITHOUT_TYPE);
    let book = EpubBook::open(&bytes).unwrap();

    assert_eq!(
        book.toc().unwrap(),
        vec![entry("唯一の nav", "OEBPS/ch1.xhtml", 0)]
    );
}

#[test]
fn treats_multi_token_properties_as_nav() {
    let opf = opf_with_nav_properties("nav scripted");
    let bytes = epub_with_toc(Some(NAV_NESTED), None, &opf);
    let book = EpubBook::open(&bytes).unwrap();

    assert_eq!(book.toc().unwrap().len(), 2);
}

#[test]
fn reads_epub2_ncx_in_document_order() {
    let bytes = epub_with_toc(None, Some(NCX_NESTED), OPF_NCX);
    let book = EpubBook::open(&bytes).unwrap();

    // `playOrder` ではなく文書順に並べ、内容の無い `navPoint` は落とす。
    assert_eq!(
        book.toc().unwrap(),
        vec![
            entry("第一章", "OEBPS/ch1.xhtml", 0),
            // `<content src="ch2.xhtml#s1"/>` のフラグメントを保持する。
            entry_with_fragment("第一節", "OEBPS/ch2.xhtml", "s1", 1),
            entry("第二章", "OEBPS/ch2.xhtml", 0),
        ]
    );
}

#[test]
fn keeps_ncx_fragment() {
    let ncx = ncx_with_sources(&["Text/ch1.xhtml#p1", "ch2.xhtml"]);
    let bytes = epub_with_toc(None, Some(&ncx), OPF_NCX);
    let book = EpubBook::open(&bytes).unwrap();
    let toc = book.toc().unwrap();

    assert_eq!(toc[0].href, "OEBPS/Text/ch1.xhtml");
    assert_eq!(toc[0].fragment.as_deref(), Some("p1"));
    assert_eq!(toc[1].href, "OEBPS/ch2.xhtml");
    assert_eq!(toc[1].fragment, None);
}

#[test]
fn skips_ncx_point_without_path() {
    let ncx = ncx_with_sources(&["#p", "ch1.xhtml"]);
    let bytes = epub_with_toc(None, Some(&ncx), OPF_NCX);
    let book = EpubBook::open(&bytes).unwrap();

    // パス部が空の `navPoint` は読み飛ばし、残りのエントリは残す。
    assert_eq!(
        book.toc().unwrap(),
        vec![entry("項目1", "OEBPS/ch1.xhtml", 0)]
    );
}

#[test]
fn prefers_nav_over_ncx() {
    let opf = opf_with_nav_and_ncx();
    let bytes = epub_with_toc(Some(NAV_NESTED), Some(NCX_NESTED), &opf);
    let book = EpubBook::open(&bytes).unwrap();

    assert_eq!(
        book.toc().unwrap(),
        vec![
            entry("第一章 & はじめに", "OEBPS/ch1.xhtml", 0),
            entry_with_fragment("第二章 1 節", "OEBPS/ch2.xhtml", "s1", 1),
        ]
    );
}

#[test]
fn returns_empty_toc_without_source() {
    // `properties` に `nav` を持たず、NCX も無い OPF。
    let opf = opf_with_nav_properties("cover");
    let bytes = epub_with_toc(Some(NAV_NESTED), None, &opf);
    let book = EpubBook::open(&bytes).unwrap();

    assert!(book.toc().unwrap().is_empty());
}

#[test]
fn returns_empty_toc_when_source_entry_is_missing() {
    // manifest には nav があるが、アーカイブに nav.xhtml が無い。
    let bytes = epub_with_toc(None, None, OPF);
    let book = EpubBook::open(&bytes).unwrap();

    assert!(book.toc().unwrap().is_empty());
}

#[test]
fn rejects_broken_nav_xml() {
    let nav = "<html><body><nav epub:type=\"toc\"><ol><li><a href=\"ch1.xhtml\">x</li></ol></nav></body></html>";
    assert!(matches!(
        toc_error(&epub_with_nav(nav)),
        CoreError::Archive(_)
    ));

    // 途中で切れた nav。
    let truncated = "<html><body><nav epub:type=\"toc\"><ol><li><a href=\"ch1.xhtml\">x</a>";
    assert!(matches!(
        toc_error(&epub_with_nav(truncated)),
        CoreError::Archive(_)
    ));
}

#[test]
fn rejects_broken_ncx_xml() {
    assert!(matches!(
        toc_error(&epub_with_toc(None, Some("<ncx><navMap>"), OPF_NCX)),
        CoreError::Archive(_)
    ));
}

#[test]
fn rejects_nav_href_escaping_root() {
    let nav = "<html><body><nav epub:type=\"toc\"><ol><li><a href=\"../../evil.xhtml\">x</a></li></ol></nav></body></html>";
    assert!(matches!(
        toc_error(&epub_with_nav(nav)),
        CoreError::Validation(_)
    ));

    // 空の `href` はエラーにせず読み飛ばす（契約による意図した更新）。
    // 従来は不正な nav として `CoreError::Archive` にしていた。
    let empty = "<html><body><nav epub:type=\"toc\"><ol><li><a href=\"\">x</a></li></ol></nav></body></html>";
    let book = EpubBook::open(&epub_with_nav(empty)).unwrap();
    assert!(book.toc().unwrap().is_empty());
}

#[test]
fn enforces_toc_entry_limit() {
    // 上限ちょうどは通る。
    let ok = epub_with_nav(&nav_with_anchors(MAX_STRUCTURE_ENTRIES));
    let book = EpubBook::open(&ok).unwrap();
    assert_eq!(book.toc().unwrap().len(), MAX_STRUCTURE_ENTRIES);

    // 上限を 1 つ超えると Validation。
    let over = epub_with_nav(&nav_with_anchors(MAX_STRUCTURE_ENTRIES + 1));
    assert!(matches!(toc_error(&over), CoreError::Validation(_)));
}

#[test]
fn reads_landmarks_and_page_list_from_typed_navs() {
    let nav = r#"<html xmlns:epub="http://www.idpf.org/2007/ops"><body>
          <nav epub:type="toc"><ol><li><a href="ch1.xhtml">Contents</a></li></ol></nav>
          <nav epub:type="landmarks"><ol>
            <li><a epub:type="cover" href="ch1.xhtml#cover">Cover</a></li>
            <li><a epub:type="bodymatter" href="ch2.xhtml">Start</a>
              <ol><li><a epub:type="index" href="ch2.xhtml#idx">Index</a></li></ol>
            </li>
          </ol></nav>
          <nav epub:type="page-list"><ol>
            <li><a href="ch1.xhtml#page1">1</a></li>
            <li><a href="ch2.xhtml#page2">2</a></li>
          </ol></nav>
        </body></html>"#;
    let book = EpubBook::open(&epub_with_nav(nav)).unwrap();

    assert_eq!(
        book.landmarks().unwrap(),
        vec![
            entry_with_fragment("Cover", "OEBPS/ch1.xhtml", "cover", 0),
            entry("Start", "OEBPS/ch2.xhtml", 0),
            entry_with_fragment("Index", "OEBPS/ch2.xhtml", "idx", 1),
        ]
    );
    assert_eq!(
        book.page_list().unwrap(),
        vec![
            entry_with_fragment("1", "OEBPS/ch1.xhtml", "page1", 0),
            entry_with_fragment("2", "OEBPS/ch2.xhtml", "page2", 0),
        ]
    );
    // 通常の目次選択も従来どおり toc 型を優先する。
    assert_eq!(
        book.toc().unwrap(),
        vec![entry("Contents", "OEBPS/ch1.xhtml", 0)]
    );
}

#[test]
fn returns_empty_navigation_lists_when_their_navs_are_missing() {
    let book = EpubBook::open(&epub_with_nav(NAV_NESTED)).unwrap();

    assert!(book.landmarks().unwrap().is_empty());
    assert!(book.page_list().unwrap().is_empty());
}

#[test]
fn rejects_invalid_href_in_landmarks() {
    let nav = r#"<html><body>
          <nav epub:type="landmarks"><ol><li><a href="../../escape">x</a></li></ol></nav>
        </body></html>"#;
    let book = EpubBook::open(&epub_with_nav(nav)).unwrap();

    assert!(matches!(book.landmarks(), Err(CoreError::Validation(_))));
}
