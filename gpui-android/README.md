# openrustbooks GPUI Android (M2 host scaffold)

openrustbooks の GPUI Android 版を、既存の Tauri 2 Android
（`com.openrustbooks.app`）と並行して開発するための独立ワークスペースです。
パッケージ ID は `com.openrustbooks.gpui` とし、既存 Tauri 版と別アプリとして
共存できる構成にします。判断と M1〜M4 の計画は
[ADR-0372](../docs/decisions/0372-gpui-android-parallel-workspace.md) を参照してください。

## 独立ワークスペースである理由

- ルート workspace（Tauri 2 Android / Web / Desktop）と Linux `gpui/` の
  ビルド・CI・MSRV を変更しないため、`gpui-android/` はルートの
  `workspace.members` に追加せず独自の `Cargo.lock` を持ちます。
- 共有ロジックは `openrustbooks-core = { path = "../core" }` 経由で再利用します。
  EPUB 解析・サニタイズ・書誌モデルを UI 非依存のまま共有します。

## M1〜M2 の範囲

- `openrustbooks-gpui-android` ライブラリ（MSRV 1.95）:
  - `summarize_epub`: `EpubBook` で EPUB を解析し、書誌・章数・目次・
    初章テキストを UI 非依存の `BookSummary` として返す。
  - `Shelf` / `ShelfBook`: 本棚モデルと章進捗、fail-closed のインポートと重複拒否。
  - `AndroidReaderSession`（`src/reader.rs`）: core の EPUB 解析から章一覧・
    現在章本文の抽出・前後章移動・章番号ジャンプ・0–100% の進捗率計算を行う。
  - `AppState` / `Screen`（`src/state.rs`）: `Bookshelf` と `Reader` の画面遷移、
    開く→章移動→本棚の進捗・最終閲覧更新→本棚へ戻る流れを型安全に扱う。
  - `mobile` feature（既定 off）: `src/mobile.rs` の adapter 境界、
    `src/mobile/pre_mobile.rs` の `gpui-pre-mobile` 接続層
    （`GpuiPreMobileAdapter` / `AndroidHostError`）、`src/mobile/entry.rs` の
    ホスト起動入口（Android は `android_main`、ホストは同等の検証用入口）。
  - `[lib] crate-type = ["rlib", "cdylib"]`: Android 用共有ライブラリと
    ホスト向け rlib / テストを同じ crate から生成する。
- `android/` の最小設定: `com.openrustbooks.gpui` の namespace / applicationId、
  `AndroidManifest.xml`、`strings.xml`。
- 専用 CI `.github/workflows/gpui-android.yml`: 既定 feature と
  `--all-features` の fmt / clippy / test を検証する。

M2 はモバイルホスト接続基盤と本棚・基本リーダー状態までを実装し、GPUI の
描画・入力・日本語 IME・SAF 文書選択は M3 以降に分離します。Tauri 2 Android・
Web・Desktop・Linux `gpui/` の既存 CI とリリース経路は変更しません。

## モバイル依存の評価と M2 の接続方針

2026-12-20 時点で crates.io の 2 候補を確認しました。

| crate | 公開日 | 評価 |
| --- | --- | --- |
| `gpui-mobile` 0.1.0 | 2026-03-03 | 公開 crate は momentum モジュールのみで、[README](https://github.com/itsbalamurali/gpui-mobile) の完全な Platform 実装は未公開の upstream `gpui` / `gpui_wgpu` を前提とする。 |
| `gpui-pre-mobile` 0.1.0 | 2026-09-15 | [longbridge/gpui-mobile](https://github.com/longbridge/gpui-mobile)。crates.io の `gpui-pre` / `gpui-pre-wgpu` 0.3.5 に固定され、Android は API 26+・wgpu/Vulkan を想定し IME 入力 Activity と文書ピッカー手順も文書化されている。 |

`gpui-pre-mobile 0.1.0` を `mobile` feature の optional 依存として追加し、
`[target.'cfg(target_os = "android")'.dependencies]` に置いています。既定 feature と
ホスト CI（`--all-features` を含む）では Android 専用依存をコンパイルせず、
`GpuiPreMobileAdapter` と `AndroidHostError` の契約をホスト上でテストできます。
`gpui-pre` / `gpui-pre-wgpu` 0.3.5 は `gpui-pre-mobile` が固定する版と揃えます。
Android 実行時は `gpui-pre-mobile` の `AndroidPlatform` を `SharedPlatform` 経由で
GPUI アプリへ渡す入口だけを用意し、描画コンテンツは M3 で接続します。

## ホスト環境での検証

Rust 1.95.0 以上で次を実行します（2026-12-20 の M2 実装時に
Rust 1.100.1 ホストで下記 5 コマンドとルート `cargo metadata --no-deps --locked`
を通過確認済み）。

```bash
cd gpui-android
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace
cargo test --workspace --all-features

cd ..
cargo metadata --no-deps --locked >/dev/null
```

## M2 の cargo-ndk + Gradle debug APK ビルド手順（`com.openrustbooks.gpui`）

1. Android SDK / NDK（r25+、API 26+、`ANDROID_HOME` / `ANDROID_NDK_HOME`）と
   `cargo-ndk` を用意し、Rust の Android ターゲットを追加します。

   ```bash
   rustup target add aarch64-linux-android
   cargo install cargo-ndk
   ```

2. `gpui-android/` で `mobile` feature 付きの cdylib をビルドし、
   `android/app/src/main/jniLibs/arm64-v8a/` へ配置します。

   ```bash
   cd gpui-android
   cargo ndk -t arm64-v8a -P 26 \
     -o android/app/src/main/jniLibs \
     build --release --features mobile
   ```

   生成物: `android/app/src/main/jniLibs/arm64-v8a/libopenrustbooks_gpui_android.so`

3. `android/` で debug APK を生成します。

   ```bash
   cd gpui-android/android
   ./gradlew assembleDebug
   ```

   APK は `android/app/build/outputs/apk/debug/app-debug.apk`、application ID は
   `com.openrustbooks.gpui`、`minSdk = 26` / `targetSdk = 37` です。
   インストール確認例:

   ```bash
   adb install -r app/build/outputs/apk/debug/app-debug.apk
   adb shell pm list packages | grep com.openrustbooks.gpui
   ```

4. **M2 の検証状況（2026-12-20）**:
   - ホスト検証: 上記 fmt / clippy（既定・all-features）/ test（既定・all-features）、
     およびルート `cargo metadata --no-deps --locked` を通過。
   - Android 実機ビルド: この作業環境には `cargo-ndk` / `ANDROID_HOME` /
     `ANDROID_NDK_HOME` が無いため、`cargo ndk` と Gradle の debug APK 生成は
     未実行（手順のみ整備）。CI は Android SDK/NDK を要求しないホスト検証を維持。
   - 日本語 IME / SAF 文書選択: `gpui-pre-mobile` の `GpuiInputActivity` /
     `GpuiPathPicker` Java ソースは crate 配布物に含まれないため未同梱。M3 で
     ホストへ追加し、manifest の Activity も切り替える。M2 の manifest は
     `android.app.NativeActivity` のまま `com.openrustbooks.gpui` と
     ネイティブライブラリ名を維持する。

## 参照

- [ADR-0372: GPUI Android の並行開発ワークスペース（M1〜M4）](../docs/decisions/0372-gpui-android-parallel-workspace.md)
- [ADR-0370: GPUI の Android アプリ化評価（後継済み）](../docs/decisions/0370-gpui-android-evaluation.md)
- [ADR-0352: Android アプリ版を Tauri 2 の Android target として追加](../docs/decisions/0352-android-app.md)
- [gpui-pre-mobile (crates.io)](https://crates.io/crates/gpui-pre-mobile)
- [gpui-mobile (crates.io)](https://crates.io/crates/gpui-mobile)
