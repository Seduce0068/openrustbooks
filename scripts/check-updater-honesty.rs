#!/usr/bin/env rust-script
#![forbid(unsafe_code)]

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

// ---------- minimal JSON parser (same as sibling scripts) ----------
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

fn main() -> ExitCode {
    let args: Vec<String> = env::args().collect();
    let root = repo_root();
    let root = if args.len() > 1 {
        PathBuf::from(&args[1])
    } else {
        root
    };

    if !root.is_dir() {
        eprintln!("ERROR: repo root がディレクトリではありません: {}", root.display());
        return ExitCode::from(1);
    }

    let mut errors: Vec<String> = Vec::new();

    // --- desktop/src/main.rs ---
    let main_path = root.join("desktop/src/main.rs");
    if let Some(main_rs) = read_text(&main_path) {
        let init = "tauri_plugin_updater::Builder::new().build()";
        if main_rs.contains(init) {
            errors.push(format!(
                "desktop/src/main.rs に {} が残っています（updater は未配線のため登録禁止）",
                init
            ));
        }
        // patterns: UpdaterExt::check, \.check_updates?\s*\(, \.check\s*\(
        if main_rs.contains("UpdaterExt::check") {
            errors.push("desktop/src/main.rs に更新チェック呼び出しがあります (pattern=UpdaterExt::check)".to_string());
        }
        // \.check_updates?\s*\(  -> check_update( or check_updates(
        for needle in ["check_update(", "check_updates("] {
            if main_rs.contains(needle) {
                errors.push(format!(
                    "desktop/src/main.rs に更新チェック呼び出しがあります (pattern=\\.check_updates?\\s*\\()"
                ));
            }
        }
        // \.check\s*\(  -> .check(
        // crude: search for ".check(" 
        if main_rs.contains(".check(") {
            errors.push("desktop/src/main.rs に更新チェック呼び出しがあります (pattern=\\.check\\s*\\()".to_string());
        }
    } else {
        errors.push(format!("desktop/src/main.rs を読み込めません"));
    }

    // --- desktop/tauri.conf.json ---
    let conf_path = root.join("desktop/tauri.conf.json");
    let conf_text = read_text(&conf_path);
    if let Some(text) = &conf_text {
        match parse_json(text) {
            Ok(conf) => {
                let plugins = conf.get("plugins");
                let updater = plugins.and_then(|p| p.get("updater"));
                if let Some(u) = updater {
                    if let Some(obj) = Some(u) {
                        // check if dict
                        if let Json::Obj(_) = obj {
                            for key in ["pubkey", "endpoints"] {
                                if obj.get(key).is_some() {
                                    errors.push(format!(
                                        "desktop/tauri.conf.json に plugins.updater.{} が存在します",
                                        key
                                    ));
                                }
                            }
                        } else {
                            errors.push("desktop/tauri.conf.json の plugins.updater が辞書型ではありません".to_string());
                        }
                    }
                }
            }
            Err(e) => {
                errors.push(format!("desktop/tauri.conf.json の JSON パースに失敗しました: {}", e));
            }
        }
    } else {
        errors.push("desktop/tauri.conf.json を読み込めません".to_string());
    }

    // --- web/src/*.rs ---
    let web_label = "web/src/*.rs";
    if let Some(web_rs) = read_web_sources(&root, &mut errors) {
        if !web_rs.contains("アプリ内自動更新は未実装") {
            errors.push(format!(
                "{} に固定文言『アプリ内自動更新は未実装』がありません",
                web_label
            ));
        }
        if web_rs.contains(r#"id="settings-check-updates""#) {
            errors.push(format!(
                r#"{} に editable な id="settings-check-updates" が存在します"#,
                web_label
            ));
        }
        // plugin の初期化のみ (with optional の / whitespace)
        // crude regex-ish: search for "plugin" then optional の/whitespace then "初期化のみ"
        if contains_pattern(&web_rs, "plugin", "初期化のみ") {
            errors.push(format!(
                "{} に陳腐化した updater コメント『plugin 初期化のみ』があります（実事実は plugin 未登録）",
                web_label
            ));
        }
        if !contains_plugin_unregistered(&web_rs) {
            errors.push(format!(
                "{} に updater の実事実コメント『plugin 未登録』がありません",
                web_label
            ));
        }
    }

    // --- desktop/src/commands/config.rs ---
    let config_path = root.join("desktop/src/commands/config.rs");
    let config_dir = root.join("desktop/src/commands/config");
    let config_rs = if config_path.is_file() {
        read_text(&config_path)
    } else if config_dir.is_dir() {
        let mut paths = Vec::new();
        if collect_rs_files(&config_dir, &mut paths).is_ok() && !paths.is_empty() {
            paths.sort();
            let mut chunks = Vec::new();
            for path in paths {
                if let Some(text) = read_text(&path) {
                    chunks.push(text);
                }
            }
            Some(chunks.join("\n"))
        } else {
            None
        }
    } else {
        None
    };
    if let Some(config_rs) = config_rs {
        let restore = "merged.general.check_updates = current.general.check_updates;";
        if !config_rs.contains(restore) {
            errors.push("desktop/src/commands/config.rs に check_updates の現在値復元がありません".to_string());
        }
        let test_name = "fn merge_secrets_preserves_check_updates_value()";
        if !config_rs.contains(test_name) {
            errors.push(format!(
                "desktop/src/commands/config.rs に {} の単体 test がありません",
                test_name
            ));
        }
    } else {
        errors.push("desktop/src/commands/config.rs を読み込めません".to_string());
    }

    if !errors.is_empty() {
        for e in &errors {
            eprintln!("ERROR: {}", e);
        }
        return ExitCode::from(1);
    }

    println!("OK: updater は未配線のまま、固定表示と check_updates 現在値復元を確認");
    ExitCode::SUCCESS
}

fn contains_pattern(text: &str, _a: &str, _b: &str) -> bool {
    // crude: if text contains "plugin" and "初期化のみ" anywhere
    text.contains("plugin") && text.contains("初期化のみ")
}


fn contains_plugin_unregistered(text: &str) -> bool {
    if !text.contains("plugin") || !text.contains("未登録") {
        return false;
    }
    let mut search_from = 0usize;
    while let Some(rel) = text[search_from..].find("plugin") {
        let idx = search_from + rel;
        let end = (idx + 40).min(text.len());
        if text[idx..end].contains("未登録") {
            return true;
        }
        search_from = idx + "plugin".len();
        if search_from >= text.len() {
            break;
        }
    }
    false
}
