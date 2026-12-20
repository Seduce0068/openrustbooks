use super::*;

#[test]
fn removes_scripts_and_event_handlers() {
    let sanitized =
        sanitize_epub_html(r#"<p onclick="alert(1)">safe</p><script>alert(1)</script>"#);
    assert_eq!(sanitized, "<p>safe</p>");
}

#[test]
fn removes_embedded_and_form_elements() {
    let sanitized = sanitize_epub_html(
        r#"<iframe src="x"></iframe><object data="x"></object><form><input></form><p>ok</p>"#,
    );
    assert_eq!(sanitized, "<p>ok</p>");
}

#[test]
fn keeps_safe_structure_and_ids() {
    let sanitized = sanitize_epub_html(
        r#"<section id="ch1"><h1 class="title">Title</h1><p><strong>bold</strong></p></section>"#,
    );
    assert!(sanitized.contains(r#"<section id="ch1">"#));
    assert!(sanitized.contains(r#"<h1 class="title">Title</h1>"#));
    assert!(sanitized.contains("<strong>bold</strong>"));
}

#[test]
fn removes_style_attributes_and_tags() {
    let sanitized = sanitize_epub_html(r#"<style>p{color:red}</style><p style="color:red">x</p>"#);
    assert_eq!(sanitized, "<p>x</p>");
}

#[test]
fn keeps_relative_image_sources() {
    let sanitized = sanitize_epub_html(r#"<img src="images/pic.png" alt="pic">"#);
    assert!(sanitized.contains(r#"src="images/pic.png""#));
    assert!(sanitized.contains(r#"alt="pic""#));
}

#[test]
fn removes_external_image_sources() {
    for src in [
        "https://example.com/x.png",
        "http://example.com/x.png",
        "//example.com/x.png",
        "data:image/png;base64,AAAA",
    ] {
        let sanitized = sanitize_epub_html(&format!(r#"<img src="{src}" alt="x">"#));
        assert!(!sanitized.contains("src="), "kept external src: {src}");
    }
}

#[test]
fn removes_javascript_links_and_adds_rel() {
    let sanitized = sanitize_epub_html(
        r#"<a href="javascript:alert(1)">bad</a><a href="https://example.com">good</a>"#,
    );
    assert!(!sanitized.contains("javascript:"));
    assert!(sanitized.contains(r#"href="https://example.com""#));
    assert!(sanitized.contains(r#"rel="noopener noreferrer""#));
}

#[test]
fn drops_html_and_head_wrappers() {
    let sanitized = sanitize_epub_html(
        r#"<html><head><title>Book</title></head><body><p>body</p></body></html>"#,
    );
    assert_eq!(sanitized, "<p>body</p>");
}

#[test]
fn keeps_table_structure_and_span_attributes() {
    let sanitized =
        sanitize_epub_html(r#"<table><tr><th colspan="2">h</th></tr><tr><td>v</td></tr></table>"#);
    assert!(sanitized.contains("<table>"));
    assert!(sanitized.contains(r#"<th colspan="2">h</th>"#));
    assert!(sanitized.contains("<td>v</td>"));
}

#[test]
fn keeps_valid_table_numbers() {
    let sanitized = sanitize_epub_html(
        r#"<table><colgroup span="2"><col span="3"></colgroup><tr><td colspan="3" rowspan="2">cell</td><th colspan="4" rowspan="1">head</th></tr></table><ol start="5"><li value="2">item</li></ol>"#,
    );
    assert!(sanitized.contains(r#"colspan="3""#), "{sanitized}");
    assert!(sanitized.contains(r#"colspan="4""#), "{sanitized}");
    assert!(sanitized.contains(r#"rowspan="2""#), "{sanitized}");
    assert!(sanitized.contains(r#"rowspan="1""#), "{sanitized}");
    assert!(sanitized.contains(r#"start="5""#), "{sanitized}");
    assert!(sanitized.contains(r#"value="2""#), "{sanitized}");
    assert!(sanitized.contains(r#"span="2""#), "{sanitized}");
    assert!(sanitized.contains(r#"span="3""#), "{sanitized}");
    assert!(sanitized.contains(">cell<"), "{sanitized}");
    assert!(sanitized.contains(">head<"), "{sanitized}");
    assert!(sanitized.contains(">item<"), "{sanitized}");
}

#[test]
fn removes_invalid_table_numbers() {
    let huge = "9".repeat(10_000);
    for value in ["0", "-1", "1001", "１２３", "3px", huge.as_str()] {
        let cases = [
            (
                format!(r#"<table><tr><td colspan="{value}">cell</td></tr></table>"#),
                "colspan",
            ),
            (
                format!(r#"<table><tr><td rowspan="{value}">cell</td></tr></table>"#),
                "rowspan",
            ),
            (
                format!(r#"<table><tr><th colspan="{value}">cell</th></tr></table>"#),
                "colspan",
            ),
            (
                format!(r#"<table><tr><th rowspan="{value}">cell</th></tr></table>"#),
                "rowspan",
            ),
            (
                format!(r#"<ol start="{value}"><li>item</li></ol>"#),
                "start",
            ),
            (
                format!(r#"<ol><li value="{value}">item</li></ol>"#),
                "value",
            ),
            (
                format!(
                    r#"<table><colgroup span="{value}"></colgroup><tr><td>cell</td></tr></table>"#
                ),
                "span",
            ),
            (
                format!(
                    r#"<table><colgroup><col span="{value}"></colgroup><tr><td>cell</td></tr></table>"#
                ),
                "span",
            ),
        ];
        for (html, attribute) in cases {
            let sanitized = sanitize_epub_html(&html);
            assert!(
                !sanitized.contains(&format!("{attribute}=")),
                "kept {attribute}={value}: {sanitized}"
            );
            assert!(
                sanitized.contains("cell") || sanitized.contains("item"),
                "lost body text: {value} -> {sanitized}"
            );
        }
    }
}

#[test]
fn keeps_non_numeric_table_attributes() {
    let sanitized = sanitize_epub_html(
        r#"<table summary="s"><tr><th scope="col" headers="h" abbr="a">head</th><td scope="row">cell</td></tr></table><ol type="a" reversed start="3"><li value="4">item</li></ol>"#,
    );
    assert!(sanitized.contains(r#"summary="s""#), "{sanitized}");
    assert!(sanitized.contains(r#"scope="col""#), "{sanitized}");
    assert!(sanitized.contains(r#"headers="h""#), "{sanitized}");
    assert!(sanitized.contains(r#"abbr="a""#), "{sanitized}");
    assert!(sanitized.contains(r#"type="a""#), "{sanitized}");
    assert!(sanitized.contains("reversed"), "{sanitized}");
    assert!(sanitized.contains(r#"start="3""#), "{sanitized}");
    assert!(sanitized.contains(r#"value="4""#), "{sanitized}");
}

#[test]
fn table_number_boundaries() {
    assert!(is_valid_table_number("1"));
    assert!(is_valid_table_number("1000"));
    assert!(is_valid_table_number("0003"));
    assert!(!is_valid_table_number("0"));
    assert!(!is_valid_table_number("1001"));
    assert!(!is_valid_table_number("00001"));
    assert!(!is_valid_table_number(""));
    assert!(!is_valid_table_number("3px"));
    assert!(!is_valid_table_number("１２"));
}

#[test]
fn rejects_empty_and_root_relative_image_sources() {
    let sanitized = sanitize_epub_html(r#"<img src="/x.png" alt="x">"#);
    assert!(!sanitized.contains("src="));
    let sanitized = sanitize_epub_html(r#"<img src="" alt="x">"#);
    assert!(!sanitized.contains("src="));
}

#[test]
fn rejects_backslash_protocol_relative_image_sources() {
    for src in [
        r"\\evil.com/x.png",
        r"\/evil.com/x.png",
        r"/\evil.com/x.png",
        r"\evil.com/x.png",
    ] {
        let sanitized = sanitize_epub_html(&format!(r#"<img src="{src}" alt="x">"#));
        assert!(!sanitized.contains("src="), "kept external src: {src}");
    }
}

#[test]
fn rejects_entity_encoded_backslash_image_sources() {
    let sanitized = sanitize_epub_html(r#"<img src="&#92;&#92;evil.com/x.png" alt="x">"#);
    assert!(!sanitized.contains("src="));
}

#[test]
fn rejects_schemes_with_embedded_whitespace() {
    for src in [
        "java\tscript:alert(1)",
        "java\nscript:alert(1)",
        "java\rscript:alert(1)",
    ] {
        let sanitized = sanitize_epub_html(&format!(r#"<img src="{src}" alt="x">"#));
        assert!(!sanitized.contains("src="), "kept scheme: {src:?}");
    }
    let sanitized = sanitize_epub_html(r#"<img src="java&#9;script:alert(1)" alt="x">"#);
    assert!(!sanitized.contains("src="));
}

#[test]
fn rejects_protocol_relative_hidden_by_control_characters() {
    for src in ["\u{1}\u{1}//evil.com/x.png", "\u{1}\\/evil.com/x.png"] {
        let sanitized = sanitize_epub_html(&format!(r#"<img src="{src}" alt="x">"#));
        assert!(!sanitized.contains("src="), "kept external src: {src:?}");
    }
}

#[test]
fn rejects_non_http_schemes_in_image_sources() {
    for src in [
        "DATA:image/png;base64,AAAA",
        "blob:https://example.com/id",
        "vbscript:msgbox(1)",
        "file:///etc/passwd",
    ] {
        let sanitized = sanitize_epub_html(&format!(r#"<img src="{src}" alt="x">"#));
        assert!(!sanitized.contains("src="), "kept scheme: {src}");
    }
}

#[test]
fn removes_srcset_and_keeps_relative_source() {
    let sanitized =
        sanitize_epub_html(r#"<img src="x.png" srcset="https://evil.com/x 1x" alt="x">"#);
    assert!(!sanitized.contains("srcset"));
    assert!(sanitized.contains(r#"src="x.png""#));
}

#[test]
fn removes_scriptable_containers() {
    for html in [
        r#"<svg><script>alert(1)</script></svg>"#,
        r#"<template><img src="x" onerror="alert(1)"></template>"#,
        r#"<noscript><img src="x" onerror="alert(1)"></noscript>"#,
        r#"<iframe srcdoc="<script>alert(1)</script>"></iframe>"#,
    ] {
        let sanitized = sanitize_epub_html(html);
        assert!(
            !sanitized.contains("script"),
            "kept script: {html} -> {sanitized}"
        );
        assert!(
            !sanitized.contains("onerror"),
            "kept handler: {html} -> {sanitized}"
        );
    }
}

#[test]
fn keeps_relative_source_with_backslash_separator() {
    let sanitized = sanitize_epub_html(r#"<img src="images\pic.png" alt="x">"#);
    assert!(sanitized.contains(r#"src="images\pic.png""#));
}

#[test]
fn rejects_deeply_nested_content_without_leaking_text() {
    // 上限を超える入れ子は ammonia に渡さず固定文字列を返す。
    let depth = MAX_SANITIZE_TAG_DEPTH + 1;
    let mut html = String::new();
    for _ in 0..depth {
        html.push_str("<div>");
    }
    html.push_str(r#"<p onclick="alert(1)">deep</p>"#);
    for _ in 0..depth {
        html.push_str("</div>");
    }
    let sanitized = sanitize_epub_html(&html);
    assert_eq!(sanitized, SANITIZE_LIMIT_REJECTED);
    assert!(!sanitized.contains("deep"));
    assert!(!sanitized.contains("onclick"));
}

#[test]
fn rejects_10k_nesting_depth() {
    // 10000 階層は従来約 5 秒かかっていたが、軽量スキャンで拒否する。
    // 時間依存の assert は不安定なため使わず、結果だけを検証する。
    let depth = 10_000;
    let mut html = String::new();
    for _ in 0..depth {
        html.push_str("<div>");
    }
    html.push_str("<p>very deep</p>");
    for _ in 0..depth {
        html.push_str("</div>");
    }
    let sanitized = sanitize_epub_html(&html);
    assert_eq!(sanitized, SANITIZE_LIMIT_REJECTED);
}

#[test]
fn keeps_nesting_at_limit() {
    // 上限ちょうどの入れ子は従来どおりサニタイズされる。
    // 内側の <p> も 1 階層として数えるため div は上限 - 1 にする。
    let mut html = String::new();
    for _ in 0..MAX_SANITIZE_TAG_DEPTH - 1 {
        html.push_str("<div>");
    }
    html.push_str(r#"<p onclick="alert(1)">edge</p>"#);
    for _ in 0..MAX_SANITIZE_TAG_DEPTH - 1 {
        html.push_str("</div>");
    }
    let sanitized = sanitize_epub_html(&html);
    assert!(sanitized.contains("edge"), "{sanitized}");
    assert!(!sanitized.contains("onclick"), "{sanitized}");
}

#[test]
fn rejects_oversized_input() {
    // 4 MiB を超える入力は走査せず固定文字列を返す。
    let html = format!("<p>{}</p>", "x".repeat(MAX_SANITIZE_INPUT_BYTES));
    assert!(html.len() > MAX_SANITIZE_INPUT_BYTES);
    assert!(exceeds_input_limits(&html));
    assert_eq!(sanitize_epub_html(&html), SANITIZE_LIMIT_REJECTED);
}

#[test]
fn sanitizes_normal_chapter_under_limits() {
    // 通常の章（見出し・段落・画像・改行）は従来どおりサニタイズされる。
    // void 要素が深度として積み上がらないことも確認する。
    let mut body = String::from(r#"<h1 id="title">第1章</h1>"#);
    for index in 0..64 {
        body.push_str(&format!(
                r#"<p class="para"><strong>段落{index}</strong>本文<img src="images/p{index}.png" alt="図"><br></p>"#
            ));
    }
    let sanitized = sanitize_epub_html(&body);
    assert!(
        sanitized.contains(r#"<h1 id="title">第1章</h1>"#),
        "{sanitized}"
    );
    assert!(sanitized.contains(r#"<p class="para"><strong>段落0</strong>"#));
    assert!(sanitized.contains(r#"src="images/p0.png""#));
    assert!(sanitized.contains("<br"));
    assert!(!sanitized.contains("<script"));
}

#[test]
fn tag_depth_scan_ignores_void_self_closing_and_comments() {
    // void 要素・自己閉じタグ・コメントは深度を増やさない。
    let mut html = String::from("<!-- <div> --><?xml version='1.0'?>");
    for _ in 0..MAX_SANITIZE_TAG_DEPTH {
        html.push_str(r#"<br><img src="x.png"><hr/>"#);
    }
    html.push_str("<p>ok</p>");
    assert!(!exceeds_tag_depth(&html));

    let mut nested = String::new();
    for _ in 0..=MAX_SANITIZE_TAG_DEPTH {
        nested.push_str("<section>");
    }
    assert!(exceeds_tag_depth(&nested));
}

#[test]
fn uppercase_void_tags_do_not_inflate_depth() {
    // HTML のタグ名は大文字小文字を区別しない。<BR>/<IMG>/<Hr/> も
    // void 要素として扱い、深度に積まない。
    let mut html = String::new();
    for _ in 0..MAX_SANITIZE_TAG_DEPTH * 2 {
        html.push_str(r#"<BR><br><IMG SRC="x.png"><Hr/>"#);
    }
    html.push_str("<p>ok</p>");
    assert!(!exceeds_tag_depth(&html));
    let sanitized = sanitize_epub_html(&html);
    assert!(sanitized.contains("ok"), "{sanitized}");
    assert!(!sanitized.contains("<BR"), "{sanitized}");
}

#[test]
fn text_angle_brackets_and_quoted_attributes_do_not_inflate_depth() {
    // 本文の `1 < 2` と属性値内の `<` `>` `"` `'` はタグ開始と数えない。
    let mut body = String::new();
    for index in 0..256 {
        body.push_str(&format!(
            r#"<p title="a > b < c ' d">式: 1 < 2 かつ 3 > 2 (段落{index})</p>"#
        ));
    }
    assert!(!exceeds_tag_depth(&body));
    let sanitized = sanitize_epub_html(&body);
    assert!(sanitized.contains("段落0"), "{sanitized}");
    assert!(sanitized.contains("&lt;"), "{sanitized}");
}

#[test]
fn unmatched_end_tags_do_not_reduce_depth() {
    // `<div></x>` は HTML パーサで div が閉じられないため、
    // 繰り返すと深い入れ子として拒否されなければならない。
    let mut html = String::new();
    for _ in 0..=MAX_SANITIZE_TAG_DEPTH {
        html.push_str("<div></x>");
    }
    assert!(exceeds_tag_depth(&html));
    assert_eq!(sanitize_epub_html(&html), SANITIZE_LIMIT_REJECTED);
}

#[test]
fn keeps_numeric_image_dimensions() {
    let sanitized = sanitize_epub_html(r#"<img src="x.png" width="100" height="200" alt="x">"#);
    assert!(sanitized.contains(r#"width="100""#), "{sanitized}");
    assert!(sanitized.contains(r#"height="200""#), "{sanitized}");
}

#[test]
fn removes_invalid_image_dimensions() {
    for value in ["100px", "-1", "0", "16385", "１２３"] {
        let sanitized = sanitize_epub_html(&format!(
            r#"<img src="x.png" width="{value}" height="{value}" alt="x">"#
        ));
        assert!(!sanitized.contains("width="), "kept width: {value}");
        assert!(!sanitized.contains("height="), "kept height: {value}");
    }
}

#[test]
fn keeps_max_and_leading_zero_dimensions() {
    let sanitized = sanitize_epub_html(r#"<img src="x.png" width="16384" height="007">"#);
    assert!(sanitized.contains(r#"width="16384""#), "{sanitized}");
    assert!(sanitized.contains(r#"height="007""#), "{sanitized}");
}

#[test]
fn external_src_still_removed_with_dimensions() {
    let sanitized =
        sanitize_epub_html(r#"<img src="https://evil.com/x.png" width="100" height="50" alt="x">"#);
    assert!(!sanitized.contains("src="), "{sanitized}");
    assert!(sanitized.contains(r#"width="100""#), "{sanitized}");
    assert!(sanitized.contains(r#"height="50""#), "{sanitized}");
}

/// E2E の EVIL_SVG と同じ悪意要素を含む入力。
const EVIL_SVG: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<?xml-stylesheet href="https://attacker.example/style.css" type="text/css"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"
     width="20" height="20" onload="window.__pwned = 1">
<script>window.__pwned = 1;</script>
<rect width="20" height="20" fill="red"/>
<foreignObject><div onclick="window.__pwned = 1">x</div></foreignObject>
<image xlink:href="java&#10;script:window.__pwned = 1" width="1" height="1"/>
<set attributeName="onload" to="window.__pwned = 1" begin="0s"/>
<animate attributeName="href" values="javascript:window.__pwned = 1" begin="0s"/>
<use xlink:href="https://attacker.example/track.svg#x" width="1" height="1"/>
<image href="data:image/png;base64,AAAA" width="1" height="1"/>
<image href="images/pic.png" width="1" height="1"/>
</svg>
"#;

#[test]
fn svg_sanitizer_removes_evil_content_and_keeps_relative_images() {
    let clean = sanitize_svg_xml(EVIL_SVG).expect("EVIL_SVG should be sanitized");
    let lowered = clean.to_ascii_lowercase();
    assert!(clean.starts_with("<svg"), "{clean}");
    assert!(clean.trim_end().ends_with("</svg>"), "{clean}");
    assert!(
        clean.contains(r#"xmlns="http://www.w3.org/2000/svg""#),
        "{clean}"
    );
    assert!(clean.contains(r#"width="20""#), "{clean}");
    assert!(clean.contains(r#"height="20""#), "{clean}");
    assert!(clean.contains("<rect"), "{clean}");
    assert!(!lowered.contains("<script"), "{clean}");
    assert!(!lowered.contains("onload="), "{clean}");
    assert!(!lowered.contains("onclick="), "{clean}");
    assert!(!lowered.contains("foreignobject"), "{clean}");
    assert!(!lowered.contains("<set"), "{clean}");
    assert!(!lowered.contains("<animate"), "{clean}");
    assert!(!lowered.contains("javascript:"), "{clean}");
    assert!(!lowered.replace('\n', "").contains("script:"), "{clean}");
    assert!(!lowered.contains("attacker.example"), "{clean}");
    assert!(!lowered.contains("data:image"), "{clean}");
    assert!(!lowered.contains("xml-stylesheet"), "{clean}");
    assert!(!lowered.contains("__pwned"), "{clean}");
    assert!(clean.contains("images/pic.png"), "{clean}");
}

#[test]
fn svg_sanitizer_rejects_empty_and_non_svg_input() {
    assert_eq!(sanitize_svg_xml(""), None);
    assert_eq!(sanitize_svg_xml("  \n\t"), None);
    assert_eq!(sanitize_svg_xml("<p>not svg</p>"), None);
    assert_eq!(sanitize_svg_xml("<?xml version='1.0'?>"), None);
    assert_eq!(sanitize_svg_xml("<?xml version='1.0'<svg/>"), None);
}

#[test]
fn svg_sanitizer_rejects_external_and_root_relative_references() {
    for href in [
        "//evil.example/x.svg",
        "/images/pic.png",
        r"\\evil.example\x.svg",
        "https://example.com/x.svg",
        "data:image/svg+xml;base64,AAAA",
        "blob:https://example.com/id",
        "",
    ] {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg"><image href="{href}" width="1" height="1"/></svg>"#
        );
        let clean = sanitize_svg_xml(&svg).expect("svg should be sanitized");
        assert!(!clean.contains("href="), "kept href {href:?}: {clean}");
    }
}

#[test]
fn svg_sanitizer_keeps_fragment_references_and_camel_case_attributes() {
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><defs><linearGradient id="g"><stop offset="0" stop-color="red"/></linearGradient></defs><rect width="10" height="10" fill="url(#g)" preserveAspectRatio="xMidYMid meet"/></svg>"#;
    let clean = sanitize_svg_xml(svg).expect("svg should be sanitized");
    assert!(clean.contains(r#"viewBox="0 0 10 10""#), "{clean}");
    assert!(clean.contains("linearGradient"), "{clean}");
    assert!(clean.contains(r#"fill="url(#g)""#), "{clean}");
    assert!(clean.contains("preserveAspectRatio"), "{clean}");
}

#[test]
fn svg_sanitizer_accepts_input_exactly_at_byte_limit() {
    let prefix = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1 1"><text>"#;
    let suffix = "</text></svg>";
    let padding = MAX_SANITIZE_INPUT_BYTES - prefix.len() - suffix.len();
    let svg = format!("{prefix}{}{suffix}", "x".repeat(padding));
    assert_eq!(svg.len(), MAX_SANITIZE_INPUT_BYTES);
    assert!(!exceeds_input_limits(&svg));
    let clean = sanitize_svg_xml(&svg).expect("at-limit svg should be sanitized");
    assert!(clean.starts_with("<svg"), "{clean}");
    assert!(clean.ends_with("</svg>"), "{clean}");
}

#[test]
fn svg_sanitizer_rejects_input_one_byte_over_byte_limit() {
    let prefix = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1 1"><text>"#;
    let suffix = "</text></svg>";
    let padding = MAX_SANITIZE_INPUT_BYTES - prefix.len() - suffix.len() + 1;
    let svg = format!("{prefix}{}{suffix}", "x".repeat(padding));
    assert_eq!(svg.len(), MAX_SANITIZE_INPUT_BYTES + 1);
    assert!(exceeds_input_limits(&svg));
    assert_eq!(sanitize_svg_xml(&svg), None);
}

#[test]
fn svg_sanitizer_accepts_nesting_exactly_at_depth_limit() {
    let mut svg = String::from(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1 1">"#);
    for _ in 0..MAX_SANITIZE_TAG_DEPTH - 1 {
        svg.push_str("<g>");
    }
    svg.push_str("<rect/>");
    for _ in 0..MAX_SANITIZE_TAG_DEPTH - 1 {
        svg.push_str("</g>");
    }
    svg.push_str("</svg>");
    assert!(!exceeds_input_limits(&svg));
    let clean = sanitize_svg_xml(&svg).expect("at-limit depth svg should be sanitized");
    assert!(clean.contains("<rect"), "{clean}");
}

#[test]
fn svg_sanitizer_rejects_nesting_one_over_depth_limit() {
    let mut svg = String::from(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1 1">"#);
    for _ in 0..MAX_SANITIZE_TAG_DEPTH {
        svg.push_str("<g>");
    }
    svg.push_str("<rect/>");
    for _ in 0..MAX_SANITIZE_TAG_DEPTH {
        svg.push_str("</g>");
    }
    svg.push_str("</svg>");
    assert!(exceeds_input_limits(&svg));
    assert_eq!(sanitize_svg_xml(&svg), None);
}

#[test]
fn tag_depth_scan_stays_linear_on_repeated_unclosed_tags() {
    // 未閉じ開始/終了タグや未閉じ引用符が大量に並んでも O(N) で完了すること。
    let unclosed_starts = "<a ".repeat(100_000);
    assert!(!exceeds_tag_depth(&unclosed_starts));

    let unclosed_ends = "</a ".repeat(100_000);
    assert!(!exceeds_tag_depth(&unclosed_ends));

    let unclosed_quotes = r#"<a title=""#.repeat(50_000);
    assert!(!exceeds_tag_depth(&unclosed_quotes));

    // bogus comment (`</ div " >`) の後に深い入れ子が続く場合は fail-closed で拒否する。
    let mut bogus_then_deep = String::from(r#"</ div " >"#);
    for _ in 0..=MAX_SANITIZE_TAG_DEPTH {
        bogus_then_deep.push_str("<div>");
    }
    assert!(exceeds_tag_depth(&bogus_then_deep));
    assert_eq!(
        sanitize_epub_html(&bogus_then_deep),
        SANITIZE_LIMIT_REJECTED
    );
}
