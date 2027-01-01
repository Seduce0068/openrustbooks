#!/usr/bin/env rust-script
#![forbid(unsafe_code)]

// 検証済み dist の保持先が「リポジトリ外の絶対パス」であることを fail-closed で検査する。
// verify.sh の --dist 検証と CI の extra_gates で同じ判定を共有する（単一情報源）。
//
// 第 1 引数省略時は DIST_ROOT（未設定なら既定の保持先）を検査する。
// 第 2 引数に manifest.txt を渡すと、必須キー / e2e expected（コード出典の
// Checker::new(N) と一致）/ failed:0 / SHA256 行形式も検査する。
// 成功時は readlink -m で正規化した絶対パスを stdout へ出力する。
// 失敗時はパス不正が rc=2、manifest 不正／期待値抽出失敗が rc=1。
//
// 本スクリプトは毎回「拒否されるべきパスが実際に拒否されること」と
// 「manifest 形式検査が正負両方で機能すること」の自己検査を先に実行する。
//
// 元スクリプト: check-distribution-path.sh
// 注: 既定の保持先は元の固定パスではなく、$HOME を動的解決して組み立てる。

use std::env;
use std::fs;
use std::io::ErrorKind;
#[cfg(unix)]
use std::os::unix::fs::symlink;
use std::path::{Component, Path, PathBuf};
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

fn default_dist_root() -> String {
    let home = env::var_os("HOME")
        .or_else(|| env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_default();
    home.join(".local")
        .join("share")
        .join("openrustbooks-verified")
        .to_string_lossy()
        .into_owned()
}

// tools/verify-web-reader.rs と include 先 .rs の Checker::new(N) を抽出する。
fn strip_rust_noise(source: &str) -> String {
    let chars: Vec<char> = source.chars().collect();
    let mut out = String::with_capacity(source.len());
    let mut i = 0usize;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '/' && chars.get(i + 1) == Some(&'/') {
            i += 2;
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if ch == '/' && chars.get(i + 1) == Some(&'*') {
            i += 2;
            let mut depth = 1usize;
            while i < chars.len() && depth > 0 {
                if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
                    depth += 1;
                    i += 2;
                } else if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            out.push(' ');
            continue;
        }
        if (ch == 'r' || ch == 'b' || ch == 'c')
            && chars.get(i + 1).is_some_and(|next| *next == '"' || *next == '#')
        {
            let mut j = i + 1;
            let mut hashes = 0usize;
            while j < chars.len() && chars[j] == '#' {
                hashes += 1;
                j += 1;
            }
            if chars.get(j) == Some(&'"') {
                j += 1;
                while j < chars.len() {
                    if chars[j] == '"' {
                        let mut k = j + 1;
                        let mut count = 0usize;
                        while k < chars.len() && chars[k] == '#' && count < hashes {
                            count += 1;
                            k += 1;
                        }
                        if count == hashes {
                            j = k;
                            break;
                        }
                    }
                    j += 1;
                }
                out.push(' ');
                i = j;
                continue;
            }
        }
        if ch == '"' {
            i += 1;
            while i < chars.len() {
                if chars[i] == '\\' {
                    i += 2;
                } else if chars[i] == '"' {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
            out.push(' ');
            continue;
        }
        if ch == '\'' {
            if chars.get(i + 1) == Some(&'\\') {
                i += 4;
                continue;
            }
            if chars.get(i + 1).is_some() && chars.get(i + 2) == Some(&'\'') {
                i += 3;
                continue;
            }
        }
        out.push(ch);
        i += 1;
    }
    out
}

fn source_files(root_dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let entry = root_dir.join("tools/verify-web-reader.rs");
    if entry.is_file() {
        files.push(entry);
    }
    let dir = root_dir.join("tools/verify-web-reader");
    if dir.is_dir() {
        if let Ok(read_dir) = fs::read_dir(&dir) {
            let mut nested: Vec<PathBuf> = read_dir
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.is_file() && path.extension().is_some_and(|ext| ext == "rs"))
                .collect();
            nested.sort();
            files.extend(nested);
        }
    }
    files
}

fn extract_expected_count(root_dir: &Path) -> Result<i128, ()> {
    let source_file = root_dir.join("tools/verify-web-reader.rs");
    if !source_file.is_file() {
        eprintln!(
            "ERROR: 期待件数の出典が見つかりません: {}",
            source_file.display()
        );
        return Err(());
    }
    let mut found: Vec<i128> = Vec::new();
    let mut invalid = false;
    for path in source_files(root_dir) {
        let source = match fs::read_to_string(&path) {
            Ok(source) => source,
            Err(err) => {
                eprintln!("ERROR: 期待件数の出典を解析できません: {}", err);
                return Err(());
            }
        };
        let cleaned = strip_rust_noise(&source);
        let mut offset = 0usize;
        while let Some(pos) = cleaned[offset..].find("Checker::new(") {
            let open = offset + pos + "Checker::new(".len();
            let rest = &cleaned[open..];
            let trimmed = rest.trim_start();
            let skip_ws = rest.len() - trimmed.len();
            let digits_len = trimmed.bytes().take_while(|b| b.is_ascii_digit()).count();
            if digits_len > 0 {
                let after_digits = trimmed[digits_len..].trim_start();
                if after_digits.starts_with(')') {
                    if let Ok(value) = trimmed[..digits_len].parse::<i128>() {
                        if value > 0 {
                            found.push(value);
                        } else {
                            invalid = true;
                        }
                    } else {
                        invalid = true;
                    }
                } else {
                    invalid = true;
                }
            } else {
                invalid = true;
            }
            offset = open + skip_ws + digits_len + 1;
        }
    }
    if found.len() != 1 {
        eprintln!(
            "ERROR: Checker::new(...) の呼び出しは 1 件である必要があります（実際: {} 件）",
            found.len()
        );
        return Err(());
    }
    if invalid {
        eprintln!("ERROR: Checker::new(...) は正の整数リテラルである必要があります");
        return Err(());
    }
    Ok(found[0])
}

// Python の Path.resolve()/readlink -m 相当。
fn resolve_path(path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("/"))
            .join(path)
    };
    let mut existing = absolute.clone();
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    loop {
        match fs::canonicalize(&existing) {
            Ok(canonical) => {
                let mut resolved = canonical;
                for component in rest.iter().rev() {
                    if component == ".." {
                        resolved.pop();
                    } else if component != "." {
                        resolved.push(component);
                    }
                }
                return resolved;
            }
            Err(_) => match existing.file_name() {
                Some(name) => {
                    rest.push(name.to_os_string());
                    existing.pop();
                }
                None => break,
            },
        }
    }
    let mut out = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::RootDir => out.push("/"),
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(part) => out.push(part),
            Component::Prefix(prefix) => out.push(prefix.as_os_str()),
        }
    }
    out
}

fn check_path(candidate: &str, root_dir: &Path) -> Result<PathBuf, (i32, String)> {
    if candidate.is_empty() {
        return Err((2, "ERROR: 配布保持先が空です".to_string()));
    }
    if !Path::new(candidate).is_absolute() {
        return Err((
            2,
            format!(
                "ERROR: 配布保持先には絶対パスを指定してください: {}",
                candidate
            ),
        ));
    }
    let resolved = resolve_path(Path::new(candidate));
    let root_canon = match fs::canonicalize(root_dir) {
        Ok(canonical) => canonical,
        Err(_) => {
            return Err((
                2,
                format!(
                    "ERROR: リポジトリルートを正規化できません: {}",
                    root_dir.display()
                ),
            ))
        }
    };
    if resolved == root_canon || resolved.starts_with(&root_canon) {
        return Err((
            2,
            format!(
                "ERROR: 配布保持先はリポジトリ配下（{}）を指定できません: {}",
                root_canon.display(),
                resolved.display()
            ),
        ));
    }
    Ok(resolved)
}

fn is_sha_line(line: &str) -> bool {
    let bytes = line.as_bytes();
    bytes.len() >= 68
        && bytes[..64]
            .iter()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte))
        && bytes[64] == b' '
        && bytes[65] == b' '
        && bytes[66] == b'.'
        && bytes[67] == b'/'
}

fn line_matches_key(line: &str, key: &str) -> bool {
    match line.strip_prefix(key) {
        Some(rest) => rest.trim_start().starts_with(':'),
        None => false,
    }
}

fn e2e_expected_ok(line: &str, expected: i128) -> bool {
    let Some(rest) = line.strip_prefix("e2e expected") else {
        return false;
    };
    let rest = rest.trim_start();
    let Some(rest) = rest.strip_prefix(':') else {
        return false;
    };
    let rest = rest.trim_start();
    let Some(rest) = rest.strip_prefix(&expected.to_string()) else {
        return false;
    };
    rest.trim().is_empty()
}

fn e2e_result_ok(line: &str) -> bool {
    let Some(rest) = line.strip_prefix("e2e result") else {
        return false;
    };
    let rest = rest.trim_start();
    let Some(rest) = rest.strip_prefix(':') else {
        return false;
    };
    let rest = rest.trim_start();
    let Some(rest) = rest.strip_prefix("passed:") else {
        return false;
    };
    let rest = rest.trim_start();
    let mut chars = rest.chars();
    match chars.next() {
        Some(first) if first.is_ascii_digit() && first != '0' => {}
        _ => return false,
    }
    let mut rest = chars.as_str();
    while let Some(next) = rest.chars().next() {
        if next.is_ascii_digit() {
            rest = &rest[next.len_utf8()..];
        } else {
            break;
        }
    }
    let Some(rest) = rest.strip_prefix(',') else {
        return false;
    };
    let rest = rest.trim_start();
    let Some(rest) = rest.strip_prefix("failed:") else {
        return false;
    };
    let rest = rest.trim_start();
    let Some(rest) = rest.strip_prefix('0') else {
        return false;
    };
    rest.trim().is_empty()
}

fn check_manifest(manifest: &Path, expected: i128) -> Result<String, String> {
    if !manifest.is_file() {
        return Err(format!("manifest が見つかりません: {}", manifest.display()));
    }
    let text = match fs::read_to_string(manifest) {
        Ok(text) => text,
        Err(err) => {
            return Err(format!(
                "manifest を読み込めません: {} ({})",
                manifest.display(),
                err
            ))
        }
    };
    let lines: Vec<&str> = text.lines().collect();

    const REQUIRED_KEYS: [&str; 12] = [
        "commit sha",
        "verified at",
        "rustc",
        "trunk",
        "e2e expected",
        "e2e result",
        "browser executable",
        "browser path",
        "browser version",
        "static port",
        "cdp port",
        "source dist",
    ];
    for key in REQUIRED_KEYS {
        if !lines.iter().any(|line| line_matches_key(line, key)) {
            return Err(format!(
                "manifest に必須キーがありません: {} ({})",
                key,
                manifest.display()
            ));
        }
    }

    if !text.contains("SHA256 (relative paths under dist):") {
        return Err(format!(
            "manifest に SHA256 セクションがありません: {}",
            manifest.display()
        ));
    }
    if !lines.iter().any(|line| e2e_expected_ok(line, expected)) {
        return Err(format!(
            "manifest の e2e expected が {} ではありません: {}",
            expected,
            manifest.display()
        ));
    }
    if !lines.iter().any(|line| e2e_result_ok(line)) {
        return Err(format!(
            "manifest の e2e result が passed>=1 / failed: 0 ではありません: {}",
            manifest.display()
        ));
    }

    let sha_lines = lines.iter().filter(|line| is_sha_line(line)).count();
    if sha_lines < 1 {
        return Err(format!(
            "manifest に有効な SHA256 行がありません: {}",
            manifest.display()
        ));
    }

    Ok(format!("manifest format OK: {}", manifest.display()))
}

fn make_temp_dir() -> Option<PathBuf> {
    let base = env::temp_dir();
    for attempt in 0..1000u32 {
        let candidate = base.join(format!(
            "openrustbooks-dist-{}-{}",
            std::process::id(),
            attempt
        ));
        match fs::create_dir(&candidate) {
            Ok(()) => return Some(candidate),
            Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
            Err(_) => return None,
        }
    }
    None
}

fn expect_path_reject(candidate: &str, root_dir: &Path) -> bool {
    match check_path(candidate, root_dir) {
        Err((2, _)) => true,
        Ok(_) => {
            eprintln!(
                "ERROR: 自己検査失敗: 拒否されるべきパスが rc=0 でした: {}",
                candidate
            );
            false
        }
        Err((code, _)) => {
            eprintln!(
                "ERROR: 自己検査失敗: 拒否されるべきパスが rc={} でした: {}",
                code, candidate
            );
            false
        }
    }
}

fn manifest_fixture(expected: i128) -> String {
    format!(
        "openrustbooks verified distribution manifest\n\
         ============================================\n\
         commit sha   : 0123456789abcdef0123456789abcdef01234567\n\
         verified at  : 2026-11-22T01:02:03Z\n\
         rustc        : rustc 1.95.0\n\
         trunk        : trunk 0.22.1\n\
         e2e expected : {}\n\
         e2e result   : passed: {}, failed: 0\n\
         browser executable : google-chrome\n\
         browser path       : /usr/bin/google-chrome\n\
         browser version    : Google Chrome 1.2.3\n\
         static port       : 8099\n\
         cdp port          : 9222\n\
         source dist  : temporary DIST_DIR (removed by trap on exit)\n\
         \n\
         SHA256 (relative paths under dist):\n\
         0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  ./index.html\n",
        expected, expected
    )
}

fn replace_expected_line(text: &str, new_value: i128) -> String {
    let mut out = String::new();
    for line in text.lines() {
        let replaced = match line.strip_prefix("e2e expected") {
            Some(rest) if rest.trim_start().starts_with(':') => {
                format!("e2e expected : {}", new_value)
            }
            _ => line.to_string(),
        };
        out.push_str(&replaced);
        out.push('\n');
    }
    out
}

// sed 's/passed:[[:space:]]*[0-9][0-9]*/passed: 0/'（各行の最初の一致のみ）。
fn replace_passed(text: &str) -> String {
    let mut out = String::new();
    for line in text.lines() {
        let chars: Vec<char> = line.chars().collect();
        let mut replaced = String::new();
        let mut i = 0usize;
        let mut done = false;
        while i < chars.len() {
            if !done {
                let rest: String = chars[i..].iter().collect();
                if let Some(after) = rest.strip_prefix("passed:") {
                    let mut j = i + "passed:".len();
                    while j < chars.len() && chars[j].is_whitespace() {
                        j += 1;
                    }
                    let digits_start = j;
                    while j < chars.len() && chars[j].is_ascii_digit() {
                        j += 1;
                    }
                    if j > digits_start {
                        replaced.push_str("passed: 0");
                        i = j;
                        done = true;
                        let _ = after;
                        continue;
                    }
                }
            }
            replaced.push(chars[i]);
            i += 1;
        }
        out.push_str(&replaced);
        out.push('\n');
    }
    out
}

fn self_test(root_dir: &Path, expected: i128) -> bool {
    if !expect_path_reject(&root_dir.to_string_lossy(), root_dir) {
        return false;
    }
    if !expect_path_reject("relative-dist", root_dir) {
        return false;
    }
    let root_name = root_dir
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_default();
    let tricky = root_dir.join("..").join(root_name).join("dist");
    if !expect_path_reject(&tricky.to_string_lossy(), root_dir) {
        return false;
    }

    let tmp = match make_temp_dir() {
        Some(tmp) => tmp,
        None => return false,
    };
    #[cfg(unix)]
    {
        let inside = tmp.join("inside");
        if symlink(root_dir, &inside).is_err() {
            let _ = fs::remove_dir_all(&tmp);
            return false;
        }
        if !expect_path_reject(&inside.to_string_lossy(), root_dir) {
            let _ = fs::remove_dir_all(&tmp);
            return false;
        }
    }
    // repo 外の一時ディレクトリ自体は受け入れられる（正の制御）。
    if check_path(&tmp.to_string_lossy(), root_dir).is_err() {
        eprintln!("ERROR: 自己検査失敗: repo 外の一時ディレクトリが拒否されました");
        let _ = fs::remove_dir_all(&tmp);
        return false;
    }

    let fixture = tmp.join("manifest.txt");
    if fs::write(&fixture, manifest_fixture(expected)).is_err() {
        let _ = fs::remove_dir_all(&tmp);
        return false;
    }
    if check_manifest(&fixture, expected).is_err() {
        eprintln!("ERROR: 自己検査失敗: 正常 fixture が拒否されました");
        let _ = fs::remove_dir_all(&tmp);
        return false;
    }

    let good = fs::read_to_string(&fixture).unwrap_or_default();

    let bad_expected_path = tmp.join("bad-expected.txt");
    if fs::write(&bad_expected_path, replace_expected_line(&good, expected + 1)).is_err() {
        let _ = fs::remove_dir_all(&tmp);
        return false;
    }
    if check_manifest(&bad_expected_path, expected).is_ok() {
        eprintln!(
            "ERROR: 自己検査失敗: e2e expected={} が受け入れられました",
            expected + 1
        );
        let _ = fs::remove_dir_all(&tmp);
        return false;
    }

    let bad_passed_path = tmp.join("bad-passed.txt");
    if fs::write(&bad_passed_path, replace_passed(&good)).is_err() {
        let _ = fs::remove_dir_all(&tmp);
        return false;
    }
    if check_manifest(&bad_passed_path, expected).is_ok() {
        eprintln!("ERROR: 自己検査失敗: passed: 0 が受け入れられました");
        let _ = fs::remove_dir_all(&tmp);
        return false;
    }

    let bad_failed_path = tmp.join("bad-failed.txt");
    if fs::write(
        &bad_failed_path,
        good.replacen("failed: 0", "failed: 1", 1),
    )
    .is_err()
    {
        let _ = fs::remove_dir_all(&tmp);
        return false;
    }
    if check_manifest(&bad_failed_path, expected).is_ok() {
        eprintln!("ERROR: 自己検査失敗: failed: 1 が受け入れられました");
        let _ = fs::remove_dir_all(&tmp);
        return false;
    }

    let bad_sha_path = tmp.join("bad-sha.txt");
    let bad_sha: String = good
        .lines()
        .filter(|line| !is_sha_line(line))
        .map(|line| format!("{}\n", line))
        .collect();
    if fs::write(&bad_sha_path, bad_sha).is_err() {
        let _ = fs::remove_dir_all(&tmp);
        return false;
    }
    if check_manifest(&bad_sha_path, expected).is_ok() {
        eprintln!("ERROR: 自己検査失敗: SHA256 行欠落が受け入れられました");
        let _ = fs::remove_dir_all(&tmp);
        return false;
    }

    let _ = fs::remove_dir_all(&tmp);
    eprintln!("distribution-path self-test OK");
    true
}

fn main() -> ExitCode {
    let root_dir = script_dir()
        .parent()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));

    let expected = match extract_expected_count(&root_dir) {
        Ok(value) => value,
        Err(()) => return ExitCode::from(1),
    };

    let mut args: Vec<String> = env::args().skip(1).collect();
    if args.first().map(String::as_str) != Some("--no-self-test") {
        if !self_test(&root_dir, expected) {
            return ExitCode::from(1);
        }
    } else {
        args.remove(0);
    }

    let dist_root = match args.first() {
        Some(value) if !value.is_empty() => value.clone(),
        _ => match env::var("DIST_ROOT") {
            Ok(value) if !value.is_empty() => value,
            _ => default_dist_root(),
        },
    };

    let resolved = match check_path(&dist_root, &root_dir) {
        Ok(path) => path,
        Err((code, message)) => {
            eprintln!("{}", message);
            return ExitCode::from(u8::try_from(code).unwrap_or(1));
        }
    };
    if args.len() >= 2 {
        match check_manifest(Path::new(&args[1]), expected) {
            Ok(message) => println!("{}", message),
            Err(message) => {
                eprintln!("ERROR: {}", message);
                return ExitCode::from(1);
            }
        }
    }
    println!("{}", resolved.display());
    ExitCode::SUCCESS
}
