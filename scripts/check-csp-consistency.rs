#!/usr/bin/env rust-script
#![forbid(unsafe_code)]

// meta CSP（web/index.html）と config CSP（desktop/tauri.conf.json）の
// 静的一貫性を検査する（ADR-0130 の未決定を解消 / ADR-0268）。
//
// - script-src / style-src は meta と config で完全一致（空白・token 順は無視）。
// - config には default-src / img-src / font-src / connect-src が必須。
// - meta に http:// / https:// オリジンは禁止。
// - config の外部オリジンは許可リストのみ（未知オリジンは fail-closed）。
// - app.withGlobalTauri は bool true（desktop の __TAURI__ 経路を有効化 / R6 A05）。
// - web/src/*.rs は __TAURI / core / invoke の reflect 経路と、
//   browser fallback の固定文言 desktop only を保持する（GOAL.md）。
//
// 第 1 引数で検査対象の repo root を差し替えられる（負向 test 用）。
//
// 元スクリプト: check-csp-consistency.sh

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

fn script_dir() -> PathBuf {
    if let Some(base) = env::var_os("RUST_SCRIPT_BASE_PATH") {
        let dir = PathBuf::from(base);
        if dir.is_dir() {
            return dir;
        }
    }
    if let Some(arg0) = env::args_os().next() {
        let path = PathBuf::from(arg0);
        if path.is_file() {
            if let Some(parent) = path.parent() {
                return fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
            }
        }
    }
    env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn collect_rs_files(dir: &std::path::Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let path = entry.path();
        if file_type.is_dir() {
            collect_rs_files(&path, out)?;
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
            out.push(path);
        }
    }
    Ok(())
}

fn read_web_sources(root: &std::path::Path, errors: &mut Vec<String>) -> Option<String> {
    let web_dir = root.join("web/src");
    if !web_dir.is_dir() {
        errors.push("web/src はディレクトリではありません".to_string());
        return None;
    }
    let mut paths = Vec::new();
    if let Err(err) = collect_rs_files(&web_dir, &mut paths) {
        errors.push(format!("web/src を読み込めません: {}", err));
        return None;
    }
    paths.sort();
    if paths.is_empty() {
        errors.push("web/src 配下に .rs ファイルがありません".to_string());
        return None;
    }
    let mut chunks = Vec::new();
    for path in paths {
        match fs::read_to_string(&path) {
            Ok(text) => chunks.push(text),
            Err(err) => {
                let rel = path
                    .strip_prefix(root)
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|_| path.display().to_string());
                errors.push(format!("{} を読み込めません: {}", rel, err));
            }
        }
    }
    Some(chunks.join("\n"))
}

// ---------- minimal JSON parser ----------

#[derive(Debug, Clone)]
enum Json {
    Null,
    Bool(bool),
    Num(String),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

fn parse_json(input: &str) -> Result<Json, String> {
    let chars: Vec<char> = input.chars().collect();
    let mut pos = 0;
    let value = parse_value(&chars, &mut pos)?;
    skip_ws(&chars, &mut pos);
    if pos != chars.len() {
        return Err("trailing data".to_string());
    }
    Ok(value)
}

fn skip_ws(c: &[char], pos: &mut usize) {
    while *pos < c.len() && c[*pos].is_whitespace() {
        *pos += 1;
    }
}

fn parse_value(c: &[char], pos: &mut usize) -> Result<Json, String> {
    skip_ws(c, pos);
    if *pos >= c.len() {
        return Err("unexpected EOF".to_string());
    }
    match c[*pos] {
        '{' => parse_obj(c, pos),
        '[' => parse_arr(c, pos),
        '"' => parse_str(c, pos).map(Json::Str),
        't' | 'f' => parse_bool(c, pos),
        'n' => parse_null(c, pos),
        '-' | '0'..='9' => parse_num(c, pos),
        other => Err(format!("unexpected char {:?}", other)),
    }
}

fn parse_str(c: &[char], pos: &mut usize) -> Result<String, String> {
    if *pos >= c.len() || c[*pos] != '"' {
        return Err("expected string".to_string());
    }
    *pos += 1;
    let mut out = String::new();
    while *pos < c.len() {
        let ch = c[*pos];
        *pos += 1;
        if ch == '"' {
            return Ok(out);
        }
        if ch == '\\' {
            if *pos >= c.len() {
                return Err("bad escape".to_string());
            }
            let escaped = c[*pos];
            *pos += 1;
            match escaped {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                '/' => out.push('/'),
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                'b' => out.push('\u{0008}'),
                'f' => out.push('\u{000c}'),
                'u' => {
                    if *pos + 4 > c.len() {
                        return Err("bad unicode escape".to_string());
                    }
                    let hex: String = c[*pos..*pos + 4].iter().collect();
                    *pos += 4;
                    let code = u32::from_str_radix(&hex, 16).map_err(|_| "bad hex".to_string())?;
                    match char::from_u32(code) {
                        Some(decoded) => out.push(decoded),
                        None => return Err("invalid codepoint".to_string()),
                    }
                }
                _ => return Err("unknown escape".to_string()),
            }
        } else {
            out.push(ch);
        }
    }
    Err("unterminated string".to_string())
}

fn parse_num(c: &[char], pos: &mut usize) -> Result<Json, String> {
    let start = *pos;
    while *pos < c.len()
        && (c[*pos].is_ascii_digit()
            || c[*pos] == '-'
            || c[*pos] == '+'
            || c[*pos] == '.'
            || c[*pos] == 'e'
            || c[*pos] == 'E')
    {
        *pos += 1;
    }
    Ok(Json::Num(c[start..*pos].iter().collect()))
}

fn parse_bool(c: &[char], pos: &mut usize) -> Result<Json, String> {
    if c[*pos..].starts_with(&['t', 'r', 'u', 'e']) {
        *pos += 4;
        Ok(Json::Bool(true))
    } else if c[*pos..].starts_with(&['f', 'a', 'l', 's', 'e']) {
        *pos += 5;
        Ok(Json::Bool(false))
    } else {
        Err("expected bool".to_string())
    }
}

fn parse_null(c: &[char], pos: &mut usize) -> Result<Json, String> {
    if c[*pos..].starts_with(&['n', 'u', 'l', 'l']) {
        *pos += 4;
        Ok(Json::Null)
    } else {
        Err("expected null".to_string())
    }
}

fn parse_arr(c: &[char], pos: &mut usize) -> Result<Json, String> {
    *pos += 1;
    skip_ws(c, pos);
    let mut items = Vec::new();
    if *pos < c.len() && c[*pos] == ']' {
        *pos += 1;
        return Ok(Json::Arr(items));
    }
    loop {
        items.push(parse_value(c, pos)?);
        skip_ws(c, pos);
        if *pos < c.len() && c[*pos] == ',' {
            *pos += 1;
            continue;
        }
        if *pos < c.len() && c[*pos] == ']' {
            *pos += 1;
            break;
        }
        return Err("expected , or ]".to_string());
    }
    Ok(Json::Arr(items))
}

fn parse_obj(c: &[char], pos: &mut usize) -> Result<Json, String> {
    *pos += 1;
    skip_ws(c, pos);
    let mut items = Vec::new();
    if *pos < c.len() && c[*pos] == '}' {
        *pos += 1;
        return Ok(Json::Obj(items));
    }
    loop {
        skip_ws(c, pos);
        let key = parse_str(c, pos)?;
        skip_ws(c, pos);
        if *pos >= c.len() || c[*pos] != ':' {
            return Err("expected :".to_string());
        }
        *pos += 1;
        let value = parse_value(c, pos)?;
        items.push((key, value));
        skip_ws(c, pos);
        if *pos < c.len() && c[*pos] == ',' {
            *pos += 1;
            continue;
        }
        if *pos < c.len() && c[*pos] == '}' {
            *pos += 1;
            break;
        }
        return Err("expected , or }".to_string());
    }
    Ok(Json::Obj(items))
}

impl Json {
    // Python の json は重複キーを後勝ちにする。
    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(items) => items
                .iter()
                .rev()
                .find(|(item_key, _)| item_key == key)
                .map(|(_, value)| value),
            _ => None,
        }
    }
}

fn json_repr(value: &Json) -> String {
    match value {
        Json::Null => "None".to_string(),
        Json::Bool(true) => "True".to_string(),
        Json::Bool(false) => "False".to_string(),
        Json::Num(number) => number.clone(),
        Json::Str(text) => py_repr_str(text),
        Json::Arr(items) => {
            let rendered: Vec<String> = items.iter().map(json_repr).collect();
            format!("[{}]", rendered.join(", "))
        }
        Json::Obj(items) => {
            let rendered: Vec<String> = items
                .iter()
                .map(|(key, value)| format!("{}: {}", py_repr_str(key), json_repr(value)))
                .collect();
            format!("{{{}}}", rendered.join(", "))
        }
    }
}

fn py_repr_str(value: &str) -> String {
    let quote = if value.contains('\'') && !value.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::new();
    out.push(quote);
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if ch == quote => {
                out.push('\\');
                out.push(ch);
            }
            ch => out.push(ch),
        }
    }
    out.push(quote);
    out
}

fn fmt_str_list(values: &BTreeSet<String>) -> String {
    let rendered: Vec<String> = values.iter().map(|value| py_repr_str(value)).collect();
    format!("[{}]", rendered.join(", "))
}

// ---------- HTML meta tag extraction ----------

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn starts_with_ignore_case(chars: &[char], pos: usize, prefix: &str) -> bool {
    let prefix: Vec<char> = prefix.chars().collect();
    if pos + prefix.len() > chars.len() {
        return false;
    }
    chars[pos..pos + prefix.len()]
        .iter()
        .zip(prefix.iter())
        .all(|(left, right)| left.eq_ignore_ascii_case(right))
}

// `<meta\b((?:"[^"]*"|'[^']*'|[^>"'])*)>` 相当。属性文字列を返す。
fn meta_tag_attributes(html: &str) -> Vec<String> {
    let chars: Vec<char> = html.chars().collect();
    let mut tags = Vec::new();
    let mut i = 0usize;
    while i + 5 <= chars.len() {
        if starts_with_ignore_case(&chars, i, "<meta") {
            let after = i + 5;
            if after < chars.len() && is_word_char(chars[after]) {
                i += 1;
                continue;
            }
            let mut j = after;
            let mut attrs = String::new();
            let mut completed = false;
            while j < chars.len() {
                let ch = chars[j];
                if ch == '"' || ch == '\'' {
                    let mut k = j + 1;
                    while k < chars.len() && chars[k] != ch {
                        k += 1;
                    }
                    if k >= chars.len() {
                        break;
                    }
                    for item in &chars[j..=k] {
                        attrs.push(*item);
                    }
                    j = k + 1;
                } else if ch == '>' {
                    completed = true;
                    break;
                } else {
                    attrs.push(ch);
                    j += 1;
                }
            }
            if completed {
                tags.push(attrs);
                i = j + 1;
                continue;
            }
        }
        i += 1;
    }
    tags
}

// `([A-Za-z_:][\w:.-]*)\s*=\s*("([^"]*)"|'([^']*)'|([^\s"'`=<>]+))` 相当。
fn parse_attributes(tag: &str, errors: &mut Vec<String>) -> Vec<(String, String)> {
    let chars: Vec<char> = tag.chars().collect();
    let mut attrs: Vec<(String, String)> = Vec::new();
    let mut i = 0usize;
    while i < chars.len() {
        let first = chars[i];
        if !(first.is_ascii_alphabetic() || first == '_' || first == ':') {
            i += 1;
            continue;
        }
        let name_start = i;
        i += 1;
        while i < chars.len()
            && (chars[i].is_alphanumeric() || matches!(chars[i], '_' | ':' | '.' | '-'))
        {
            i += 1;
        }
        let name: String = chars[name_start..i].iter().collect();
        let after_name = i;
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= chars.len() || chars[i] != '=' {
            i = after_name;
            continue;
        }
        i += 1;
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= chars.len() {
            break;
        }
        let value: Option<String> = match chars[i] {
            quote @ ('"' | '\'') => {
                let mut end = i + 1;
                while end < chars.len() && chars[end] != quote {
                    end += 1;
                }
                if end < chars.len() {
                    let text: String = chars[i + 1..end].iter().collect();
                    i = end + 1;
                    Some(text)
                } else {
                    None
                }
            }
            ch if !ch.is_whitespace() && !matches!(ch, '"' | '\'' | '`' | '=' | '<' | '>') => {
                let value_start = i;
                while i < chars.len()
                    && !chars[i].is_whitespace()
                    && !matches!(chars[i], '"' | '\'' | '`' | '=' | '<' | '>')
                {
                    i += 1;
                }
                Some(chars[value_start..i].iter().collect())
            }
            _ => None,
        };
        match value {
            Some(value) => {
                let key = name.to_lowercase();
                if attrs.iter().any(|(existing, _)| *existing == key) {
                    errors.push(format!(
                        "web/index.html の meta タグに属性 {} が重複しています",
                        key
                    ));
                }
                attrs.push((key, value));
            }
            None => {
                errors.push(format!(
                    "web/index.html の meta タグ属性 {} の値を取得できません",
                    name.to_lowercase()
                ));
            }
        }
    }
    attrs
}

// ---------- CSP policy ----------

const KNOWN_DIRECTIVES: [&str; 10] = [
    "default-src",
    "script-src",
    "style-src",
    "img-src",
    "font-src",
    "connect-src",
    // 追加の強化 directive（ADR-0364）。取得先を増やさず、埋め込み・遷移先・
    // フォーム送信先を絞るためだけに使う。
    "object-src",
    "base-uri",
    "form-action",
    "frame-ancestors",
];

fn parse_policy(
    label: &str,
    policy: &str,
    errors: &mut Vec<String>,
) -> Vec<(String, BTreeSet<String>)> {
    let mut directives: Vec<(String, BTreeSet<String>)> = Vec::new();
    for raw in policy.split(';') {
        let part = raw.trim();
        if part.is_empty() {
            continue;
        }
        let tokens: Vec<&str> = part.split_whitespace().collect();
        let name = tokens[0].to_lowercase();
        if !KNOWN_DIRECTIVES.contains(&name.as_str()) {
            errors.push(format!(
                "{} に既知集合外の directive があります: {}",
                label, name
            ));
            continue;
        }
        if directives.iter().any(|(existing, _)| *existing == name) {
            errors.push(format!("{} に directive {} が重複しています", label, name));
        }
        let token_set: BTreeSet<String> = tokens[1..].iter().map(|token| token.to_string()).collect();
        match directives.iter_mut().find(|(existing, _)| *existing == name) {
            Some(entry) => entry.1 = token_set,
            None => directives.push((name, token_set)),
        }
    }
    directives
}

fn directive<'a>(
    directives: &'a [(String, BTreeSet<String>)],
    name: &str,
) -> Option<&'a BTreeSet<String>> {
    directives
        .iter()
        .find(|(existing, _)| existing == name)
        .map(|(_, tokens)| tokens)
}

fn contains_http_origin(policy: &str) -> bool {
    let chars: Vec<char> = policy.chars().collect();
    let mut i = 0usize;
    while i + 4 <= chars.len() {
        if starts_with_ignore_case(&chars, i, "http") {
            let mut j = i + 4;
            if j < chars.len() && chars[j].eq_ignore_ascii_case(&'s') {
                j += 1;
            }
            if j + 3 <= chars.len() && chars[j] == ':' && chars[j + 1] == '/' && chars[j + 2] == '/' {
                return true;
            }
        }
        i += 1;
    }
    false
}

fn is_keyword(token: &str) -> bool {
    let chars: Vec<char> = token.chars().collect();
    chars.len() >= 2 && chars[0] == '\'' && chars[chars.len() - 1] == '\''
}

fn main() -> ExitCode {
    let root = env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            script_dir()
                .parent()
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."))
        });

    if !root.is_dir() {
        eprintln!("ERROR: repo root がディレクトリではありません: {}", root.display());
        return ExitCode::from(1);
    }

    let mut errors: Vec<String> = Vec::new();
    let meta_rel = "web/index.html";
    let conf_rel = "desktop/tauri.conf.json";

    // --- web/index.html から meta CSP を抽出 ---
    let mut meta_policy: Option<String> = None;
    match fs::read_to_string(root.join(meta_rel)) {
        Err(err) => errors.push(format!("{} を読み込めません: {}", meta_rel, err)),
        Ok(html) => {
            let mut csp_tags: Vec<String> = Vec::new();
            for tag in meta_tag_attributes(&html) {
                let attrs = parse_attributes(&tag, &mut errors);
                let http_equiv = attrs
                    .iter()
                    .rev()
                    .find(|(key, _)| key == "http-equiv")
                    .map(|(_, value)| value.to_lowercase());
                if http_equiv.as_deref() == Some("content-security-policy") {
                    match attrs.iter().rev().find(|(key, _)| key == "content") {
                        None => errors.push(format!(
                            "{} の CSP meta タグに content 属性がありません",
                            meta_rel
                        )),
                        Some((_, content)) => csp_tags.push(content.clone()),
                    }
                }
            }
            if csp_tags.len() != 1 {
                errors.push(format!(
                    "{} の CSP meta タグは 1 件である必要があります（実際: {} 件）",
                    meta_rel,
                    csp_tags.len()
                ));
            } else if csp_tags[0].trim().is_empty() {
                errors.push(format!("{} の CSP content が空です", meta_rel));
            } else {
                meta_policy = Some(csp_tags[0].clone());
            }
        }
    }

    // --- desktop/tauri.conf.json から app.security.csp を取得 ---
    let mut config_policy: Option<String> = None;
    let mut conf: Option<Json> = None;
    match fs::read_to_string(root.join(conf_rel)) {
        Err(err) => errors.push(format!(
            "{} の JSON 読み込み/パースに失敗しました: {}",
            conf_rel, err
        )),
        Ok(text) => match parse_json(&text) {
            Err(err) => errors.push(format!(
                "{} の JSON 読み込み/パースに失敗しました: {}",
                conf_rel, err
            )),
            Ok(value) => conf = Some(value),
        },
    }

    if let Some(conf_value) = &conf {
        if !matches!(conf_value, Json::Obj(_)) {
            errors.push(format!(
                "{} のトップレベルは JSON オブジェクトである必要があります",
                conf_rel
            ));
        } else {
            match csp_from_conf(conf_value) {
                Err(reason) => errors.push(format!(
                    "{} から app.security.csp を取得できません: {}",
                    conf_rel, reason
                )),
                Ok(Json::Str(csp)) if !csp.trim().is_empty() => {
                    config_policy = Some(csp.clone());
                }
                Ok(_) => errors.push(format!(
                    "{} の app.security.csp が空/文字列ではありません",
                    conf_rel
                )),
            }
        }
    }

    // --- app.withGlobalTauri が bool true であること ---
    if let Some(conf_value) = &conf {
        if matches!(conf_value, Json::Obj(_)) {
            let app_conf = conf_value.get("app");
            let with_global = match app_conf {
                Some(app @ Json::Obj(_)) => app.get("withGlobalTauri"),
                _ => None,
            };
            if !matches!(with_global, Some(Json::Bool(true))) {
                let actual = with_global
                    .map(json_repr)
                    .unwrap_or_else(|| "None".to_string());
                errors.push(format!(
                    "{} の app.withGlobalTauri は bool true である必要があります（実際: {}）",
                    conf_rel, actual
                ));
            }
        }
    }

    // --- web/src/*.rs の IPC reflect 経路と browser fallback ---
    let web_label = "web/src/*.rs";
    match read_web_sources(&root, &mut errors) {
        None => {}
        Some(web_lib) => {
            for needle in ["\"__TAURI__\"", "\"core\"", "\"invoke\""] {
                if !web_lib.contains(needle) {
                    errors.push(format!(
                        "{} に reflect 経路の参照がありません: {}",
                        web_label, needle
                    ));
                }
            }
            if web_lib.contains("\"__TAURI\"") {
                errors.push(format!(
                    "{} に末尾 __ が欠落した __TAURI 参照があります（正: __TAURI__）",
                    web_label
                ));
            }
            if !web_lib.contains("Reflect::get") {
                errors.push(format!(
                    "{} に Reflect::get による reflect 経路がありません",
                    web_label
                ));
            }
            if !web_lib.contains("\"desktop only\"") {
                errors.push(format!(
                    "{} に browser fallback の固定文言 desktop only がありません",
                    web_label
                ));
            }
        }
    }

    // --- directive 名と token 集合を正規化（空白・順不同） ---
    let meta_dirs = match &meta_policy {
        Some(policy) => parse_policy(meta_rel, policy, &mut errors),
        None => Vec::new(),
    };
    let config_dirs = match &config_policy {
        Some(policy) => parse_policy(conf_rel, policy, &mut errors),
        None => Vec::new(),
    };

    // --- script-src / style-src は meta と config で完全一致 ---
    for name in ["script-src", "style-src"] {
        let meta = directive(&meta_dirs, name);
        let config = directive(&config_dirs, name);
        if meta.is_none() {
            errors.push(format!("{} に {} がありません", meta_rel, name));
        }
        if config.is_none() {
            errors.push(format!("{} に {} がありません", conf_rel, name));
        }
        if let (Some(meta), Some(config)) = (meta, config) {
            if meta != config {
                errors.push(format!(
                    "{} が一致しません: meta={} config={}",
                    name,
                    fmt_str_list(meta),
                    fmt_str_list(config)
                ));
            }
        }
    }

    // --- config に必須 directive が存在すること ---
    for name in ["default-src", "img-src", "font-src", "connect-src"] {
        if directive(&config_dirs, name).is_none() {
            errors.push(format!("{} に必須 directive {} がありません", conf_rel, name));
        }
    }

    // --- 'unsafe-eval' は ADR-0130 で棄却済み（両 CSP で禁止） ---
    for (label, dirs) in [(meta_rel, &meta_dirs), (conf_rel, &config_dirs)] {
        if let Some(tokens) = directive(dirs, "script-src") {
            if tokens
                .iter()
                .any(|token| token.to_lowercase() == "'unsafe-eval'")
            {
                errors.push(format!(
                    "{} の script-src に 'unsafe-eval' が含まれています（ADR-0130 違反）",
                    label
                ));
            }
        }
    }

    // --- meta に http:// / https:// が無いこと ---
    if let Some(policy) = &meta_policy {
        if contains_http_origin(policy) {
            errors.push(format!(
                "{} の CSP に http:// / https:// オリジンが含まれています",
                meta_rel
            ));
        }
    }

    // --- config の外部オリジンは許可リストのみ ---
    const ALLOWED_ORIGINS: [&str; 5] = [
        "ipc:",
        "http://ipc.localhost",
        "https://api.openai.com",
        "wss://api.openai.com",
        "http://localhost:11434",
    ];
    const ALLOWED_SCHEMES: [&str; 2] = ["data:", "blob:"];

    let mut unknown: BTreeSet<String> = BTreeSet::new();
    for (_, tokens) in &config_dirs {
        for token in tokens {
            let lowered = token.to_lowercase();
            if is_keyword(token)
                || ALLOWED_SCHEMES.contains(&lowered.as_str())
                || ALLOWED_ORIGINS.contains(&lowered.as_str())
            {
                continue;
            }
            unknown.insert(token.clone());
        }
    }
    if !unknown.is_empty() {
        errors.push(format!(
            "{} の CSP に許可リスト外のオリジン/トークンがあります: {}",
            conf_rel,
            fmt_str_list(&unknown)
        ));
    }

    if !errors.is_empty() {
        for error in &errors {
            eprintln!("ERROR: {}", error);
        }
        return ExitCode::from(1);
    }

    println!(
        "OK: meta/config の script-src / style-src は一致、\
         config の必須 directive とオリジン許可リストも適合、\
         withGlobalTauri=true と web の IPC reflect 経路 / desktop only fallback も適合"
    );
    ExitCode::SUCCESS
}

fn csp_from_conf(conf: &Json) -> Result<&Json, String> {
    let app = conf.get("app").ok_or_else(|| "'app'".to_string())?;
    if !matches!(app, Json::Obj(_)) {
        return Err("app は JSON オブジェクトではありません".to_string());
    }
    let security = app.get("security").ok_or_else(|| "'security'".to_string())?;
    if !matches!(security, Json::Obj(_)) {
        return Err("security は JSON オブジェクトではありません".to_string());
    }
    security.get("csp").ok_or_else(|| "'csp'".to_string())
}
