---
type: Decision
title: "ADR-0365: desktop を lib/main に分離し dead_code の全 package 許可を撤廃する"
description: "main.rs と lib を同一ソースで共有した結果必要だった dead_code = "allow" を、Tauri 2 公式構成へ合わせた lib/main 分離で不要にする決定。"
tags:
  - ADR
  - desktop
  - tauri
  - quality
generated:
  by: dsh (lead)
  at: "2026-12-13T01:30:00+09:00"
status: accepted
---

## 背景

`desktop/Cargo.toml` は `[lib] path = "src/main.rs"` として同一ソースを lib と
bin の両方でビルドし、その副作用（`#[cfg(not(mobile))] fn main` が lib 側で
dead_code になる）を `[lints.rust] dead_code = "allow"` で package 全体に対して
許容していた（ADR-0352）。この設定は desktop crate の全 target に及ぶため、
本当に未使用のコードを検出できなくなる。

## 決定

- `desktop/src/lib.rs` を新設し、`commands` / `state` / `window` のモジュール宣言と
  `run()`・plugin 登録・invoke_handler・window event を移す。
- `desktop/src/main.rs` は `openrustbooks_desktop::run()` を呼ぶだけの薄い
  エントリポイントにする（失敗時 `eprintln` + `exit(101)`、mobile は
  `#[tauri::mobile_entry_point]` を維持）。
- `[lib] path = "src/lib.rs"`、`crate-type = ["staticlib", "cdylib", "rlib"]`
  （iOS の staticlib / Android の cdylib 要件）。
- `[lints.rust] dead_code = "allow"` を削除する。

## 結果・悪い影響

- `cargo clippy -p openrustbooks-desktop --all-targets -- -D warnings` が
  dead_code を含めて通ることを確認済み。未使用コードの検出が再有効化される。
- Tauri 2 の公式レイアウト（`src-tauri/src/lib.rs` + 薄い `main.rs`）と一致する。
