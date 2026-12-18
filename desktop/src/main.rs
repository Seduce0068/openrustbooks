//! openrustbooks-desktop: バイナリのエントリポイント。
//!
//! アプリ本体は `openrustbooks_desktop` ライブラリ（`src/lib.rs`）にあり、
//! ここでは起動とエラー時の終了コードだけを扱う（ADR-0365）。

fn main() {
    if let Err(error) = openrustbooks_desktop::try_run() {
        eprintln!("error while running tauri application: {error}");
        std::process::exit(101);
    }
}
