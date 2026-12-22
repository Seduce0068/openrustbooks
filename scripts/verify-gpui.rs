#!/usr/bin/env rust-script
#![forbid(unsafe_code)]

use std::env;
use std::path::PathBuf;
use std::process::{Command, ExitCode};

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

fn die(msg: &str) -> ! {
    eprintln!("ERROR: {}", msg);
    std::process::exit(1);
}

fn run_checked(cmd: &str, args: &[&str], cwd: Option<&std::path::Path>) -> bool {
    let mut c = Command::new(cmd);
    c.args(args);
    if let Some(d) = cwd {
        c.current_dir(d);
    }
    match c.status() {
        Ok(s) => s.success(),
        Err(_) => false,
    }
}

fn main() -> ExitCode {
    let root = repo_root();
    let gpui_dir = root.join("gpui");

    if !gpui_dir.join("Cargo.toml").is_file() {
        die(&format!("gpui/Cargo.toml がありません: {}", gpui_dir.display()));
    }
    if !gpui_dir.join("Cargo.lock").is_file() {
        die(&format!("gpui/Cargo.lock がありません（cargo check で生成）: {}", gpui_dir.display()));
    }

    // rust version check
    let out = Command::new("rustc").arg("--version").output();
    let rust_version = match out {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).trim().to_string(),
        _ => die("rustc --version の取得に失敗しました"),
    };
    // parse major.minor
    // format: "rustc 1.100.1 (...)"
    let ver_part = rust_version.trim_start_matches("rustc ").to_string();
    let mut parts = ver_part.split('.');
    let major: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let minor_str = parts.next().unwrap_or("0");
    let minor: u32 = minor_str.parse().unwrap_or(0);
    if major < 1 || (major == 1 && minor < 100) {
        die(&format!("GPUI には rustc >= 1.100 が必要です: {}", rust_version));
    }

    println!("===== gpui: fmt =====");
    if !run_checked("cargo", &["fmt", "--all", "--", "--check"], Some(&gpui_dir)) {
        return ExitCode::from(1);
    }
    println!("===== gpui: check =====");
    if !run_checked("cargo", &["check", "--all-targets", "--locked"], Some(&gpui_dir)) {
        return ExitCode::from(1);
    }
    println!("===== gpui: test =====");
    if !run_checked("cargo", &["test", "--locked"], Some(&gpui_dir)) {
        return ExitCode::from(1);
    }
    println!("===== gpui: clippy =====");
    if !run_checked(
        "cargo",
        &["clippy", "--all-targets", "--locked", "--", "-D", "warnings", "-D", "clippy::undocumented_unsafe_blocks"],
        Some(&gpui_dir),
    ) {
        return ExitCode::from(1);
    }
    println!("===== gpui: dependency-hygiene =====");
    let hygiene_rs = root.join("scripts/check-dependency-hygiene.rs");
    if !hygiene_rs.is_file() {
        die(&format!("scripts/check-dependency-hygiene.rs がありません: {}", hygiene_rs.display()));
    }
    let temp_dir = env::var_os("RUNNER_TEMP")
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let hygiene_bin = temp_dir.join("openrustbooks-check-dependency-hygiene");
    if !run_checked(
        "rustc",
        &[
            "--edition",
            "2021",
            hygiene_rs.to_str().unwrap_or("scripts/check-dependency-hygiene.rs"),
            "-o",
            hygiene_bin.to_str().unwrap_or("/tmp/openrustbooks-check-dependency-hygiene"),
        ],
        Some(&root),
    ) {
        return ExitCode::from(1);
    }
    let lock_path = gpui_dir.join("Cargo.lock");
    let mut hygiene_cmd = Command::new(&hygiene_bin);
    hygiene_cmd
        .arg(&lock_path)
        .env("RUST_SCRIPT_BASE_PATH", root.join("scripts"))
        .current_dir(&root);
    let hygiene_ok = matches!(hygiene_cmd.status(), Ok(s) if s.success());
    let _ = std::fs::remove_file(&hygiene_bin);
    if !hygiene_ok {
        return ExitCode::from(1);
    }
    println!("===== gpui: all gates passed =====");
    ExitCode::SUCCESS
}
