#!/usr/bin/env rust-script
#![forbid(unsafe_code)]

// core/Cargo.toml の rumdl 依存 1 行（native / wasm 共通）が featureless であることを厳密検査する。
// Cargo.lock には feature が記録されないため、default-features = false はここが唯一の担保。
// 第 1 引数で検査対象ファイルを差し替えられる（negative test 用）。

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

const EXPECTED: &str = r#"rumdl = { version = "0.3", default-features = false }"#;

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

fn is_rumdl_decl(line: &str) -> bool {
    let trimmed = line.trim_start();
    if let Some(rest) = trimmed.strip_prefix("rumdl") {
        return rest.trim_start().starts_with('=');
    }
    false
}

fn main() -> ExitCode {
    let file = match env::args_os().nth(1) {
        Some(arg) => PathBuf::from(arg),
        None => script_dir().join("../core/Cargo.toml"),
    };

    if !file.is_file() {
        eprintln!("ERROR: {} が見つかりません", file.display());
        return ExitCode::FAILURE;
    }

    let content = match fs::read_to_string(&file) {
        Ok(c) => c,
        Err(err) => {
            eprintln!("ERROR: {} の読み込みに失敗しました: {err}", file.display());
            return ExitCode::FAILURE;
        }
    };

    let mut decl_count = 0usize;
    let mut expected_count = 0usize;

    for (idx, line) in content.lines().enumerate() {
        let line_no = idx + 1;
        if is_rumdl_decl(line) {
            decl_count += 1;
            if line == EXPECTED {
                expected_count += 1;
            } else {
                eprintln!(
                    "ERROR: {}:{line_no} の rumdl 宣言が期待と異なります: {line}",
                    file.display()
                );
            }
        }
    }

    if expected_count != 1 {
        eprintln!(
            "ERROR: {} の rumdl featureless 宣言は 1 行必要です（実際: {expected_count} 行）",
            file.display()
        );
    }

    if expected_count != 1 || decl_count != expected_count {
        return ExitCode::FAILURE;
    }

    ExitCode::SUCCESS
}
