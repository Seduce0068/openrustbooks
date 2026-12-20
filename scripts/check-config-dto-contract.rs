#!/usr/bin/env rust-script
#![forbid(unsafe_code)]

// Config DTO の desktop / web 契約を静的に検証する（fail-closed）。
//
// desktop/src/commands/config.rs と web/src/*.rs から struct のフィールド名集合
// （pub / private の別を問わず）を抽出し、PEER 対応する struct 同士で完全一致を検査する。
// 未知フィールド・欠落フィールド・struct 名の消失・重複定義は失敗。
// 第 1 引数で repo root を差し替えられる（負向 test 用）。
//
// 元スクリプト: check-config-dto-contract.sh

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

fn starts_with_chars(chars: &[char], pos: usize, prefix: &str) -> bool {
    let prefix: Vec<char> = prefix.chars().collect();
    pos + prefix.len() <= chars.len() && chars[pos..pos + prefix.len()] == prefix[..]
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

// `(?:pub(?:\s*\([^)]*\))?\s+)?` に一致する場合、その終端位置を返す。
fn parse_pub_prefix(chars: &[char], start: usize) -> Option<usize> {
    if !starts_with_chars(chars, start, "pub") {
        return None;
    }
    let mut after_group = start + 3;
    let mut probe = after_group;
    while probe < chars.len() && chars[probe].is_whitespace() {
        probe += 1;
    }
    if probe < chars.len() && chars[probe] == '(' {
        let mut close = probe + 1;
        while close < chars.len() && chars[close] != ')' {
            close += 1;
        }
        if close < chars.len() {
            after_group = close + 1;
        }
    }
    let mut end = after_group;
    while end < chars.len() && chars[end].is_whitespace() {
        end += 1;
    }
    if end > after_group {
        Some(end)
    } else {
        None
    }
}

// `^\s*(?:pub(?:\s*\([^)]*\))?\s+)?(?:unsafe\s+)?struct\s+([A-Za-z_][A-Za-z0-9_]*)\b`
fn match_struct_line(line: &str) -> Option<String> {
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0usize;
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    if let Some(next) = parse_pub_prefix(&chars, i) {
        i = next;
    }
    if starts_with_chars(&chars, i, "unsafe") {
        let mut j = i + "unsafe".len();
        while j < chars.len() && chars[j].is_whitespace() {
            j += 1;
        }
        if j > i + "unsafe".len() {
            i = j;
        }
    }
    if !starts_with_chars(&chars, i, "struct") {
        return None;
    }
    let mut j = i + "struct".len();
    let ws_start = j;
    while j < chars.len() && chars[j].is_whitespace() {
        j += 1;
    }
    if j == ws_start || j >= chars.len() {
        return None;
    }
    if !(chars[j].is_ascii_alphabetic() || chars[j] == '_') {
        return None;
    }
    let name_start = j;
    j += 1;
    while j < chars.len() && (chars[j].is_ascii_alphanumeric() || chars[j] == '_') {
        j += 1;
    }
    if j < chars.len() && is_word_char(chars[j]) {
        return None;
    }
    Some(chars[name_start..j].iter().collect())
}

// `^\s*(?:pub(?:\s*\([^)]*\))?\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*:\s*.+[,;]\s*$`
fn match_field_line(line: &str) -> Option<String> {
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0usize;
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    if let Some(next) = parse_pub_prefix(&chars, i) {
        i = next;
    }
    if i >= chars.len() || !(chars[i].is_ascii_alphabetic() || chars[i] == '_') {
        return None;
    }
    let name_start = i;
    i += 1;
    while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
        i += 1;
    }
    let name: String = chars[name_start..i].iter().collect();
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    if i >= chars.len() || chars[i] != ':' {
        return None;
    }
    i += 1;
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    let mut end = chars.len();
    while end > i && chars[end - 1].is_whitespace() {
        end -= 1;
    }
    if end <= i + 1 {
        return None;
    }
    let last = chars[end - 1];
    if last != ',' && last != ';' {
        return None;
    }
    Some(name)
}

fn parse_structs(
    text: &str,
    rel: &str,
    expected: &BTreeSet<String>,
    errors: &mut Vec<String>,
) -> Vec<(String, BTreeSet<String>)> {
    let lines: Vec<&str> = text.lines().collect();
    let mut found: Vec<(String, BTreeSet<String>)> = Vec::new();
    let mut i = 0usize;
    while i < lines.len() {
        let name = match match_struct_line(lines[i]) {
            Some(name) if expected.contains(&name) => name,
            _ => {
                i += 1;
                continue;
            }
        };

        let mut depth: i64 = 0;
        let mut opened_line: Option<usize> = None;
        let mut j = i;
        while j < lines.len() {
            // 行コメント（doc comment 含む）は波括弧の数えから除外する。
            let code = lines[j].split("//").next().unwrap_or("");
            if code.contains('{') && opened_line.is_none() {
                opened_line = Some(j);
            }
            depth += code.matches('{').count() as i64 - code.matches('}').count() as i64;
            if opened_line.is_some() && depth <= 0 {
                break;
            }
            j += 1;
        }
        let opened_line = match opened_line {
            Some(line) if j < lines.len() => line,
            _ => {
                errors.push(format!(
                    "{}: struct {} の本体を検出できません（tuple struct 等）",
                    rel, name
                ));
                i += 1;
                continue;
            }
        };

        let mut fields: BTreeSet<String> = BTreeSet::new();
        let mut in_attribute = false;
        for raw in &lines[opened_line + 1..j] {
            let stripped = raw.trim();
            if in_attribute {
                if stripped.contains(']') {
                    in_attribute = false;
                }
                continue;
            }
            if stripped.is_empty() || stripped.starts_with("//") {
                continue;
            }
            if stripped.starts_with('#') {
                if stripped.contains('[') && !stripped.contains(']') {
                    in_attribute = true;
                }
                continue;
            }
            match match_field_line(raw.split("//").next().unwrap_or("")) {
                Some(field) => {
                    fields.insert(field);
                }
                None => errors.push(format!(
                    "{}: struct {} の本体を解釈できません: {}",
                    rel, name, stripped
                )),
            }
        }

        if found.iter().any(|(existing, _)| *existing == name) {
            errors.push(format!("{}: struct {} が重複定義されています", rel, name));
        } else {
            found.push((name, fields));
        }
        i = j + 1;
    }
    found
}

#[derive(Clone, Copy)]
struct Rule {
    allowed: &'static [&'static str],
    required: &'static [&'static str],
}

struct Peer {
    desktop: &'static str,
    web: &'static str,
    desktop_rel: &'static str,
    one_sided: &'static [(&'static str, Rule)],
}

const WEB_RULE: Rule = Rule {
    allowed: &["web"],
    required: &["web"],
};
const DESKTOP_RULE: Rule = Rule {
    allowed: &["desktop"],
    required: &["desktop"],
};
const BOTH_RULE: Rule = Rule {
    allowed: &["desktop", "web"],
    required: &["web"],
};

// DTO から完全に除外したフィールド。allow-list に戻す片側例外は作らない。
const EXCLUDED_FROM_BOTH: [&str; 1] = ["prefer_local"];

fn peers() -> Vec<Peer> {
    vec![
        Peer {
            desktop: "ConfigView",
            web: "SettingsView",
            desktop_rel: "desktop/src/commands/config.rs",
            one_sided: &[("revision", BOTH_RULE)],
        },
        Peer {
            desktop: "ConfigPatch",
            web: "SettingsView",
            desktop_rel: "desktop/src/commands/config.rs",
            one_sided: &[("revision", WEB_RULE), ("expected", DESKTOP_RULE)],
        },
        Peer {
            desktop: "GeneralConfigView",
            web: "SettingsGeneralView",
            desktop_rel: "desktop/src/commands/config.rs",
            one_sided: &[],
        },
        Peer {
            desktop: "AiConfigView",
            web: "SettingsAiView",
            desktop_rel: "desktop/src/commands/config.rs",
            one_sided: &[],
        },
        Peer {
            desktop: "OpenAiConfigView",
            web: "SettingsOpenAiView",
            desktop_rel: "desktop/src/commands/config.rs",
            one_sided: &[],
        },
        Peer {
            desktop: "OllamaConfigView",
            web: "SettingsOllamaView",
            desktop_rel: "desktop/src/commands/config.rs",
            one_sided: &[],
        },
        Peer {
            desktop: "LintConfigView",
            web: "SettingsLintView",
            desktop_rel: "desktop/src/commands/config.rs",
            one_sided: &[],
        },
        Peer {
            desktop: "StorageConfigView",
            web: "StorageConfigView",
            desktop_rel: "desktop/src/commands/config.rs",
            one_sided: &[],
        },
        Peer {
            desktop: "EditorConfigView",
            web: "SettingsEditorView",
            desktop_rel: "desktop/src/commands/config.rs",
            one_sided: &[],
        },
        // desktop には ReaderConfigView が無いため core::ReaderConfig を PEER とする。
        Peer {
            desktop: "ReaderConfig",
            web: "SettingsReaderView",
            desktop_rel: "core/src/config.rs",
            one_sided: &[],
        },
        Peer {
            desktop: "LocalRootView",
            web: "LocalRootView",
            desktop_rel: "desktop/src/commands/config.rs",
            one_sided: &[],
        },
        Peer {
            desktop: "GoogleDriveConfigView",
            web: "GoogleDriveConfigView",
            desktop_rel: "desktop/src/commands/config.rs",
            one_sided: &[],
        },
    ]
}

fn fmt_list(values: &BTreeSet<String>) -> String {
    let rendered: Vec<String> = values
        .iter()
        .map(|value| format!("'{}'", value))
        .collect();
    format!("[{}]", rendered.join(", "))
}

fn fmt_list_or_none(values: &BTreeSet<String>) -> String {
    if values.is_empty() {
        "なし".to_string()
    } else {
        fmt_list(values)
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

    let mut errors: Vec<String> = Vec::new();
    const WEB: &str = "web/src/*.rs";

    let peers = peers();

    // expected_by_rel は Python の dict と同じ挿入順（WEB → DESKTOP → CORE）を保つ。
    let mut expected_by_rel: Vec<(String, BTreeSet<String>)> = Vec::new();
    for peer in &peers {
        for (rel, name) in [(WEB, peer.web), (peer.desktop_rel, peer.desktop)] {
            match expected_by_rel.iter_mut().find(|(existing, _)| existing == rel) {
                Some((_, names)) => {
                    names.insert(name.to_string());
                }
                None => {
                    let mut names = BTreeSet::new();
                    names.insert(name.to_string());
                    expected_by_rel.push((rel.to_string(), names));
                }
            }
        }
    }

    let mut sources: Vec<(String, Vec<(String, BTreeSet<String>)>)> = Vec::new();
    for (rel, expected) in &expected_by_rel {
        let parsed = if rel == WEB {
            match read_web_sources(&root, &mut errors) {
                Some(text) => parse_structs(&text, rel, expected, &mut errors),
                None => Vec::new(),
            }
        } else {
            let file_path = root.join(rel);
            let mod_dir = rel.strip_suffix(".rs").map(|stem| root.join(stem));
            if file_path.is_file() {
                match fs::read_to_string(&file_path) {
                    Ok(text) => parse_structs(&text, rel, expected, &mut errors),
                    Err(err) => {
                        errors.push(format!("{} を読み込めません: {}", rel, err));
                        Vec::new()
                    }
                }
            } else if let Some(dir) = mod_dir.filter(|dir| dir.is_dir()) {
                let mut paths = Vec::new();
                if let Err(err) = collect_rs_files(&dir, &mut paths) {
                    errors.push(format!("{} を読み込めません: {}", dir.display(), err));
                    Vec::new()
                } else {
                    paths.sort();
                    if paths.is_empty() {
                        errors.push(format!("{} 配下に .rs ファイルがありません", dir.display()));
                        Vec::new()
                    } else {
                        let mut chunks = Vec::new();
                        for path in paths {
                            match fs::read_to_string(&path) {
                                Ok(text) => chunks.push(text),
                                Err(err) => {
                                    let path_rel = path
                                        .strip_prefix(&root)
                                        .map(|p| p.display().to_string())
                                        .unwrap_or_else(|_| path.display().to_string());
                                    errors.push(format!("{} を読み込めません: {}", path_rel, err));
                                }
                            }
                        }
                        parse_structs(&chunks.join("\n"), rel, expected, &mut errors)
                    }
                }
            } else {
                errors.push(format!("{} を読み込めません: ファイルまたはモジュールディレクトリが存在しません", rel));
                Vec::new()
            }
        };
        sources.push((rel.clone(), parsed));
    }

    let lookup = |rel: &str, name: &str| -> Option<BTreeSet<String>> {
        sources
            .iter()
            .find(|(existing, _)| existing == rel)
            .and_then(|(_, structs)| structs.iter().find(|(existing, _)| existing == name))
            .map(|(_, fields)| fields.clone())
    };

    for peer in &peers {
        let desktop_fields = lookup(peer.desktop_rel, peer.desktop);
        let web_fields = lookup(WEB, peer.web);
        if desktop_fields.is_none() {
            errors.push(format!(
                "{}: struct {} が見つかりません（改名／削除）",
                peer.desktop_rel, peer.desktop
            ));
        }
        if web_fields.is_none() {
            errors.push(format!(
                "{}: struct {} が見つかりません（改名／削除）",
                WEB, peer.web
            ));
        }
        let (desktop_fields, web_fields) = match (desktop_fields, web_fields) {
            (Some(desktop), Some(web)) => (desktop, web),
            _ => continue,
        };
        let mut only_desktop = desktop_fields;
        let mut only_web = web_fields;

        for (field, rule) in peer.one_sided {
            for (side, present) in [
                ("desktop", only_desktop.contains(*field)),
                ("web", only_web.contains(*field)),
            ] {
                if present && !rule.allowed.contains(&side) {
                    errors.push(format!(
                        "{}:{} ↔ {}:{}: {} は {} 側に許されません（片側例外の範囲外）",
                        peer.desktop_rel, peer.desktop, WEB, peer.web, field, side
                    ));
                }
                if !present && rule.required.contains(&side) {
                    errors.push(format!(
                        "{}:{} ↔ {}:{}: {} が {} 側にありません（CAS 契約上必須）",
                        peer.desktop_rel, peer.desktop, WEB, peer.web, field, side
                    ));
                }
            }
            only_desktop.remove(*field);
            only_web.remove(*field);
        }

        // 死設定は desktop / web のどちらにも現れてはならない（片側例外なし）。
        for field in EXCLUDED_FROM_BOTH {
            for (side, present) in [
                ("desktop", only_desktop.contains(field)),
                ("web", only_web.contains(field)),
            ] {
                if present {
                    errors.push(format!(
                        "{}:{} ↔ {}:{}: {} は DTO 除外対象のため {} 側に現れてはいけません",
                        peer.desktop_rel, peer.desktop, WEB, peer.web, field, side
                    ));
                }
            }
            only_desktop.remove(field);
            only_web.remove(field);
        }

        let extra_desktop: BTreeSet<String> =
            only_desktop.difference(&only_web).cloned().collect();
        let extra_web: BTreeSet<String> = only_web.difference(&only_desktop).cloned().collect();
        if !extra_desktop.is_empty() || !extra_web.is_empty() {
            errors.push(format!(
                "{}:{} ↔ {}:{} のフィールド集合が不一致です（desktop のみ: {} / web のみ: {}）",
                peer.desktop_rel,
                peer.desktop,
                WEB,
                peer.web,
                fmt_list_or_none(&extra_desktop),
                fmt_list_or_none(&extra_web)
            ));
        }
    }

    if !errors.is_empty() {
        for error in &errors {
            eprintln!("ERROR: {}", error);
        }
        return ExitCode::from(1);
    }

    println!(
        "OK: Config DTO 契約 {} ペアのフィールド集合が完全一致（片側例外: revision / expected のみ明示的に許可）",
        peers.len()
    );
    ExitCode::SUCCESS
}
