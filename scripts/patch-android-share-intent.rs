#!/usr/bin/env rust-script
#![forbid(unsafe_code)]

// Tauri 生成の Android プロジェクトへ ACTION_SEND 共有ターゲットを追加するパッチ。
// 互換元: scripts/patch-android-share-intent.py

use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const MARKER: &str = "openrustbooks-android-share-intent";

const REQUIRED_IMPORTS: [&str; 4] = [
    "import android.content.Intent",
    "import android.os.Bundle",
    "import android.webkit.WebView",
    "import org.json.JSONObject",
];

const ON_CREATE_METHOD: &str = r#"  override fun onCreate(savedInstanceState: Bundle?) {
    super.onCreate(savedInstanceState)
    handleSharedIntent(intent, coldStart = true)
  }
"#;

const ON_NEW_INTENT_METHOD: &str = r#"  override fun onNewIntent(intent: Intent) {
    super.onNewIntent(intent)
    setIntent(intent)
    handleSharedIntent(intent, coldStart = false)
  }
"#;

const ON_WEB_VIEW_CREATE_METHOD: &str = r#"  override fun onWebViewCreate(webView: WebView) {
    sharedWebView = webView
    dispatchPendingSharedUrl()
  }
"#;

const SHARE_HELPER_BLOCK: &str = r#"  // openrustbooks-android-share-intent
  private var pendingSharedUrl: String? = null
  private var sharedWebView: WebView? = null
  private var lastDeliveredSharedUrl: String? = null
  private var sharedDeliveryAttempts: Int = 0

  private fun handleSharedIntent(intent: Intent?, coldStart: Boolean) {
    if (intent == null || intent.action != Intent.ACTION_SEND) {
      return
    }
    val sharedText = intent.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString()?.takeIf { it.isNotBlank() }
      ?: intent.getStringExtra(Intent.EXTRA_SUBJECT)?.takeIf { it.isNotBlank() }
      ?: return
    val sharedUrl = extractSharedUrl(sharedText) ?: return
    if (coldStart) {
      pendingSharedUrl = sharedUrl
      sharedDeliveryAttempts = 0
      dispatchPendingSharedUrl()
    } else {
      deliverSharedUrlNow(sharedUrl)
    }
  }

  private fun extractSharedUrl(text: String): String? {
    val match = Regex("https?://[^\\s<>]+").find(text) ?: return null
    return match.value.trimEnd(
      '」', '）', ')', '。', '、', '，', ',', '.', ';', ':', '!', '?', '！', '？',
      '"', '\'', '>', ']', '】', '》', '〕', '］'
    )
  }

  private fun dispatchPendingSharedUrl() {
    val sharedUrl = pendingSharedUrl ?: return
    val webView = sharedWebView ?: return
    webView.post { deliverPendingSharedUrl(webView, sharedUrl) }
  }

  private fun deliverPendingSharedUrl(webView: WebView, sharedUrl: String) {
    if (pendingSharedUrl != sharedUrl || lastDeliveredSharedUrl == sharedUrl) {
      if (lastDeliveredSharedUrl == sharedUrl) {
        pendingSharedUrl = null
      }
      return
    }
    val quoted = JSONObject.quote(sharedUrl)
    val script = "(function(){if(document.readyState!=='complete'||location.href==='about:blank'){return 'wait';}" +
      "window.__OPENRUSTBOOKS_SHARED_URL__ = $quoted;" +
      "window.dispatchEvent(new CustomEvent('openrustbooks:share-url', { detail: $quoted }));" +
      "return 'ok';})()"
    webView.evaluateJavascript(script) { result ->
      if (result != null && result.contains("ok")) {
        lastDeliveredSharedUrl = sharedUrl
        pendingSharedUrl = null
        sharedDeliveryAttempts = 0
      } else if (sharedDeliveryAttempts < 200) {
        sharedDeliveryAttempts += 1
        webView.postDelayed({ deliverPendingSharedUrl(webView, sharedUrl) }, 50L)
      }
    }
  }

  private fun deliverSharedUrlNow(sharedUrl: String) {
    val webView = sharedWebView
    if (webView == null) {
      pendingSharedUrl = sharedUrl
      return
    }
    val quoted = JSONObject.quote(sharedUrl)
    val script = "window.__OPENRUSTBOOKS_SHARED_URL__ = $quoted;" +
      "window.dispatchEvent(new CustomEvent('openrustbooks:share-url', { detail: $quoted }));"
    lastDeliveredSharedUrl = sharedUrl
    if (pendingSharedUrl == sharedUrl) {
      pendingSharedUrl = null
    }
    runOnUiThread {
      webView.evaluateJavascript(script) { _ -> }
    }
  }
"#;

fn split_lines_keepends(source: &str) -> Vec<&str> {
    let bytes = source.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0;
    let mut idx = 0;
    while idx < bytes.len() {
        if bytes[idx] == b'\n' || bytes[idx] == b'\r' {
            let mut end = idx + 1;
            if bytes[idx] == b'\r' && bytes.get(idx + 1) == Some(&b'\n') {
                end += 1;
            }
            lines.push(&source[start..end]);
            start = end;
            idx = end;
        } else {
            idx += 1;
        }
    }
    if start < source.len() {
        lines.push(&source[start..]);
    }
    lines
}

fn ensure_imports(source: &str) -> String {
    let missing: Vec<&str> = REQUIRED_IMPORTS.iter().copied().filter(|imp| !source.contains(imp)).collect();
    if missing.is_empty() {
        return source.to_string();
    }

    let lines = split_lines_keepends(source);
    let mut insert_at = 0usize;
    for (idx, line) in lines.iter().enumerate() {
        let stripped = line.trim();
        if stripped.starts_with("package ") || stripped.starts_with("import ") {
            insert_at = idx + 1;
        }
    }

    let mut import_block = String::new();
    for imp in missing {
        import_block.push_str(imp);
        import_block.push('\n');
    }
    if insert_at > 0 && lines[insert_at - 1].starts_with("package ") {
        import_block.insert(0, '\n');
    }

    let mut out = String::with_capacity(source.len() + import_block.len());
    for (idx, line) in lines.iter().enumerate() {
        if idx == insert_at {
            out.push_str(&import_block);
        }
        out.push_str(line);
    }
    if insert_at == lines.len() {
        out.push_str(&import_block);
    }
    out
}

fn skip_ws(s: &str, mut idx: usize) -> usize {
    while let Some(ch) = s.get(idx..).and_then(|rest| rest.chars().next()) {
        if !ch.is_whitespace() {
            break;
        }
        idx += ch.len_utf8();
    }
    idx
}

fn find_line_stmt(source: &str, stmt_prefix: &str) -> Option<(usize, usize)> {
    let bytes = source.as_bytes();
    let mut line_start = 0usize;
    loop {
        let line_end = bytes[line_start..].iter().position(|&b| b == b'\n').map(|p| line_start + p).unwrap_or(bytes.len());
        let mut idx = line_start;
        while idx < line_end && (bytes[idx] == b' ' || bytes[idx] == b'\t') {
            idx += 1;
        }
        if source[idx..].starts_with(stmt_prefix) {
            let mut end = line_end;
            while end > idx && (bytes[end - 1] == b' ' || bytes[end - 1] == b'\t') {
                end -= 1;
            }
            let rest_start = idx + stmt_prefix.len();
            if end > rest_start && bytes[end - 1] == b')' {
                return Some((line_start, line_end));
            }
        }
        if line_end == bytes.len() {
            break;
        }
        line_start = line_end + 1;
    }
    None
}

fn match_class_base_at(s: &str, start: usize) -> Option<usize> {
    let mut idx = start;
    if !s.get(idx..)?.starts_with("class") {
        return None;
    }
    idx += 5;
    let ws = skip_ws(s, idx);
    if ws == idx {
        return None;
    }
    idx = ws;
    if !s.get(idx..)?.starts_with("MainActivity") {
        return None;
    }
    idx += 12;
    idx = skip_ws(s, idx);
    if !s.get(idx..)?.starts_with(':') {
        return None;
    }
    idx += 1;
    idx = skip_ws(s, idx);
    if !s.get(idx..)?.starts_with("TauriActivity()") {
        return None;
    }
    Some(idx + 15)
}

fn find_class_base(s: &str) -> Option<(usize, usize)> {
    let mut search_from = 0usize;
    while let Some(rel) = s[search_from..].find("class") {
        let start = search_from + rel;
        if let Some(end) = match_class_base_at(s, start) {
            return Some((start, end));
        }
        search_from = start + 1;
    }
    None
}

fn match_method_header_at(s: &str, start: usize, method: &str, param: &str, ty: &str) -> Option<usize> {
    let parts = [
        ("override", true),
        ("fun", true),
        (method, false),
        ("(", false),
        (param, false),
        (":", false),
        (ty, false),
        (")", false),
        ("{", false),
    ];
    let mut idx = start;
    for (pos, &(part, require_space)) in parts.iter().enumerate() {
        if !s.get(idx..)?.starts_with(part) {
            return None;
        }
        idx += part.len();
        if pos + 1 < parts.len() {
            let next = skip_ws(s, idx);
            if require_space && next == idx {
                return None;
            }
            idx = next;
        }
    }
    Some(idx)
}

fn find_method_header(source: &str, method: &str, param: &str, ty: &str) -> Option<(usize, usize)> {
    let mut search_from = 0usize;
    while let Some(rel) = source[search_from..].find("override") {
        let start = search_from + rel;
        if let Some(end) = match_method_header_at(source, start, method, param, ty) {
            return Some((start, end));
        }
        search_from = start + 1;
    }
    None
}

fn find_matching_brace(source: &str, open_index: usize) -> Result<usize, String> {
    let bytes = source.as_bytes();
    let mut depth = 0i64;
    let mut in_string = false;
    let mut in_char = false;
    let mut escaped = false;
    for (idx, &ch) in bytes.iter().enumerate().skip(open_index) {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == b'\\' {
                escaped = true;
            } else if ch == b'"' {
                in_string = false;
            }
        } else if in_char {
            if escaped {
                escaped = false;
            } else if ch == b'\\' {
                escaped = true;
            } else if ch == b'\'' {
                in_char = false;
            }
        } else if ch == b'"' {
            in_string = true;
        } else if ch == b'\'' {
            in_char = true;
        } else if ch == b'{' {
            depth += 1;
        } else if ch == b'}' {
            depth -= 1;
            if depth == 0 {
                return Ok(idx);
            }
        }
    }
    Err("Closing brace not found".into())
}

fn insert_before_class_close(source: &str, block: &str) -> Result<String, String> {
    let last_brace = source.rfind('}').ok_or("Closing brace for MainActivity class not found")?;
    let mut prefix = source[..last_brace].to_string();
    if !prefix.ends_with('\n') {
        prefix.push('\n');
    }
    Ok(format!("{prefix}{block}{}", &source[last_brace..]))
}

fn inject_into_method(source: &str, header: Option<(usize, usize)>, lines_to_add: &[&str], super_stmt: Option<&str>) -> Result<(String, bool), String> {
    let Some((_, header_end)) = header else {
        return Ok((source.to_string(), false));
    };
    if header_end == 0 || source.as_bytes().get(header_end - 1) != Some(&b'{') {
        return Err("Method opening brace not found".into());
    }
    let open_index = header_end - 1;
    let close_index = find_matching_brace(source, open_index)?;
    let body = &source[open_index + 1..close_index];
    let missing: Vec<&str> = lines_to_add.iter().copied().filter(|line| !body.contains(line)).collect();
    if missing.is_empty() {
        return Ok((source.to_string(), true));
    }
    let mut insert_at = 0usize;
    if let Some(stmt) = super_stmt {
        if let Some((_, line_end)) = find_line_stmt(body, stmt) {
            insert_at = line_end;
        }
    }
    let mut addition = String::from("\n");
    for (pos, line) in missing.iter().enumerate() {
        if pos > 0 {
            addition.push('\n');
        }
        addition.push_str("    ");
        addition.push_str(line);
    }
    let mut new_body = String::with_capacity(body.len() + addition.len());
    new_body.push_str(&body[..insert_at]);
    new_body.push_str(&addition);
    new_body.push_str(&body[insert_at..]);
    let mut updated = String::with_capacity(source.len() + addition.len());
    updated.push_str(&source[..open_index + 1]);
    updated.push_str(&new_body);
    updated.push_str(&source[close_index..]);
    Ok((updated, true))
}

fn ensure_class_body(source: &str) -> Result<String, String> {
    let (_, end) = find_class_base(source).ok_or("MainActivity class declaration not found")?;
    let rest = &source[end..];
    let brace_pos = skip_ws(rest, 0);
    if rest.as_bytes().get(brace_pos) == Some(&b'{') {
        return Ok(source.to_string());
    }
    Ok(format!("{} {{\n}}{}", &source[..end], &source[end..]))
}

fn patch_main_activity_source(source: &str) -> Result<String, String> {
    if source.contains(MARKER) {
        return Ok(source.to_string());
    }
    if !source.contains("class MainActivity") {
        return Err("MainActivity class declaration not found".into());
    }

    let mut updated = ensure_imports(source);
    updated = ensure_class_body(&updated)?;

    let header = find_method_header(&updated, "onCreate", "savedInstanceState", "Bundle?");
    let (next, has_on_create) = inject_into_method(&updated, header, &["handleSharedIntent(intent, coldStart = true)"], Some("super.onCreate("))?;
    updated = next;
    if !has_on_create {
        updated = insert_before_class_close(&updated, ON_CREATE_METHOD)?;
    }

    let header = find_method_header(&updated, "onNewIntent", "intent", "Intent");
    let (next, has_on_new_intent) = inject_into_method(
        &updated,
        header,
        &["setIntent(intent)", "handleSharedIntent(intent, coldStart = false)"],
        Some("super.onNewIntent("),
    )?;
    updated = next;
    if !has_on_new_intent {
        updated = insert_before_class_close(&updated, ON_NEW_INTENT_METHOD)?;
    }

    let header = find_method_header(&updated, "onWebViewCreate", "webView", "WebView");
    let (next, has_on_web_view_create) = inject_into_method(&updated, header, &["sharedWebView = webView", "dispatchPendingSharedUrl()"], None)?;
    updated = next;
    if !has_on_web_view_create {
        updated = insert_before_class_close(&updated, ON_WEB_VIEW_CREATE_METHOD)?;
    }

    insert_before_class_close(&updated, SHARE_HELPER_BLOCK)
}

fn is_xml_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\r' | b'\n')
}

fn skip_xml_space(bytes: &[u8], mut idx: usize) -> usize {
    while idx < bytes.len() && is_xml_space(bytes[idx]) {
        idx += 1;
    }
    idx
}

fn is_xml_name_start(ch: char) -> bool {
    ch.is_ascii_alphabetic() || ch == '_' || ch == ':' || (ch as u32) >= 0x80
}

fn is_xml_name_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '_' | ':' | '-' | '.') || (ch as u32) >= 0x80
}

fn parse_xml_name(source: &str, idx: usize) -> Option<(String, usize)> {
    let first = source.get(idx..)?.chars().next()?;
    if !is_xml_name_start(first) {
        return None;
    }
    let mut out = String::new();
    out.push(first);
    let mut pos = idx + first.len_utf8();
    while let Some(ch) = source.get(pos..).and_then(|rest| rest.chars().next()) {
        if is_xml_name_char(ch) {
            out.push(ch);
            pos += ch.len_utf8();
        } else {
            break;
        }
    }
    Some((out, pos))
}

fn validate_entities(text: &str) -> Result<(), String> {
    let bytes = text.as_bytes();
    let mut idx = 0usize;
    while idx < bytes.len() {
        if bytes[idx] == b'&' {
            let rel = text[idx + 1..].find(';').ok_or("unterminated entity reference")?;
            let semi = idx + 1 + rel;
            let name = &text[idx + 1..semi];
            if !matches!(name, "amp" | "lt" | "gt" | "quot" | "apos") && !valid_numeric_entity(name) {
                return Err(format!("undefined entity &{name};"));
            }
            idx = semi + 1;
        } else {
            idx += 1;
        }
    }
    Ok(())
}

fn valid_numeric_entity(name: &str) -> bool {
    let Some(rest) = name.strip_prefix('#') else {
        return false;
    };
    if rest.is_empty() {
        return false;
    }
    let (digits, radix) = match rest.strip_prefix('x').or_else(|| rest.strip_prefix('X')) {
        Some(hex) => (hex, 16),
        None => (rest, 10),
    };
    if digits.is_empty() {
        return false;
    }
    if !digits.chars().all(|ch| ch.is_digit(radix)) {
        return false;
    }
    if let Ok(value) = u32::from_str_radix(digits, radix) {
        value != 0 && value <= 0x10FFFF && !(0xD800..=0xDFFF).contains(&value)
    } else {
        false
    }
}

fn skip_doctype(source: &str, start: usize) -> Result<usize, String> {
    let bytes = source.as_bytes();
    let mut idx = start + "<!DOCTYPE".len();
    let mut bracket_depth = 0usize;
    let mut quote: Option<u8> = None;
    while idx < bytes.len() {
        let ch = bytes[idx];
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            }
        } else if ch == b'"' || ch == b'\'' {
            quote = Some(ch);
        } else if ch == b'[' {
            bracket_depth += 1;
        } else if ch == b']' {
            if bracket_depth == 0 {
                return Err("unexpected ] in DOCTYPE".into());
            }
            bracket_depth -= 1;
        } else if ch == b'>' && bracket_depth == 0 {
            return Ok(idx + 1);
        }
        idx += 1;
    }
    Err("unterminated DOCTYPE".into())
}

struct XmlFrame {
    name: String,
    ns_decls: Vec<(String, String)>,
}

fn lookup_xml_prefix(frames: &[XmlFrame], current_decls: &[(String, String)], prefix: &str) -> bool {
    prefix == "xml"
        || current_decls.iter().any(|(declared, _)| declared == prefix)
        || frames.iter().rev().any(|frame| frame.ns_decls.iter().any(|(declared, _)| declared == prefix))
}

fn validate_xml_namespaces(frames: &[XmlFrame], tag_name: &str, attrs: &[(String, String)]) -> Result<Vec<(String, String)>, String> {
    let mut decls: Vec<(String, String)> = Vec::new();
    for (name, value) in attrs {
        if name == "xmlns" {
            decls.push((String::new(), value.clone()));
        } else if let Some(prefix) = name.strip_prefix("xmlns:") {
            if prefix.is_empty() || prefix == "xmlns" || value.is_empty() {
                return Err("invalid namespace declaration".into());
            }
            decls.push((prefix.to_string(), value.clone()));
        }
    }
    if let Some(colon) = tag_name.find(':') {
        let prefix = &tag_name[..colon];
        if !valid_xml_prefix(frames, &decls, prefix) {
            return Err(format!("unbound prefix: {prefix}"));
        }
    }
    for (name, _) in attrs {
        if name == "xmlns" || name.starts_with("xmlns:") {
            continue;
        }
        if let Some(colon) = name.find(':') {
            let prefix = &name[..colon];
            if !valid_xml_prefix(frames, &decls, prefix) {
                return Err(format!("unbound prefix: {prefix}"));
            }
        }
    }
    Ok(decls)
}

fn valid_xml_prefix(frames: &[XmlFrame], decls: &[(String, String)], prefix: &str) -> bool {
    !prefix.is_empty() && prefix != "xmlns" && lookup_xml_prefix(frames, decls, prefix)
}

fn validate_xml(source: &str) -> Result<(), String> {
    let bytes = source.as_bytes();
    let len = bytes.len();
    let mut idx = 0usize;
    let mut stack: Vec<XmlFrame> = Vec::new();
    let mut root_seen = false;

    while idx < len {
        if bytes[idx] == b'<' {
            if source[idx..].starts_with("<!--") {
                let rel = source[idx + 4..].find("-->").ok_or("unterminated comment")?;
                let end = idx + 4 + rel;
                if source[idx + 4..end].contains("--") {
                    return Err("invalid -- inside comment".into());
                }
                idx = end + 3;
            } else if source[idx..].starts_with("<![CDATA[") {
                if stack.is_empty() {
                    return Err("CDATA outside root element".into());
                }
                let rel = source[idx + 9..].find("]]>").ok_or("unterminated CDATA")?;
                idx = idx + 9 + rel + 3;
            } else if source[idx..].starts_with("<!DOCTYPE") {
                if !stack.is_empty() || root_seen {
                    return Err("DOCTYPE must precede root element".into());
                }
                idx = skip_doctype(source, idx)?;
            } else if source[idx..].starts_with("<?") {
                let rel = source[idx + 2..].find("?>").ok_or("unterminated processing instruction")?;
                let end = idx + 2 + rel;
                if parse_xml_name(source, idx + 2).is_none() {
                    return Err("invalid processing instruction target".into());
                }
                idx = end + 2;
            } else if source[idx..].starts_with("</") {
                let (name, mut pos) = parse_xml_name(source, idx + 2).ok_or("invalid closing tag name")?;
                pos = skip_xml_space(bytes, pos);
                if pos >= len || bytes[pos] != b'>' {
                    return Err("expected > in closing tag".into());
                }
                match stack.pop() {
                    Some(frame) if frame.name == name => {}
                    Some(frame) => {
                        return Err(format!("mismatched closing tag </{name}> for <{}>", frame.name));
                    }
                    None => return Err("unexpected closing tag".into()),
                }
                idx = pos + 1;
            } else if source[idx..].starts_with("<!") {
                return Err("unsupported markup declaration".into());
            } else {
                let (name, mut pos) = parse_xml_name(source, idx + 1).ok_or("invalid tag name")?;
                let mut attrs: Vec<(String, String)> = Vec::new();
                loop {
                    let ws_start = pos;
                    let ws_end = skip_xml_space(bytes, pos);
                    if ws_end >= len {
                        return Err("unterminated tag".into());
                    }
                    if bytes[ws_end] == b'>' {
                        if stack.is_empty() {
                            if root_seen {
                                return Err("multiple root elements".into());
                            }
                            root_seen = true;
                        }
                        let ns_decls = validate_xml_namespaces(&stack, &name, &attrs)?;
                        stack.push(XmlFrame { name, ns_decls });
                        idx = ws_end + 1;
                        break;
                    }
                    if bytes[ws_end] == b'/' {
                        if ws_end + 1 >= len || bytes[ws_end + 1] != b'>' {
                            return Err("invalid self-closing tag".into());
                        }
                        if stack.is_empty() {
                            if root_seen {
                                return Err("multiple root elements".into());
                            }
                            root_seen = true;
                        }
                        let _ns_decls = validate_xml_namespaces(&stack, &name, &attrs)?;
                        idx = ws_end + 2;
                        break;
                    }
                    if ws_end == ws_start {
                        return Err("expected whitespace before attribute".into());
                    }
                    pos = ws_end;
                    let (attr_name, after_name) = parse_xml_name(source, pos).ok_or("invalid attribute name")?;
                    if attrs.iter().any(|(existing, _)| existing == &attr_name) {
                        return Err(format!("duplicate attribute {attr_name}"));
                    }
                    pos = skip_xml_space(bytes, after_name);
                    if pos >= len || bytes[pos] != b'=' {
                        return Err("expected = after attribute name".into());
                    }
                    pos = skip_xml_space(bytes, pos + 1);
                    if pos >= len || (bytes[pos] != b'"' && bytes[pos] != b'\'') {
                        return Err("expected quoted attribute value".into());
                    }
                    let quote = bytes[pos];
                    let value_start = pos + 1;
                    let rel = source[value_start..].find(quote as char).ok_or("unterminated attribute value")?;
                    let value_end = value_start + rel;
                    let value = &source[value_start..value_end];
                    if value.contains('<') {
                        return Err("invalid < inside attribute value".into());
                    }
                    validate_entities(value)?;
                    attrs.push((attr_name, value.to_string()));
                    pos = value_end + 1;
                }
            }
        } else {
            let next_tag = source[idx..].find('<').map(|rel| idx + rel).unwrap_or(len);
            let text = &source[idx..next_tag];
            if stack.is_empty() && !text.chars().all(is_xml_space_char) {
                return Err("text outside root element".into());
            }
            if text.contains("]]>") {
                return Err("invalid ]]> in character data".into());
            }
            validate_entities(text)?;
            idx = next_tag;
        }
    }

    if !stack.is_empty() {
        return Err("unclosed element".into());
    }
    if !root_seen {
        return Err("no root element".into());
    }
    Ok(())
}

fn is_xml_space_char(ch: char) -> bool {
    matches!(ch, ' ' | '\t' | '\r' | '\n')
}

fn find_android_name_attr(tag: &str) -> Option<String> {
    let mut search_from = 0usize;
    while let Some(rel) = tag[search_from..].find("android:name") {
        let start = search_from + rel;
        let mut pos = start + "android:name".len();
        pos = skip_ws(tag, pos);
        if tag.as_bytes().get(pos) != Some(&b'=') {
            search_from = start + 1;
            continue;
        }
        pos = skip_ws(tag, pos + 1);
        if tag.as_bytes().get(pos) != Some(&b'"') {
            search_from = start + 1;
            continue;
        }
        let value_start = pos + 1;
        match tag[value_start..].find('"') {
            Some(rel_end) => {
                return Some(tag[value_start..value_start + rel_end].to_string());
            }
            None => {
                search_from = start + 1;
            }
        }
    }
    None
}

fn find_main_activity_tag(source: &str) -> Result<(usize, usize), String> {
    let mut search_from = 0usize;
    while let Some(rel) = source[search_from..].find("<activity") {
        let start = search_from + rel;
        let after_name = start + "<activity".len();
        if after_name < source.len() {
            let next_byte = source.as_bytes()[after_name];
            let is_word = next_byte.is_ascii_alphanumeric() || next_byte == b'_' || next_byte >= 0x80;
            if is_word {
                search_from = start + 1;
                continue;
            }
        }
        let rel_gt = match source[after_name..].find('>') {
            Some(rel) => rel,
            None => {
                search_from = start + 1;
                continue;
            }
        };
        let tag_end = after_name + rel_gt + 1;
        let tag = &source[start..tag_end];
        let name = match find_android_name_attr(tag) {
            Some(name) => name,
            None => {
                search_from = start + 1;
                continue;
            }
        };
        let simple_name = name.rsplit('.').next().unwrap_or("");
        if simple_name != "MainActivity" {
            search_from = start + 1;
            continue;
        }
        if tag.trim_end().ends_with("/>") {
            return Err("Self-closing MainActivity activity tag is not supported".into());
        }
        return Ok((start, tag_end));
    }
    Err("MainActivity <activity> element not found".into())
}

fn has_launch_mode(tag: &str) -> bool {
    let bytes = tag.as_bytes();
    let mut search_from = 0usize;
    while let Some(rel) = tag[search_from..].find("android:launchMode") {
        let start = search_from + rel;
        let boundary_ok = if start == 0 {
            true
        } else {
            let prev = bytes[start - 1];
            !(prev.is_ascii_alphanumeric() || prev == b'_' || prev >= 0x80)
        };
        if boundary_ok {
            let mut pos = start + "android:launchMode".len();
            pos = skip_ws(tag, pos);
            if bytes.get(pos) == Some(&b'=') {
                return true;
            }
        }
        search_from = start + 1;
    }
    false
}

fn patch_manifest_source(source: &str) -> Result<String, String> {
    if let Err(err) = validate_xml(source) {
        return Err(format!("AndroidManifest.xml is not valid XML: {err}"));
    }
    if source.contains(MARKER) {
        return Ok(source.to_string());
    }

    let (open_start, open_end) = find_main_activity_tag(source)?;
    let close_start = source[open_end..]
        .find("</activity>")
        .map(|rel| open_end + rel)
        .ok_or("Closing </activity> tag not found")?;
    let open_tag = &source[open_start..open_end];
    let mut updated = source.to_string();
    let mut open_end = open_end;
    let mut close_start = close_start;

    if !has_launch_mode(open_tag) {
        let addition = if open_tag.contains('\n') {
            let last_line = match open_tag.rsplit('\n').next() {
                Some(line) => line,
                None => "",
            };
            let indent_len = last_line.bytes().take_while(|b| *b == b' ' || *b == b'\t').count();
            let indent = &last_line[..indent_len];
            format!("\n{indent}android:launchMode=\"singleTask\"")
        } else {
            " android:launchMode=\"singleTask\"".to_string()
        };
        let insert_pos = open_end - 1;
        updated = format!("{}{}{}", &updated[..insert_pos], addition, &updated[insert_pos..]);
        open_end += addition.len();
        close_start += addition.len();
    }

    let body = &updated[open_end..close_start];
    if !body.contains("android.intent.action.SEND") || !body.contains("android:mimeType=\"text/plain\"") {
        let line_start = updated[..close_start].rfind('\n').map(|pos| pos + 1).unwrap_or(0);
        let mut closing_indent = updated[line_start..close_start].to_string();
        let mut line_start = line_start;
        if !closing_indent.trim().is_empty() {
            closing_indent = "        ".to_string();
            line_start = close_start;
        }
        let child_indent = format!("{closing_indent}    ");
        let intent_filter = format!(
            "{child_indent}<!-- {MARKER} -->\n\
{child_indent}<intent-filter>\n\
{child_indent}    <action android:name=\"android.intent.action.SEND\" />\n\
{child_indent}    <category android:name=\"android.intent.category.DEFAULT\" />\n\
{child_indent}    <data android:mimeType=\"text/plain\" />\n\
{child_indent}</intent-filter>\n"
        );
        updated = format!("{}{}{}", &updated[..line_start], intent_filter, &updated[line_start..]);
    }

    if let Err(err) = validate_xml(&updated) {
        return Err(format!("Patched AndroidManifest.xml is not valid XML: {err}"));
    }
    Ok(updated)
}

fn collect_main_activity_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let file_type = match entry.file_type() {
            Ok(ft) => ft,
            Err(_) => continue,
        };
        if file_type.is_dir() {
            collect_main_activity_files(&path, out);
        } else if entry.file_name() == "MainActivity.kt" {
            out.push(path);
        }
    }
}

fn find_default_main_activity(root: &Path) -> Result<PathBuf, String> {
    let search_root = root.join("desktop").join("gen").join("android").join("app").join("src").join("main").join("java");
    let mut matches = Vec::new();
    collect_main_activity_files(&search_root, &mut matches);
    matches.sort();
    if matches.is_empty() {
        return Err(format!("MainActivity.kt not found under {}; run `cargo tauri android init` first", search_root.display()));
    }
    if matches.len() > 1 {
        let rendered: Vec<String> = matches.iter().map(|path| format!("PosixPath('{}')", path.display())).collect();
        return Err(format!("Multiple MainActivity.kt files found: [{}]", rendered.join(", ")));
    }
    Ok(matches.remove(0))
}

fn find_default_manifest(root: &Path) -> Result<PathBuf, String> {
    let manifest = root
        .join("desktop")
        .join("gen")
        .join("android")
        .join("app")
        .join("src")
        .join("main")
        .join("AndroidManifest.xml");
    if !manifest.is_file() {
        return Err(format!("AndroidManifest.xml not found at {}; run `cargo tauri android init` first", manifest.display()));
    }
    Ok(manifest)
}

fn normalize_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

fn patch_file(path: &Path, patcher: fn(&str) -> Result<String, String>) -> Result<bool, String> {
    let original_raw = fs::read_to_string(path).map_err(|err| format!("failed to read {}: {err}", path.display()))?;
    let original = normalize_newlines(&original_raw);
    let patched = patcher(&original)?;
    if patched == original {
        return Ok(false);
    }
    fs::write(path, patched.as_bytes()).map_err(|err| format!("failed to write {}: {err}", path.display()))?;
    Ok(true)
}

struct TestRunner {
    failures: Vec<String>,
    passed: usize,
}

impl TestRunner {
    fn new() -> Self {
        Self { failures: Vec::new(), passed: 0 }
    }

    fn check(&mut self, name: &str, condition: bool) {
        if condition {
            self.passed += 1;
            println!("test {name} ... ok");
        } else {
            println!("test {name} ... FAILED");
            self.failures.push(name.to_string());
        }
    }

    fn finish(self) -> bool {
        if self.failures.is_empty() {
            println!("{} tests passed", self.passed);
            true
        } else {
            println!("{} passed, {} failed", self.passed, self.failures.len());
            false
        }
    }
}

fn expect_patch_ok(source: &str, patcher: fn(&str) -> Result<String, String>) -> String {
    match patcher(source) {
        Ok(patched) => patched,
        Err(err) => panic!("unexpected patch error: {err}"),
    }
}

fn has_all(text: &str, needles: &[&str]) -> bool {
    needles.iter().all(|needle| text.contains(needle))
}

fn run_self_test() -> bool {
    let mut runner = TestRunner::new();
    const BASE_MANIFEST: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<manifest xmlns:android="http://schemas.android.com/apk/res/android">
    <uses-permission android:name="android.permission.INTERNET" />
    <application android:label="openrustbooks">
        <activity
            android:configChanges="orientation|screenSize"
            android:label="main"
            android:name=".MainActivity"
            android:exported="true">
            <intent-filter>
                <action android:name="android.intent.action.MAIN" />
                <category android:name="android.intent.category.LAUNCHER" />
            </intent-filter>
        </activity>
    </application>
</manifest>
"#;
    const BASE_ACTIVITY: &str = r#"package com.openrustbooks.app

import android.os.Bundle
import androidx.activity.enableEdgeToEdge

class MainActivity : TauriActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
  }
}
"#;
    const MINIMAL_ACTIVITY: &str = "package com.openrustbooks.app\n\nclass MainActivity : TauriActivity()\n";

    let patched = expect_patch_ok(BASE_MANIFEST, patch_manifest_source);
    runner.check(
        "patches_manifest_adds_launch_mode_and_send_filter",
        has_all(
            &patched,
            &[
                "android:launchMode=\"singleTask\"",
                "android.intent.action.SEND",
                "android.intent.category.DEFAULT",
                "android:mimeType=\"text/plain\"",
                MARKER,
            ],
        ) && validate_xml(&patched).is_ok()
            && expect_patch_ok(&patched, patch_manifest_source) == patched,
    );

    let existing = BASE_MANIFEST.replace(
        "android:configChanges=\"orientation|screenSize\"",
        "android:configChanges=\"orientation|screenSize\"\n            android:launchMode=\"singleTask\"",
    );
    let patched = expect_patch_ok(&existing, patch_manifest_source);
    runner.check(
        "manifest_preserves_existing_launch_mode",
        patched.matches("android:launchMode=\"singleTask\"").count() == 1
            && patched.contains("android.intent.action.SEND")
            && expect_patch_ok(&patched, patch_manifest_source) == patched,
    );

    let patched = expect_patch_ok(BASE_ACTIVITY, patch_main_activity_source);
    runner.check(
        "patches_kotlin_template",
        has_all(
            &patched,
            &[
                MARKER,
                "import android.content.Intent",
                "import android.webkit.WebView",
                "import org.json.JSONObject",
                "override fun onCreate(savedInstanceState: Bundle?)",
                "handleSharedIntent(intent, coldStart = true)",
                "override fun onNewIntent(intent: Intent)",
                "setIntent(intent)",
                "handleSharedIntent(intent, coldStart = false)",
                "override fun onWebViewCreate(webView: WebView)",
                "private var pendingSharedUrl: String? = null",
                "Intent.ACTION_SEND",
                "Intent.EXTRA_TEXT",
                "Intent.EXTRA_SUBJECT",
                "JSONObject.quote(sharedUrl)",
                "window.__OPENRUSTBOOKS_SHARED_URL__",
                "openrustbooks:share-url",
                "document.readyState",
                "runOnUiThread",
                "evaluateJavascript",
            ],
        ) && expect_patch_ok(&patched, patch_main_activity_source) == patched,
    );

    let patched = expect_patch_ok(MINIMAL_ACTIVITY, patch_main_activity_source);
    runner.check(
        "patches_minimal_main_activity",
        has_all(
            &patched,
            &[
                MARKER,
                "override fun onCreate(savedInstanceState: Bundle?)",
                "override fun onNewIntent(intent: Intent)",
                "override fun onWebViewCreate(webView: WebView)",
            ],
        ) && expect_patch_ok(&patched, patch_main_activity_source) == patched,
    );

    let insets_tail = "    applySystemBarInsets()\n  }\n  // openrustbooks-android-insets\n}\n";
    let insets_first = BASE_ACTIVITY.replace("  }\n}\n", insets_tail);
    let first = patch_main_activity_source(&insets_first).unwrap_or_default();
    let share_first = patch_main_activity_source(BASE_ACTIVITY).unwrap_or_default();
    let second = share_first.replace("  }\n}\n", insets_tail);
    runner.check(
        "sequential_application_with_insets_patch",
        [first, second].iter().all(|patched| {
            has_all(
                patched,
                &[
                    MARKER,
                    "openrustbooks-android-insets",
                    "applySystemBarInsets()",
                    "handleSharedIntent(intent, coldStart = true)",
                    "super.onCreate(savedInstanceState)",
                    "override fun onNewIntent(intent: Intent)",
                    "override fun onWebViewCreate(webView: WebView)",
                ],
            ) && expect_patch_ok(patched, patch_main_activity_source) == *patched
        }),
    );

    runner.check(
        "rejects_unknown_inputs",
        patch_main_activity_source("package foo\nclass Other {}\n").is_err() && patch_manifest_source("<manifest><application></application></manifest>").is_err(),
    );

    let patched = expect_patch_ok(BASE_ACTIVITY, patch_main_activity_source);
    let deliver_now = patched.find("private fun deliverSharedUrlNow").map(|pos| &patched[pos..]).unwrap_or("");
    runner.check(
        "spannable_share_text_and_same_url_reshare",
        patched.contains("intent.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString()?.takeIf { it.isNotBlank() }")
            && !patched.contains("intent.getStringExtra(Intent.EXTRA_TEXT)")
            && !deliver_now.contains("if (lastDeliveredSharedUrl == sharedUrl)")
            && deliver_now.contains("lastDeliveredSharedUrl = sharedUrl")
            && deliver_now.contains("evaluateJavascript(script)"),
    );

    let tmp = env::temp_dir().join(format!("openrustbooks-patch-share-test-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let roundtrip_ok = if fs::create_dir_all(&tmp).is_ok() {
        let manifest = tmp.join("AndroidManifest.xml");
        let activity = tmp.join("MainActivity.kt");
        fs::write(&manifest, BASE_MANIFEST).is_ok()
            && fs::write(&activity, BASE_ACTIVITY).is_ok()
            && patch_file(&manifest, patch_manifest_source) == Ok(true)
            && patch_file(&manifest, patch_manifest_source) == Ok(false)
            && patch_file(&activity, patch_main_activity_source) == Ok(true)
            && patch_file(&activity, patch_main_activity_source) == Ok(false)
    } else {
        false
    };
    let _ = fs::remove_dir_all(&tmp);
    runner.check("patch_files_roundtrip", roundtrip_ok);
    runner.finish()
}

fn usage(program: &str) {
    eprintln!("usage: {program} [-h] [--manifest MANIFEST] [--main-activity MAIN_ACTIVITY] [--self-test]");
}

fn print_help(program: &str) {
    println!(
        "usage: {program} [-h] [--manifest XML] [--main-activity KT] [--self-test]\n\nPatch AndroidManifest.xml and MainActivity.kt for ACTION_SEND share URLs\n\noptions:\n  -h, --help            show this help\n  --manifest XML        AndroidManifest.xml path\n  --main-activity KT    MainActivity.kt path\n  --self-test           run built-in tests"
    );
}

fn die(message: &str) -> ! {
    eprintln!("ERROR: {message}");
    std::process::exit(1);
}

fn state_label(changed: bool) -> &'static str {
    if changed {
        "patched"
    } else {
        "already patched"
    }
}

fn main() -> ExitCode {
    let mut args = env::args_os();
    let program = args
        .next()
        .map(|arg| arg.to_string_lossy().into_owned())
        .unwrap_or_else(|| "patch-android-share-intent.rs".into());
    let mut self_test = false;
    let mut manifest: Option<PathBuf> = None;
    let mut main_activity: Option<PathBuf> = None;

    while let Some(arg) = args.next() {
        let text = arg.to_string_lossy().into_owned();
        if text == "-h" || text == "--help" {
            print_help(&program);
            return ExitCode::SUCCESS;
        }
        if text == "--self-test" {
            self_test = true;
            continue;
        }
        let (flag, inline) = match text.split_once('=') {
            Some((flag, value)) => (flag, Some(value)),
            None => (text.as_str(), None),
        };
        if flag == "--manifest" || flag == "--main-activity" {
            let value = match inline {
                Some(value) => OsString::from(value),
                None => args.next().unwrap_or_else(|| {
                    eprintln!("{program}: error: argument {flag}: expected one argument");
                    usage(&program);
                    std::process::exit(2);
                }),
            };
            if flag == "--manifest" {
                manifest = Some(PathBuf::from(value));
            } else {
                main_activity = Some(PathBuf::from(value));
            }
            continue;
        }
        eprintln!("{program}: error: unrecognized arguments: {text}");
        usage(&program);
        return ExitCode::from(2);
    }

    if self_test {
        return if run_self_test() { ExitCode::SUCCESS } else { ExitCode::FAILURE };
    }

    let root = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let manifest = manifest.unwrap_or_else(|| find_default_manifest(&root).unwrap_or_else(|err| die(&err)));
    let main_activity = main_activity.unwrap_or_else(|| find_default_main_activity(&root).unwrap_or_else(|err| die(&err)));
    let manifest_changed = patch_file(&manifest, patch_manifest_source).unwrap_or_else(|err| die(&err));
    let activity_changed = patch_file(&main_activity, patch_main_activity_source).unwrap_or_else(|err| die(&err));
    println!("android share intent manifest ({}): {}", state_label(manifest_changed), manifest.display());
    println!("android share intent activity ({}): {}", state_label(activity_changed), main_activity.display());
    ExitCode::SUCCESS
}
