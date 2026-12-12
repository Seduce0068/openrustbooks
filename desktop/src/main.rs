//! openrustbooks-desktop: バイナリのエントリポイント。
//!
//! アプリ本体は `openrustbooks_desktop` ライブラリ（`src/lib.rs`）にあり、
//! ここでは起動とエラー時の終了コードだけを扱う（ADR-0365）。

#[cfg(not(mobile))]
fn main() {
    if let Err(error) = openrustbooks_desktop::run() {
        eprintln!("error while running tauri application: {error}");
        std::process::exit(101);
    }
}

/// Tauri mobile entry point (for iOS/Android)
#[cfg(mobile)]
#[tauri::mobile_entry_point]
fn main() {
    if let Err(error) = openrustbooks_desktop::run() {
        log::error!("error while running tauri application: {error}");
    }
}
