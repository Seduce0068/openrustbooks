#!/usr/bin/env rust-script
#![forbid(unsafe_code)]

// web 側ソースが呼び出す設定 command 4 種（get_config / update_config_patch /
// set_openai_api_key / clear_secrets）+ ファイル一覧 read_directory
// + document command 3 種（open_document / get_document_content / save_document）に
// 限定する静的ゲート（fail-closed）。これはソース検査であり、runtime の capability / ACL ではない。
// 第 1 引数で検査対象の repo root を差し替えられる（負向 test 用）。
//
// 元スクリプト: check-capability-scope.sh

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

const ALLOWED_COMMANDS: [&str; 8] = [
    "get_config",
    "update_config_patch",
    "set_openai_api_key",
    "clear_secrets",
    "read_directory",
    "open_document",
    "get_document_content",
    "save_document",
];
const CONFIG_COMMANDS: [&str; 4] = [
    "get_config",
    "update_config_patch",
    "set_openai_api_key",
    "clear_secrets",
];
const DOCUMENT_COMMANDS: [&str; 3] = ["open_document", "get_document_content", "save_document"];

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn starts_with_chars(chars: &[char], pos: usize, prefix: &str) -> bool {
    let prefix: Vec<char> = prefix.chars().collect();
    pos + prefix.len() <= chars.len() && chars[pos..pos + prefix.len()] == prefix[..]
}

fn join_sorted<'a>(values: impl Iterator<Item = &'a str>) -> String {
    let mut sorted: Vec<&str> = values.collect();
    sorted.sort_unstable();
    sorted.join(", ")
}

// `\binvoke(?:_update)?\s*\(\s*"([^"]*)"` の findall 相当。
fn find_invoke_commands(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut found = Vec::new();
    let mut i = 0usize;
    while i < chars.len() {
        if starts_with_chars(&chars, i, "invoke") && (i == 0 || !is_word_char(chars[i - 1])) {
            let mut j = i + "invoke".len();
            if starts_with_chars(&chars, j, "_update") {
                j += "_update".len();
            }
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            if j < chars.len() && chars[j] == '(' {
                j += 1;
                while j < chars.len() && chars[j].is_whitespace() {
                    j += 1;
                }
                if j < chars.len() && chars[j] == '"' {
                    let start = j + 1;
                    let mut end = start;
                    while end < chars.len() && chars[end] != '"' {
                        end += 1;
                    }
                    if end < chars.len() {
                        found.push(chars[start..end].iter().collect());
                        i = end + 1;
                        continue;
                    }
                }
            }
        }
        i += 1;
    }
    found
}

fn contains_word(text: &str, word: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    let word_chars: Vec<char> = word.chars().collect();
    let mut i = 0usize;
    while i + word_chars.len() <= chars.len() {
        if chars[i..i + word_chars.len()] == word_chars[..]
            && (i == 0 || !is_word_char(chars[i - 1]))
            && (i + word_chars.len() == chars.len() || !is_word_char(chars[i + word_chars.len()]))
        {
            return true;
        }
        i += 1;
    }
    false
}

// `\.check_updates?\s*\(`
fn contains_dot_update_call(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == '.' && starts_with_chars(&chars, i + 1, "check_update") {
            let mut j = i + 1 + "check_update".len();
            if j < chars.len() && chars[j] == 's' {
                j += 1;
            }
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            if j < chars.len() && chars[j] == '(' {
                return true;
            }
        }
        i += 1;
    }
    false
}

// `\.check\s*\(`
fn contains_dot_check_call(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == '.' && starts_with_chars(&chars, i + 1, "check") {
            let mut j = i + 1 + "check".len();
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            if j < chars.len() && chars[j] == '(' {
                return true;
            }
        }
        i += 1;
    }
    false
}

// `generate_handler!\s*\[(.*?)\]`（DOTALL、非貪欲）相当。括弧内を返す。
fn extract_handler_list(text: &str) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        if starts_with_chars(&chars, i, "generate_handler!") {
            let mut j = i + "generate_handler!".len();
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            if j < chars.len() && chars[j] == '[' {
                let start = j + 1;
                let mut end = start;
                while end < chars.len() && chars[end] != ']' {
                    end += 1;
                }
                if end < chars.len() {
                    return Some(chars[start..end].iter().collect());
                }
            }
        }
        i += 1;
    }
    None
}

// `commands::config::([A-Za-z0-9_]+)` の findall 相当（集合）。
fn find_registered(text: &str, prefix: &str) -> BTreeSet<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut registered = BTreeSet::new();
    let mut i = 0usize;
    while i < chars.len() {
        if starts_with_chars(&chars, i, prefix) {
            let mut j = i + prefix.len();
            let start = j;
            while j < chars.len() && (chars[j].is_ascii_alphanumeric() || chars[j] == '_') {
                j += 1;
            }
            if j > start {
                registered.insert(chars[start..j].iter().collect());
                i = j;
                continue;
            }
        }
        i += 1;
    }
    registered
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
    let web_label = "web/src/*.rs";
    let main_rel = "desktop/src/main.rs";

    // --- web/src/*.rs: 設定画面の IPC 呼び出し ---
    match read_web_sources(&root, &mut errors) {
        None => {}
        Some(web_rs) => {
            let found: BTreeSet<String> = find_invoke_commands(&web_rs).into_iter().collect();
            if found.is_empty() {
                errors.push(format!(
                    "{} に設定画面用の invoke 呼び出しが見つかりません (期待: {})",
                    web_label,
                    join_sorted(ALLOWED_COMMANDS.iter().copied())
                ));
            }
            let allowed: BTreeSet<&str> = ALLOWED_COMMANDS.iter().copied().collect();
            let missing: BTreeSet<&str> = allowed
                .iter()
                .copied()
                .filter(|name| !found.contains(*name))
                .collect();
            if !missing.is_empty() {
                errors.push(format!(
                    "{} に許可 command の呼び出しがありません: {}",
                    web_label,
                    join_sorted(missing.iter().copied())
                ));
            }
            let extra: BTreeSet<&str> = found
                .iter()
                .map(String::as_str)
                .filter(|name| !allowed.contains(name))
                .collect();
            if !extra.is_empty() {
                errors.push(format!(
                    "{} に許可されていない command 呼び出しがあります: {}",
                    web_label,
                    join_sorted(extra.iter().copied())
                ));
            }

            if web_rs.contains("plugin:") {
                errors.push(format!(
                    "{} に plugin: 参照（Tauri plugin invoke）が存在します",
                    web_label
                ));
            }

            let updater_patterns: [(&str, &str, fn(&str) -> bool); 5] = [
                ("UpdaterExt::check", r"UpdaterExt::check", |text| {
                    text.contains("UpdaterExt::check")
                }),
                ("checkUpdates", r"\bcheckUpdates\b", |text| {
                    contains_word(text, "checkUpdates")
                }),
                ("check_update", r"\bcheck_update\b", |text| {
                    contains_word(text, "check_update")
                }),
                (".check_update(s)(", r"\.check_updates?\s*\(", contains_dot_update_call),
                (".check(", r"\.check\s*\(", contains_dot_check_call),
            ];
            for (label, pattern, matcher) in updater_patterns {
                if matcher(&web_rs) {
                    errors.push(format!(
                        "{} に更新チェック呼び出しがあります ({}, pattern={})",
                        web_label,
                        label,
                        py_repr_str(pattern)
                    ));
                }
            }
        }
    }

    // --- desktop/src/lib.rs（本体）と main.rs（薄いラッパ）: invoke_handler の登録検査（ADR-0365） ---
    let entry_result = fs::read_to_string(root.join("desktop/src/lib.rs"))
        .or_else(|_| fs::read_to_string(root.join(main_rel)));
    match entry_result {
        Err(err) => errors.push(format!("desktop/src/lib.rs または {} を読み込めません: {}", main_rel, err)),
        Ok(main_rs) => match extract_handler_list(&main_rs) {
            None => errors.push(
                "desktop/src/main.rs から generate_handler! の登録一覧を抽出できません".to_string(),
            ),
            Some(handler) => {
                let registered = find_registered(&handler, "commands::config::");
                let fs_registered = find_registered(&handler, "commands::fs::");
                let document_registered = find_registered(&handler, "commands::document::");

                let missing: Vec<&str> = CONFIG_COMMANDS
                    .iter()
                    .copied()
                    .filter(|name| !registered.contains(*name))
                    .collect();
                if !missing.is_empty() {
                    errors.push(format!(
                        "desktop/src/main.rs の invoke_handler に設定画面用 command の登録がありません: {}",
                        join_sorted(missing.into_iter())
                    ));
                }
                if !fs_registered.contains("read_directory") {
                    errors.push(
                        "desktop/src/main.rs の invoke_handler にファイル一覧 command の登録がありません: read_directory (commands::fs::)"
                            .to_string(),
                    );
                }
                let missing_document: Vec<&str> = DOCUMENT_COMMANDS
                    .iter()
                    .copied()
                    .filter(|name| !document_registered.contains(*name))
                    .collect();
                if !missing_document.is_empty() {
                    errors.push(format!(
                        "desktop/src/main.rs の invoke_handler に document command の登録がありません: {} (commands::document::)",
                        join_sorted(missing_document.into_iter())
                    ));
                }
            }
        },
    }

    if !errors.is_empty() {
        for error in &errors {
            eprintln!("ERROR: {}", error);
        }
        return ExitCode::from(1);
    }

    println!(
        "OK: web 側ソースの設定 command 4 種 + ファイル一覧 read_directory + document command 3 種の呼び出しは \
         get_config / update_config_patch / set_openai_api_key / clear_secrets / read_directory / open_document / \
         get_document_content / save_document に限定されています（source inspection のみ。実 WebView は \
         invoke_handler 登録全 command へ到達可能）"
    );
    ExitCode::SUCCESS
}
