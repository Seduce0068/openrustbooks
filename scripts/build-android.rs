#!/usr/bin/env rust-script
#![forbid(unsafe_code)]

// Android 向け Tauri ビルド（ADR-0352 / docs/runbook-mobile.md）。
// ローカル導入済みの JDK / Android SDK を各環境変数と PATH へ fail-closed で補う。
//
// 元スクリプト: build-android.sh

use std::env;
use std::ffi::OsString;
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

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

fn die(message: &str) -> ! {
    eprintln!("ERROR: {}", message);
    std::process::exit(1);
}

fn usage(program: &str) {
    eprintln!("usage: {} [debug|release]", program);
}

// 空文字は bash の `${VAR:-default}` と同じく「未設定」として扱う。
fn non_empty_env(name: &str) -> Option<OsString> {
    env::var_os(name).filter(|value| !value.is_empty())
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

// bash の nullglob 付き glob 相当。存在しないディレクトリは空。
fn glob_entries(dir: &Path) -> Vec<PathBuf> {
    let mut entries = Vec::new();
    if let Ok(read_dir) = fs::read_dir(dir) {
        for entry in read_dir.flatten() {
            entries.push(entry.path());
        }
    }
    entries.sort();
    entries
}

fn main() -> ExitCode {
    let mut args = env::args_os();
    let program = args
        .next()
        .and_then(|arg0| PathBuf::from(arg0).file_name().map(|name| name.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "build-android.rs".to_string());
    let args: Vec<OsString> = args.collect();

    if args.len() > 1 {
        usage(&program);
        return ExitCode::from(2);
    }

    let mode = args
        .first()
        .map(|arg| arg.to_string_lossy().into_owned())
        .unwrap_or_else(|| "release".to_string());
    if mode != "debug" && mode != "release" {
        usage(&program);
        return ExitCode::from(2);
    }

    let script_dir = script_dir();
    let root_dir = script_dir
        .parent()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    if let Err(err) = env::set_current_dir(&root_dir) {
        die(&format!(
            "リポジトリルートへ移動できません: {} ({})",
            root_dir.display(),
            err
        ));
    }

    let home = env::var("HOME").unwrap_or_default();
    let tools_home = non_empty_env("DSH_ANDROID_TOOLS_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(format!("{}/.local/share/dsh-android-tools", home)));
    let android_home = non_empty_env("ANDROID_HOME")
        .map(PathBuf::from)
        .or_else(|| non_empty_env("ANDROID_SDK_ROOT").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from(format!("{}/.local/share/android-sdk", home)));

    // 既存の JAVA_HOME が無効な場合のみ、ローカル導入先の JDK を一意に特定する。
    let mut java_home = non_empty_env("JAVA_HOME").map(PathBuf::from);
    let java_home_valid = java_home
        .as_ref()
        .map(|home| is_executable(&home.join("bin/java")))
        .unwrap_or(false);
    if !java_home_valid {
        let local_jdks: Vec<PathBuf> = glob_entries(&tools_home)
            .into_iter()
            .filter(|path| {
                path.file_name()
                    .map(|name| name.to_string_lossy().starts_with("jdk-"))
                    .unwrap_or(false)
            })
            .collect();
        if local_jdks.len() != 1 {
            die(&format!(
                "JDK を一意に特定できません: {}/jdk-* (JAVA_HOME を明示してください)",
                tools_home.display()
            ));
        }
        java_home = Some(local_jdks[0].clone());
    }
    let java_home = java_home.expect("JAVA_HOME は必ず設定される");
    if !is_executable(&java_home.join("bin/java")) {
        die(&format!(
            "java が実行できません: {}/bin/java",
            java_home.display()
        ));
    }
    env::set_var("JAVA_HOME", &java_home);

    if !android_home.is_dir() {
        die(&format!(
            "Android SDK が見つかりません: {}",
            android_home.display()
        ));
    }
    env::set_var("ANDROID_HOME", &android_home);
    env::set_var("ANDROID_SDK_ROOT", &android_home);
    if !is_executable(&android_home.join("cmdline-tools/latest/bin/sdkmanager")) {
        die(&format!(
            "cmdline-tools が見つかりません: {}/cmdline-tools/latest/bin/sdkmanager",
            android_home.display()
        ));
    }
    if !android_home.join("platform-tools").is_dir() {
        die(&format!(
            "platform-tools が見つかりません: {}/platform-tools",
            android_home.display()
        ));
    }

    // NDK_HOME が無効な場合、インストール済み NDK の末尾を選択する（Tauri CLI と同じ規則）。
    let mut ndk_home = non_empty_env("NDK_HOME").map(PathBuf::from);
    if !ndk_home.as_ref().map(|path| path.is_dir()).unwrap_or(false) {
        let local_ndks = glob_entries(&android_home.join("ndk"));
        if local_ndks.is_empty() {
            die(&format!("NDK が見つかりません: {}/ndk", android_home.display()));
        }
        ndk_home = local_ndks.last().cloned();
    }
    let ndk_home = ndk_home.expect("NDK_HOME は必ず設定される");
    if !ndk_home.join("source.properties").is_file() {
        die(&format!("NDK が不完全です: {}", ndk_home.display()));
    }
    env::set_var("NDK_HOME", &ndk_home);

    let current_path = env::var("PATH").unwrap_or_default();
    let new_path = format!(
        "{}:{}:{}:{}",
        java_home.join("bin").display(),
        android_home.join("platform-tools").display(),
        android_home.join("cmdline-tools/latest/bin").display(),
        current_path
    );
    env::set_var("PATH", new_path);

    if !root_dir.join("desktop/gen/android/gradlew").is_file() {
        die("Android プロジェクトが未生成です: cargo tauri android init を実行してください");
    }
    if !root_dir.join("web/dist/index.html").is_file() {
        die("検証済み web/dist が見つかりません: beforeBuildCommand 無効化のため必要です");
    }

    // 成功実績のある構成を既定にする。既存 web/dist を使い、ABI は aarch64 のみ。
    let mut build_args: Vec<OsString> = vec![
        "android".into(),
        "build".into(),
        "--ci".into(),
        "--target".into(),
        "aarch64".into(),
        "-c".into(),
        r#"{"build":{"beforeBuildCommand":"true"}}"#.into(),
    ];
    if mode == "debug" {
        build_args.push("--debug".into());
    }

    println!(
        "Android build ({}): JAVA_HOME={} ANDROID_HOME={} NDK_HOME={}",
        mode,
        java_home.display(),
        android_home.display(),
        ndk_home.display()
    );
    println!("既存 web/dist を使用し、beforeBuildCommand は設定マージで無効化します。");
    println!("ビルド対象は aarch64 のみ（universal 成果物でも全 ABI ではありません）。");

    match Command::new("cargo").arg("tauri").args(&build_args).status() {
        Ok(status) => match status.code() {
            Some(code) => ExitCode::from(u8::try_from(code).unwrap_or(1)),
            None => ExitCode::from(1),
        },
        Err(err) => {
            eprintln!("ERROR: cargo を実行できません: {}", err);
            ExitCode::from(127)
        }
    }
}
