#!/usr/bin/env rust-script
#![forbid(unsafe_code)]

// core/Cargo.toml の rumdl 依存 1 行（native / wasm 共通）が featureless であることを厳密検査する。
// Cargo.lock には feature が記録されないため、default-features = false はここが唯一の担保。
// 第 1 引数で検査対象ファイルを差し替えられる（negative test 用）。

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

fn is_rumdl_decl(line: &str) -> bool {
    let trimmed = line.trim_start();
    match trimmed.strip_prefix("rumdl") {
        Some(rest) => rest.trim_start().starts_with('='),
        None => false,
    }
}

fn main() -> ExitCode {
    let file = env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| script_dir().join("../core/Cargo.toml"));

    if !file.is_file() {
        println!("ERROR: {} が見つかりません", file.display());
        return ExitCode::from(1);
    }

    let content = match fs::read_to_string(&file) {
        Ok(c) => c,
        Err(err) => {
            println!("ERROR: {} を読み込めません: {}", file.display(), err);
            return ExitCode::from(1);
        }
    };

    let expected = r#"rumdl = { version = "0.3", default-features = false }"#;
    let mut decl_count: usize = 0;
    let mut expected_count: usize = 0;

    for (idx, line) in content.lines().enumerate() {
        if is_rumdl_decl(line) {
            decl_count += 1;
            if line == expected {
                expected_count += 1;
            } else {
                println!(
                    "ERROR: {}:{} の rumdl 宣言が期待と異なります: {}",
                    file.display(),
                    idx + 1,
                    line
                );
            }
        }
    }

    if expected_count != 1 {
        println!(
            "ERROR: {} の rumdl featureless 宣言は 1 行必要です（実際: {} 行）",
            file.display(),
            expected_count
        );
    }
    if expected_count != 1 || decl_count != expected_count {
        return ExitCode::from(1);
    }

    ExitCode::SUCCESS
}
