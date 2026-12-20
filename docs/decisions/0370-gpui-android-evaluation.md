---
type: Decision
title: "ADR-0370: GPUI の Android アプリ化評価と Tauri 2 Android 継続方針"
description: "2026年12月時点の GPUI Android 対応状況を評価し、Android 本番アプリは Tauri 2 を継続しつつ GPUI Android は PoC 枠に留める決定。"
tags:
  - ADR
  - android
  - gpui
  - mobile
generated:
  by: gemini
  at: "2026-12-18T16:36:00+09:00"
status: superseded
superseded_by: "0372-gpui-android-parallel-workspace.md"
---

> 本 ADR は [ADR-0372](0372-gpui-android-parallel-workspace.md) により後継された。
> Android 本番を Tauri 2 で継続する決定は維持しつつ、GPUI Android は PoC 止まりのままに
> せず、`com.openrustbooks.gpui` の独立 workspace で並行開発する。

## 背景

`openrustbooks` は現在、デスクトップ・Android アプリ版に Tauri 2（`desktop/` + `web/`）、ネイティブ描画試作に
独立 workspace の `gpui/`（MSRV 1.100）を採用している（ADR-0352 / ADR-0366 / ADR-0369）。
Android 版でも GPUI ベースのネイティブアプリ化が可能か検討が必要になった。

2026年12月時点の一次情報を確認した結果は以下のとおり。

- 2026年12月9日に Zed Industries が GPUI を独立リポジトリ（`zed-industries/gpui`, Apache-2.0）へ分離したが、
  公式サポート対象はデスクトップ（macOS / Linux / Windows）中心であり、Android バックエンドの公式安定版は未提供。
- コミュニティでは `gpui-mobile` や `zed-android-port`（`gpui_android` + Vulkan 描画）などの実験的移植が存在するものの、
  日本語 IME・TalkBack アクセシビリティ・ルビ／縦書き組版・SAF（Storage Access Framework）連携は自前実装コストが高い。
- 一方、Tauri 2 Android は署名付き APK の自動リリース（ADR-0369）まで稼働済みで、`web/` 側の UI/UX 改善
  （セピアテーマ、明朝体、縦書き、進捗バー、片手タップ操作）を Web / Desktop / Android へ単一コードベースで展開できる。

## 決定

- **Android 本番アプリは Tauri 2（`desktop/` + `web/`）を継続する**。片手タップナビ・折りたたみツールバー・
  Intent 開封・`WebViewSmokeTest.kt` 拡充などの Android 向け改善は Tauri 2 経路で優先実装する。
- **GPUI Android は本番採用を見送り、PoC 評価枠とする**。公式 `zed-industries/gpui` が Android プラットフォーム
  バックエンドを公式サポートするまで、本リポジトリのリリース対象には含めない。
- 将来の GPUI Android 移行や併用を見据え、書誌・章モデル・読書進捗・検索・ローカル保存ロジックは UI 非依存のまま
  `core/` へ集約する原則を維持する。

## 結果・悪い影響

- Web / Desktop / Android の UI 改善投資が分散せず、署名付き APK リリースの安定性を維持できる。
- GPUI 版の 120 FPS GPU 描画メリットは当面デスクトップ試作（Linux 等）に限定される。
- 公式 GPUI に Android バックエンドが追加された段階で、本 ADR を再評価（supersede）する。

## 参照

- [ADR-0352: Android アプリ版を Tauri 2 の Android target として追加](0352-android-app.md)
- [ADR-0366: GPUI ビューアの描画割当を削減し CI へ配線する](0366-gpui-render-state-and-ci.md)
- [ADR-0369: Android 署名付き APK を GitHub Actions で公開する](0369-android-signed-release-workflow.md)
- [Runbook: Android ビルド手順](../runbook-mobile.md)
