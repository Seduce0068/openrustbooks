use std::io::{Cursor, Write};

use url::Url;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use super::text::{convert_aozora_ruby_to_html, escape_xml};
use super::{
    MAX_CHAPTER_BYTES, MAX_CHAPTERS, MAX_TOTAL_CHAPTER_BYTES, NovelChapter, NovelMetadata,
    WebNovelError, WritingDirection,
};

fn render_chapter_body_html(body_text: &str) -> String {
    let mut out = String::new();
    for line in body_text.lines() {
        let trimmed = line.trim_end();
        if trimmed.is_empty() {
            out.push_str("<p class=\"blank\"><br/></p>\n");
        } else {
            out.push_str("<p>");
            out.push_str(&convert_aozora_ruby_to_html(trimmed));
            out.push_str("</p>\n");
        }
    }
    out
}

fn build_stylesheet(direction: WritingDirection) -> &'static str {
    match direction {
        WritingDirection::HorizontalLtr => {
            "body { font-family: serif; line-height: 1.85; margin: 1.2em; }\n\
             p { margin: 0 0 0.6em; }\n\
             p.blank { margin: 0.4em 0; }\n"
        }
        WritingDirection::VerticalRtl => {
            "html, body { writing-mode: vertical-rl; -webkit-writing-mode: vertical-rl; line-height: 1.9; font-family: serif; }\n\
             p { margin: 0 0 0 0.6em; }\n\
             p.blank { margin: 0 0 0 0.4em; }\n"
        }
    }
}

fn build_container_xml() -> &'static str {
    r#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>
"#
}

fn validate_source_url(raw: &str) -> Result<String, WebNovelError> {
    let trimmed = raw.trim();
    let parsed = Url::parse(trimmed).map_err(|_| WebNovelError::InvalidSourceUrl)?;
    if parsed.scheme() != "https"
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return Err(WebNovelError::InvalidSourceUrl);
    }
    Ok(parsed.to_string())
}

/// ローカル小説データから EPUB3 バイト列を生成する（外部通信ゼロ）。
pub fn build_epub3_bytes(
    metadata: &NovelMetadata,
    chapters: &[NovelChapter],
) -> Result<Vec<u8>, WebNovelError> {
    let title = metadata.title.trim();
    if title.is_empty() {
        return Err(WebNovelError::EmptyTitle);
    }
    if chapters.is_empty() {
        return Err(WebNovelError::EmptyChapters);
    }
    if chapters.len() > MAX_CHAPTERS {
        return Err(WebNovelError::TooManyChapters);
    }
    let mut total_bytes: usize = 0;
    for ch in chapters {
        if ch.body_text.len() > MAX_CHAPTER_BYTES {
            return Err(WebNovelError::ChapterTooLarge {
                title: ch.title.clone(),
            });
        }
        total_bytes = total_bytes.saturating_add(ch.body_text.len());
        if total_bytes > MAX_TOTAL_CHAPTER_BYTES {
            return Err(WebNovelError::TotalSizeTooLarge);
        }
    }

    let source_url = match metadata.source_url.as_deref() {
        Some(raw) if !raw.trim().is_empty() => Some(validate_source_url(raw)?),
        _ => None,
    };

    let lang = if metadata.language.trim().is_empty() {
        "ja"
    } else {
        metadata.language.trim()
    };
    let identifier = if metadata.identifier.trim().is_empty() {
        "urn:openrustbooks:local-novel"
    } else {
        metadata.identifier.trim()
    };
    let author = metadata.author.trim();
    let page_dir = match metadata.direction {
        WritingDirection::HorizontalLtr => "ltr",
        WritingDirection::VerticalRtl => "rtl",
    };

    let mut manifest = String::new();
    let mut spine = String::new();
    let mut nav_items = String::new();
    for (idx, chapter) in chapters.iter().enumerate() {
        let num = idx + 1;
        let ch_file = format!("chapter_{num:04}.xhtml");
        let ch_title = if chapter.title.trim().is_empty() {
            format!("第{num}章")
        } else {
            chapter.title.trim().to_string()
        };
        manifest.push_str(&format!(
            "    <item id=\"ch{num}\" href=\"{ch_file}\" media-type=\"application/xhtml+xml\"/>\n"
        ));
        spine.push_str(&format!("    <itemref idref=\"ch{num}\"/>\n"));
        nav_items.push_str(&format!(
            "        <li><a href=\"{ch_file}\">{}</a></li>\n",
            escape_xml(&ch_title)
        ));
    }

    let source_meta = source_url
        .as_deref()
        .map(|u| format!("    <dc:source>{}</dc:source>\n", escape_xml(u)))
        .unwrap_or_default();
    let author_meta = if author.is_empty() {
        String::new()
    } else {
        format!("    <dc:creator>{}</dc:creator>\n", escape_xml(author))
    };

    let opf = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="pub-id" xml:lang="{lang}">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="pub-id">{id}</dc:identifier>
    <dc:title>{title}</dc:title>
    <dc:language>{lang}</dc:language>
{author_meta}{source_meta}  </metadata>
  <manifest>
    <item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>
    <item id="style" href="style.css" media-type="text/css"/>
{manifest}  </manifest>
  <spine page-progression-direction="{page_dir}">
{spine}  </spine>
</package>
"#,
        lang = escape_xml(lang),
        id = escape_xml(identifier),
        title = escape_xml(title),
    );

    let nav_xhtml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" xml:lang="{lang}" lang="{lang}">
  <head>
    <meta charset="UTF-8"/>
    <title>{title}</title>
    <link rel="stylesheet" type="text/css" href="style.css"/>
  </head>
  <body>
    <nav epub:type="toc" id="toc">
      <h1>{title}</h1>
      <ol>
{nav_items}      </ol>
    </nav>
  </body>
</html>
"#,
        lang = escape_xml(lang),
        title = escape_xml(title),
    );

    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    // EPUB 仕様: mimetype は先頭・無圧縮で格納する。
    writer
        .start_file("mimetype", stored)
        .map_err(|e| WebNovelError::Zip(e.to_string()))?;
    writer
        .write_all(b"application/epub+zip")
        .map_err(|e| WebNovelError::Zip(e.to_string()))?;

    for (path, data) in [
        ("META-INF/container.xml", build_container_xml().as_bytes()),
        ("OEBPS/content.opf", opf.as_bytes()),
        ("OEBPS/nav.xhtml", nav_xhtml.as_bytes()),
        (
            "OEBPS/style.css",
            build_stylesheet(metadata.direction).as_bytes(),
        ),
    ] {
        writer
            .start_file(path, deflated)
            .map_err(|e| WebNovelError::Zip(e.to_string()))?;
        writer
            .write_all(data)
            .map_err(|e| WebNovelError::Zip(e.to_string()))?;
    }

    for (idx, chapter) in chapters.iter().enumerate() {
        let num = idx + 1;
        let ch_file = format!("OEBPS/chapter_{num:04}.xhtml");
        let ch_title = if chapter.title.trim().is_empty() {
            format!("第{num}章")
        } else {
            chapter.title.trim().to_string()
        };
        let xhtml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xml:lang="{lang}" lang="{lang}">
  <head>
    <meta charset="UTF-8"/>
    <title>{ch_title}</title>
    <link rel="stylesheet" type="text/css" href="style.css"/>
  </head>
  <body>
    <h1>{ch_title}</h1>
{body}  </body>
</html>
"#,
            lang = escape_xml(lang),
            ch_title = escape_xml(&ch_title),
            body = render_chapter_body_html(&chapter.body_text),
        );
        writer
            .start_file(&ch_file, deflated)
            .map_err(|e| WebNovelError::Zip(e.to_string()))?;
        writer
            .write_all(xhtml.as_bytes())
            .map_err(|e| WebNovelError::Zip(e.to_string()))?;
    }

    let cursor = writer
        .finish()
        .map_err(|e| WebNovelError::Zip(e.to_string()))?;
    Ok(cursor.into_inner())
}
