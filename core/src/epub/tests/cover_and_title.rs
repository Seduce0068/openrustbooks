use super::super::*;
use super::*;

/// 表紙画像のバイト列。
const COVER: &[u8] = b"\x89PNG\r\n\x1a\ncover";

/// 表紙を EPUB3 の `properties="cover-image"` で宣言する OPF。
///
/// EPUB2 の `<meta name="cover">` も併記し、EPUB3 の宣言を優先することを
/// 確認できるようにする。
const OPF_COVER3: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="pub-id">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>サンプル本</dc:title>
    <dc:identifier id="pub-id">urn:isbn:9784000000000</dc:identifier>
    <meta name="cover" content="meta-cover"/>
  </metadata>
  <manifest>
    <item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
    <item id="ch2" href="ch2.xhtml" media-type="application/xhtml+xml"/>
    <item id="meta-cover" href="meta.png" media-type="image/png"/>
    <item id="prop-cover" href="images/cover.png" media-type="image/png" properties="cover-image"/>
  </manifest>
  <spine>
    <itemref idref="ch1"/>
    <itemref idref="ch2"/>
  </spine>
</package>
"#;

/// 表紙を EPUB2 の `<meta name="cover">` で宣言する OPF。
const OPF_COVER2: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="pub-id">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>サンプル本</dc:title>
    <dc:identifier id="pub-id">urn:isbn:9784000000000</dc:identifier>
    <meta name="cover" content="cover-img"/>
  </metadata>
  <manifest>
    <item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
    <item id="ch2" href="ch2.xhtml" media-type="application/xhtml+xml"/>
    <item id="cover-img" href="cover.jpg" media-type="image/jpeg"/>
  </manifest>
  <spine>
    <itemref idref="ch1"/>
    <itemref idref="ch2"/>
  </spine>
</package>
"#;

/// 表紙が画像ではない item を指す OPF。
const OPF_COVER_PAGE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="pub-id">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>サンプル本</dc:title>
    <dc:identifier id="pub-id">urn:isbn:9784000000000</dc:identifier>
    <meta name="cover" content="cover-page"/>
  </metadata>
  <manifest>
    <item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
    <item id="ch2" href="ch2.xhtml" media-type="application/xhtml+xml"/>
    <item id="cover-page" href="cover.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine>
    <itemref idref="ch1"/>
    <itemref idref="ch2"/>
  </spine>
</package>
"#;

/// 表紙の `href` がパーセントエンコードされた OPF。
const OPF_COVER_ENCODED: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="pub-id">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>サンプル本</dc:title>
    <dc:identifier id="pub-id">urn:isbn:9784000000000</dc:identifier>
    <meta name="cover" content="cover-img"/>
  </metadata>
  <manifest>
    <item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
    <item id="ch2" href="ch2.xhtml" media-type="application/xhtml+xml"/>
    <item id="cover-img" href="cover%20img.png" media-type="image/png"/>
  </manifest>
  <spine>
    <itemref idref="ch1"/>
    <itemref idref="ch2"/>
  </spine>
</package>
"#;

/// OPF と追加エントリから EPUB を組み立てる（章は標準の 2 つ）。
fn epub_with_opf_and_files(opf: &str, extra: &[(&str, &[u8])]) -> Vec<u8> {
    let mut files: Vec<(&str, &[u8])> = vec![
        ("META-INF/container.xml", CONTAINER.as_bytes()),
        ("OEBPS/content.opf", opf.as_bytes()),
        ("OEBPS/ch1.xhtml", CH1.as_bytes()),
        ("OEBPS/ch2.xhtml", CH2.as_bytes()),
    ];
    files.extend_from_slice(extra);
    build_epub(&files)
}

/// 非対応の圧縮方式として扱われるコード（既知の方式と重ならない値）。
const UNSUPPORTED_COMPRESSION: u16 = 99;

/// 指定エントリの圧縮方式だけを書き換えた ZIP を返す。
///
/// 一覧の走査は通り、そのエントリの読み出しだけが失敗するアーカイブを作る
/// ために使う。ローカルファイルヘッダーとセントラルディレクトリの両方を
/// 書き換えないと整合しないため、両方を探して同じ値にする。
fn patch_compression_method(zip: &[u8], name: &str, method: u16) -> Vec<u8> {
    let mut bytes = zip.to_vec();
    let name = name.as_bytes();
    for (signature, name_offset, method_offset) in [(b"PK\x03\x04", 30, 8), (b"PK\x01\x02", 46, 10)]
    {
        let at = find_compression_method(&bytes, signature, name_offset, method_offset, name);
        bytes[at..at + 2].copy_from_slice(&method.to_le_bytes());
    }
    bytes
}

/// `name` を持つヘッダーの圧縮方式の位置を返す（テスト専用）。
///
/// `name_offset` は署名の先頭からファイル名まで、`method_offset` は署名の
/// 先頭から圧縮方式までの距離。見つからない場合はテストの前提が崩れて
/// いるため panic する。
fn find_compression_method(
    zip: &[u8],
    signature: &[u8; 4],
    name_offset: usize,
    method_offset: usize,
    name: &[u8],
) -> usize {
    for start in 0..zip.len().saturating_sub(4) {
        if &zip[start..start + 4] != signature {
            continue;
        }
        let name_start = start + name_offset;
        if zip.get(name_start..name_start + name.len()) == Some(name) {
            let at = start + method_offset;
            assert!(at + 2 <= zip.len(), "ヘッダーが途中で切れています");
            return at;
        }
    }
    panic!("ZIP のヘッダーが見つかりません");
}

/// 目次の情報源を持たない OPF を返す。
fn opf_without_toc() -> String {
    opf_with_nav_properties("cover")
}

#[test]
fn is_image_media_type_accepts_empty_and_image_types() {
    // 未宣言（空）を許容し、明示された image/ を大文字・前後空白も含めて受け付け、
    // 画像以外（text/html）は拒否する（ADR-0008 の契約）。
    assert!(is_image_media_type(""));
    assert!(is_image_media_type("image/png"));
    assert!(is_image_media_type(" IMAGE/SVG+XML "));
    assert!(!is_image_media_type("text/html"));
}

#[test]
fn reads_cover_image_from_epub3_properties() {
    let bytes = epub_with_opf_and_files(OPF_COVER3, &[("OEBPS/images/cover.png", COVER)]);
    let book = EpubBook::open(&bytes).unwrap();
    let cover = book.cover_image().unwrap().unwrap();

    // EPUB3 の `properties` を優先する（`meta` は別の item を指している）。
    assert_eq!(cover.id, "prop-cover");
    assert_eq!(cover.href, "OEBPS/images/cover.png");
    assert_eq!(cover.media_type, "image/png");
    assert_eq!(cover.bytes, COVER.to_vec());
}

#[test]
fn reads_cover_image_from_epub2_meta() {
    let bytes = epub_with_opf_and_files(OPF_COVER2, &[("OEBPS/cover.jpg", COVER)]);
    let book = EpubBook::open(&bytes).unwrap();
    let cover = book.cover_image().unwrap().unwrap();

    assert_eq!(cover.id, "cover-img");
    assert_eq!(cover.href, "OEBPS/cover.jpg");
    assert_eq!(cover.media_type, "image/jpeg");
    assert_eq!(cover.bytes, COVER.to_vec());
}

#[test]
fn returns_none_without_cover_declaration() {
    // `properties="nav"` を差し替えた OPF は表紙を宣言していない。
    let bytes = epub_with_toc(None, None, &opf_without_toc());
    let book = EpubBook::open(&bytes).unwrap();

    assert!(book.cover_image().unwrap().is_none());
}

#[test]
fn returns_none_when_cover_id_is_unknown() {
    // 標準の OPF は `cover-image` を指すが、その id の item が無い。
    let bytes = sample_epub();
    let book = EpubBook::open(&bytes).unwrap();

    assert!(book.cover_image().unwrap().is_none());
}

#[test]
fn returns_none_when_cover_entry_is_missing() {
    // 宣言はあるがアーカイブにエントリが無い場合は表紙なしとする。
    let bytes = epub_with_opf_and_files(OPF_COVER2, &[]);
    let book = EpubBook::open(&bytes).unwrap();

    assert!(book.cover_image().unwrap().is_none());
}

#[test]
fn ignores_cover_item_that_is_not_an_image() {
    let bytes = epub_with_opf_and_files(
        OPF_COVER_PAGE,
        &[("OEBPS/cover.xhtml", b"<html><body>cover</body></html>")],
    );
    let book = EpubBook::open(&bytes).unwrap();

    // 表紙ページ（XHTML）を指す `id` は画像ではないため表紙にしない。
    assert!(book.cover_image().unwrap().is_none());
}

#[test]
fn reads_percent_encoded_cover_href() {
    let bytes = epub_with_opf_and_files(OPF_COVER_ENCODED, &[("OEBPS/cover img.png", COVER)]);
    let book = EpubBook::open(&bytes).unwrap();
    let cover = book.cover_image().unwrap().unwrap();

    // `href` は元の綴りのまま、バイト列は復号した名前で読む。
    assert_eq!(cover.href, "OEBPS/cover%20img.png");
    assert_eq!(cover.bytes, COVER.to_vec());
}

#[test]
fn reads_chapter_title_from_toc() {
    let bytes = epub_with_nav(NAV_NESTED);
    let book = EpubBook::open(&bytes).unwrap();

    // 目次の表示名を章と `href` で対応付けて返す（章の `<title>` より優先）。
    assert_eq!(
        book.chapter_title(0).unwrap().as_deref(),
        Some("第一章 & はじめに")
    );
    assert_eq!(
        book.chapter_title(1).unwrap().as_deref(),
        Some("第二章 1 節")
    );
}

#[test]
fn falls_back_to_chapter_document_title() {
    // 目次の情報源を持たない EPUB では章の `<title>` を使う。
    let bytes = epub_with_toc(None, None, &opf_without_toc());
    let book = EpubBook::open(&bytes).unwrap();

    assert_eq!(
        book.chapter_title(0).unwrap().as_deref(),
        Some("Head Title")
    );
    // `<title>` を持たない章は `None`。
    assert_eq!(book.chapter_title(1).unwrap(), None);
}

#[test]
fn normalizes_chapter_document_title() {
    let chapter = "<html><head><title>  第一章 &amp; 序 &#x3042;  </title></head>\
                   <body><p>x</p></body></html>";
    let bytes = epub_with_chapter_and_opf(chapter, &opf_without_toc());
    let book = EpubBook::open(&bytes).unwrap();

    // 実体参照を戻し、連続する空白をまとめて前後を落とす。
    assert_eq!(
        book.chapter_title(0).unwrap().as_deref(),
        Some("第一章 & 序 あ")
    );
}

#[test]
fn treats_empty_document_title_as_none() {
    let chapter = "<html><head><title/></head><body><p>x</p></body></html>";
    let bytes = epub_with_chapter_and_opf(chapter, &opf_without_toc());
    let book = EpubBook::open(&bytes).unwrap();

    assert_eq!(book.chapter_title(0).unwrap(), None);
}

#[test]
fn rejects_out_of_range_chapter_title() {
    let bytes = sample_epub();
    let book = EpubBook::open(&bytes).unwrap();

    assert!(matches!(
        book.chapter_title(9),
        Err(CoreError::DocumentNotFound(_))
    ));
}

#[test]
fn rejects_chapter_title_when_document_is_broken() {
    // 目次が無く、`<title>` も持たないまま要素が閉じられていない章。
    let chapter = "<html><body><p>x</body></html>";
    let bytes = epub_with_chapter_and_opf(chapter, &opf_without_toc());
    let book = EpubBook::open(&bytes).unwrap();

    assert!(matches!(book.chapter_title(0), Err(CoreError::Archive(_))));
}

#[test]
fn ignores_titles_outside_the_document_head() {
    // `<head>` に `<title>` を持たず、本文のインライン SVG にだけ持つ章。
    let chapter = "<html><head></head><body><svg><title>図</title></svg><p>x</p></body></html>";
    let bytes = epub_with_chapter_and_opf(chapter, &opf_without_toc());
    let book = EpubBook::open(&bytes).unwrap();

    assert_eq!(book.chapter_title(0).unwrap(), None);
}

#[test]
fn prefers_head_title_over_inline_svg_title() {
    let chapter = "<html><head><title>章の名前</title></head>\
                   <body><svg><title>図</title></svg><p>x</p></body></html>";
    let bytes = epub_with_chapter_and_opf(chapter, &opf_without_toc());
    let book = EpubBook::open(&bytes).unwrap();

    assert_eq!(book.chapter_title(0).unwrap().as_deref(), Some("章の名前"));
}

#[test]
fn reports_cover_errors_other_than_a_missing_entry() {
    // 表紙エントリの圧縮方式だけを非対応の値に書き換えた EPUB を組み立てる。
    let bytes = epub_with_opf_and_files(OPF_COVER2, &[("OEBPS/cover.jpg", COVER)]);
    let broken = patch_compression_method(&bytes, "OEBPS/cover.jpg", UNSUPPORTED_COMPRESSION);
    let book = EpubBook::open(&broken).unwrap();

    // エントリの欠落は表紙なしにするが、読み出しの失敗は報告する。
    assert!(matches!(book.cover_image(), Err(CoreError::Archive(_))));
}
