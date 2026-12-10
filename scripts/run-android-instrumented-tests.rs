#!/usr/bin/env rust-script
#![forbid(unsafe_code)]

use std::env;
use std::path::PathBuf;
use std::process::{Command, ExitCode};

fn die(msg: &str) -> ! {
    eprintln!("ERROR: {}", msg);
    std::process::exit(1);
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
    let root = repo_root();
    let _ = std::env::set_current_dir(&root);

    let android_home = env::var("ANDROID_HOME")
        .or_else(|_| env::var("ANDROID_SDK_ROOT"))
        .unwrap_or_else(|_| {
            let home = env::var("HOME").unwrap_or_default();
            format!("{}/.local/share/android-sdk", home)
        });
    let java_home = env::var("JAVA_HOME").unwrap_or_else(|_| {
        let home = env::var("HOME").unwrap_or_default();
        format!("{}/.local/share/dsh-android-tools/jdk-zulu-25.38.201", home)
    });

    let mut ndk_home = env::var("NDK_HOME").unwrap_or_default();
    if ndk_home.is_empty() {
        let ndk_dir = PathBuf::from(&android_home).join("ndk");
        let mut entries: Vec<PathBuf> = Vec::new();
        if let Ok(rd) = std::fs::read_dir(&ndk_dir) {
            for e in rd.flatten() {
                if e.path().is_dir() {
                    entries.push(e.path());
                }
            }
        }
        entries.sort();
        if entries.is_empty() {
            die(&format!("NDK が見つかりません: {}", ndk_dir.display()));
        }
        ndk_home = entries.last().unwrap().to_string_lossy().to_string();
    }

    let adb = format!("{}/platform-tools/adb", android_home);
    let android_gen = root.join("desktop/gen/android");
    let options_file = android_gen.join(".tauri/cli-options-server.json");

    if !PathBuf::from(&adb).is_file() {
        // check executable
    }
    // executable check
    {
        let p = PathBuf::from(&adb);
        if !p.is_file() {
            die(&format!("adb が見つかりません: {}", adb));
        }
    }
    let java_bin = format!("{}/bin/java", java_home);
    {
        let p = PathBuf::from(&java_bin);
        if !p.is_file() {
            die(&format!("java が見つかりません: {}", java_bin));
        }
    }
    if !PathBuf::from(&ndk_home).is_dir() {
        die("NDK が見つかりません");
    }
    if !android_gen.join("gradlew").is_file() {
        die("Android プロジェクトが未生成です");
    }
    if !options_file.is_file() {
        die("options server がありません。cargo tauri android dev を別端末で起動してください");
    }

    // identifier from tauri.conf.json
    let conf_text = std::fs::read_to_string(root.join("desktop/tauri.conf.json")).unwrap_or_default();
    // crude extract "identifier": "..."
    let mut identifier = String::new();
    if let Some(idx) = conf_text.find("\"identifier\"") {
        let rest = &conf_text[idx..];
        // find quote after colon
        if let Some(colon) = rest.find(':') {
            let after = &rest[colon + 1..];
            // find first quote
            if let Some(q1) = after.find('"') {
                let s = &after[q1 + 1..];
                if let Some(q2) = s.find('"') {
                    identifier = s[..q2].to_string();
                }
            }
        }
    }

    let gradle_file = android_gen.join("app/build.gradle.kts");
    if !gradle_file.is_file() {
        die(&format!("build.gradle.kts がありません: {}", gradle_file.display()));
    }
    let gradle_text = std::fs::read_to_string(&gradle_file).unwrap_or_default();
    // namespace = "..."
    let mut namespace = String::new();
    for line in gradle_text.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("namespace = ") {
            let rest = rest.trim();
            if rest.starts_with('"') {
                if let Some(end) = rest[1..].find('"') {
                    namespace = rest[1..1 + end].to_string();
                }
            }
        }
    }
    if namespace != identifier {
        die(&format!(
            "namespace ({}) が tauri.conf.json ({}) と不一致です。gen/android を再生成してください",
            namespace, identifier
        ));
    }
    if !gradle_text.contains("android-test/androidTest") {
        die("androidTest sourceSets が未配線です。docs/runbook-mobile.md を参照してください");
    }
    if !gradle_text.contains("androidx.test.espresso:espresso-web") {
        die("espresso-web 依存が未配線です。docs/runbook-mobile.md を参照してください");
    }

    // disconnect non-emulator devices
    let devices_out = match Command::new(&adb).args(["devices"]).output() {
        Ok(o) => o,
        Err(_) => {
            die("adb devices の実行に失敗しました");
        }
    };
    let devices_str = String::from_utf8_lossy(&devices_out.stdout);
    for line in devices_str.lines().skip(1) {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() >= 2 && fields[1] == "device" {
            let serial = fields[0];
            if !serial.starts_with("emulator-") {
                let _ = Command::new(&adb).args(["disconnect", serial]).output();
            }
        }
    }
    // pick first device
    let devices_out = match Command::new(&adb).args(["devices"]).output() {
        Ok(o) => o,
        Err(_) => {
            die("adb devices の実行に失敗しました");
        }
    };
    let devices_str = String::from_utf8_lossy(&devices_out.stdout);
    let mut chosen = String::new();
    for line in devices_str.lines().skip(1) {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() >= 2 && fields[1] == "device" {
            chosen = fields[0].to_string();
            break;
        }
    }
    if chosen.is_empty() {
        die("接続中のエミュレータがありません");
    }
    env::set_var("ANDROID_SERIAL", &chosen);

    env::set_var("JAVA_HOME", &java_home);
    env::set_var("ANDROID_HOME", &android_home);
    env::set_var("NDK_HOME", &ndk_home);
    env::set_var("ANDROID_SDK_ROOT", &android_home);
    let _path = format!(
        "{}/bin:{}:{}/platform-tools:{}",
        java_home,
        env::var("PATH").unwrap_or_default(),
        android_home,
        env::var("PATH").unwrap_or_default()
    );
    // avoid duplicate; just prepend
    let new_path = format!("{}/bin:{}/platform-tools:{}", java_home, android_home, env::var("PATH").unwrap_or_default());
    env::set_var("PATH", new_path);
    let linker = format!("{}/toolchains/llvm/prebuilt/linux-x86_64/bin/x86_64-linux-android24-clang", ndk_home);
    env::set_var("CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER", &linker);
    env::set_var("CARGO_TARGET_X86_64_LINUX_ANDROID_RUSTFLAGS", "-Clink-arg=-landroid -Clink-arg=-llog -Clink-arg=-lOpenSLES");

    println!("端末: {} / NDK: {}", chosen, ndk_home);

    // cd android_gen and run gradlew
    let _ = std::env::set_current_dir(&android_gen);
    let args: Vec<String> = env::args().skip(1).collect();
    let mut cmd = Command::new("./gradlew");
    cmd.arg(":app:connectedX86_64DebugAndroidTest");
    for a in &args {
        cmd.arg(a);
    }
    let status = cmd.status();
    match status {
        Ok(s) => {
            if s.success() {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(s.code().unwrap_or(1) as u8)
            }
        }
        Err(e) => {
            eprintln!("ERROR: gradlew 実行失敗: {}", e);
            ExitCode::from(1)
        }
    }
}
