---
type: Decision
title: "ADR-0369: Android 署名付き APK を GitHub Actions で公開する"
description: "v* タグ push で Tauri Android の署名済み app-universal-release.apk と SHA256SUMS.txt を GitHub Releases へ自動公開し、モバイル入口点と wasm-opt の既存不具合も修復する決定。"
tags:
  - ADR
  - android
  - release
  - ci
generated:
  by: dsh (lead)
  at: "2026-12-18T12:13:32+09:00"
status: accepted
---

## 背景

Android APK はローカル手順（[ADR-0352](0352-android-app.md)）でしか生成できず、
署名済み成果物の公開経路が無かった。スマホの更新管理アプリ（Obtainium 等）から
継続的に取得・上書き更新できるよう、タグ起点で署名・公開する仕組みが必要になった。

実装の検証中に、既存のビルド経路に次の 3 件の不具合を確認した。

- `cargo tauri android build` は Android がライブラリを直接リンクするため、
  `tauri::mobile_entry_point` が `desktop/src/lib.rs` に無いと runtime symbol の
  検証で失敗する。ADR-0365 の lib/main 分離後、属性は `desktop/src/main.rs` に
  だけ残っていた。
- `trunk build --release` の wasm-opt 131 は、Rust が出力した `memory.copy` /
  `memory.fill` と既定の wasm target features を検証できず失敗する
  （`docs/runbook-mobile.md` の既知問題）。
- `desktop/tauri.conf.json` は version を持たない契約（`scripts/check-version-consistency.sh`）
  のため、tauri-cli 2.12.6 は Android の `versionName` / `versionCode` を
  既定値 `1.0` / `1` で生成する。

既存の署名鍵（PKCS12、alias `upload`、証明書 SHA-256
`2c65719bf0a9a0231753b503b9c022889d9b5a92e319cc0d05d3a424bd9873e5`）と
ドラフト Release `v0.1.0` が存在したため、鍵は再生成せず再利用する。

## 決定

- `.github/workflows/release-android.yml` を追加し、`v*` タグ push と
  `workflow_dispatch`（`tag` / `dry_run`）をトリガにする。`vX.Y.Z` 形式のタグと
  Cargo workspace version の一致、および `scripts/check-version-consistency.sh`
  をビルド前に fail-closed で検証する。
- ワークフロー全体の `permissions` は `contents: read` とし、Release を公開する
  `release` ジョブだけに `contents: write` を与える。全 `uses:` はフル commit SHA で
  固定し、`actions/checkout` には `persist-credentials: false` を設定する。
- ビルドは `ubuntu-latest` で Rust 1.95.0（`aarch64-linux-android` /
  `wasm32-unknown-unknown`）、Temurin JDK 21、Android SDK の
  `platforms;android-37.0` / `build-tools;37.0.0` / `ndk;29.0.14206865` を使う。
  trunk 0.22.2 と tauri-cli 2.12.6 は公式リリースを SHA-256 で照合して導入する。
- Web は `trunk build --release --locked` で生成し、`web/index.html` の rust リンクに
  `data-wasm-opt-params`（bulk-memory / mutable-globals / sign-ext /
  nontrapping-fptoint）を付けて wasm-opt の検証を通す。
- Android は `cargo tauri android init --ci --skip-targets-install` の後
  `cargo tauri android build --ci --target aarch64 --apk` を実行する。
  `versionName` / `versionCode` はビルド時だけ `-c` で Cargo のバージョンから注入し、
  `tauri.conf.json` へ version を書き戻さない。
- 署名材料は GitHub Actions Secrets の `ANDROID_KEYSTORE_BASE64` /
  `ANDROID_KEYSTORE_PASSWORD` / `ANDROID_KEY_ALIAS` / `ANDROID_KEY_PASSWORD` から
  受け取り、`$RUNNER_TEMP/android-release` にだけ展開する。`zipalign` →
  `apksigner sign` の後、証明書 SHA-256 を固定値と照合し、`aapt2 dump badging` で
  package 名・versionCode・versionName を確認する。`if: always()` のステップで
  一時署名材料を削除する。ローカル控えは
  `$HOME/.local/share/openrustbooks-signing/`（ディレクトリ 700、ファイル 600）のみ。
- 署名済み `app-universal-release.apk` と `SHA256SUMS.txt` を artifact で渡し、
  `release` ジョブで checksum を再検証して GitHub Release を作成または更新する。
  既存 Release（ドラフトを含む）は asset を上書きして非ドラフトへ変更し、
  API で `draft=false` と 2 asset の存在を確認する。
- `desktop/src/lib.rs` の `run()` に `#[cfg_attr(mobile, tauri::mobile_entry_point)]` を
  付け、デスクトップの `main.rs` は `try_run()` を使う形へ変更する。

## 結果・悪い影響

- `vX.Y.Z` タグを push すると、同じコミットから再現可能に署名済み APK を公開できる。
  初回の `v0.1.0` は既存のドラフト Release を上書きして公開する。
- 生成 APK は arm64-v8a のみ、minSdk 24。`versionCode` は Tauri CLI の規則で
  `major * 1,000,000 + minor * 1,000 + patch`（0.1.0 は 1000）。
  全 ABI 対応と Google Play 登録は未実施のまま。
- 署名鍵を変更すると旧版を上書き更新できないため、旧版のアンインストールが必要になる。
  鍵のバックアップとローテーション手順は `docs/runbook-release.md` に置く。
- タグと Cargo version の一致が必須のため、バージョン更新コミットの後にタグを打つ。
  Secrets 欠落、署名検証不一致、ビルド失敗はすべて fail-closed で停止し Release を公開しない。
- GitHub Actions と runner image、公式リリースからのダウンロードに依存する。

## 参照

- [ADR-0352: Android アプリ版を Tauri 2 の Android target として追加](0352-android-app.md)
- [ADR-0365: desktop を lib/main に分離する](0365-desktop-lib-split-and-dead-code.md)
- [ADR-0254: リリース運用の文書先行開示](0254-release-operations-disclosure.md)
- [ADR-0222: updater 未配線の設計受容](0222-updater-deferred.md)
- [Runbook: Android ビルド手順](../runbook-mobile.md)
- [Runbook: リリース運用](../runbook-release.md)
