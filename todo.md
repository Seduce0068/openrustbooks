---
type: Todo
title: "openrustbooks プロジェクトTODO"
description: "openrustbooks 固有の未着手・進行中タスク管理（完了済み 201 件は docs/todo-archive.md へ退避）"
tags:
  - todo
  - openrustbooks
  - tasks
generated:
  by: "gemini"
  at: "2026-12-18T18:45:00+09:00"
status: "current"
---

## 進行中

（項目なし）

## 未着手

### 優先度: 高

- [ ] 【CI 復旧】直近の CI `extra_gates` 失敗（exit code 1）の原因をローカルで特定し修正する。
- [ ] 【desktop dead_code 復旧】`desktop/src/lib.rs` と `desktop/src/main.rs` を分離し、
      `desktop/Cargo.toml` のパッケージ全体 `[lints.rust] dead_code = "allow"` を撤廃する。

### 優先度: 中

- [ ] 【web モジュール分割】7,404 行の単一ファイル `web/src/lib.rs` を
      `pages/`・`components/`・`state/`・`ipc/` 等へ段階的に分割する。
- [ ] 【依存 feature 最適化】`web/Cargo.toml`・`core/Cargo.toml` の未使用 `web-sys` feature を
      `cargo check --target wasm32-unknown-unknown` で検証しつつ削減し、
      ルート `Cargo.toml` の `tokio = { features = ["full"] }` 継承を見直す。
- [ ] 【Android 実 WebView 確認】`android-test/androidTest/WebViewSmokeTest.kt` は現状維持
      （ホームの `h1` とナビゲーションリンク検証、ADR-0356 により `@Ignore` 継続）。
      Wave 1〜3 のリーダー UI とローカル変換パネルは Web / Desktop / Android 共通コードで提供されるため、
      実機 WebView の手動確認観点を整理し、instrumented test の拡充・再有効化は別途判断する。

### 優先度: 低

- [ ] 【ドキュメント整理】91KB の `README.md` と肥大化した `GOAL.md` の完了記録セクションを整理し、
      初見の導線を簡潔化する。
- [ ] 【ツール設定除外】`.serena/project.yml` の追跡要否を確認し、不要なら `.gitignore` へ移す。

## 完了

- 2026-12-18: 【GPUI CI 配線】`.github/workflows/gpui.yml` が `gpui/**`・`core/**`・
  `scripts/verify-gpui.sh` 等を paths 条件に `scripts/verify-gpui.sh` を実行することを確認し、
  CI 配線済みとして完了。Android 手動スモーク確認チェックリストと
  `WebViewSmokeTest.kt` 再有効化判断条件は `docs/runbook-mobile.md` に追記した。
- 2026-12-18: PR #34・#35 を反映。
  - GPUI: 折りたたみ目次パネル（クリックで章移動、`g` キーで開閉）。
  - Web: オフライン小説のローカル EPUB3 変換パネル（`core/src/wasm/web_novel.rs`、ダウンロード／すぐに開く）。
- 2026-12-18: Wave 1〜3（PR #25〜#33）を反映。
  - パブリックドメイン EPUB サンプル 5 冊のカタログと SHA-256 検証付き取得スクリプト（`samples/README.md` / `scripts/fetch-samples.rs`）。
  - Web リーダー: セピアテーマ、縦書き、折りたたみ目次、集中モード、章内検索、モバイルタップゾーン、進捗バー、EPUB ドラッグ＆ドロップ。
  - GPUI: テーマ（ダーク / ライト / セピア）、フォントサイズ、章進捗バー。
  - ADR-0370（GPUI Android 評価）・ADR-0371（Web 小説ローカル保存・礼儀フェッチャー）と `core/src/web_novel.rs`。
- 2026-12-06 以前の完了タスク 201 件は [docs/todo-archive.md](docs/todo-archive.md) へ退避済み。
