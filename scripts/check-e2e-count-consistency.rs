#!/usr/bin/env rust-script
#![forbid(unsafe_code)]

// E2E 期待件数（Checker::new(N)）と ctx.check / ctx.equal 実数の一致を
// 静的に検査する（fail-closed）。単一情報源はコードのみ（ADR-0090）。
// documentation-operations.md の current 表記は頻出 drift 防止の補助検査に留め、
// drift 時はコード出典が正とする。todo.md の CI-H01 行は gate 条件に含めない。
// 第 1 引数で検査対象の repo root を差し替えられる（負向 test 用）。
//
// 対象は Rust 版 E2E（tools/verify-web-reader.rs とその include ファイル）。
// コメントと文字列リテラルを除外した Rust トークン列から呼び出しを検査する。

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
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

#[derive(Clone, Debug, PartialEq)]
enum TokenKind {
    Ident(String),
    Int(i128),
    Str(String),
    Punct(char),
}

#[derive(Clone, Debug)]
struct Token {
    kind: TokenKind,
    line: usize,
}

fn is_ident_start(ch: char) -> bool {
    ch == '_' || ch.is_alphabetic()
}

fn is_ident_continue(ch: char) -> bool {
    ch == '_' || ch.is_alphanumeric()
}

fn decode_escape(chars: &[char], pos: usize) -> (String, usize) {
    let ch = chars.get(pos).copied().unwrap_or('\0');
    match ch {
        'n' => ("\n".to_string(), pos + 1),
        'r' => ("\r".to_string(), pos + 1),
        't' => ("\t".to_string(), pos + 1),
        '0' => ("\0".to_string(), pos + 1),
        '\\' => ("\\".to_string(), pos + 1),
        '"' => ("\"".to_string(), pos + 1),
        '\'' => ("'".to_string(), pos + 1),
        'x' => {
            let hex: String = chars.iter().skip(pos + 1).take(2).collect();
            match u8::from_str_radix(&hex, 16) {
                Ok(value) => ((value as char).to_string(), pos + 3),
                Err(_) => ("x".to_string(), pos + 1),
            }
        }
        'u' if chars.get(pos + 1) == Some(&'{') => {
            let mut j = pos + 2;
            let mut hex = String::new();
            while j < chars.len() && chars[j] != '}' {
                hex.push(chars[j]);
                j += 1;
            }
            if j < chars.len() && chars[j] == '}' {
                match u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                    Some(value) => (value.to_string(), j + 1),
                    None => ("u".to_string(), pos + 1),
                }
            } else {
                ("u".to_string(), pos + 1)
            }
        }
        other => (other.to_string(), pos + 1),
    }
}

fn tokenize_rust(source: &str) -> Result<Vec<Token>, String> {
    let chars: Vec<char> = source.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0usize;
    let mut line = 1usize;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '\n' {
            line += 1;
            i += 1;
            continue;
        }
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        if ch == '/' && chars.get(i + 1) == Some(&'/') {
            i += 2;
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if ch == '/' && chars.get(i + 1) == Some(&'*') {
            i += 2;
            let mut depth = 1usize;
            while i < chars.len() && depth > 0 {
                if chars[i] == '\n' {
                    line += 1;
                    i += 1;
                } else if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
                    depth += 1;
                    i += 2;
                } else if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            if depth != 0 {
                return Err(format!("unterminated block comment (line {})", line));
            }
            continue;
        }
        // Rust の raw string（r"..." / r#"..."#、b/c 接頭辞付きも許可）
        if (ch == 'r' || ch == 'b' || ch == 'c')
            && chars.get(i + 1).is_some_and(|next| *next == '"' || *next == '#')
        {
            let mut j = i + 1;
            let mut hashes = 0usize;
            while j < chars.len() && chars[j] == '#' {
                hashes += 1;
                j += 1;
            }
            if hashes > 0 || chars.get(j) == Some(&'"') {
                if chars.get(j) != Some(&'"') {
                    // b# などの接頭辞単体は識別子として扱う
                    let start = i;
                    while i < chars.len() && is_ident_continue(chars[i]) {
                        i += 1;
                    }
                    let word: String = chars[start..i].iter().collect();
                    tokens.push(Token {
                        kind: TokenKind::Ident(word),
                        line,
                    });
                    continue;
                }
                let start_line = line;
                j += 1;
                let mut content = String::new();
                let mut closed = false;
                while j < chars.len() {
                    if chars[j] == '"' {
                        let mut k = j + 1;
                        let mut count = 0usize;
                        while k < chars.len() && chars[k] == '#' && count < hashes {
                            count += 1;
                            k += 1;
                        }
                        if count == hashes {
                            j = k;
                            closed = true;
                            break;
                        }
                    }
                    if chars[j] == '\n' {
                        line += 1;
                    }
                    content.push(chars[j]);
                    j += 1;
                }
                if !closed {
                    return Err(format!("unterminated raw string (line {})", start_line));
                }
                tokens.push(Token {
                    kind: TokenKind::Str(content),
                    line: start_line,
                });
                i = j;
                continue;
            }
        }
        if ch == '"' {
            let start_line = line;
            i += 1;
            let mut content = String::new();
            let mut terminated = false;
            while i < chars.len() {
                if chars[i] == '"' {
                    i += 1;
                    terminated = true;
                    break;
                }
                if chars[i] == '\n' {
                    line += 1;
                }
                if chars[i] == '\\' {
                    let (decoded, next) = decode_escape(&chars, i + 1);
                    content.push_str(&decoded);
                    i = next;
                } else {
                    content.push(chars[i]);
                    i += 1;
                }
            }
            if !terminated {
                return Err(format!("unterminated string literal (line {})", start_line));
            }
            tokens.push(Token {
                kind: TokenKind::Str(content),
                line: start_line,
            });
            continue;
        }
        if ch == '\'' {
            // char リテラル（'a' / '\n'）を消費し、ライフタイムは記号として扱う。
            if chars.get(i + 1) == Some(&'\\') {
                let (_, next) = decode_escape(&chars, i + 2);
                if chars.get(next) == Some(&'\'') {
                    i = next + 1;
                    continue;
                }
            } else if chars.get(i + 1).is_some() && chars.get(i + 2) == Some(&'\'') {
                i += 3;
                continue;
            }
            tokens.push(Token {
                kind: TokenKind::Punct('\''),
                line,
            });
            i += 1;
            continue;
        }
        if ch.is_ascii_digit() {
            let start = i;
            while i < chars.len()
                && (chars[i].is_ascii_alphanumeric() || chars[i] == '_')
            {
                i += 1;
            }
            let raw: String = chars[start..i].iter().collect();
            let cleaned: String = raw.chars().filter(|c| *c != '_').collect();
            let value = if let Some(rest) = cleaned.strip_prefix("0x") {
                i128::from_str_radix(rest, 16).ok()
            } else if let Some(rest) = cleaned.strip_prefix("0o") {
                i128::from_str_radix(rest, 8).ok()
            } else if let Some(rest) = cleaned.strip_prefix("0b") {
                i128::from_str_radix(rest, 2).ok()
            } else {
                cleaned.parse::<i128>().ok()
            };
            if let Some(value) = value {
                tokens.push(Token {
                    kind: TokenKind::Int(value),
                    line,
                });
            } else {
                // 浮動小数点数などは対象外のトークンとして読み飛ばす。
                let value = cleaned.parse::<f64>().unwrap_or(0.0) as i128;
                tokens.push(Token {
                    kind: TokenKind::Int(value),
                    line,
                });
            }
            continue;
        }
        if is_ident_start(ch) {
            let start = i;
            while i < chars.len() && is_ident_continue(chars[i]) {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            tokens.push(Token {
                kind: TokenKind::Ident(word),
                line,
            });
            continue;
        }
        tokens.push(Token {
            kind: TokenKind::Punct(ch),
            line,
        });
        i += 1;
    }
    Ok(tokens)
}

fn bullet_block(lines: &[&str], index: usize) -> String {
    let mut block = vec![lines[index]];
    for line in &lines[index + 1..] {
        if line.starts_with("- ") || line.starts_with('#') {
            break;
        }
        block.push(line);
    }
    block.join("\n")
}

// `current 値は\s*(\d+)\s*件` の search 相当。
fn search_current_count(text: &str) -> Option<i128> {
    let chars: Vec<char> = text.chars().collect();
    let needle: Vec<char> = "current 値は".chars().collect();
    let mut i = 0usize;
    while i + needle.len() <= chars.len() {
        if chars[i..i + needle.len()] != needle[..] {
            i += 1;
            continue;
        }
        let mut j = i + needle.len();
        while j < chars.len() && chars[j].is_whitespace() {
            j += 1;
        }
        let digits_start = j;
        while j < chars.len() && chars[j].is_ascii_digit() {
            j += 1;
        }
        if j == digits_start {
            i += 1;
            continue;
        }
        let digits: String = chars[digits_start..j].iter().collect();
        while j < chars.len() && chars[j].is_whitespace() {
            j += 1;
        }
        if j < chars.len() && chars[j] == '件' {
            return digits.parse::<i128>().ok();
        }
        i += 1;
    }
    None
}

fn rust_sources(root: &Path) -> Vec<(String, PathBuf)> {
    let mut sources = Vec::new();
    let entry_rel = "tools/verify-web-reader.rs";
    let entry = root.join(entry_rel);
    if entry.is_file() {
        sources.push((entry_rel.to_string(), entry));
    }
    let dir = root.join("tools/verify-web-reader");
    if dir.is_dir() {
        if let Ok(read_dir) = fs::read_dir(&dir) {
            let mut files: Vec<PathBuf> = read_dir
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file() && p.extension().is_some_and(|e| e == "rs"))
                .collect();
            files.sort();
            for path in files {
                let rel = format!(
                    "tools/verify-web-reader/{}",
                    path.file_name().unwrap_or_default().to_string_lossy()
                );
                sources.push((rel, path));
            }
        }
    }
    sources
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
    let sources = rust_sources(&root);
    let entry_rel = "tools/verify-web-reader.rs";
    if !sources.iter().any(|(rel, _)| rel == entry_rel) {
        errors.push(format!(
            "期待件数の出典が見つかりません: {}",
            root.join(entry_rel).display()
        ));
    }

    let mut all_tokens: Vec<Token> = Vec::new();
    for (rel, path) in &sources {
        match fs::read_to_string(path) {
            Err(err) => errors.push(format!("{} を読み込めません: {}", rel, err)),
            Ok(source) => match tokenize_rust(&source) {
                Ok(tokens) => all_tokens.extend(tokens),
                Err(err) => errors.push(format!("{} の Rust パースに失敗しました: {}", rel, err)),
            },
        }
    }

    let mut expected: Option<i128> = None;
    let mut checker_new_calls = 0usize;
    let mut bad_checker = false;
    let mut index = 0usize;
    while index + 2 < all_tokens.len() {
        let is_checker_new = matches!(&all_tokens[index].kind, TokenKind::Ident(name) if name == "Checker")
            && all_tokens[index + 1].kind == TokenKind::Punct(':')
            && all_tokens.get(index + 2).is_some_and(|t| t.kind == TokenKind::Punct(':'))
            && all_tokens.get(index + 3).is_some_and(|t| matches!(&t.kind, TokenKind::Ident(name) if name == "new"))
            && all_tokens.get(index + 4).is_some_and(|t| t.kind == TokenKind::Punct('('));
        if is_checker_new {
            checker_new_calls += 1;
            match all_tokens.get(index + 5).map(|t| &t.kind) {
                Some(TokenKind::Int(value)) if *value > 0
                    && all_tokens.get(index + 6).is_some_and(|t| t.kind == TokenKind::Punct(')')) =>
                {
                    expected = Some(*value);
                }
                _ => bad_checker = true,
            }
            index += 5;
        } else {
            index += 1;
        }
    }
    if checker_new_calls != 1 {
        errors.push(format!(
            "Checker::new(...) の呼び出しは 1 件である必要があります（実際: {} 件）",
            checker_new_calls
        ));
    }
    if bad_checker {
        errors.push("Checker::new(...) は正の整数リテラルである必要があります".to_string());
    }

    let mut names: Vec<String> = Vec::new();
    let mut check_calls = 0usize;
    let mut i = 0usize;
    while i + 4 < all_tokens.len() {
        let is_ctx_call = matches!(&all_tokens[i].kind, TokenKind::Ident(name) if name == "ctx")
            && all_tokens[i + 1].kind == TokenKind::Punct('.')
            && matches!(&all_tokens[i + 2].kind, TokenKind::Ident(name) if matches!(name.as_str(), "check" | "check_simple" | "equal" | "equal_str"))
            && all_tokens[i + 3].kind == TokenKind::Punct('(');
        if is_ctx_call {
            check_calls += 1;
            let line = all_tokens[i].line;
            match all_tokens.get(i + 4).map(|t| &t.kind) {
                Some(TokenKind::Str(name)) => names.push(name.clone()),
                _ => errors.push(format!(
                    "ctx.check の第 1 引数は文字列リテラルである必要があります (line {})",
                    line
                )),
            }
            i += 4;
        } else {
            i += 1;
        }
    }
    let _ = check_calls;

    let mut seen = BTreeSet::new();
    let mut duplicates_set = BTreeSet::new();
    for name in &names {
        if !seen.insert(name.clone()) {
            duplicates_set.insert(name.clone());
        }
    }
    let duplicates: Vec<String> = duplicates_set.into_iter().collect();
    if !duplicates.is_empty() {
        let rendered: Vec<String> = duplicates
            .iter()
            .map(|name| format!("'{}'", name))
            .collect();
        errors.push(format!("check 名が重複しています: [{}]", rendered.join(", ")));
    }
    if let Some(expected) = expected {
        if names.len() as i128 != expected {
            errors.push(format!(
                "ctx.check + ctx.equal = {} 件、Checker::new({}) と不一致です",
                names.len(),
                expected
            ));
        }
    }

    // --- docs/documentation-operations.md の current 値節（補助検査） ---
    let doc_rel = "docs/documentation-operations.md";
    match fs::read_to_string(root.join(doc_rel)) {
        Err(err) => errors.push(format!("{} を読み込めません: {}", doc_rel, err)),
        Ok(doc) => {
            let lines: Vec<&str> = doc.lines().collect();
            let indexes: Vec<usize> = lines
                .iter()
                .enumerate()
                .filter(|(_, line)| line.starts_with("- current 値は"))
                .map(|(index, _)| index)
                .collect();
            if indexes.len() != 1 {
                errors.push(format!(
                    "documentation-operations.md の current 値行は 1 件である必要があります（実際: {} 件）",
                    indexes.len()
                ));
            } else {
                let text = bullet_block(&lines, indexes[0]);
                match search_current_count(&text) {
                    None => errors.push(
                        "documentation-operations.md の current 値節が『current 値は N 件』形式ではありません"
                            .to_string(),
                    ),
                    Some(value) => {
                        if let Some(expected) = expected {
                            if value != expected {
                                errors.push(format!(
                                    "documentation-operations.md の current 値は {} 件で、Checker::new({}) と不一致です",
                                    value, expected
                                ));
                            }
                        }
                    }
                }
                if let Some(expected) = expected {
                    if !text.contains(&format!("Checker::new({})", expected)) {
                        errors.push(format!(
                            "documentation-operations.md の current 値節に『Checker::new({})』が含まれていません",
                            expected
                        ));
                    }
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

    let expected_text = match expected {
        Some(value) => value.to_string(),
        None => "None".to_string(),
    };
    println!(
        "OK: E2E 件数の単一情報源は Checker::new({})、ctx.check + ctx.equal = {} 件が一致（documentation-operations.md の current 表記は補助検査で一致）",
        expected_text,
        names.len()
    );
    ExitCode::SUCCESS
}
