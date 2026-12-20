---
type: Decision
title: "ADR-0372: GPUI Android を独立ワークスペースとして並行開発する（M1〜M4）"
description: "Tauri 2 Android を継続しつつ、com.openrustbooks.gpui の独立 workspace で GPUI Android を並行開発する決定。"
tags:
  - ADR
  - android
  - gpui
  - mobile
generated:
  by: dsh
  at: "2026-12-20T11:51:48+09:00"
status: accepted
---

## 背景

ADR-0370 は 2026年12月時点の GPUI Android 対応を評価し、Android 本番アプリは
Tauri 2（`com.openrustbooks.app`）を継続して GPUI Android は PoC 枠に留める決定を
記録した。一方で GPUI の GPU 描画性能と将来のモバイル IME・アクセシビリティ対応を
継続検証するため、既存アプリを置き換えずに並行開発する必要が生じた。

並行開発の制約は次のとおり。

- Tauri 2 Android、Web、Desktop、Linux `gpui/` のビルド・CI・リリースを変更しない。
- `gpui-android/` はルート `Cargo.toml` の workspace members に追加せず、
  独自の `Cargo.lock` を持つ独立ワークスペースとする。
- Android のパッケージ ID は既存 `com.openrustbooks.app` と区別するため
  `com.openrustbooks.gpui` とする。
- 書誌・章・EPUB 解析などの共有ロジックは
  `openrustbooks-core = { path = "../core" }` で再利用する。

### モバイル crate の評価結果（2026-12-20）

crates.io の公開情報と配布 Cargo.toml / README を確認した。

- `gpui-mobile` 0.1.0（2026-03-03 公開、作者は Balamurali Pandranki）は
  crates.io 配布物の依存が空で、公開 `lib.rs` は momentum スクロールのみを
  公開する。README 上の完全な Platform 実装は未公開の upstream `gpui` /
  `gpui_wgpu` を前提とし、そのままの依存追加では Android プラットフォームを
  提供しない。
- `gpui-pre-mobile` 0.1.0（2026-09-15 公開、longbridge/gpui-mobile）は
  crates.io の `gpui-pre = 0.3.5` と `gpui-pre-wgpu = 0.3.5` に版を固定し、
  Android 向けに `android-activity`、`ndk`、`jni` などを target 限定で使う。
  ライセンスは `GPL-3.0-or-later OR AGPL-3.0-or-later OR Apache-2.0` で、
  本リポジトリの `AGPL-3.0-or-later` と両立する。README は API 26+、
  Vulkan/GL 描画、IME 用 `GpuiInputActivity`、文書ピッカー用
  `GpuiPathPicker` の導入手順を記載している。
- 両 crate とも `rust-version` を宣言しておらず、Android 実機能は
  Android SDK / NDK と experimental な GPUI snapshot に依存する。
  ホスト CI の既定ビルドでは直接ビルドを前提にしない。

## 決定

- **Tauri 2 Android（`com.openrustbooks.app`）を本番アプリの正として継続する。**
  既存の署名付き APK リリース（ADR-0369）、Web/Desktop、Linux `gpui/` の
  CI とビルドパスは変更しない。
- **`gpui-android/` を独立ワークスペースとして並行開発する。**
  `[workspace]` と `gpui-android/Cargo.lock` を持ち、パッケージ ID は
  `com.openrustbooks.gpui`、共有ロジックは
  `openrustbooks-core = { path = "../core" }` を参照する。
- **M1 の既定ビルドは GPUI / モバイル crate から分離する。**
  `openrustbooks-gpui-android` は MSRV 1.95 の UI 非依存ライブラリとして、
  core 連携の EPUB 解析（`BookSummary`）と本棚モデル（`Shelf`）を
  ホスト環境と CI でテストする。`mobile` feature は既定 off とし、
  M2 のホスト接続に使う adapter 境界（`AndroidHostSpec` /
  `MobileHostAdapter`）だけを用意する。
- **M2 のモバイルプラットフォーム第一候補は `gpui-pre-mobile 0.1.0` とする。**
  `gpui-pre = 0.3.5` / `gpui-pre-wgpu = 0.3.5` と固定版を揃え、optional 依存として
  `mobile` feature 配下で評価する。`gpui-mobile 0.1.0` は公開 crate に
  完全な Platform 実装が無いため M1〜M2 の依存には採用しない。
- **M1 の Android 設定は最小限にとどめる。**
  `gpui-android/android/` に `com.openrustbooks.gpui` の namespace /
  applicationId、`AndroidManifest.xml`、`strings.xml` を置き、ネイティブ
  ライブラリ名 `openrustbooks_gpui_android` を設定する。描画・入力の実装は M2
  以降に分離する。
- **専用 CI `.github/workflows/gpui-android.yml` を追加する。**
  `gpui-android/**`、`core/**`、本 workflow を対象に、`gpui-android/` 内で
  `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、
  `cargo test --workspace` を実行する。
- ADR-0370 を本 ADR で後継する。Android 本番を Tauri 2 で継続する決定は
  維持しつつ、「GPUI Android は PoC 止まり」の部分を本 ADR で置き換える。

## マイルストーン M1→M4

- **M1（本 ADR / 本 PR）**: ADR 改定、`gpui-android/` 独立ワークスペース雛形、
  core 連携の EPUB 解析・本棚モデルと単体テスト、`com.openrustbooks.gpui` の
  最小 Android 設定、専用 CI。ホスト環境で fmt / clippy / test を通過させ、
  ルート workspace の `cargo metadata --no-deps --locked` を維持する。
- **M2（モバイルホスト実証）**: `mobile` feature に `gpui-pre-mobile 0.1.0` を
  optional 依存として接続し、`MobileHostAdapter` を実装する。`crate-type` に
  `cdylib` を追加し、`cargo-ndk` と Gradle で `com.openrustbooks.gpui` の
  debug APK を生成する。manifest を `GpuiInputActivity` / `GpuiPathPicker` 対応へ
  更新し、日本語 IME と SAF 文書選択を実機またはエミュレータで確認する。
  ホスト CI の既定ビルドは引き続きモバイル依存なしで維持する。
- **M3（リーダー MVP）**: 本棚・EPUB 表示・章移動・読書進捗と設定の永続化を
  core 型と接続し、Linux `gpui/` の表示状態と知見を再利用する。TalkBack・
  キーボード操作・ルビ／縦書きの未対応範囲を明示し、Tauri 2 版との差分を
  記録する。描画性能とメモリ使用量を実機で計測する。
- **M4（並行配布の判断）**: `com.openrustbooks.gpui` の署名付きビルド経路、
  配布・更新方針、Tauri 2 版との UX / 性能 / 保守コスト比較を整理し、
  本番昇格・並行配布継続・アーカイブのいずれかを別 ADR で決定する。
  それまで Tauri 2 Android をリリース正とする。

## 代替案と不採用理由

- **ADR-0370 の PoC 枠を維持する**: GPU 描画・モバイル IME の検証を進められず、
  将来の判断材料が増えないため、並行開発へ移行する。
- **ルート workspace へ追加する**: root の MSRV 1.95、wasm / Tauri Android の
  クロスビルドと CI に実験的依存・Android ツールチェーンが混入するため不採用。
- **`gpui-mobile 0.1.0` を今すぐ採用する**: crates.io 版に完全な Platform 実装が
  無く、未公開 upstream を前提とするため不採用。
- **`gpui-pre-mobile` を M1 から既定依存にする**: Android SDK/NDK と
  experimental GPUI snapshot がホスト CI を不安定にするため、M1 は adapter 層と
  `mobile` feature に分離し、M2 で評価する。
- **Tauri 2 Android を即時置換する**: 署名付き APK、WebView、IME / a11y の既存
  実装を失い、リリースリスクが高いため不採用。

## 結果・悪い影響

- Tauri 2 Android のリリース安定性を維持したまま、GPUI Android の技術検証を
  独立して進められる。専用 CI のパス絞り込みで常用 CI の時間増加を抑える。
- 一方で `gpui-pre-mobile` は実験的な外部 fork であり、GPUI 本体の版更新に
  追従する保守コスト、Android 実機ビルド・署名・IME / a11y / SAF の追加実装が
  残る。パッケージ ID を分けた二重配布の説明・サポートコストも発生する。
- 共有 core の変更は `gpui/**` と同様に `gpui-android/**` の CI も起動する。
- 戻し方は `gpui-android/` と専用 workflow を削除し、ADR-0370 の後継参照を
  取り消すだけで完結し、既存 Tauri 2 / Web / Desktop / Linux `gpui/` には
  影響しない。

## 検証

```bash
cd gpui-android
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

cd ..
cargo metadata --no-deps --locked
```

CI では `.github/workflows/gpui-android.yml` が同じ 3 コマンドを
`gpui-android/` で実行する。`AndroidManifest.xml`、Gradle の namespace /
applicationId、Rust の `ANDROID_PACKAGE_ID` が `com.openrustbooks.gpui` で
一致することもレビューで確認する。

## 参照

- [ADR-0352: Android アプリ版を Tauri 2 の Android target として追加](0352-android-app.md)
- [ADR-0354: GPUI 版ビューアのプロトタイプ追加](0354-gpui-viewer-prototype.md)
- [ADR-0366: GPUI ビューアの描画割当を削減し CI へ配線する](0366-gpui-render-state-and-ci.md)
- [ADR-0369: Android 署名付き APK を GitHub Actions で公開する](0369-android-signed-release-workflow.md)
- [ADR-0370: GPUI の Android アプリ化評価と Tauri 2 Android 継続方針](0370-gpui-android-evaluation.md)
- [`gpui-android/README.md`](../../gpui-android/README.md)
- [`gpui-android/Cargo.toml`](../../gpui-android/Cargo.toml)
- [`.github/workflows/gpui-android.yml`](../../.github/workflows/gpui-android.yml)
- [gpui-mobile (crates.io)](https://crates.io/crates/gpui-mobile)
- [itsbalamurali/gpui-mobile](https://github.com/itsbalamurali/gpui-mobile)
- [gpui-pre-mobile (crates.io)](https://crates.io/crates/gpui-pre-mobile)
- [longbridge/gpui-mobile](https://github.com/longbridge/gpui-mobile)
- [gpui-pre (crates.io)](https://crates.io/crates/gpui-pre)
