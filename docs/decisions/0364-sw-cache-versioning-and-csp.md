---
type: Decision
title: "ADR-0364: Service Worker のキャッシュ名をビルドハッシュへ連動させ CSP を強化する"
description: "固定キャッシュ名による旧ハッシュ資産の蓄積を、ビルド成果物のハッシュ連動と Trunk post_build フックで解消し、CSP の connect-src を WebView の実利用に合わせて絞る決定。"
tags:
  - ADR
  - pwa
  - csp
  - build
generated:
  by: dsh (lead)
  at: "2026-12-13T01:30:00+09:00"
status: accepted
---

## 背景

`web/sw.js` の `CACHE_NAME` は `orb-shell-v1` 固定だった（ADR-0353 の未決定）。
Trunk は `.js` / `_bg.wasm` のファイル名に内容ハッシュを付けるため、ビルドのたびに
新しい URL が生まれる。固定キャッシュ名では `activate` の削除条件
（`CACHE_PREFIX` 一致かつ `!== CACHE_NAME`）が常に偽になり、実行時キャッシュへ
古いハッシュ資産が永久に蓄積する。

CSP については、`desktop/tauri.conf.json` の `connect-src` に
`https://api.openai.com` / `wss://api.openai.com` / `http://localhost:11434` が
残っていたが、AI 呼び出しは Rust 側（`reqwest` / `async-openai`）が行い、
WebView からは直接接続しない。不要な接続許可は攻撃面を広げるだけになる。

## 決定

- `web/sw.js` の `CACHE_VERSION` を `__ORB_SW_VERSION__` プレースホルダにし、
  `scripts/stamp-sw-version.sh` が dist 直下の `.js` / `.wasm` ファイル名一覧の
  sha256 先頭 12 桁で置換する。未置換時は `dev` へフォールバックし、SW 自体は
  従来どおり動作する。
- 注入は Trunk の `[[hooks]] stage = "post_build"` から行う。`post_build` は
  staging 書き出し後・dist 差し替え前なので `TRUNK_STAGING_DIR` 側を書き換える。
  `trunk build` と `trunk serve` の両方で単一の配線点になる。
- `scripts/check-frontend-dist.sh` に、`dist/sw.js` が未注入でないこと・
  `CACHE_VERSION` が 12 桁ハッシュであることの検査を追加する（fail-closed）。
- Service Worker の登録を `web/sw-register.js` へ外部化し、`web/index.html` から
  インライン script を 1 つ減らす。
- `connect-src` から WebView が使わない外部 AI オリジンを外す。あわせて
  `object-src 'none'` / `base-uri 'self'` / `form-action 'self'`（+ config のみ
  `frame-ancestors 'none'`）を追加し、`scripts/check-csp-consistency.sh` の
  既知 directive 集合へ反映する。

## 代替案と不採用理由

- **ビルド後スクリプトで `verify.sh` / `build-desktop.sh` の 2 箇所を sed 置換**:
  配線点が増え、`trunk serve`（WDIO / dev）で未注入のままになる。
- **`script-src` から `'unsafe-inline'` を除去**: Trunk が wasm 初期化のために
  インライン module script を必ず出力するため、除去するとアプリが起動しない。
  SW 登録の外部化だけ行い、`'unsafe-inline'` は維持する。
- **`web/build.rs` で版数を埋める**: build.rs は Trunk の dist を知らない。

## 結果・悪い影響

- ビルド内容が変わらなければキャッシュ名も変わらず、不要な再取得は起きない。
- `trunk serve` でも post_build フックが走るため、開発中も挙動が一致する。
- `'unsafe-inline'` が `script-src` に残る制約は変わらない（Trunk 依存）。
  解消には Trunk 側の設定追加かビルドパイプラインの置き換えが必要で、別 ADR とする。
