#!/usr/bin/env rust-script
#![forbid(unsafe_code)]

// Web 版 EPUB リーダーのエンドツーエンド検証（Chrome DevTools Protocol）。
//
// trunk のビルド成果物を静的配信し、ヘッドレス Chrome で
// ファイル選択 → 章表示 → 相対リンク移動 → サニタイズを確認する。
//
// 使い方:
//     cd web && trunk build --dist dist
//     cd .. && rust-script tools/verify-web-reader.rs --dist web/dist
//
// 必要なもの: Chrome または Chromium、静的配信と CDP クライアントは std のみ。
// サンプル EPUB は一時ディレクトリに生成する。
include!("verify-web-reader/constants.rs");
include!("verify-web-reader/json.rs");
include!("verify-web-reader/binary.rs");
include!("verify-web-reader/net_http.rs");
include!("verify-web-reader/net_ws.rs");
include!("verify-web-reader/core_part1.rs");
include!("verify-web-reader/core_part2.rs");
include!("verify-web-reader/core_part3.rs");
include!("verify-web-reader/core_part4.rs");
include!("verify-web-reader/chunk_1.rs");
include!("verify-web-reader/chunk_2.rs");
include!("verify-web-reader/chunk_3a.rs");
include!("verify-web-reader/chunk_3b.rs");
include!("verify-web-reader/chunk_4a.rs");
include!("verify-web-reader/chunk_4b.rs");
include!("verify-web-reader/chunk_5a.rs");
include!("verify-web-reader/chunk_5b.rs");
include!("verify-web-reader/chunk_6.rs");
include!("verify-web-reader/chunk_7.rs");
include!("verify-web-reader/chunk_8.rs");
include!("verify-web-reader/chunk_9.rs");

fn main() -> ExitCode {
    let code = run_main();
    ExitCode::from(code.clamp(0, 255) as u8)
}
