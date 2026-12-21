#!/usr/bin/env rust-script
#![forbid(unsafe_code)]

// serde_yaml / tikv-jemalloc-sys の Cargo.lock 残存を fail-closed で検査する。
//
// 判定の考え方（既定は失敗、明示例外のみ通過）:
//   1. Cargo.lock に crate が無く依存ツリーからも到達不能なら通過（消去済み）。
//   2. 依存ツリーから到達できる場合は、下記の既知例外テーブルに一致し、
//      かつ有効期限内、かつ逆依存経路が想定どおりの場合のみ通過。
//   3. それ以外（新しい必須経路・想定外の中間依存・期限切れ・lock のみの残存）は失敗。
//
// 負向テスト専用の環境変数（DEP_HYGIENE_TEST_MODE=1 のときだけ有効）:
//   DEP_HYGIENE_TEST_MODE テストモード明示フラグ（0 / 1 のみ許可）。
//   DEP_HYGIENE_TODAY     ISO date (YYYY-MM-DD)。
//   DEP_HYGIENE_TREE_DIR  <crate>.tree 形式の cargo tree 出力ディレクトリ。
//   DEP_HYGIENE_MANIFEST  検査対象の Cargo.toml パス。

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

const EXPECTED_RUMDL_DECL: &str = r#"rumdl = { version = "0.3", default-features = false }"#;

struct Exception {
    crate_name: &'static str,
    id: &'static str,
    expiry: &'static str,
    chain: &'static [&'static str],
    reason: &'static str,
}

const EXCEPTIONS: &[Exception] = &[
    Exception {
        crate_name: "serde_yaml",
        id: "EXC-DEP-001",
        expiry: "2027-03-31",
        chain: &["rumdl"],
        reason: "rumdl v0.3.x（ルート lock 0.3.2 / gpui lock 0.3.4）の非 optional 依存。core は rumdl を default-features=false で宣言済みだが、rumdl 本体が serde_yaml をハード依存するため lock に残存する。rumdl 側の削除には依存更新が必要でスコープ外のため、期限まで明示例外とする。",
    },
    Exception {
        crate_name: "tikv-jemalloc-sys",
        id: "EXC-DEP-002",
        expiry: "2027-03-31",
        chain: &["tikv-jemallocator", "rumdl"],
        reason: "rumdl v0.3.x（ルート lock 0.3.2 / gpui lock 0.3.4）の native target 向け非 optional 依存 tikv-jemallocator 経由（wasm ターゲットでは入らない）。core の rumdl は default-features=false だが rumdl 本体がハード依存するため lock に残存する。依存更新はスコープ外のため期限まで明示例外とする。",
    },
];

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

fn is_valid_iso_date(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    let y: u32 = match s[0..4].parse() {
        Ok(v) => v,
        Err(_) => return false,
    };
    let m: u32 = match s[5..7].parse() {
        Ok(v) => v,
        Err(_) => return false,
    };
    let d: u32 = match s[8..10].parse() {
        Ok(v) => v,
        Err(_) => return false,
    };
    if !(1..=12).contains(&m) || d == 0 {
        return false;
    }
    let leap = (y % 4 == 0 && y % 100 != 0) || (y % 400 == 0);
    let max_d = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    d <= max_d
}

fn resolve_today(test_mode: bool) -> Result<String, String> {
    if test_mode {
        if let Ok(val) = env::var("DEP_HYGIENE_TODAY") {
            if !is_valid_iso_date(&val) {
                return Err(format!("日付形式または実在性が不正です: {val}"));
            }
            return Ok(val);
        }
    }
    let out = Command::new("date")
        .arg("+%F")
        .output()
        .map_err(|e| format!("現在日付を取得できません: {e}"))?;
    if !out.status.success() {
        return Err("現在日付を取得できません".to_string());
    }
    let today = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !is_valid_iso_date(&today) {
        return Err(format!("日付形式が不正です: {today}"));
    }
    Ok(today)
}

fn is_rumdl_decl(line: &str) -> bool {
    let trimmed = line.trim_start();
    if let Some(rest) = trimmed.strip_prefix("rumdl") {
        return rest.trim_start().starts_with('=');
    }
    false
}

fn check_rumdl_featureless(manifest: &Path) -> bool {
    let content = match fs::read_to_string(manifest) {
        Ok(c) => c,
        Err(err) => {
            eprintln!("ERROR: {} の読み込みに失敗しました: {err}", manifest.display());
            return false;
        }
    };
    let mut decl_count = 0usize;
    let mut expected_count = 0usize;
    for (idx, line) in content.lines().enumerate() {
        if is_rumdl_decl(line) {
            decl_count += 1;
            if line == EXPECTED_RUMDL_DECL {
                expected_count += 1;
            } else {
                eprintln!(
                    "ERROR: {}:{} の rumdl 宣言が期待と異なります: {line}",
                    manifest.display(),
                    idx + 1
                );
            }
        }
    }
    if expected_count != 1 {
        eprintln!(
            "ERROR: {} の rumdl featureless 宣言は 1 行必要です（実際: {expected_count} 行）",
            manifest.display()
        );
    }
    expected_count == 1 && decl_count == expected_count
}

fn lock_has_crate(lock_content: &str, crate_name: &str) -> bool {
    let needle = format!("name = \"{crate_name}\"");
    lock_content.contains(&needle)
}

enum TreeFetch {
    Ok(String),
    NotFound,
    Err,
}

fn fetch_tree(
    crate_name: &str,
    lock_dir: &Path,
    test_tree_dir: Option<&Path>,
) -> TreeFetch {
    if let Some(dir) = test_tree_dir {
        let fixture = dir.join(format!("{crate_name}.tree"));
        if !fixture.is_file() {
            eprintln!("ERROR: 負向テスト用 fixture が見つかりません: {}", fixture.display());
            return TreeFetch::Err;
        }
        return match fs::read_to_string(&fixture) {
            Ok(text) => TreeFetch::Ok(text),
            Err(err) => {
                eprintln!("ERROR: fixture 読み込み失敗: {err}");
                TreeFetch::Err
            }
        };
    }

    let out = match Command::new("cargo")
        .current_dir(lock_dir)
        .args(["tree", "-i", crate_name, "--prefix", "none", "--depth", "1", "--locked", "--offline"])
        .output()
    {
        Ok(o) => o,
        Err(err) => {
            eprintln!("ERROR: cargo tree -i {crate_name} の起動に失敗しました: {err}");
            return TreeFetch::Err;
        }
    };

    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();

    if !out.status.success() {
        if stdout.trim().is_empty() && stderr.contains("did not match any packages") {
            return TreeFetch::NotFound;
        }
        eprintln!(
            "ERROR: cargo tree -i {crate_name} が失敗しました (status={})",
            out.status
        );
        if !stderr.is_empty() {
            eprint!("{stderr}");
        }
        return TreeFetch::Err;
    }

    TreeFetch::Ok(stdout)
}

fn verify_hop(tree_out: &str, current: &str, expected: &str) -> bool {
    let mut count = 0usize;
    let mut matched = 0usize;

    for line in tree_out.lines() {
        if line.is_empty() {
            continue;
        }
        let name = line.split(' ').next().unwrap_or("");
        if name == current {
            continue;
        }
        count += 1;
        if name == expected {
            matched += 1;
        } else {
            eprintln!("  想定外の逆依存: {line}");
        }
    }

    if count != 1 || matched != 1 {
        eprintln!(
            "  {current} の直接逆依存は {expected} のみである必要があります（観測: {count} 件 / 一致: {matched} 件）"
        );
        return false;
    }
    true
}

fn check_crate(
    exc: &Exception,
    lock_content: &str,
    lock_dir: &Path,
    today: &str,
    test_tree_dir: Option<&Path>,
) -> bool {
    let crate_name = exc.crate_name;
    let in_lock = lock_has_crate(lock_content, crate_name);
    match fetch_tree(crate_name, lock_dir, test_tree_dir) {
        TreeFetch::NotFound => {
            if in_lock {
                eprintln!(
                    "ERROR: {crate_name} は Cargo.lock に残存していますが依存ツリーから到達できません（未使用依存の残存）"
                );
                return false;
            }
            println!("OK: {crate_name} は Cargo.lock / 依存ツリーの両方に存在しません（例外不要）");
            return true;
        }
        TreeFetch::Err => return false,
        TreeFetch::Ok(_) => {
            if !in_lock {
                eprintln!(
                    "ERROR: {crate_name} は依存ツリーに存在しますが Cargo.lock にありません（判定不能）"
                );
                return false;
            }
        }
    }

    if today > exc.expiry {
        eprintln!(
            "ERROR: 既知例外 {} ({crate_name}) は期限切れです: today={today}, expiry={}",
            exc.id, exc.expiry
        );
        return false;
    }

    if exc.chain.is_empty() {
        eprintln!("ERROR: 既知例外 {} ({crate_name}) の許容経路が定義されていません", exc.id);
        return false;
    }

    let mut current = crate_name;
    for hop in exc.chain {
        let tree_out = match fetch_tree(current, lock_dir, test_tree_dir) {
            TreeFetch::Ok(out) => out,
            TreeFetch::NotFound => {
                eprintln!("ERROR: 経路途中の {current} の依存ツリーを取得できません (not found)");
                return false;
            }
            TreeFetch::Err => {
                eprintln!("ERROR: 経路途中の {current} の依存ツリーを取得できません");
                return false;
            }
        };
        if !verify_hop(&tree_out, current, hop) {
            eprintln!(
                "ERROR: {crate_name} に既知例外 {} 以外の必須依存経路があります (from={current}, expected={hop})",
                exc.id
            );
            return false;
        }
        current = hop;
    }

    println!(
        "OK: {crate_name} は既知例外 {} として許容 (expiry={}, chain={})",
        exc.id,
        exc.expiry,
        exc.chain.join(" ")
    );
    println!("    理由: {}", exc.reason);
    true
}

fn main() -> ExitCode {
    let sdir = script_dir();
    let root_dir = sdir.parent().unwrap_or_else(|| Path::new(".")).to_path_buf();

    let lock_file = match env::args_os().nth(1) {
        Some(arg) => {
            if arg.is_empty() {
                eprintln!("ERROR: lock パス引数が空です（省略するか有効なパスを指定）");
                return ExitCode::FAILURE;
            }
            PathBuf::from(arg)
        }
        None => root_dir.join("Cargo.lock"),
    };

    if !lock_file.is_file() {
        eprintln!("ERROR: Cargo.lock が見つかりません: {}", lock_file.display());
        return ExitCode::FAILURE;
    }
    let lock_dir = match lock_file.parent().and_then(|p| {
        if p.as_os_str().is_empty() {
            Some(Path::new("."))
        } else {
            Some(p)
        }
    }) {
        Some(d) => match fs::canonicalize(d) {
            Ok(c) => c,
            Err(err) => {
                eprintln!("ERROR: lock の親ディレクトリを解決できません: {err}");
                return ExitCode::FAILURE;
            }
        },
        None => {
            eprintln!("ERROR: lock の親ディレクトリを解決できません: {}", lock_file.display());
            return ExitCode::FAILURE;
        }
    };

    let test_mode_raw = env::var("DEP_HYGIENE_TEST_MODE").unwrap_or_else(|_| "0".to_string());
    if test_mode_raw != "0" && test_mode_raw != "1" {
        eprintln!("ERROR: DEP_HYGIENE_TEST_MODE は 1 のみ許可されています: {test_mode_raw}");
        return ExitCode::FAILURE;
    }
    let test_mode = test_mode_raw == "1";

    for hook in ["DEP_HYGIENE_TODAY", "DEP_HYGIENE_TREE_DIR", "DEP_HYGIENE_MANIFEST"] {
        if env::var_os(hook).is_some() && !test_mode {
            eprintln!(
                "ERROR: テスト用環境変数 {hook} が設定されています。通常実行では使用できません（DEP_HYGIENE_TEST_MODE=1 を明示してください）"
            );
            return ExitCode::FAILURE;
        }
    }

    let today = match resolve_today(test_mode) {
        Ok(d) => d,
        Err(msg) => {
            eprintln!("ERROR: {msg}");
            return ExitCode::FAILURE;
        }
    };

    let manifest = if test_mode {
        match env::var_os("DEP_HYGIENE_MANIFEST") {
            Some(m) => PathBuf::from(m),
            None => root_dir.join("core/Cargo.toml"),
        }
    } else {
        root_dir.join("core/Cargo.toml")
    };
    if !manifest.is_file() {
        eprintln!("ERROR: 検査対象の Cargo.toml が見つかりません: {}", manifest.display());
        return ExitCode::FAILURE;
    }
    if !check_rumdl_featureless(&manifest) {
        eprintln!(
            "ERROR: rumdl の featureless 宣言が壊れており依存例外を適用できません: {}",
            manifest.display()
        );
        return ExitCode::FAILURE;
    }

    let lock_content = match fs::read_to_string(&lock_file) {
        Ok(c) => c,
        Err(err) => {
            eprintln!("ERROR: {} の読み込みに失敗しました: {err}", lock_file.display());
            return ExitCode::FAILURE;
        }
    };

    let test_tree_dir = if test_mode {
        env::var_os("DEP_HYGIENE_TREE_DIR").map(PathBuf::from)
    } else {
        None
    };

    let mut failed = false;
    for exc in EXCEPTIONS {
        if !check_crate(exc, &lock_content, &lock_dir, &today, test_tree_dir.as_deref()) {
            failed = true;
        }
    }

    if failed {
        eprintln!("ERROR: 依存 hygiene ゲートに失敗しました");
        return ExitCode::FAILURE;
    }

    println!("依存 hygiene ゲート成功");
    ExitCode::SUCCESS
}
