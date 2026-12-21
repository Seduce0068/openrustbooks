#!/usr/bin/env rust-script
#![forbid(unsafe_code)]

// Service Worker のキャッシュ名をビルド成果物の内容ハッシュへ連動させる（ADR-0364）。
//
// 使い方:
//   stamp-sw-version <dist-dir>   # dist を明示
//   stamp-sw-version              # $TRUNK_STAGING_DIR / web/dist を自動検出
//
// ハッシュ対象は dist 直下の .js / .wasm のファイル名（Trunk の filehash が
// 内容ハッシュを含む）。sw.js 自身は対象外（自己参照を避ける）。

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const PLACEHOLDER: &str = "__ORB_SW_VERSION__";

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

fn sha256_hex(data: &[u8]) -> String {
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
        0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];
    let mut msg = data.to_vec();
    let bit_len = (data.len() as u64) * 8;
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, word) in w.iter_mut().take(16).enumerate() {
            *word = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = String::with_capacity(64);
    for word in h {
        use std::fmt::Write;
        let _ = write!(&mut out, "{word:08x}");
    }
    out
}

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

fn resolve_dist(root_dir: &Path) -> Result<PathBuf, String> {
    if let Some(arg) = env::args_os().nth(1) {
        if !arg.is_empty() {
            return Ok(PathBuf::from(arg));
        }
    }
    if let Some(staging) = env::var_os("TRUNK_STAGING_DIR") {
        let p = PathBuf::from(staging);
        if p.is_dir() {
            return Ok(p);
        }
    }
    let fallback = root_dir.join("web/dist");
    if fallback.is_dir() {
        return Ok(fallback);
    }
    Err("dist ディレクトリを特定できません（引数か TRUNK_STAGING_DIR が必要）".to_string())
}

fn main() -> ExitCode {
    let sdir = script_dir();
    let root_dir = sdir.parent().unwrap_or_else(|| Path::new("."));

    let dist = match resolve_dist(root_dir) {
        Ok(d) => d,
        Err(msg) => {
            eprintln!("ERROR: {msg}");
            return ExitCode::from(2);
        }
    };

    let sw_file = dist.join("sw.js");
    if !sw_file.is_file() {
        eprintln!("ERROR: sw.js が見つかりません: {}", sw_file.display());
        return ExitCode::from(2);
    }

    let entries = match fs::read_dir(&dist) {
        Ok(rd) => rd,
        Err(err) => {
            eprintln!("ERROR: dist の読み取りに失敗しました: {err}");
            return ExitCode::FAILURE;
        }
    };

    let mut assets: Vec<String> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name != "sw.js" && (name.ends_with(".js") || name.ends_with(".wasm")) {
            assets.push(name);
        }
    }
    assets.sort();

    if assets.is_empty() {
        eprintln!(
            "ERROR: ハッシュ対象の .js / .wasm が dist にありません: {}",
            dist.display()
        );
        return ExitCode::FAILURE;
    }

    let mut joined = assets.join("\n");
    joined.push('\n');
    let digest = sha256_hex(joined.as_bytes());
    let version = &digest[..12];

    let text = match fs::read_to_string(&sw_file) {
        Ok(t) => t,
        Err(err) => {
            eprintln!("ERROR: sw.js の読み込みに失敗しました: {err}");
            return ExitCode::FAILURE;
        }
    };

    if !text.contains(PLACEHOLDER) {
        println!("sw.js は既に版数注入済みのためスキップ: {}", sw_file.display());
        return ExitCode::SUCCESS;
    }

    let updated = text.replace(PLACEHOLDER, version);
    if let Err(err) = fs::write(&sw_file, updated) {
        eprintln!("ERROR: sw.js の書き込みに失敗しました: {err}");
        return ExitCode::FAILURE;
    }

    println!("sw.js のキャッシュ版数を注入: {version} ({})", sw_file.display());
    ExitCode::SUCCESS
}
