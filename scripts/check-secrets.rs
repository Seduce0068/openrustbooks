#!/usr/bin/env rust-script
#![forbid(unsafe_code)]

use std::env;
use std::path::PathBuf;
use std::process::{Command, ExitCode};

fn command_exists(cmd: &str) -> bool {
    if let Some(path) = env::var_os("PATH") {
        for dir in env::split_paths(&path) {
            if dir.as_os_str().is_empty() {
                continue;
            }
            let p = dir.join(cmd);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if let Ok(meta) = std::fs::metadata(&p) {
                    if meta.is_file() && (meta.permissions().mode() & 0o111 != 0) {
                        return true;
                    }
                }
            }
            #[cfg(not(unix))]
            {
                if p.is_file() {
                    return true;
                }
            }
        }
    }
    false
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
    let source_dir = if args.len() > 1 {
        PathBuf::from(&args[1])
    } else {
        root.clone()
    };

    if !command_exists("betterleaks") {
        eprintln!(
            "ERROR: betterleaks is required; install it with 'bash scripts/install-betterleaks.sh' (see https://github.com/betterleaks/betterleaks)"
        );
        return ExitCode::from(127);
    }

    if !source_dir.is_dir() {
        eprintln!("ERROR: 走査対象ディレクトリが存在しません: {}", source_dir.display());
        return ExitCode::from(2);
    }

    let config_file = root.join(".betterleaks.toml");
    if !config_file.is_file() {
        eprintln!("ERROR: Betterleaks 設定がありません: {}", config_file.display());
        return ExitCode::from(2);
    }

    let check = Command::new("betterleaks")
        .arg("config")
        .arg("check")
        .arg("-c")
        .arg(&config_file)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    match check {
        Ok(s) if s.success() => {}
        _ => {
            eprintln!("ERROR: Betterleaks 設定が不正です: {}", config_file.display());
            return ExitCode::from(2);
        }
    }

    println!(
        "===== betterleaks git --config .betterleaks.toml --redact --verbose (source={}) =====",
        source_dir.display()
    );

    let mut cmd = Command::new("betterleaks");
    cmd.arg("git")
        .arg(&source_dir)
        .arg("--config")
        .arg(&config_file)
        .arg("--redact")
        .arg("--verbose");
    let ignore_file = source_dir.join(".betterleaksignore");
    if ignore_file.is_file() {
        cmd.arg("--gitleaks-ignore-path").arg(&ignore_file);
    }
    let status = cmd.status();

    match status {
        Ok(s) => {
            let rc = s.code().unwrap_or(1);
            if rc != 0 {
                eprintln!("ERROR: Betterleaks がシークレットを検出しました、または走査に失敗しました (rc={})", rc);
                return ExitCode::from(rc as u8);
            }
        }
        Err(e) => {
            eprintln!("ERROR: betterleaks の実行に失敗しました: {}", e);
            return ExitCode::from(1);
        }
    }

    println!("betterleaks: no secrets detected");
    ExitCode::SUCCESS
}
