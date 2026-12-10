#!/usr/bin/env rust-script
#![forbid(unsafe_code)]

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, ExitCode};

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
    *pos += 1; // [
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
    *pos += 1; // {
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
    fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }
    fn is_obj(&self) -> bool {
        matches!(self, Json::Obj(_))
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

fn main() -> ExitCode {
    let args: Vec<String> = env::args().collect();
    let root = repo_root();
    let file = if args.len() > 1 {
        PathBuf::from(&args[1])
    } else {
        root.join("desktop/tauri.conf.json")
    };

    if !file.is_file() {
        eprintln!("ERROR: {} が見つかりません", file.display());
        return ExitCode::from(1);
    }

    // cargo metadata
    let metadata_output = Command::new("cargo")
        .arg("metadata")
        .arg("--no-deps")
        .arg("--locked")
        .arg("--format-version")
        .arg("1")
        .current_dir(&root)
        .output();
    let metadata_raw = match metadata_output {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).to_string(),
        _ => {
            eprintln!("ERROR: cargo metadata の実行に失敗しました");
            return ExitCode::from(1);
        }
    };

    // parse conf
    let conf_text = match fs::read_to_string(&file) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("ERROR: {} の読み込みに失敗しました: {}", file.display(), e);
            return ExitCode::from(1);
        }
    };

    let conf = match parse_json(&conf_text) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("ERROR: {} の JSON パースに失敗しました: {}", file.display(), e);
            return ExitCode::from(1);
        }
    };

    if !conf.is_obj() {
        eprintln!("ERROR: {} のトップレベルは JSON オブジェクトである必要があります", file.display());
        return ExitCode::from(1);
    }

    if conf.get("version").is_some() {
        let v = conf.get("version").unwrap();
        eprintln!(
            "ERROR: {} にトップレベル version キーが存在します（Cargo 単一情報源の違反）: {:?}",
            file.display(),
            v
        );
        return ExitCode::from(1);
    }

    let metadata = match parse_json(&metadata_raw) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("ERROR: cargo metadata の JSON パースに失敗しました: {}", e);
            return ExitCode::from(1);
        }
    };

    let packages = match metadata.get("packages") {
        Some(Json::Arr(arr)) => arr,
        _ => {
            eprintln!("ERROR: cargo metadata に packages がありません");
            return ExitCode::from(1);
        }
    };

    let mut desktop_versions: Vec<String> = Vec::new();
    for p in packages {
        if let Some(obj) = Some(p) {
            if let (Some(name), Some(version)) = (obj.get("name"), obj.get("version")) {
                if name.as_str() == Some("openrustbooks-desktop") {
                    if let Some(v) = version.as_str() {
                        desktop_versions.push(v.to_string());
                    }
                }
            }
        }
    }

    if desktop_versions.len() != 1 {
        eprintln!("ERROR: Cargo workspace から openrustbooks-desktop のバージョンを取得できませんでした");
        return ExitCode::from(1);
    }

    println!(
        "OK: {} は version を省略（Cargo workspace version = {} にフォールバック）",
        file.display(),
        desktop_versions[0]
    );
    ExitCode::SUCCESS
}
