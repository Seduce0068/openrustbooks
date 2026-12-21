#!/usr/bin/env rust-script
#![forbid(unsafe_code)]

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

// ---------- minimal JSON parser ----------
# [allow(dead_code)]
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
    let v = parse_value(&chars, &mut pos)?;
    skip_ws(&chars, &mut pos);
    if pos != chars.len() {
        return Err("trailing data".to_string());
    }
    Ok(v)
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
        _ => Err(format!("unexpected char {:?}", c[*pos])),
    }
}
fn parse_str(c: &[char], pos: &mut usize) -> Result<String, String> {
    if c[*pos] != '"' {
        return Err("expected string".to_string());
    }
    *pos += 1;
    let mut s = String::new();
    while *pos < c.len() {
        let ch = c[*pos];
        *pos += 1;
        if ch == '"' {
            return Ok(s);
        }
        if ch == '\\' {
            if *pos >= c.len() {
                return Err("bad escape".to_string());
            }
            let e = c[*pos];
            *pos += 1;
            match e {
                '"' => s.push('"'),
                '\\' => s.push('\\'),
                '/' => s.push('/'),
                'n' => s.push('\n'),
                't' => s.push('\t'),
                'r' => s.push('\r'),
                'u' => {
                    if *pos + 4 > c.len() {
                        return Err("bad unicode escape".to_string());
                    }
                    let hex: String = c[*pos..*pos + 4].iter().collect();
                    *pos += 4;
                    let cp = u32::from_str_radix(&hex, 16).map_err(|_| "bad hex".to_string())?;
                    if let Some(ch) = char::from_u32(cp) {
                        s.push(ch);
                    } else {
                        return Err("invalid codepoint".to_string());
                    }
                }
                _ => return Err("unknown escape".to_string()),
            }
        } else {
            s.push(ch);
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
    let s: String = c[start..*pos].iter().collect();
    Ok(Json::Num(s))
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
        let val = parse_value(c, pos)?;
        items.push((key, val));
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
    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(items) => items.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
}

fn repo_root() -> PathBuf {
    let cwd = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    if cwd.join("Cargo.toml").exists() {
        return cwd;
    }
    if let Some(parent) = cwd.parent() {
        if parent.join("Cargo.toml").exists() {
            return parent.to_path_buf();
        }
    }
    cwd
}

fn read_text(path: &std::path::Path) -> Option<String> {
    fs::read_to_string(path).ok()
}

fn walk_keys(node: &Json, path: &str, invalid: &[&str], errors: &mut Vec<String>, conf_rel: &str) {
    let invalid_lower: Vec<String> = invalid.iter().map(|s| s.to_lowercase()).collect();
    match node {
        Json::Obj(items) => {
            for (key, val) in items {
                if invalid_lower.contains(&key.to_lowercase()) {
                    errors.push(format!(
                        "{} に既知無効キー {:?} が残っています ({})",
                        conf_rel, key, path
                    ));
                }
                walk_keys(val, &format!("{}.{}", path, key), invalid, errors, conf_rel);
            }
        }
        Json::Arr(items) => {
            for (i, val) in items.iter().enumerate() {
                walk_keys(val, &format!("{}[{}]", path, i), invalid, errors, conf_rel);
            }
        }
        _ => {}
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().collect();
    let default_root = repo_root();
    let root = if args.len() > 1 {
        PathBuf::from(&args[1])
    } else {
        default_root
    };

    if !root.is_dir() {
        eprintln!("ERROR: repo root がディレクトリではありません: {}", root.display());
        return ExitCode::from(1);
    }

    let mut errors: Vec<String> = Vec::new();

    let conf_rel = "desktop/tauri.conf.json";
    let main_rel = "desktop/src/main.rs";
    let plugin_names = ["fs", "dialog", "shell"];
    let invalid_keys = ["scope", "allowedPaths"];
    let plugin_inits = ["tauri_plugin_log::Builder::new()", "tauri_plugin_dialog::init()"];
    let removed_prefixes = [
        "tauri_plugin_store::",
        "tauri_plugin_global_shortcut::",
        "tauri_plugin_shell::",
        "tauri_plugin_fs::",
        "tauri_plugin_opener::",
        "tauri_plugin_notification::",
    ];

    // --- conf ---
    let conf_path = root.join(conf_rel);
    let conf_text: Option<String> = read_text(&conf_path);
    if conf_text.is_none() {
        // still record? original records read error
        errors.push(format!("{} を読み込めません: (io error)", conf_rel));
    }
    let mut conf: Option<Json> = None;
    if let Some(text) = &conf_text {
        match parse_json(text) {
            Ok(loaded) => {
                if !matches!(loaded, Json::Obj(_)) {
                    errors.push(format!("{} のトップレベルは JSON オブジェクトである必要があります", conf_rel));
                } else {
                    conf = Some(loaded);
                }
            }
            Err(e) => {
                errors.push(format!("{} の JSON 読み込み/パースに失敗しました: {}", conf_rel, e));
            }
        }
    }

    // complete removal: top-level plugins key absent
    if let Some(c) = &conf {
        if let Some(plugins) = c.get("plugins") {
            errors.push(format!("{} にトップレベル plugins キーが存在します（完全削除が必要）", conf_rel));
            if let Json::Obj(items) = plugins {
                let found: Vec<&str> = plugin_names
                    .iter()
                    .filter(|n| items.iter().any(|(k, _)| k == *n))
                    .copied()
                    .collect();
                if !found.is_empty() {
                    errors.push(format!(
                        "{} の plugins 配下に plugin 設定があります: {}",
                        conf_rel,
                        found.join(", ")
                    ));
                }
            }
        }
    }

    // invalid keys walk
    if let Some(c) = &conf {
        walk_keys(c, "$", &invalid_keys, &mut errors, conf_rel);
    }

    // KEY_TOKEN_RE fallback when conf is None but text present
    if conf.is_none() {
        if let Some(text) = &conf_text {
            // regex: ["']\s*(scope|allowedPaths)\s*["']\s*:
            // crude: search for "scope" or "allowedPaths" followed by colon with quotes
            if text.contains("\"scope\"") || text.contains("'scope'") ||
               text.contains("\"allowedPaths\"") || text.contains("'allowedPaths'") {
                // ensure it's a key (has colon nearby) - original requires \s*:
                errors.push(format!("{} に既知無効キー scope / allowedPaths がキーとして残っています", conf_rel));
            }
        }
    }

    // --- lib.rs + main.rs (ADR-0365 で分離) ---
    let mut main_parts: Vec<String> = Vec::new();
    for rel in ["desktop/src/lib.rs", main_rel] {
        if let Some(content) = read_text(&root.join(rel)) {
            main_parts.push(content);
        }
    }
    if main_parts.is_empty() {
        errors.push("desktop/src/lib.rs または desktop/src/main.rs を読み込めません".to_string());
    } else {
        let main_rs = main_parts.join("\n");
        for init_call in &plugin_inits {
            if !main_rs.contains(init_call) {
                errors.push(format!("desktop/src に plugin 初期化がありません: {}", init_call));
            }
        }
        for prefix in &removed_prefixes {
            if main_rs.contains(prefix) {
                errors.push(format!("desktop/src に削除済み plugin が再混入しています: {}", prefix));
            }
        }
    }

    // --- window/mod.rs ---
    let window_rel = "desktop/src/window/mod.rs";
    let window_path = root.join(window_rel);
    match read_text(&window_path) {
        Some(window_rs) => {
            for line in window_rs.lines() {
                let stripped = line.trim();
                if stripped.starts_with("//") || stripped.starts_with("/*") || stripped.starts_with("*") {
                    continue;
                }
                // regex \bglobal_shortcut\b case-insensitive
                if line.to_lowercase().contains("global_shortcut") {
                    errors.push(format!("{} に global_shortcut が再混入しています", window_rel));
                    break;
                }
            }
        }
        None => {
            errors.push(format!("{} を読み込めません", window_rel));
        }
    }

    // --- capability JSON ---
    let cap_rel = "desktop/capabilities/wdio/wdio.json";
    let cap_path = root.join(cap_rel);
    match read_text(&cap_path) {
        Some(cap_text) => {
            match parse_json(&cap_text) {
                Ok(cap) => {
                    if !matches!(cap, Json::Obj(_)) {
                        errors.push(format!("{} のトップレベルは JSON オブジェクトである必要があります", cap_rel));
                    } else {
                        // identifier check
                        let id_ok = match cap.get("identifier") {
                            Some(Json::Str(s)) if s == "wdio" => true,
                            _ => false,
                        };
                        if !id_ok {
                            let got = cap.get("identifier");
                            let got_str = match got {
                                Some(Json::Str(s)) => s.clone(),
                                _ => "None".to_string(),
                            };
                            errors.push(format!("{} の identifier は wdio 固定です: {:?}", cap_rel, got_str));
                        }
                        // permissions
                        match cap.get("permissions") {
                            Some(Json::Arr(arr)) => {
                                let all_str = arr.iter().all(|x| matches!(x, Json::Str(_)));
                                if !all_str {
                                    errors.push(format!("{} の permissions は文字列配列である必要があります", cap_rel));
                                } else {
                                    let perms: Vec<&str> = arr.iter().filter_map(|x| match x { Json::Str(s) => Some(s.as_str()), _ => None }).collect();
                                    if !perms.contains(&"wdio:default") || !perms.contains(&"wdio-webdriver:default") {
                                        errors.push(format!("{} に WDIO 用 permission がありません", cap_rel));
                                    }
                                    if !perms.contains(&"core:default") {
                                        errors.push(format!("{} に core:default がありません", cap_rel));
                                    }
                                }
                            }
                            _ => {
                                errors.push(format!("{} の permissions は文字列配列である必要があります", cap_rel));
                            }
                        }
                        // conf_text markers
                        if let Some(ct) = &conf_text {
                            for marker in ["wdio:default", "wdio-webdriver:default"] {
                                if ct.contains(marker) {
                                    errors.push(format!("{} に test 用 permission {} が混入しています", conf_rel, marker));
                                }
                            }
                        }
                    }
                }
                Err(e) => {
                    errors.push(format!("{} の JSON パースに失敗しました: {}", cap_rel, e));
                }
            }
        }
        None => {
            errors.push(format!("{} を読み込めません: (io error)", cap_rel));
        }
    }

    if !errors.is_empty() {
        for e in &errors {
            eprintln!("ERROR: {}", e);
        }
        return ExitCode::from(1);
    }

    println!(
        "OK: tauri.conf.json に plugins / scope / allowedPaths はなく、\
         log / dialog の初期化は維持され、未使用 plugin の再混入はありません。\
         wdio capability は test 用ファイルに閉じられています"
    );
    ExitCode::SUCCESS
}
