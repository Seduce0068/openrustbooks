#!/usr/bin/env rust-script
#![forbid(unsafe_code)]

// desktop バイナリを「現行 frontend」からビルドする（ADR-0289 / GOAL.md）。
//
// Tauri の beforeBuildCommand (`trunk build --release`) は `tauri build` 実行時のみ
// 発火し、`cargo build` からは呼ばれない。本スクリプトが web/dist の生成を
// 明示することで、古い／存在しない web/dist を埋め込むことを防ぐ。
// `tauri build` と競合しないよう、ここでは `cargo build` を直接呼ぶ。
//
// 元スクリプト: build-desktop.sh

use std::env;
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, ExitStatus};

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

fn is_executable(path: &Path) -> bool {
    match fs::metadata(path) {
        Ok(metadata) => {
            if !metadata.is_file() {
                return false;
            }
            #[cfg(unix)]
            {
                metadata.permissions().mode() & 0o111 != 0
            }
            #[cfg(not(unix))]
            {
                true
            }
        }
        Err(_) => false,
    }
}

fn command_exists(name: &str) -> bool {
    let Some(path) = env::var_os("PATH") else {
        return false;
    };
    for dir in env::split_paths(&path) {
        let base = if dir.as_os_str().is_empty() {
            PathBuf::from(".")
        } else {
            dir
        };
        if is_executable(&base.join(name)) {
            return true;
        }
        #[cfg(windows)]
        {
            let pathext = env::var("PATHEXT")
                .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_string());
            for ext in pathext.split(';').filter(|e| !e.is_empty()) {
                if is_executable(&base.join(format!("{name}{ext}"))) {
                    return true;
                }
            }
        }
    }
    false
}

fn run_script(script: &Path, args: &[String]) -> std::io::Result<ExitStatus> {
    match Command::new(script).args(args).status() {
        Ok(status) => Ok(status),
        Err(_) => Command::new("rust-script")
            .arg(script)
            .args(args)
            .status(),
    }
}

fn run_in_dir(dir: &Path, program: &str, args: &[&str]) -> i32 {
    match Command::new(program)
        .args(args)
        .current_dir(dir)
        .status()
    {
        Ok(status) => status.code().unwrap_or(1),
        Err(err) => {
            eprintln!("ERROR: {} を実行できません: {}", program, err);
            127
        }
    }
}

fn exit_code(code: i32) -> ExitCode {
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}

// --- wasm-bindgen CLI ゲート（verify.sh / build-desktop で同一。変更時は両方を更新） ---
// バージョンの単一情報源は Cargo.lock。固定パスのディレクトリ名だけを信じず、
// PATH 上で解決された CLI の --version まで照合して fail-closed にする。

fn parse_quoted_assignment(line: &str, key: &str) -> Option<String> {
    let rest = line.strip_prefix(key)?;
    let rest = rest.trim_start();
    let rest = rest.strip_prefix('=')?;
    let rest = rest.trim_start();
    let rest = rest.strip_prefix('"')?;
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

fn is_semver(version: &str) -> bool {
    let parts: Vec<&str> = version.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.chars().all(|ch| ch.is_ascii_digit()))
}

// Cargo.lock が固定する wasm-bindgen のバージョンを抽出する。
// 抽出失敗（読取不能 / 0 件 / 複数件 / semver 不正）はすべて fail-closed で Err。
fn wasm_bindgen_locked_version(lock_file: &Path) -> Result<String, ()> {
    let text = match fs::read_to_string(lock_file) {
        Ok(text) => text,
        Err(_) => {
            eprintln!("ERROR: Cargo.lock が読めません: {}", lock_file.display());
            return Err(());
        }
    };

    let mut versions: Vec<String> = Vec::new();
    let mut is_target = false;
    let mut version = String::new();
    for line in text.lines() {
        if line.trim_end() == "[[package]]" {
            if is_target && !version.is_empty() {
                versions.push(version.clone());
            }
            is_target = false;
            version.clear();
            continue;
        }
        if let Some(name) = parse_quoted_assignment(line, "name") {
            is_target = name == "wasm-bindgen";
            continue;
        }
        if is_target {
            if let Some(value) = parse_quoted_assignment(line, "version") {
                version = value;
            }
        }
    }
    if is_target && !version.is_empty() {
        versions.push(version);
    }

    if versions.len() != 1 {
        eprintln!(
            "ERROR: Cargo.lock の wasm-bindgen エントリが不正です（{} 件）: {}",
            versions.len(),
            lock_file.display()
        );
        return Err(());
    }
    if !is_semver(&versions[0]) {
        eprintln!(
            "ERROR: Cargo.lock の wasm-bindgen バージョンが不正です: {}",
            versions[0]
        );
        return Err(());
    }
    Ok(versions[0].clone())
}

// Cargo.lock の版に対応する trunk キャッシュ CLI を PATH の先頭へ追加する。
fn setup_wasm_bindgen_path(lock_file: &Path) -> Result<(), ()> {
    let version = wasm_bindgen_locked_version(lock_file)?;
    let home = env::var("HOME").unwrap_or_default();
    let home = home.strip_suffix('/').unwrap_or(&home);
    let cache_dir = PathBuf::from(format!(
        "{}/.cache/trunk/wasm-bindgen-{}",
        home, version
    ));
    if cache_dir.is_dir() {
        let path = env::var("PATH").unwrap_or_default();
        env::set_var("PATH", format!("{}:{}", cache_dir.display(), path));
    } else {
        eprintln!(
            "警告: wasm-bindgen CLI キャッシュがありません: {}",
            cache_dir.display()
        );
    }
    Ok(())
}

// PATH 上で解決される wasm-bindgen CLI の --version が Cargo.lock 版と一致するか検査する。
fn check_wasm_bindgen_version(lock_file: &Path) -> Result<(), ()> {
    let expected = wasm_bindgen_locked_version(lock_file)?;

    if !command_exists("wasm-bindgen") {
        eprintln!(
            "ERROR: wasm-bindgen CLI が PATH にありません（Cargo.lock: {}）",
            expected
        );
        return Err(());
    }

    let (output, success) = match Command::new("wasm-bindgen").arg("--version").output() {
        Ok(result) => {
            let mut text = String::from_utf8_lossy(&result.stdout).into_owned();
            text.push_str(&String::from_utf8_lossy(&result.stderr));
            (text.trim_end_matches('\n').to_string(), result.status.success())
        }
        Err(_) => (String::new(), false),
    };

    if !success {
        eprintln!(
            "ERROR: wasm-bindgen --version が失敗しました（期待: {}）: {}",
            expected,
            if output.is_empty() {
                "<no output>"
            } else {
                output.as_str()
            }
        );
        return Err(());
    }

    // 出力は "wasm-bindgen <version>"。バージョン直後が空白または行末であることを確認する。
    let exact = format!("wasm-bindgen {}", expected);
    if output != exact && !output.starts_with(&format!("{} ", exact)) {
        eprintln!(
            "ERROR: wasm-bindgen CLI と Cargo.lock のバージョンが不一致 (CLI: {}, Cargo.lock: {})",
            if output.is_empty() {
                "<no output>"
            } else {
                output.as_str()
            },
            expected
        );
        return Err(());
    }

    println!(
        "wasm-bindgen CLI バージョン一致: {} (Cargo.lock)",
        expected
    );
    Ok(())
}
// --- wasm-bindgen CLI ゲート END ---

fn touch(path: &Path) -> std::io::Result<()> {
    if path.exists() {
        let file = fs::OpenOptions::new().write(true).open(path)?;
        file.set_modified(std::time::SystemTime::now())?;
    } else {
        fs::OpenOptions::new().create(true).write(true).open(path)?;
    }
    Ok(())
}

fn main() -> ExitCode {
    let mut args: Vec<String> = env::args().skip(1).collect();
    let root_dir = script_dir()
        .parent()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));

    // wasm-bindgen ゲート単独の実行（負向テスト／運用確認用）。
    if args.first().map(String::as_str) == Some("--check-wasm-bindgen") {
        args.remove(0);
        let lock_file = match args.first() {
            Some(value) => PathBuf::from(value),
            None => root_dir.join("Cargo.lock"),
        };
        if setup_wasm_bindgen_path(&lock_file).is_err() {
            return ExitCode::from(1);
        }
        if check_wasm_bindgen_version(&lock_file).is_err() {
            return ExitCode::from(1);
        }
        return ExitCode::SUCCESS;
    }

    // 開発ホストの絶対パスを配布 WASM に残さない（末尾の / を 1 つ除去）。
    let home = env::var("HOME").unwrap_or_default();
    let home = home.strip_suffix('/').unwrap_or(&home).to_string();
    if home.is_empty() {
        eprintln!("ERROR: HOME が空のため --remap-path-prefix を設定できません");
        return ExitCode::from(1);
    }

    let lock_file = root_dir.join("Cargo.lock");
    if setup_wasm_bindgen_path(&lock_file).is_err() {
        return ExitCode::from(1);
    }
    if check_wasm_bindgen_version(&lock_file).is_err() {
        return ExitCode::from(1);
    }

    // プロファイル方針: verify.sh の E2E trunk build と同一の dev プロファイルを使う。
    println!("===== START: trunk build (web/dist) =====");
    let trunk_code = match Command::new("trunk")
        .args(["build", "--offline", "--locked", "--dist", "dist"])
        .env("RUSTFLAGS", format!("--remap-path-prefix={}=~", home))
        .current_dir(root_dir.join("web"))
        .status()
    {
        Ok(status) => status.code().unwrap_or(1),
        Err(err) => {
            eprintln!("ERROR: trunk を実行できません: {}", err);
            127
        }
    };
    if trunk_code != 0 {
        return exit_code(trunk_code);
    }
    println!("===== END: trunk build rc=0 =====");

    // 生成直後の dist を同じゲートで検証する。
    println!("===== START: check-frontend-dist =====");
    let check_script = script_dir().join("check-frontend-dist.rs");
    let check_code = match run_script(&check_script, &[root_dir.to_string_lossy().into_owned()]) {
        Ok(status) => status.code().unwrap_or(1),
        Err(err) => {
            eprintln!(
                "ERROR: check-frontend-dist を実行できません: {}",
                err
            );
            127
        }
    };
    if check_code != 0 {
        return exit_code(check_code);
    }
    println!("===== END: check-frontend-dist rc=0 =====");

    // tauri-build は web/dist の更新を cargo が検知しないため、build.rs の mtime を進める。
    if let Err(err) = touch(&root_dir.join("desktop/build.rs")) {
        eprintln!("ERROR: desktop/build.rs の mtime を更新できません: {}", err);
        return ExitCode::from(1);
    }

    println!("===== START: cargo build (openrustbooks-desktop) =====");
    let cargo_code = run_in_dir(
        &root_dir,
        "cargo",
        &["build", "-p", "openrustbooks-desktop", "--locked"],
    );
    if cargo_code != 0 {
        return exit_code(cargo_code);
    }
    println!("===== END: cargo build rc=0 =====");
    ExitCode::SUCCESS
}
