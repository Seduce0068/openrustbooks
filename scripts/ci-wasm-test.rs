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

fn wasm_pack_version_ok(output: &str, expected: &str) -> bool {
    output == format!("wasm-pack {}", expected)
        || output.starts_with(&format!("wasm-pack {} ", expected))
}

fn wasm_bindgen_locked_version(lock_file: &std::path::Path) -> Result<String, String> {
    let content = std::fs::read_to_string(lock_file).map_err(|e| format!("{}", e))?;
    let mut versions: Vec<String> = Vec::new();
    // parse [[package]] blocks
    let mut is_target = false;
    let mut version = String::new();
    let mut in_package = false;
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed == "[[package]]" {
            if in_package && is_target && !version.is_empty() {
                versions.push(version.clone());
            }
            in_package = true;
            is_target = false;
            version.clear();
            continue;
        }
        if in_package {
            // name = "..."
            if trimmed.starts_with("name") {
                // extract
                if let Some(q1) = trimmed.find('"') {
                    let s = &trimmed[q1 + 1..];
                    if let Some(q2) = s.find('"') {
                        let name = &s[..q2];
                        is_target = name == "wasm-bindgen";
                    }
                }
            }
            if is_target && trimmed.starts_with("version") {
                if let Some(q1) = trimmed.find('"') {
                    let s = &trimmed[q1 + 1..];
                    if let Some(q2) = s.find('"') {
                        version = s[..q2].to_string();
                    }
                }
            }
        }
    }
    if in_package && is_target && !version.is_empty() {
        versions.push(version);
    }
    if versions.len() != 1 {
        return Err(format!("Cargo.lock の wasm-bindgen エントリが不正です（{} 件）", versions.len()));
    }
    let v = &versions[0];
    // validate semver x.y.z
    let parts: Vec<&str> = v.split('.').collect();
    if parts.len() != 3 || !parts.iter().all(|p| p.chars().all(|c| c.is_ascii_digit())) {
        return Err(format!("Cargo.lock の wasm-bindgen バージョンが不正です: {}", v));
    }
    Ok(v.clone())
}

fn runner_matches(runner: &std::path::Path, expected: &str) -> bool {
    if !runner.is_file() {
        return false;
    }
    let out = Command::new(runner).arg("--version").output();
    match out {
        Ok(o) if o.status.success() => {
            let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
            s == format!("wasm-bindgen-test-runner {}", expected)
                || s.starts_with(&format!("wasm-bindgen-test-runner {} ", expected))
        }
        _ => false,
    }
}

fn main() -> ExitCode {
    let root = repo_root();
    let _ = std::env::set_current_dir(&root);

    let wasm_pack_version = "0.13.1";

    // check wasm-pack
    if command_exists("wasm-pack") {
        let (success, current) = match Command::new("wasm-pack").arg("--version").output() {
            Ok(o) => (o.status.success(), String::from_utf8_lossy(&o.stdout).trim().to_string()),
            Err(_) => (false, String::new()),
        };
        if success && wasm_pack_version_ok(&current, wasm_pack_version) {
            // ok
        } else {
            let current = if current.is_empty() {
                "version 取得失敗".to_string()
            } else {
                current
            };
            eprintln!("ERROR: wasm-pack のバージョンは {} 固定です: {}", wasm_pack_version, current);
            return ExitCode::from(1);
        }
    } else {
        println!("wasm-pack が見つからないため {} を導入します（ネットワークが必要）", wasm_pack_version);
        let status = Command::new("cargo")
            .args(["install", "wasm-pack", "--locked", "--version", wasm_pack_version])
            .status();
        match status {
            Ok(s) if s.success() => {}
            _ => {
                eprintln!("ERROR: wasm-pack の導入に失敗しました。レジストリ到達性 / CARGO_NET_OFFLINE を確認してください");
                return ExitCode::from(1);
            }
        }
        // update PATH
        let cargo_home = env::var("CARGO_HOME").unwrap_or_else(|_| {
            let home = env::var("HOME").unwrap_or_default();
            format!("{}/.cargo", home)
        });
        let bin = format!("{}/bin", cargo_home);
        let path = env::var("PATH").unwrap_or_default();
        env::set_var("PATH", format!("{}:{}", bin, path));

        let (success, current) = match Command::new("wasm-pack").arg("--version").output() {
            Ok(o) => (o.status.success(), String::from_utf8_lossy(&o.stdout).trim().to_string()),
            Err(_) => (false, String::new()),
        };
        if !command_exists("wasm-pack") || !success || !wasm_pack_version_ok(&current, wasm_pack_version) {
            let current = if current.is_empty() {
                "version 取得失敗".to_string()
            } else {
                current
            };
            eprintln!("ERROR: 導入後の wasm-pack が {} ではありません: {}", wasm_pack_version, current);
            return ExitCode::from(1);
        }
    }

    // wasm-bindgen locked version
    let lock_file = root.join("Cargo.lock");
    let locked = match wasm_bindgen_locked_version(&lock_file) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("ERROR: {}", e);
            return ExitCode::from(1);
        }
    };

    // PATH prepend for cached runner
    let home = env::var("HOME").unwrap_or_default();
    let cache_glob = format!("{}/.cache/.wasm-pack/wasm-bindgen-*", home);
    // glob manually
    let cache_parent = PathBuf::from(&home).join(".cache/.wasm-pack");
    if let Ok(rd) = std::fs::read_dir(&cache_parent) {
        let mut dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        dirs.sort();
        for d in dirs {
            let name = d.file_name().unwrap_or_default().to_string_lossy();
            if !name.starts_with("wasm-bindgen-") {
                continue;
            }
            let runner = d.join("wasm-bindgen-test-runner");
            if runner_matches(&runner, &locked) {
                let path = env::var("PATH").unwrap_or_default();
                env::set_var("PATH", format!("{}:{}", d.display(), path));
                break;
            }
        }
    }
    let _ = cache_glob;

    // cd core and run wasm-pack test
    let core_dir = root.join("core");
    let _ = std::env::set_current_dir(&core_dir);
    let status = Command::new("wasm-pack")
        .args(["test", "--node", "--locked"])
        .status();
    match status {
        Ok(s) if s.success() => ExitCode::SUCCESS,
        Ok(s) => ExitCode::from(s.code().unwrap_or(1) as u8),
        Err(e) => {
            eprintln!("ERROR: {}", e);
            ExitCode::from(1)
        }
    }
}
