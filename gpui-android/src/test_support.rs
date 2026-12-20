use std::io::{Cursor, Write};
use zip::CompressionMethod;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

const CONTAINER: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>
"#;

pub(crate) fn sample_epub_bytes() -> Vec<u8> {
    epub_bytes(&[("第一章", "第一章の本文"), ("第二章", "第二章の本文")])
}

pub(crate) fn three_chapter_epub_bytes() -> Vec<u8> {
    epub_bytes(&[
        ("第一章", "第一章の本文"),
        ("第二章", "第二章の本文"),
        ("第三章", "第三章の本文"),
    ])
}

pub(crate) fn search_epub_bytes() -> Vec<u8> {
    epub_bytes(&[
        ("第一章", "Alpha beta alpha"),
        ("第二章", "ALPHA Ärger ärger"),
    ])
}

fn epub_bytes(chapters: &[(&str, &str)]) -> Vec<u8> {
    let manifest = chapters
        .iter()
        .enumerate()
        .map(|(index, _)| {
            format!(
                "    <item id=\"ch{}\" href=\"ch{}.xhtml\" media-type=\"application/xhtml+xml\"/>",
                index + 1,
                index + 1
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let spine = chapters
        .iter()
        .enumerate()
        .map(|(index, _)| format!("    <itemref idref=\"ch{}\"/>", index + 1))
        .collect::<Vec<_>>()
        .join("\n");
    let toc = chapters
        .iter()
        .enumerate()
        .map(|(index, (title, _))| {
            format!(
                "      <li><a href=\"ch{}.xhtml\">{}</a></li>",
                index + 1,
                title
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    let opf = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="pub-id">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>テスト本</dc:title>
    <dc:creator>著者A</dc:creator>
    <dc:language>ja</dc:language>
    <dc:identifier id="pub-id">urn:isbn:9784000000000</dc:identifier>
  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
{manifest}
  </manifest>
  <spine>
{spine}
  </spine>
</package>
"#
    );
    let nav = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<body>
  <nav epub:type="toc">
    <ol>
{toc}
    </ol>
  </nav>
</body>
</html>
"#
    );

    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut cursor);
        let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        let entries = [
            ("mimetype", stored, "application/epub+zip".to_string()),
            ("META-INF/container.xml", deflated, CONTAINER.to_string()),
            ("OEBPS/content.opf", deflated, opf),
            ("OEBPS/nav.xhtml", deflated, nav),
        ];
        for (path, options, content) in entries {
            writer
                .start_file(path, options)
                .expect("zip entry should start");
            writer
                .write_all(content.as_bytes())
                .expect("zip entry should write");
        }
        for (index, (_, body)) in chapters.iter().enumerate() {
            let chapter = format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml"><body><p>{body}</p></body></html>"#
            );
            writer
                .start_file(format!("OEBPS/ch{}.xhtml", index + 1), deflated)
                .expect("zip entry should start");
            writer
                .write_all(chapter.as_bytes())
                .expect("zip entry should write");
        }
        writer.finish().expect("zip writer should finish");
    }
    cursor.into_inner()
}
