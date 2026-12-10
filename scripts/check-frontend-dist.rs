#!/usr/bin/env rust-script
#![forbid(unsafe_code)]

// desktop/tauri.conf.json の build.frontendDist が想定の web/dist を指し、
// 生成物（index.html / *_bg.wasm / *.js）が揃っていることを静的に検査する（fail-closed）。
// 第 1 引数で検査対象の repo root を差し替えられる（負向 test 用）。
//
// 元スクリプト: check-frontend-dist.sh

use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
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

// Python の Path.resolve()/readlink -m 相当。存在する最長の祖先を canonicalize し、
// 残りの成分は字句的に正規化する（存在しないパスでも絶対パスを返す）。
fn resolve_path(path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("/"))
            .join(path)
    };
    let mut existing = absolute.clone();
    let mut rest: Vec<OsString> = Vec::new();
    loop {
        match fs::canonicalize(&existing) {
            Ok(canonical) => {
                let mut resolved = canonical;
                for component in rest.iter().rev() {
                    if component == ".." {
                        resolved.pop();
                    } else if component != "." {
                        resolved.push(component);
                    }
                }
                return resolved;
            }
            Err(_) => match existing.file_name() {
                Some(name) => {
                    rest.push(name.to_os_string());
                    existing.pop();
                }
                None => break,
            },
        }
    }
    lexical_normalize(&absolute)
}

fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::RootDir => out.push("/"),
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(part) => out.push(part),
            Component::Prefix(prefix) => out.push(prefix.as_os_str()),
        }
    }
    out
}

fn relative_to(path: &Path, root: &Path) -> String {
    match path.strip_prefix(root) {
        Ok(relative) => relative.display().to_string(),
        Err(_) => path.display().to_string(),
    }
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    haystack.windows(needle.len()).any(|window| window == needle)
}

// Python の glob `*<suffix>` + is_file() 相当（先頭ドットの名前は対象外）。
fn files_with_suffix(dir: &Path, suffix: &str) -> Vec<PathBuf> {
    let mut files = Vec::new();
    if let Ok(read_dir) = fs::read_dir(dir) {
        for entry in read_dir.flatten() {
            let path = entry.path();
            let hidden = path
                .file_name()
                .map(|name| name.to_string_lossy().starts_with('.'))
                .unwrap_or(false);
            if hidden || !path.is_file() {
                continue;
            }
            if path
                .file_name()
                .map(|name| name.to_string_lossy().ends_with(suffix))
                .unwrap_or(false)
            {
                files.push(path);
            }
        }
    }
    files
}

// バイナリをチャンク読みし、チャンク境界をまたぐ一致も見逃さない。
fn file_contains(path: &Path, needle: &[u8]) -> std::io::Result<bool> {
    let mut file = fs::File::open(path)?;
    let mut buffer = vec![0u8; 1 << 20];
    let mut tail: Vec<u8> = Vec::new();
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            return Ok(false);
        }
        let mut window = Vec::with_capacity(tail.len() + read);
        window.extend_from_slice(&tail);
        window.extend_from_slice(&buffer[..read]);
        if contains(&window, needle) {
            return Ok(true);
        }
        let keep = needle.len().saturating_sub(1);
        let start = window.len().saturating_sub(keep);
        tail = window[start..].to_vec();
    }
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
    let root = resolve_path(&root);

    let mut errors: Vec<String> = Vec::new();
    let conf_rel = "desktop/tauri.conf.json";
    let expected_rel = "web/dist";
    let conf_path = root.join(conf_rel);

    let mut conf: Option<Json> = None;
    match fs::read_to_string(&conf_path) {
        Err(err) => errors.push(format!(
            "{} の読み込み/パースに失敗しました: {}",
            conf_rel, err
        )),
        Ok(text) => match parse_json(&text) {
            Err(err) => errors.push(format!(
                "{} の読み込み/パースに失敗しました: {}",
                conf_rel, err
            )),
            Ok(value) => conf = Some(value),
        },
    }

    let mut frontend_dist_entries: Vec<String> = Vec::new();
    if let Some(conf) = &conf {
        if !matches!(conf, Json::Obj(_)) {
            errors.push(format!(
                "{} のトップレベルは JSON オブジェクトである必要があります",
                conf_rel
            ));
        } else {
            match conf.get("build") {
                Some(build @ Json::Obj(_)) => match build.get("frontendDist") {
                    None | Some(Json::Null) => {
                        errors.push(format!("{} に build.frontendDist がありません", conf_rel));
                    }
                    Some(Json::Str(entry)) => frontend_dist_entries.push(entry.clone()),
                    Some(frontend_dist @ Json::Arr(items)) if !items.is_empty() => {
                        let all_valid = items.iter().all(
                            |entry| matches!(entry, Json::Str(text) if !text.is_empty()),
                        );
                        if all_valid {
                            frontend_dist_entries = items
                                .iter()
                                .filter_map(|entry| match entry {
                                    Json::Str(text) => Some(text.clone()),
                                    _ => None,
                                })
                                .collect();
                        } else {
                            errors.push(format!(
                                "{} の build.frontendDist 配列に空/非文字列要素があります: {}",
                                conf_rel,
                                json_repr(frontend_dist)
                            ));
                        }
                    }
                    Some(frontend_dist) => errors.push(format!(
                        "{} の build.frontendDist は文字列（または非空の文字列配列）である必要があります: {}",
                        conf_rel,
                        json_repr(frontend_dist)
                    )),
                },
                _ => errors.push(format!("{} に build オブジェクトがありません", conf_rel)),
            }
        }
    }

    // 相対パスは desktop/tauri.conf.json を基準に解決し、想定先と厳密に照合する。
    let expected = resolve_path(&root.join(expected_rel));
    let conf_parent = conf_path.parent().unwrap_or_else(|| Path::new("."));
    for entry in &frontend_dist_entries {
        let resolved = resolve_path(&conf_parent.join(entry));
        if resolved != expected {
            errors.push(format!(
                "{} の build.frontendDist={} は想定の {} を指していません (resolved={}, expected={})",
                conf_rel,
                py_repr_str(entry),
                expected_rel,
                resolved.display(),
                expected.display()
            ));
        }
    }

    // 生成物の存在検査（欠落時は fail-closed）。
    if !expected.is_dir() {
        errors.push(format!(
            "{} がディレクトリではありません: {}",
            expected_rel,
            expected.display()
        ));
    } else {
        if !expected.join("index.html").is_file() {
            errors.push(format!("{}/index.html がありません", expected_rel));
        }

        let wasm_files = files_with_suffix(&expected, "_bg.wasm");
        if wasm_files.is_empty() {
            errors.push(format!("{}/*_bg.wasm がありません", expected_rel));
        }

        let js_files = files_with_suffix(&expected, ".js");
        if js_files.is_empty() {
            errors.push(format!("{}/*.js がありません", expected_rel));
        }

        // 開発ホストの絶対パス混入を検査する。
        let home = env::var_os("HOME")
            .map(|value| value.to_string_lossy().into_owned())
            .unwrap_or_default();
        let home = home.trim_end_matches('/');
        if home.is_empty() {
            errors.push("HOME が空のため開発ホストのパス検査を実行できません".to_string());
        } else {
            let needle = format!("{}/", home);
            for path in wasm_files.iter().chain(js_files.iter()) {
                match file_contains(path, needle.as_bytes()) {
                    Ok(true) => errors.push(format!(
                        "{} に開発ホストの絶対パスが含まれています",
                        relative_to(path, &root)
                    )),
                    Ok(false) => {}
                    Err(err) => errors.push(format!(
                        "{} のパス検査に失敗しました: {}",
                        relative_to(path, &root),
                        err
                    )),
                }
            }
        }
    }

    if !errors.is_empty() {
        for error in &errors {
            eprintln!("ERROR: {}", error);
        }
        return ExitCode::from(1);
    }

    println!(
        "OK: frontendDist は {} を指し、index.html / wasm / JS グルーが存在します",
        expected_rel
    );
    ExitCode::SUCCESS
}
