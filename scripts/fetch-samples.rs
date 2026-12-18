#!/usr/bin/env rust-script
//! ```cargo
//! [package]
//! edition = "2024"
//! ```
//!
//! パブリックドメイン EPUB3 サンプル書籍 5 冊を `samples/` へ取得し、
//! SHA-256 チェックサムを fail-closed で検証するスクリプト。

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

struct SampleBook {
    filename: &'static str,
    title: &'static str,
    url: &'static str,
    sha256: &'static str,
}

const SAMPLES: &[SampleBook] = &[
    SampleBook {
        filename: "rashomon-akutagawa.epub",
        title: "羅生門 (芥川龍之介)",
        url: "https://www.gutenberg.org/ebooks/1982.epub3.images",
        sha256: "090f520a4178b3a5575952728e5da718cc5e631de5255130d5ccd6608d11ed94",
    },
    SampleBook {
        filename: "alice-in-wonderland.epub",
        title: "Alice's Adventures in Wonderland (Lewis Carroll)",
        url: "https://www.gutenberg.org/ebooks/11.epub3.images",
        sha256: "8920c32185106b53e7a87c101b7908193ce1ad00048ee77e0aa60f2fa2dbf4ae",
    },
    SampleBook {
        filename: "sherlock-holmes.epub",
        title: "The Adventures of Sherlock Holmes (Arthur Conan Doyle)",
        url: "https://www.gutenberg.org/ebooks/1661.epub3.images",
        sha256: "1fdda8199d16c4408ceed245cf754c1813a00e2484c0f308cecd754e1e57c244",
    },
    SampleBook {
        filename: "frankenstein.epub",
        title: "Frankenstein (Mary Wollstonecraft Shelley)",
        url: "https://www.gutenberg.org/ebooks/84.epub3.images",
        sha256: "b6e688812023020349c0ea0810d1932709c56ce8d34a53cc966922da445ddcd1",
    },
    SampleBook {
        filename: "metamorphosis.epub",
        title: "Metamorphosis (Franz Kafka)",
        url: "https://www.gutenberg.org/ebooks/5200.epub3.images",
        sha256: "81a841cac683831522c7ae24ba6de819f1e360494ed0a122895efe93b4feeb97",
    },
];

fn usage() {
    eprintln!(
        "Usage: rust-script scripts/fetch-samples.rs [--dir <path>] [--force] [--verify-only]"
    );
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let output = Command::new("sha256sum")
        .arg(path)
        .output()
        .map_err(|e| format!("sha256sum の起動に失敗しました: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "sha256sum が失敗しました: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    stdout
        .split_whitespace()
        .next()
        .map(str::to_ascii_lowercase)
        .filter(|h| h.len() == 64 && h.chars().all(|c| c.is_ascii_hexdigit()))
        .ok_or_else(|| format!("sha256sum の出力を解釈できません: {}", stdout.trim()))
}

fn download_file(url: &str, dest: &Path) -> Result<(), String> {
    let tmp = dest.with_extension("epub.part");
    let status = Command::new("curl")
        .args([
            "-fsSL",
            "--proto",
            "=https",
            "--max-time",
            "60",
            "-o",
        ])
        .arg(&tmp)
        .arg(url)
        .status()
        .map_err(|e| format!("curl の起動に失敗しました: {e}"))?;
    if !status.success() {
        let _ = fs::remove_file(&tmp);
        return Err(format!("ダウンロードに失敗しました ({url}): {status}"));
    }
    fs::rename(&tmp, dest).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("一時ファイルの配置に失敗しました: {e}")
    })
}

fn main() -> ExitCode {
    let mut target_dir = PathBuf::from("samples");
    let mut force = false;
    let mut verify_only = false;

    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--dir" => {
                let Some(val) = args.next() else {
                    eprintln!("ERROR: --dir にはパスが必要です");
                    usage();
                    return ExitCode::from(2);
                };
                target_dir = PathBuf::from(val);
            }
            "--force" => force = true,
            "--verify-only" => verify_only = true,
            "-h" | "--help" => {
                usage();
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("ERROR: 未知の引数: {other}");
                usage();
                return ExitCode::from(2);
            }
        }
    }

    if !verify_only && let Err(e) = fs::create_dir_all(&target_dir) {
        eprintln!(
            "ERROR: ディレクトリ作成に失敗しました ({}): {e}",
            target_dir.display()
        );
        return ExitCode::FAILURE;
    }

    let mut verified = 0usize;
    for book in SAMPLES {
        let path = target_dir.join(book.filename);
        let need_download = if verify_only {
            false
        } else if force || !path.exists() {
            true
        } else {
            match sha256_file(&path) {
                Ok(actual) if actual == book.sha256 => false,
                _ => true,
            }
        };

        if need_download {
            println!("Downloading {} -> {}", book.title, path.display());
            if let Err(e) = download_file(book.url, &path) {
                eprintln!("ERROR: {e}");
                return ExitCode::FAILURE;
            }
        } else if !path.exists() {
            eprintln!("ERROR: ファイルが存在しません: {}", path.display());
            return ExitCode::FAILURE;
        }

        match sha256_file(&path) {
            Ok(actual) if actual == book.sha256 => {
                println!("OK: {} ({})", book.filename, book.title);
                verified += 1;
            }
            Ok(actual) => {
                eprintln!(
                    "ERROR: SHA-256 不一致 ({}): expected={}, actual={}",
                    book.filename, book.sha256, actual
                );
                return ExitCode::FAILURE;
            }
            Err(e) => {
                eprintln!("ERROR: {e}");
                return ExitCode::FAILURE;
            }
        }
    }

    println!("Verified {verified}/{} sample EPUB files.", SAMPLES.len());
    ExitCode::SUCCESS
}
