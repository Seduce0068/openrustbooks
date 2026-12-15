#!/usr/bin/env rust-script
#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, ExitCode};

fn die(msg: &str) -> ! {
    eprintln!("ERROR: {}", msg);
    std::process::exit(1);
}

fn log(msg: &str) {
    eprintln!("{}", msg);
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

fn main() -> ExitCode {
    let args: Vec<String> = env::args().collect();
    if args.len() > 2 {
        die("引数は bin ディレクトリ 1 個だけです: install-betterleaks [bin-dir]");
    }
    let default_bin = "/tmp/betterleaks-bin";
    let bin_dir = if args.len() > 1 {
        args[1].clone()
    } else {
        default_bin.to_string()
    };
    if bin_dir.is_empty() {
        die("bin ディレクトリが空です");
    }

    let version = "1.10.1";
    let tag = format!("v{}", version);
    let release_base = format!(
        "https://github.com/betterleaks/betterleaks/releases/download/{}",
        tag
    );

    let mut pinned: BTreeMap<&str, &str> = BTreeMap::new();
    pinned.insert("betterleaks_1.10.1_linux_x64.tar.gz", "c174b42d7aa60caf58c0c3e555c0e4bed01fe6b0d99a412bce777b5af4ce913e");
    pinned.insert("betterleaks_1.10.1_linux_arm64.tar.gz", "62a63199f9f61a6b5e5a6f58f048493db20fbc8c770014f4d903a4d97886e1bf");
    pinned.insert("betterleaks_1.10.1_darwin_x64.tar.gz", "1ae2e3885d161918d8ad2e911e205e73f0d9ffba52c85b38126586c52d355ef4");
    pinned.insert("betterleaks_1.10.1_darwin_arm64.tar.gz", "ca91eb3b006f15478411f235b5e2712fb15cea74f6701ebadc2364efe0af1403");

    // platform detect
    let os = Command::new("uname").arg("-s").output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    let arch = Command::new("uname").arg("-m").output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();

    let asset = match (os.as_str(), arch.as_str()) {
        ("Linux", "x86_64") => format!("betterleaks_{}_linux_x64.tar.gz", version),
        ("Linux", "aarch64") | ("Linux", "arm64") => format!("betterleaks_{}_linux_arm64.tar.gz", version),
        ("Darwin", "arm64") => format!("betterleaks_{}_darwin_arm64.tar.gz", version),
        ("Darwin", "x86_64") => format!("betterleaks_{}_darwin_x64.tar.gz", version),
        _ => die(&format!("unsupported platform: os={} arch={} (linux_x64 / linux_arm64 / darwin_arm64 / darwin_x64 のみ対応)", os, arch)),
    };

    for tool in ["curl", "tar"] {
        if !command_exists(tool) {
            die(&format!("{} is required", tool));
        }
    }

    let sha_tool = if command_exists("sha256sum") {
        "sha256sum".to_string()
    } else if command_exists("shasum") {
        "shasum".to_string()
    } else {
        die("sha256sum または shasum -a 256 が必要です");
    };

    let bin_path = PathBuf::from(&bin_dir);
    if bin_path.exists() && !bin_path.is_dir() {
        die(&format!("bin ディレクトリ指定先がディレクトリではありません: {}", bin_dir));
    }
    if let Err(e) = fs::create_dir_all(&bin_path) {
        die(&format!("bin ディレクトリを作成できません: {}", e));
    }

    // work dir
    let tmp_base = env::var("TMPDIR").unwrap_or_else(|_| "/tmp".to_string());
    let work = PathBuf::from(&tmp_base).join(format!("betterleaks-install.{}", std::process::id()));
    let _ = fs::create_dir_all(&work);
    // cleanup on exit via scope not possible; do manual at end. We'll clean best-effort.

    log(&format!("Downloading {} from {}/", asset, release_base));
    let asset_url = format!("{}/{}", release_base, asset);
    let asset_file = work.join(&asset);
    let status = Command::new("curl")
        .args(["-fsSL", "--retry", "3", "--max-time", "180", "-o"])
        .arg(&asset_file)
        .arg(&asset_url)
        .status();
    match status {
        Ok(s) if s.success() => {}
        _ => die(&format!("tarball の取得に失敗しました: {}", asset)),
    }
    let checksums_url = format!("{}/checksums.txt", release_base);
    let checksums_file = work.join("checksums.txt");
    let status = Command::new("curl")
        .args(["-fsSL", "--retry", "3", "--max-time", "60", "-o"])
        .arg(&checksums_file)
        .arg(&checksums_url)
        .status();
    match status {
        Ok(s) if s.success() => {}
        _ => die("checksums.txt の取得に失敗しました"),
    }

    // expected hash from checksums.txt: awk '$2 == name { print $1; exit }'
    let cs_text = fs::read_to_string(&checksums_file).unwrap_or_default();
    let mut expected = String::new();
    for line in cs_text.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() >= 2 && fields[1] == asset {
            expected = fields[0].to_string();
            break;
        }
    }
    if expected.is_empty() {
        die(&format!("checksums.txt に {} のエントリがありません", asset));
    }
    if expected.len() != 64 {
        die(&format!("checksums.txt の {} のハッシュ長が不正です: {}", asset, expected.len()));
    }
    if !expected.chars().all(|c| c.is_ascii_hexdigit()) {
        die(&format!("checksums.txt の {} のハッシュに 16 進以外が含まれています", asset));
    }
    let pinned_hash = match pinned.get(asset.as_str()) {
        Some(h) => *h,
        None => die(&format!("固定 digest がありません: {}", asset)),
    };
    if expected != pinned_hash {
        die(&format!("checksums.txt と固定 digest が不一致: release={} pinned={}", expected, pinned_hash));
    }

    // compute actual sha256
    let actual = if sha_tool == "sha256sum" {
        match Command::new("sha256sum").arg(&asset_file).output() {
            Ok(o) => String::from_utf8_lossy(&o.stdout).split_whitespace().next().unwrap_or("").to_string(),
            Err(_) => String::new(),
        }
    } else {
        match Command::new("shasum").args(["-a", "256"]).arg(&asset_file).output() {
            Ok(o) => String::from_utf8_lossy(&o.stdout).split_whitespace().next().unwrap_or("").to_string(),
            Err(_) => String::new(),
        }
    };
    if actual != pinned_hash {
        die(&format!("sha256 不一致: expected={} actual={}", pinned_hash, actual));
    }
    log(&format!("sha256 verified (pinned + release): {}", asset));

    // extract
    let extract_dir = work.join("extract");
    let _ = fs::create_dir_all(&extract_dir);
    let status = Command::new("tar")
        .args(["-xzf"])
        .arg(&asset_file)
        .arg("-C")
        .arg(&extract_dir)
        .status();
    match status {
        Ok(s) if s.success() => {}
        _ => die(&format!("tarball の展開に失敗しました: {}", asset)),
    }
    let src = extract_dir.join("betterleaks");
    if !src.is_file() {
        die("tarball に betterleaks バイナリが含まれていません");
    }

    let dest = bin_path.join("betterleaks");
    let final_dest = if dest.exists() {
        let alias_dest = bin_path.join(format!("betterleaks-{}", version));
        if alias_dest.exists() {
            log(&format!("既存の betterleaks と {} があるため、上書きせずスキップします", alias_dest.file_name().unwrap().to_string_lossy()));
            // cleanup work
            let _ = fs::remove_dir_all(&work);
            return ExitCode::SUCCESS;
        }
        alias_dest
    } else {
        dest
    };

    // copy
    if let Err(e) = fs::copy(&src, &final_dest) {
        die(&format!("バイナリの配置に失敗しました: {}", e));
    }
    // chmod 0755
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&final_dest, fs::Permissions::from_mode(0o755));
    }

    // version check
    let vo = Command::new(&final_dest).arg("--version").output();
    match vo {
        Ok(o) if o.status.success() => {
            let vout = String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr).to_string();
            if !vout.contains(version) {
                die(&format!("導入したバイナリのバージョンが一致しません: {}", vout));
            }
            log(&format!("Installed: {} ({})", final_dest.display(), vout.trim()));
        }
        _ => die(&format!("導入したバイナリが --version で失敗しました: {}", final_dest.display())),
    }

    let _ = fs::remove_dir_all(&work);
    ExitCode::SUCCESS
}
