#!/usr/bin/env rust-script
#![forbid(unsafe_code)]

// E2E 期待件数（Checker(expected=N)）と checker.check / checker.equal 実数の一致を
// 静的に検査する（fail-closed）。単一情報源はコードのみ（ADR-0090）。
// documentation-operations.md の current 表記は頻出 drift 防止の補助検査に留め、
// drift 時はコード出典が正とする。todo.md の CI-H01 行は gate 条件に含めない。
// 第 1 引数で検査対象の repo root を差し替えられる（負向 test 用）。
//
// 元スクリプト: check-e2e-count-consistency.sh
//
// 注: 元実装は Python の ast を使うが、stdlib のみの制約下では
// Python のトークナイザ相当（名前・数値・文字列・記号）を自前で実装し、
// AST の Call / keyword 構造をトークン列から再現する。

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

// ---------- Python tokenizer（AST 代替） ----------

#[derive(Clone, Debug)]
enum TokenKind {
    Name(String),
    Int(i128),
    Str(String),
    OtherStr,
    OtherNum,
    Punct(char),
}

struct Token {
    kind: TokenKind,
    line: usize,
}

fn is_name(token: &Token, expected: &str) -> bool {
    matches!(&token.kind, TokenKind::Name(name) if name == expected)
}

fn is_punct(token: &Token, expected: char) -> bool {
    matches!(token.kind, TokenKind::Punct(ch) if ch == expected)
}

fn string_prefix(chars: &[char], i: usize) -> Option<(usize, String)> {
    let mut j = i;
    let mut prefix = String::new();
    while j < chars.len()
        && prefix.len() < 2
        && matches!(chars[j].to_ascii_lowercase(), 'r' | 'b' | 'u' | 'f')
    {
        prefix.push(chars[j].to_ascii_lowercase());
        j += 1;
    }
    if !prefix.is_empty() && j < chars.len() && (chars[j] == '\'' || chars[j] == '"') {
        Some((j - i, prefix))
    } else {
        None
    }
}

fn decode_escape(chars: &[char], pos: usize) -> (String, usize) {
    // pos はバックスラッシュを指す。
    if pos + 1 >= chars.len() {
        return ("\\".to_string(), 1);
    }
    let next = chars[pos + 1];
    match next {
        'n' => ("\n".to_string(), 2),
        't' => ("\t".to_string(), 2),
        'r' => ("\r".to_string(), 2),
        '\\' => ("\\".to_string(), 2),
        '\'' => ("'".to_string(), 2),
        '"' => ("\"".to_string(), 2),
        '\n' => (String::new(), 2),
        '0'..='7' => {
            let mut digits = String::new();
            let mut k = pos + 1;
            while k < chars.len() && digits.len() < 3 && ('0'..='7').contains(&chars[k]) {
                digits.push(chars[k]);
                k += 1;
            }
            let code = u32::from_str_radix(&digits, 8).unwrap_or(0);
            (
                char::from_u32(code).map(|ch| ch.to_string()).unwrap_or_default(),
                k - pos,
            )
        }
        'x' | 'u' | 'U' => {
            let width = match next {
                'x' => 2,
                'u' => 4,
                _ => 8,
            };
            if pos + 2 + width <= chars.len() {
                let hex: String = chars[pos + 2..pos + 2 + width].iter().collect();
                if let Ok(code) = u32::from_str_radix(&hex, 16) {
                    if let Some(decoded) = char::from_u32(code) {
                        return (decoded.to_string(), 2 + width);
                    }
                }
            }
            (next.to_string(), 2)
        }
        other => (format!("\\{}", other), 2),
    }
}

fn parse_int_literal(text: &str) -> Option<i128> {
    let cleaned: String = text.chars().filter(|ch| *ch != '_').collect();
    if cleaned.is_empty() {
        return None;
    }
    let (radix, digits) = if let Some(rest) = cleaned
        .strip_prefix("0x")
        .or_else(|| cleaned.strip_prefix("0X"))
    {
        (16, rest)
    } else if let Some(rest) = cleaned
        .strip_prefix("0o")
        .or_else(|| cleaned.strip_prefix("0O"))
    {
        (8, rest)
    } else if let Some(rest) = cleaned
        .strip_prefix("0b")
        .or_else(|| cleaned.strip_prefix("0B"))
    {
        (2, rest)
    } else {
        if cleaned.contains('.') || cleaned.contains('e') || cleaned.contains('E') {
            return None;
        }
        (10, cleaned.as_str())
    };
    i128::from_str_radix(digits, radix).ok()
}

fn tokenize_python(source: &str) -> Result<Vec<Token>, String> {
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
        if ch == '#' {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if ch == '\\' && i + 1 < chars.len() && chars[i + 1] == '\n' {
            i += 2;
            line += 1;
            continue;
        }

        let (prefix_len, prefix) = string_prefix(&chars, i).unwrap_or((0, String::new()));
        let quote_pos = i + prefix_len;
        if quote_pos < chars.len() && (chars[quote_pos] == '"' || chars[quote_pos] == '\'') {
            let quote = chars[quote_pos];
            let triple = quote_pos + 2 < chars.len()
                && chars[quote_pos + 1] == quote
                && chars[quote_pos + 2] == quote;
            let start_line = line;
            let mut j = quote_pos + if triple { 3 } else { 1 };
            let mut content = String::new();
            let mut terminated = false;

            while j < chars.len() {
                let current = chars[j];
                if current == '\\' && j + 1 < chars.len() {
                    if prefix.contains('r') {
                        content.push('\\');
                        content.push(chars[j + 1]);
                        if chars[j + 1] == '\n' {
                            line += 1;
                        }
                        j += 2;
                    } else {
                        if chars[j + 1] == '\n' {
                            line += 1;
                        }
                        let (decoded, consumed) = decode_escape(&chars, j);
                        content.push_str(&decoded);
                        j += consumed;
                    }
                    continue;
                }
                if current == '\n' {
                    line += 1;
                }
                if current == quote {
                    if triple {
                        if j + 2 < chars.len() && chars[j + 1] == quote && chars[j + 2] == quote {
                            j += 3;
                            terminated = true;
                            break;
                        }
                        content.push(current);
                        j += 1;
                    } else {
                        j += 1;
                        terminated = true;
                        break;
                    }
                } else {
                    content.push(current);
                    j += 1;
                }
            }

            if !terminated {
                return Err(format!("unterminated string literal (line {})", start_line));
            }

            let kind = if prefix.contains('f') || prefix.contains('b') {
                TokenKind::OtherStr
            } else {
                TokenKind::Str(content)
            };
            tokens.push(Token {
                kind,
                line: start_line,
            });
            i = j;
            continue;
        }

        if ch.is_alphabetic() || ch == '_' {
            let start = i;
            i += 1;
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            tokens.push(Token {
                kind: TokenKind::Name(chars[start..i].iter().collect()),
                line,
            });
            continue;
        }

        if ch.is_ascii_digit() {
            let start = i;
            i += 1;
            while i < chars.len() && (chars[i].is_alphanumeric() || matches!(chars[i], '_' | '.'))
            {
                if chars[i] == '.' && i + 1 < chars.len() && chars[i + 1] == '.' {
                    break;
                }
                i += 1;
            }
            let text: String = chars[start..i].iter().collect();
            let kind = match parse_int_literal(&text) {
                Some(value) => TokenKind::Int(value),
                None => TokenKind::OtherNum,
            };
            tokens.push(Token { kind, line });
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

// 開き括弧の位置から対応する閉じ括弧を探す。
fn matching_paren(tokens: &[Token], open: usize) -> Option<usize> {
    let mut depth = 0i64;
    for (index, token) in tokens.iter().enumerate().skip(open) {
        if is_punct(token, '(') {
            depth += 1;
        } else if is_punct(token, ')') {
            depth -= 1;
            if depth == 0 {
                return Some(index);
            }
        }
    }
    None
}

// 呼び出しの引数領域（depth 1）で keyword `name = value` を探す。
fn find_keyword(tokens: &[Token], open: usize, close: usize, name: &str) -> Vec<usize> {
    let mut found = Vec::new();
    let mut depth = 0i64;
    for index in open..close {
        let token = &tokens[index];
        if is_punct(token, '(') || is_punct(token, '[') || is_punct(token, '{') {
            depth += 1;
            continue;
        }
        if is_punct(token, ')') || is_punct(token, ']') || is_punct(token, '}') {
            depth -= 1;
            continue;
        }
        if depth != 1 || !is_name(token, name) {
            continue;
        }
        let previous_is_separator = index > open
            && (is_punct(&tokens[index - 1], '(') || is_punct(&tokens[index - 1], ','));
        let next_is_assign = index + 1 < close && is_punct(&tokens[index + 1], '=');
        let not_double_assign =
            index + 2 >= close || !is_punct(&tokens[index + 2], '=');
        if previous_is_separator && next_is_assign && not_double_assign {
            found.push(index + 2);
        }
    }
    found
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

    // --- 出典: tools/verify-web-reader.py の Checker(expected=N) ---
    let source_rel = "tools/verify-web-reader.py";
    let mut tokens: Option<Vec<Token>> = None;
    match fs::read_to_string(root.join(source_rel)) {
        Err(err) => errors.push(format!("{} を読み込めません: {}", source_rel, err)),
        Ok(source) => match tokenize_python(&source) {
            Ok(parsed) => tokens = Some(parsed),
            Err(err) => errors.push(format!("{} の AST パースに失敗しました: {}", source_rel, err)),
        },
    }

    let mut expected: Option<i128> = None;
    if let Some(tokens) = &tokens {
        let checker_calls: Vec<usize> = tokens
            .windows(2)
            .enumerate()
            .filter(|(index, window)| {
                is_name(&window[0], "Checker")
                    && is_punct(&window[1], '(')
                    && (*index == 0 || !is_punct(&tokens[index - 1], '.'))
            })
            .map(|(index, _)| index + 1)
            .collect();
        if checker_calls.len() != 1 {
            errors.push(format!(
                "Checker(...) の呼び出しは 1 件である必要があります（実際: {} 件）",
                checker_calls.len()
            ));
        } else {
            let open = checker_calls[0];
            if let Some(close) = matching_paren(tokens, open) {
                let expected_kw = find_keyword(tokens, open, close, "expected");
                if expected_kw.len() != 1 {
                    errors.push(format!(
                        "Checker(expected=...) は 1 件である必要があります（実際: {} 件）",
                        expected_kw.len()
                    ));
                } else {
                    match tokens.get(expected_kw[0]).map(|token| &token.kind) {
                        Some(TokenKind::Int(value)) if *value > 0 => expected = Some(*value),
                        _ => errors.push(
                            "Checker(expected=...) は正の整数リテラルである必要があります"
                                .to_string(),
                        ),
                    }
                }
            }
        }
    }

    // --- checker.check / checker.equal の第 1 引数（文字列リテラル）を数える ---
    let mut names: Vec<String> = Vec::new();
    if let Some(tokens) = &tokens {
        let mut index = 0usize;
        while index + 3 < tokens.len() {
            let receiver_ok = is_name(&tokens[index], "checker")
                && (index == 0 || !is_punct(&tokens[index - 1], '.'));
            let attribute = match &tokens[index + 2].kind {
                TokenKind::Name(name) => Some(name.as_str()),
                _ => None,
            };
            let is_target = receiver_ok
                && is_punct(&tokens[index + 1], '.')
                && matches!(attribute, Some("check") | Some("equal"))
                && is_punct(&tokens[index + 3], '(');
            if !is_target {
                index += 1;
                continue;
            }
            let attribute = attribute.unwrap_or("");
            let line = tokens[index].line;
            let open = index + 3;
            let close = matching_paren(tokens, open).unwrap_or(tokens.len());
            if open + 1 >= close {
                errors.push(format!(
                    "checker.{} の第 1 引数がありません (line {})",
                    attribute, line
                ));
            } else {
                let first = &tokens[open + 1];
                let string_value = match &first.kind {
                    TokenKind::Str(value) => Some(value.clone()),
                    _ => None,
                };
                let first_arg_ends = open + 1 == close - 1
                    || is_punct(&tokens[open + 2], ',')
                    || is_punct(&tokens[open + 2], ')');
                match string_value {
                    Some(value) if first_arg_ends => names.push(value),
                    _ => errors.push(format!(
                        "checker.{} の第 1 引数は文字列リテラルである必要があります (line {})",
                        attribute, line
                    )),
                }
            }
            index += 1;
        }

        // 同名 check の重複検知（ADR-0182）
        let unique: BTreeSet<&String> = names.iter().collect();
        let duplicates: Vec<&String> = unique
            .into_iter()
            .filter(|name| names.iter().filter(|other| *other == *name).count() > 1)
            .collect();
        if !duplicates.is_empty() {
            let rendered: Vec<String> = duplicates
                .iter()
                .map(|name| format!("'{}'", name))
                .collect();
            errors.push(format!("check 名が重複しています: [{}]", rendered.join(", ")));
        }

        // 期待総数との一致（ADR-0090）
        if let Some(expected) = expected {
            if names.len() as i128 != expected {
                errors.push(format!(
                    "checker.check + checker.equal = {} 件、Checker(expected={}) と不一致です",
                    names.len(),
                    expected
                ));
            }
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
                                    "documentation-operations.md の current 値は {} 件で、Checker(expected={}) と不一致です",
                                    value, expected
                                ));
                            }
                        }
                    }
                }
                if let Some(expected) = expected {
                    if !text.contains(&format!("Checker(expected={})", expected)) {
                        errors.push(format!(
                            "documentation-operations.md の current 値節に『Checker(expected={})』が含まれていません",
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
        "OK: E2E 件数の単一情報源は Checker(expected={})、checker.check + checker.equal = {} 件が一致（documentation-operations.md の current 表記は補助検査で一致）",
        expected_text,
        names.len()
    );
    ExitCode::SUCCESS
}
