#!/usr/bin/env rust-script
#![forbid(unsafe_code)]

// web/index.html に第三者フォント参照が混入していないことを静的に検査する。
// Google Fonts の外部送信（preconnect / stylesheet）が再混入するのをゲートで防ぐ。
// 第 1 引数で検査対象ファイルを差し替えられる（負向 test 用）。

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

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    haystack.windows(needle.len()).any(|window| window == needle)
}

fn main() -> ExitCode {
    let root_dir = script_dir()
        .parent()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let file = env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| root_dir.join("web/index.html"));

    if !file.is_file() {
        eprintln!("ERROR: {} が見つかりません", file.display());
        return ExitCode::from(1);
    }

    let data = match fs::read(&file) {
        Ok(data) => data,
        Err(_) => {
            // grep の rc>=2（読取不可）に相当する fail-closed。
            eprintln!(
                "ERROR: {} の第三者フォント参照検査に失敗しました (grep rc=2)",
                file.display()
            );
            return ExitCode::from(1);
        }
    };

    let needles: [&[u8]; 3] = [b"fonts.googleapis", b"fonts.gstatic", b"preconnect"];
    let mut matched = false;
    for (index, line) in data.split(|byte| *byte == b'\n').enumerate() {
        if needles.iter().any(|needle| contains(line, needle)) {
            println!("{}:{}", index + 1, String::from_utf8_lossy(line));
            matched = true;
        }
    }

    if matched {
        eprintln!(
            "ERROR: {} に第三者フォント参照（fonts.googleapis / fonts.gstatic / preconnect）が含まれています",
            file.display()
        );
        return ExitCode::from(1);
    }

    println!("no-external-font-refs OK: {}", file.display());
    ExitCode::SUCCESS
}
