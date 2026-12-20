use super::{CoreError, EpubBook, EpubTocEntry};
use std::io::{Cursor, Write};
use zip::CompressionMethod;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

mod cover_and_title;
mod links_and_limits;
mod open_and_metadata;
mod resources;
mod toc;

/// テストで使う `META-INF/container.xml`（OPF は `OEBPS/content.opf`）。
const CONTAINER: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>
"#;

/// テストで使う OPF。`linear="no"` の章と EPUB2 形式の `meta` を含む。
const OPF: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="pub-id">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>サンプル本</dc:title>
    <dc:creator>Alice</dc:creator>
    <dc:creator>Bob</dc:creator>
    <dc:language>ja</dc:language>
    <dc:identifier id="other">urn:uuid:0000</dc:identifier>
    <dc:identifier id="pub-id">urn:isbn:9784000000000</dc:identifier>
    <dc:publisher>Example Press</dc:publisher>
    <dc:date>2024-05-01</dc:date>
    <meta property="dcterms:modified">2024-05-02T10:00:00Z</meta>
    <meta name="cover" content="cover-image"/>
  </metadata>
  <manifest>
    <item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="ch2" href="ch2.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine>
    <itemref idref="ch1"/>
    <itemref idref="ch2" linear="no"/>
  </spine>
</package>
"#;

/// 接頭辞付きの OPF。要素名のローカル名だけで解析できることを確認する。
const OPF_PREFIXED: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<opf:package xmlns:opf="http://www.idpf.org/2007/opf"
             xmlns:dc="http://purl.org/dc/elements/1.1/"
             version="3.0" unique-identifier="pub-id">
  <opf:metadata>
    <dc:title>サンプル本</dc:title>
    <dc:creator>Alice</dc:creator>
    <dc:creator>Bob</dc:creator>
    <dc:language>ja</dc:language>
    <dc:identifier id="pub-id">urn:isbn:9784000000000</dc:identifier>
    <dc:publisher>Example Press</dc:publisher>
    <dc:date>2024-05-01</dc:date>
    <opf:meta property="dcterms:modified">2024-05-02T10:00:00Z</opf:meta>
  </opf:metadata>
  <opf:manifest>
    <opf:item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
    <opf:item id="ch2" href="ch2.xhtml" media-type="application/xhtml+xml"/>
  </opf:manifest>
  <opf:spine>
    <opf:itemref idref="ch1"/>
    <opf:itemref idref="ch2" linear="no"/>
  </opf:spine>
</opf:package>
"#;

/// 本文抽出を検証する章。`head` の `title` と `script`・`style` を含む。
const CH1: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml">
<head>
  <title>Head Title</title>
  <style>p { color: red; }</style>
</head>
<body>
  <script>var marker = "script-marker";</script>
  <h1>T</h1>
  <p>a &amp; b</p>
  <p>c &lt;d&gt; &#x30; &foo;</p>
</body>
</html>"#;

/// 2 章目の内容（`chapter_bytes` の検証に使う）。
const CH2: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml"><body><p>第二章</p></body></html>"#;

/// 章本文の期待値。
const CH1_TEXT: &str = "T\na & b\nc <d> 0";

/// 入れ子の `<ol>` / `<li>` / `<a>` を持つ EPUB3 の nav。
const NAV_NESTED: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<head><title>目次</title></head>
<body>
  <nav epub:type="toc">
    <h1>目次</h1>
    <ol>
      <li><a href="ch1.xhtml">第一章 &amp; はじめに</a></li>
      <li><span>第二部</span>
        <ol>
          <li><a href="ch2.xhtml#s1">第二章 1 節</a></li>
          <li><span>見出しだけ</span></li>
        </ol>
      </li>
    </ol>
  </nav>
</body>
</html>
"#;

/// `<a>` を持たない `<li>` を含む nav。
const NAV_SPAN_ONLY: &str = r#"<html xmlns:epub="http://www.idpf.org/2007/ops"><body>
  <nav epub:type="toc">
    <ol>
      <li><span>見出しだけ</span></li>
      <li><a href="ch1.xhtml">実項目</a></li>
    </ol>
  </nav>
</body></html>
"#;

/// `landmarks` が先、`toc` が後ろにある nav。
const NAV_LANDMARKS_FIRST: &str = r#"<html xmlns:epub="http://www.idpf.org/2007/ops"><body>
  <nav epub:type="landmarks">
    <ol><li><a href="ch1.xhtml">表紙</a></li></ol>
  </nav>
  <nav epub:type="toc">
    <ol><li><a href="ch2.xhtml">目次の項目</a></li></ol>
  </nav>
</body></html>
"#;

/// `epub:type` を持たない `<nav>` だけの nav。
const NAV_WITHOUT_TYPE: &str = r#"<html><body>
  <nav><ol><li><a href="ch1.xhtml">唯一の nav</a></li></ol></nav>
</body></html>
"#;

/// フラグメント付きと無しの `<a>` を混ぜた入れ子の nav。
const NAV_FRAGMENT_MIXED: &str = r##"<html xmlns:epub="http://www.idpf.org/2007/ops"><body>
  <nav epub:type="toc">
    <ol>
      <li><a href="ch1.xhtml#s1">第一章</a>
        <ol><li><a href="ch2.xhtml">第二章</a></li></ol>
      </li>
    </ol>
  </nav>
</body></html>
"##;

/// パス部が空の `<a>` を挟む入れ子の nav。
const NAV_WITH_EMPTY_PATHS: &str = r##"<html xmlns:epub="http://www.idpf.org/2007/ops"><body>
  <nav epub:type="toc">
    <ol>
      <li><a href="#only-fragment">位置だけ</a>
        <ol><li><a href="ch1.xhtml">第一章</a></li></ol>
      </li>
      <li><a href="  ">空白だけ</a></li>
      <li><a href="ch2.xhtml#s1">第二章</a></li>
    </ol>
  </nav>
</body></html>
"##;

/// 入れ子の `navPoint` を持つ EPUB2 の NCX。
///
/// `playOrder` は文書順と逆にしてあり、内容を持たない `navPoint` も含む。
const NCX_NESTED: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1">
  <head><meta name="dtb:uid" content="urn:isbn:9784000000000"/></head>
  <docTitle><text>サンプル本</text></docTitle>
  <navMap>
    <navPoint id="n1" playOrder="3">
      <navLabel><text>第一章</text></navLabel>
      <content src="ch1.xhtml"/>
      <navPoint id="n1-1" playOrder="2">
        <navLabel><text>第一節</text></navLabel>
        <content src="ch2.xhtml#s1"/>
      </navPoint>
    </navPoint>
    <navPoint id="n2" playOrder="1">
      <navLabel><text>第二章</text></navLabel>
      <content src="ch2.xhtml"/>
    </navPoint>
    <navPoint id="n3" playOrder="4">
      <navLabel><text>内容の無い項目</text></navLabel>
    </navPoint>
  </navMap>
</ncx>
"#;

/// NCX だけを情報源に持つ EPUB2 相当の OPF。
const OPF_NCX: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="2.0" unique-identifier="pub-id">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>サンプル本</dc:title>
    <dc:identifier id="pub-id">urn:isbn:9784000000000</dc:identifier>
  </metadata>
  <manifest>
    <item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
    <item id="ch2" href="ch2.xhtml" media-type="application/xhtml+xml"/>
    <item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
  </manifest>
  <spine>
    <itemref idref="ch1"/>
    <itemref idref="ch2"/>
  </spine>
</package>
"#;

/// エントリを順に書き込んだ ZIP を組み立てる。
fn write_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (path, data) in files {
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        writer.start_file(*path, options).unwrap();
        writer.write_all(data).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

/// `mimetype` を先頭に `Stored` で書いた EPUB を組み立てる。
fn build_epub(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    writer
        .start_file(
            "mimetype",
            SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
        )
        .unwrap();
    writer.write_all(b"application/epub+zip").unwrap();
    for (path, data) in files {
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        writer.start_file(*path, options).unwrap();
        writer.write_all(data).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

/// `mimetype` が重複する EPUB を組み立てる。
///
/// `zip` 9.1.3 は同じ raw 名を 2 回書けないため、2 回目は `./mimetype`
/// として書き込む。`normalize_path` により両方 `mimetype` へ正規化される。
fn build_epub_with_duplicate_mimetype() -> Vec<u8> {
    let mut files: Vec<(&str, &[u8])> = vec![("./mimetype", b"application/epub+zip")];
    files.extend_from_slice(&[
        ("META-INF/container.xml", CONTAINER.as_bytes()),
        ("OEBPS/content.opf", OPF.as_bytes()),
        ("OEBPS/ch1.xhtml", CH1.as_bytes()),
        ("OEBPS/ch2.xhtml", CH2.as_bytes()),
    ]);
    build_epub(&files)
}

/// `container.xml` を差し替えた EPUB を組み立てる。
fn epub_with_container(container: &str) -> Vec<u8> {
    build_epub(&[
        ("META-INF/container.xml", container.as_bytes()),
        ("OEBPS/content.opf", OPF.as_bytes()),
        ("OEBPS/ch1.xhtml", CH1.as_bytes()),
        ("OEBPS/ch2.xhtml", CH2.as_bytes()),
    ])
}

/// OPF を差し替えた EPUB を組み立てる。
fn epub_with_opf(opf: &str) -> Vec<u8> {
    build_epub(&[
        ("META-INF/container.xml", CONTAINER.as_bytes()),
        ("OEBPS/content.opf", opf.as_bytes()),
        ("OEBPS/ch1.xhtml", CH1.as_bytes()),
        ("OEBPS/ch2.xhtml", CH2.as_bytes()),
    ])
}

/// 標準の EPUB3 相当（`OEBPS/content.opf` と 2 章）。
fn sample_epub() -> Vec<u8> {
    build_epub(&[
        ("META-INF/container.xml", CONTAINER.as_bytes()),
        ("OEBPS/content.opf", OPF.as_bytes()),
        ("OEBPS/ch1.xhtml", CH1.as_bytes()),
        ("OEBPS/ch2.xhtml", CH2.as_bytes()),
        (
            "OEBPS/nav.xhtml",
            b"<html><body><nav>nav</nav></body></html>",
        ),
    ])
}

/// `open` のエラーを取り出す。
fn open_error(bytes: &[u8]) -> CoreError {
    match EpubBook::open(bytes) {
        Err(err) => err,
        Ok(_) => panic!("エラーを期待したが開けた"),
    }
}

/// 固定文言の Archive エラーを検証する（値・ファイル名が漏れないこと）。
fn assert_fixed_archive_error(err: CoreError, expected: &str) {
    match err {
        CoreError::Archive(message) => {
            assert_eq!(message, expected);
            // ADR-0212 の redaction 契約: id 値・href 値・ファイル名を出さない。
            for leaked in ["ch1", "ch1.xhtml", "content.opf", "OEBPS"] {
                assert!(
                    !message.contains(leaked),
                    "エラー文言に {leaked} が含まれています: {message}"
                );
            }
        }
        other => panic!("CoreError::Archive を期待したが {other:?}"),
    }
}

/// 目次の XHTML（nav / NCX）と OPF を差し替えた EPUB を組み立てる。
fn epub_with_toc(nav: Option<&str>, ncx: Option<&str>, opf: &str) -> Vec<u8> {
    let mut files: Vec<(&str, &[u8])> = vec![
        ("META-INF/container.xml", CONTAINER.as_bytes()),
        ("OEBPS/content.opf", opf.as_bytes()),
        ("OEBPS/ch1.xhtml", CH1.as_bytes()),
        ("OEBPS/ch2.xhtml", CH2.as_bytes()),
    ];
    if let Some(nav) = nav {
        files.push(("OEBPS/nav.xhtml", nav.as_bytes()));
    }
    if let Some(ncx) = ncx {
        files.push(("OEBPS/toc.ncx", ncx.as_bytes()));
    }
    build_epub(&files)
}

/// nav の XHTML を差し替えた EPUB（OPF は標準）を組み立てる。
fn epub_with_nav(nav: &str) -> Vec<u8> {
    epub_with_toc(Some(nav), None, OPF)
}

/// `properties` を差し替えた OPF を返す。
fn opf_with_nav_properties(properties: &str) -> String {
    OPF.replace(
        "properties=\"nav\"",
        &format!("properties=\"{properties}\""),
    )
}

/// nav と NCX の両方を manifest に持つ OPF を返す。
fn opf_with_nav_and_ncx() -> String {
    OPF.replace(
        "<manifest>\n",
        "<manifest>\n    <item id=\"ncx\" href=\"toc.ncx\" media-type=\"application/x-dtbncx+xml\"/>\n",
    )
}

/// `<a>` を `count` 個持つ nav を組み立てる。
fn nav_with_anchors(count: usize) -> String {
    let mut nav = String::from("<html><body><nav epub:type=\"toc\"><ol>");
    for _ in 0..count {
        nav.push_str("<li><a href=\"ch1.xhtml\">項目</a></li>");
    }
    nav.push_str("</ol></nav></body></html>");
    nav
}

/// `href` の並びから nav を組み立てる。`None` の要素は `href` 属性なし。
fn nav_with_hrefs(hrefs: &[Option<&str>]) -> String {
    let mut nav = String::from("<html><body><nav epub:type=\"toc\"><ol>");
    for href in hrefs {
        match href {
            Some(value) => nav.push_str(&format!("<li><a href=\"{value}\">項目</a></li>")),
            None => nav.push_str("<li><a>項目</a></li>"),
        }
    }
    nav.push_str("</ol></nav></body></html>");
    nav
}

/// `src` の並びから `<navMap>` を組み立てた NCX を返す。
fn ncx_with_sources(sources: &[&str]) -> String {
    let mut ncx = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <ncx xmlns=\"http://www.daisy.org/z3986/2005/ncx/\" version=\"2005-1\"><navMap>",
    );
    for (index, src) in sources.iter().enumerate() {
        ncx.push_str(&format!(
            "<navPoint id=\"n{index}\"><navLabel><text>項目{index}</text></navLabel>\
             <content src=\"{src}\"/></navPoint>"
        ));
    }
    ncx.push_str("</navMap></ncx>");
    ncx
}

/// 期待する目次エントリを組み立てる（フラグメント無し）。
fn entry(title: &str, href: &str, depth: usize) -> EpubTocEntry {
    EpubTocEntry {
        title: title.to_string(),
        href: href.to_string(),
        fragment: None,
        depth,
    }
}

/// フラグメント付きの期待する目次エントリを組み立てる。
fn entry_with_fragment(title: &str, href: &str, fragment: &str, depth: usize) -> EpubTocEntry {
    EpubTocEntry {
        title: title.to_string(),
        href: href.to_string(),
        fragment: Some(fragment.to_string()),
        depth,
    }
}

/// `toc()` のエラーを取り出す。
fn toc_error(bytes: &[u8]) -> CoreError {
    match EpubBook::open(bytes).and_then(|book| book.toc()) {
        Err(err) => err,
        Ok(entries) => panic!("エラーを期待したが {} 件返った", entries.len()),
    }
}

/// 1 章目のバイト列を差し替えた EPUB を組み立てる。
fn epub_with_chapter(data: &[u8]) -> Vec<u8> {
    build_epub(&[
        ("META-INF/container.xml", CONTAINER.as_bytes()),
        ("OEBPS/content.opf", OPF.as_bytes()),
        ("OEBPS/ch1.xhtml", data),
    ])
}

/// `chapter_resource` のエラーを取り出す。
fn resource_error(book: &EpubBook, index: usize, href: &str) -> CoreError {
    match book.chapter_resource(index, href) {
        Err(err) => err,
        Ok(data) => panic!("エラーを期待したが {} バイト返った", data.len()),
    }
}

/// 1 章目を差し替えた EPUB を組み立てる（目次と `<title>` の検証用）。
fn epub_with_chapter_and_opf(chapter: &str, opf: &str) -> Vec<u8> {
    build_epub(&[
        ("META-INF/container.xml", CONTAINER.as_bytes()),
        ("OEBPS/content.opf", opf.as_bytes()),
        ("OEBPS/ch1.xhtml", chapter.as_bytes()),
        ("OEBPS/ch2.xhtml", CH2.as_bytes()),
    ])
}
