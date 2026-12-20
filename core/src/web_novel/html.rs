fn find_ascii_case_insensitive(haystack_lower: &str, needle: &str, from: usize) -> Option<usize> {
    haystack_lower[from..].find(needle).map(|idx| from + idx)
}

pub(super) fn strip_tag_block(html: &str, tag: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let open_needle = format!("<{tag}");
    let close_needle = format!("</{tag}");
    let mut out = String::with_capacity(html.len());
    let mut cursor = 0;
    while let Some(mut rel_start) = find_ascii_case_insensitive(&lower, &open_needle, cursor) {
        loop {
            let after = lower[rel_start + open_needle.len()..].chars().next();
            if matches!(after, None | Some('>' | '/' | ' ' | '\t' | '\n' | '\r')) {
                break;
            }
            let next = rel_start + 1;
            let Some(found) = find_ascii_case_insensitive(&lower, &open_needle, next) else {
                out.push_str(&html[cursor..]);
                return out;
            };
            rel_start = found;
        }
        out.push_str(&html[cursor..rel_start]);
        let Some(open_end) = lower[rel_start..].find('>').map(|idx| rel_start + idx) else {
            return out;
        };
        let Some(close_start) = find_ascii_case_insensitive(&lower, &close_needle, open_end + 1)
        else {
            return out;
        };
        let Some(close_end) = lower[close_start..]
            .find('>')
            .map(|idx| close_start + idx + 1)
        else {
            return out;
        };
        cursor = close_end;
    }
    out.push_str(&html[cursor..]);
    out
}

pub(super) fn strip_html_comments(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut cursor = 0;
    while let Some(rel_start) = html[cursor..].find("<!--").map(|idx| cursor + idx) {
        out.push_str(&html[cursor..rel_start]);
        let Some(rel_end) = html[rel_start + 4..].find("-->") else {
            return out;
        };
        cursor = rel_start + 4 + rel_end + 3;
    }
    out.push_str(&html[cursor..]);
    out
}

fn is_block_tag(tag_content: &str) -> bool {
    let name = tag_content
        .trim_start_matches('/')
        .split(|ch: char| ch.is_whitespace() || ch == '/')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        name.as_str(),
        "br" | "p"
            | "div"
            | "li"
            | "ul"
            | "ol"
            | "tr"
            | "table"
            | "section"
            | "article"
            | "header"
            | "footer"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "blockquote"
            | "pre"
            | "hr"
            | "title"
    )
}

fn decode_html_entity(entity: &str) -> Option<char> {
    match entity {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some(' '),
        _ => {
            let numeric = entity.strip_prefix('#')?;
            let code = if let Some(hex) = numeric
                .strip_prefix('x')
                .or_else(|| numeric.strip_prefix('X'))
            {
                u32::from_str_radix(hex, 16).ok()?
            } else {
                numeric.parse::<u32>().ok()?
            };
            char::from_u32(code).filter(|ch| !ch.is_control() || *ch == '\n')
        }
    }
}

fn decode_html_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 1..];
        if let Some(semi) = after.find(';').filter(|semi| *semi > 0 && *semi <= 10) {
            let entity = &after[..semi];
            if let Some(decoded) = decode_html_entity(entity) {
                out.push(decoded);
                rest = &after[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
}

/// 小説本文コンテナとして優先抽出する属性トークン。
pub(super) const LOCAL_HTML_BODY_ATTRS: [(&str, &str); 12] = [
    ("id", "novel_honbun"),
    ("class", "novel_honbun"),
    ("class", "p-novel__body"),
    ("class", "js-novel-text"),
    ("class", "widget-episodeBody"),
    ("id", "honbun"),
    ("class", "episode-body"),
    ("class", "p-novel__text"),
    ("class", "p-novel__text--afterword"),
    ("id", "novel_body"),
    ("class", "novel_body"),
    ("class", "widget-episodeBody--text"),
];

/// 本文コンテナ内部を抽出する。見つからない場合は `None`。
fn extract_local_html_body_container(cleaned: &str) -> Option<String> {
    LOCAL_HTML_BODY_ATTRS
        .into_iter()
        .find_map(|(attr, token)| extract_element_by_attr(cleaned, attr, token))
        .filter(|inner| !inner.trim().is_empty())
}

/// 汎用 HTML フォールバックでページ共通のナビゲーション領域を除去する。
fn strip_page_chrome(html: &str) -> String {
    ["header", "nav", "footer", "aside", "form", "noscript"]
        .into_iter()
        .fold(html.to_string(), |acc, tag| strip_tag_block(&acc, tag))
}

/// ローカル HTML から `<script>` / `<style>` / コメントを除去し、
/// タグを落としたプレーンテキスト本文を抽出する（外部通信なし）。
///
/// 既知の小説本文コンテナが存在する場合はその内部だけを対象にし、汎用 HTML の
/// フォールバックでは `<header>` / `<nav>` / `<footer>` / `<aside>` / `<form>` /
/// `<noscript>` を除去してサイト共通のナビ文言を本文へ混入させない。
/// `<body>` が存在する場合はその内側だけを対象にする。未閉じのタグやブロックは
/// fail-closed で以降の内容を破棄する。
pub fn extract_text_from_local_html(html: &str) -> String {
    let cleaned = strip_html_comments(&strip_tag_block(&strip_tag_block(html, "script"), "style"));
    let body_container = extract_local_html_body_container(&cleaned);

    let scope = body_container.as_deref().unwrap_or(cleaned.as_str());
    let lower = scope.to_ascii_lowercase();
    let body_scope = if let Some(open_start) = find_ascii_case_insensitive(&lower, "<body", 0) {
        if let Some(open_end) = lower[open_start..]
            .find('>')
            .map(|idx| open_start + idx + 1)
        {
            let end =
                find_ascii_case_insensitive(&lower, "</body", open_end).unwrap_or(scope.len());
            &scope[open_end..end]
        } else {
            scope
        }
    } else {
        scope
    };
    let fallback_cleaned;
    let body_slice = if body_container.is_some() {
        body_scope
    } else {
        fallback_cleaned = strip_page_chrome(body_scope);
        fallback_cleaned.as_str()
    };

    let mut out = String::with_capacity(body_slice.len());
    let mut cursor = 0;
    let bytes = body_slice.as_bytes();
    while cursor < bytes.len() {
        if bytes[cursor] == b'<' {
            let Some(rel_end) = body_slice[cursor + 1..].find('>') else {
                break;
            };
            let tag_content = &body_slice[cursor + 1..cursor + 1 + rel_end];
            if is_block_tag(tag_content) {
                out.push('\n');
            }
            cursor += 1 + rel_end + 1;
        } else {
            let Some(ch) = body_slice[cursor..].chars().next() else {
                break;
            };
            out.push(ch);
            cursor += ch.len_utf8();
        }
    }

    let decoded = decode_html_entities(&out);
    let mut normalized: Vec<String> = Vec::new();
    let mut blank_run = 0usize;
    for line in decoded.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            blank_run += 1;
            if blank_run <= 1 && !normalized.is_empty() {
                normalized.push(String::new());
            }
        } else {
            blank_run = 0;
            normalized.push(trimmed.to_string());
        }
    }
    while normalized.last().is_some_and(|line| line.is_empty()) {
        normalized.pop();
    }
    normalized.join("\n")
}

fn find_tag_close(html: &str, start: usize) -> Option<usize> {
    let bytes = html.as_bytes();
    let mut i = start;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(q) => {
                if b == q {
                    quote = None;
                }
            }
            None => {
                if b == b'"' || b == b'\'' {
                    quote = Some(b);
                } else if b == b'>' {
                    return Some(i);
                }
            }
        }
        i += 1;
    }
    None
}

fn extract_attr_value(tag_header: &str, attr_name: &str) -> Option<String> {
    let lower = tag_header.to_ascii_lowercase();
    let bytes = tag_header.as_bytes();
    let lower_bytes = lower.as_bytes();
    let needle = attr_name.to_ascii_lowercase();
    let mut cursor = 0;

    while let Some(rel) = lower[cursor..].find(&needle) {
        let pos = cursor + rel;
        let prev_ok = pos == 0 || lower_bytes[pos - 1].is_ascii_whitespace();
        let after_pos = pos + needle.len();
        if !prev_ok || after_pos >= bytes.len() {
            cursor = pos + 1;
            continue;
        }
        let mut eq = after_pos;
        while eq < bytes.len() && bytes[eq].is_ascii_whitespace() {
            eq += 1;
        }
        if eq >= bytes.len() || bytes[eq] != b'=' {
            cursor = pos + 1;
            continue;
        }
        let mut val_start = eq + 1;
        while val_start < bytes.len() && bytes[val_start].is_ascii_whitespace() {
            val_start += 1;
        }
        if val_start >= bytes.len() {
            return None;
        }
        let val = if bytes[val_start] == b'"' || bytes[val_start] == b'\'' {
            let q = bytes[val_start];
            let content_start = val_start + 1;
            let rel_end = tag_header[content_start..].find(q as char)?;
            &tag_header[content_start..content_start + rel_end]
        } else {
            let rel_end = tag_header[val_start..]
                .find(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/')
                .unwrap_or(tag_header.len() - val_start);
            &tag_header[val_start..val_start + rel_end]
        };
        return Some(decode_html_entities(val));
    }
    None
}

fn extract_matching_element_span(
    html: &str,
    open_pos: usize,
    tag_name: &str,
) -> Option<(String, usize)> {
    let open_end = find_tag_close(html, open_pos)?;
    let header = &html[open_pos..=open_end];
    if header.trim_end().ends_with("/>") {
        return Some((String::new(), open_end + 1));
    }
    let content_start = open_end + 1;
    let lower = html.to_ascii_lowercase();
    let open_pat = format!("<{tag_name}");
    let close_pat = format!("</{tag_name}");
    let mut depth = 1usize;
    let mut cursor = content_start;

    while cursor < html.len() {
        let next_open = find_ascii_case_insensitive(&lower, &open_pat, cursor);
        let next_close = find_ascii_case_insensitive(&lower, &close_pat, cursor);
        match (next_open, next_close) {
            (Some(o), Some(c)) if o < c => {
                let after = lower[o + open_pat.len()..].chars().next();
                if matches!(after, Some('>' | '/' | ' ' | '\t' | '\n' | '\r')) {
                    let end = find_tag_close(html, o)?;
                    if !html[o..=end].trim_end().ends_with("/>") {
                        depth += 1;
                    }
                    cursor = end + 1;
                } else {
                    cursor = o + 1;
                }
            }
            (_, Some(c)) => {
                let after = lower[c + close_pat.len()..].chars().next();
                if matches!(after, Some('>' | ' ' | '\t' | '\n' | '\r')) {
                    depth -= 1;
                    if depth == 0 {
                        let end = find_tag_close(html, c).map_or(html.len(), |e| e + 1);
                        return Some((html[content_start..c].to_string(), end));
                    }
                    cursor = find_tag_close(html, c).map_or(html.len(), |e| e + 1);
                } else {
                    cursor = c + 1;
                }
            }
            _ => return None,
        }
    }
    None
}

fn extract_matching_element_inner(html: &str, open_pos: usize, tag_name: &str) -> Option<String> {
    extract_matching_element_span(html, open_pos, tag_name).map(|(inner, _)| inner)
}

pub(super) fn extract_element_by_attr(html: &str, attr_name: &str, token: &str) -> Option<String> {
    let bytes = html.as_bytes();
    let mut cursor = 0;
    while cursor < bytes.len() {
        let Some(rel) = html[cursor..].find('<') else {
            break;
        };
        let open_pos = cursor + rel;
        let Some(open_end) = find_tag_close(html, open_pos) else {
            break;
        };
        let tag_header = &html[open_pos + 1..open_end];
        if !tag_header.starts_with('/') && !tag_header.starts_with('!') {
            let tag_name = tag_header
                .split(|c: char| c.is_ascii_whitespace() || c == '/')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            if !tag_name.is_empty()
                && let Some(val) = extract_attr_value(tag_header, attr_name)
            {
                let matched = if attr_name.eq_ignore_ascii_case("class") {
                    val.split_whitespace().any(|cls| cls == token)
                } else {
                    val.trim() == token
                };
                if matched
                    && let Some(inner) = extract_matching_element_inner(html, open_pos, &tag_name)
                {
                    return Some(inner);
                }
            }
        }
        cursor = open_end + 1;
    }
    None
}

pub(super) fn extract_all_elements_by_attr(
    html: &str,
    attr_name: &str,
    token: &str,
) -> Vec<String> {
    let bytes = html.as_bytes();
    let mut cursor = 0;
    let mut elements = Vec::new();
    while cursor < bytes.len() {
        let Some(rel) = html[cursor..].find('<') else {
            break;
        };
        let open_pos = cursor + rel;
        let Some(open_end) = find_tag_close(html, open_pos) else {
            break;
        };
        let tag_header = &html[open_pos + 1..open_end];
        if !tag_header.starts_with('/') && !tag_header.starts_with('!') {
            let tag_name = tag_header
                .split(|c: char| c.is_ascii_whitespace() || c == '/')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            if !tag_name.is_empty()
                && let Some(val) = extract_attr_value(tag_header, attr_name)
            {
                let matched = if attr_name.eq_ignore_ascii_case("class") {
                    val.split_whitespace().any(|cls| cls == token)
                } else {
                    val.trim() == token
                };
                if matched
                    && let Some((inner, end)) =
                        extract_matching_element_span(html, open_pos, &tag_name)
                {
                    elements.push(inner);
                    cursor = end;
                    continue;
                }
            }
        }
        cursor = open_end + 1;
    }
    elements
}

#[cfg(any(not(target_arch = "wasm32"), test))]
pub(super) fn contains_element_attr_token(html: &str, attr_name: &str, token: &str) -> bool {
    let bytes = html.as_bytes();
    let mut cursor = 0;
    while cursor < bytes.len() {
        let Some(rel) = html[cursor..].find('<') else {
            break;
        };
        let open_pos = cursor + rel;
        let Some(open_end) = find_tag_close(html, open_pos) else {
            break;
        };
        let tag_header = &html[open_pos + 1..open_end];
        if !tag_header.starts_with('/')
            && !tag_header.starts_with('!')
            && let Some(val) = extract_attr_value(tag_header, attr_name)
        {
            let matched = if attr_name.eq_ignore_ascii_case("class") {
                val.split_whitespace().any(|cls| cls == token)
            } else {
                val.trim() == token
            };
            if matched {
                return true;
            }
        }
        cursor = open_end + 1;
    }
    false
}

pub(super) fn extract_first_tag_inner(html: &str, tag_name: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let open_pat = format!("<{tag_name}");
    let mut cursor = 0;
    while let Some(pos) = find_ascii_case_insensitive(&lower, &open_pat, cursor) {
        let after = lower[pos + open_pat.len()..].chars().next();
        if matches!(after, Some('>' | '/' | ' ' | '\t' | '\n' | '\r')) {
            return extract_matching_element_inner(html, pos, tag_name);
        }
        cursor = pos + 1;
    }
    None
}

pub(super) fn extract_meta_content(html: &str, name: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let mut cursor = 0;
    while let Some(pos) = find_ascii_case_insensitive(&lower, "<meta", cursor) {
        let Some(end) = find_tag_close(html, pos) else {
            break;
        };
        let header = &html[pos + 1..end];
        if let Some(meta_name) = extract_attr_value(header, "name")
            && meta_name.eq_ignore_ascii_case(name)
            && let Some(content) = extract_attr_value(header, "content")
        {
            let trimmed = content.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
        cursor = end + 1;
    }
    None
}

pub(super) fn extract_anchor_links(html: &str) -> Vec<(String, String)> {
    let lower = html.to_ascii_lowercase();
    let mut links = Vec::new();
    let mut cursor = 0;
    while let Some(pos) = find_ascii_case_insensitive(&lower, "<a", cursor) {
        let after = lower[pos + 2..].chars().next();
        if !matches!(after, Some('>' | ' ' | '\t' | '\n' | '\r')) {
            cursor = pos + 2;
            continue;
        }
        let Some(open_end) = find_tag_close(html, pos) else {
            break;
        };
        let header = &html[pos + 1..open_end];
        let Some(close_pos) = find_ascii_case_insensitive(&lower, "</a", open_end + 1) else {
            cursor = open_end + 1;
            continue;
        };
        let Some(close_end) = find_tag_close(html, close_pos) else {
            break;
        };
        if let Some(href) = extract_attr_value(header, "href") {
            let label = extract_text_from_local_html(&html[open_end + 1..close_pos])
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            links.push((href, label));
        }
        cursor = close_end + 1;
    }
    links
}

/// HTML の `<ruby>親<rp>(</rp><rt>ルビ</rt><rp>)</rp></ruby>` を青空文庫ルビ記法へ変換する。
pub(super) fn convert_html_ruby_to_aozora(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let mut out = String::with_capacity(html.len());
    let mut cursor = 0;

    while let Some(pos) = find_ascii_case_insensitive(&lower, "<ruby", cursor) {
        let after = lower[pos + 5..].chars().next();
        if !matches!(after, Some('>' | ' ' | '\t' | '\n' | '\r')) {
            out.push_str(&html[cursor..pos + 5]);
            cursor = pos + 5;
            continue;
        }
        out.push_str(&html[cursor..pos]);
        let Some(open_end) = find_tag_close(html, pos) else {
            out.push_str(&html[pos..]);
            return out;
        };
        let Some(close_pos) = find_ascii_case_insensitive(&lower, "</ruby", open_end + 1) else {
            out.push_str(&html[pos..]);
            return out;
        };
        let Some(close_end) = find_tag_close(html, close_pos) else {
            out.push_str(&html[pos..]);
            return out;
        };
        let inner = &html[open_end + 1..close_pos];
        let without_rp = strip_tag_block(inner, "rp");
        let rt_text = extract_first_tag_inner(&without_rp, "rt")
            .map(|rt| extract_text_from_local_html(&rt))
            .unwrap_or_default();
        let base_html = strip_tag_block(&without_rp, "rt");
        let base_text = extract_text_from_local_html(&base_html);
        if !base_text.is_empty() && !rt_text.is_empty() {
            out.push('｜');
            out.push_str(&base_text);
            out.push('《');
            out.push_str(&rt_text);
            out.push('》');
        } else {
            out.push_str(&base_text);
        }
        cursor = close_end + 1;
    }

    out.push_str(&html[cursor..]);
    out
}

pub(super) fn clean_single_line_text(html_fragment: &str) -> String {
    extract_text_from_local_html(html_fragment)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}
