# openrustbooks GPUI Android (M1 scaffold)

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

## M1 の範囲

- `openrustbooks-gpui-android` ライブラリ（MSRV 1.95）:
  - `summarize_epub`: `EpubBook` で EPUB を解析し、書誌・章数・目次・
    初章テキストを UI 非依存の `BookSummary` として返す。
  - `Shelf` / `ShelfBook`: 本棚モデルと章進捗、fail-closed のインポートと重複拒否。
  - `mobile` feature（既定 off）: M2 でモバイルホストを接続する adapter 境界。
- `android/` の最小設定: `com.openrustbooks.gpui` の namespace / applicationId、
  `AndroidManifest.xml`、`strings.xml`。
- 専用 CI `.github/workflows/gpui-android.yml`。

M1 では GPUI の描画・入力・実機 APK ビルドは実装しません。Tauri 2 Android・
Web・Desktop・Linux `gpui/` の既存 CI とリリース経路は変更しません。

## モバイル依存の評価と M1 の方針

2026-12-20 時点で crates.io の 2 候補を確認しました。

| crate | 公開日 | 評価 |
| --- | --- | --- |
| `gpui-mobile` 0.1.0 | 2026-03-03 | 公開 crate は momentum モジュールのみで、[README](https://github.com/itsbalamurali/gpui-mobile) の完全な Platform 実装は未公開の upstream `gpui` / `gpui_wgpu` を前提とする。 |
| `gpui-pre-mobile` 0.1.0 | 2026-09-15 | [longbridge/gpui-mobile](https://github.com/longbridge/gpui-mobile)。crates.io の `gpui-pre` / `gpui-pre-wgpu` 0.3.5 に固定され、Android は API 26+・wgpu/Vulkan を想定し IME 入力 Activity と文書ピッカー手順も文書化されている。 |

M1 は `gpui-pre-mobile` を M2 の第一候補としつつ、既定の依存には追加しません。
理由は、ホスト CI を Android SDK/NDK・実験的 GPUI snapshot・未検証の
モバイル依存から切り離し、現在の root / Linux `gpui` と同じく確実に
`cargo fmt` / `clippy` / `test` できる状態を保つためです。

## ホスト環境での検証

Rust 1.95.0 で次を実行します。

```bash
cd gpui-android
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
# adapter 境界も含めて確認する場合
cargo test --workspace --features mobile
```

## M2 でモバイルホストを導入する手順

1. `gpui-android/Cargo.toml` の `mobile` feature に optional 依存を接続します。

   ```toml
   [features]
   default = []
   mobile = ["dep:gpui-pre-mobile"]

   [dependencies]
   gpui-pre-mobile = { version = "=0.1.0", optional = true }
   ```

2. `gpui-android/Cargo.toml` の `[lib]` を `crate-type = ["rlib", "cdylib"]` にし、
   `src/mobile.rs` の `MobileHostAdapter` を `gpui_platform` / `gpui-pre-mobile`
   へ実装します。GPUI 本体は `gpui-pre 0.3.5` に固定し、`gpui-pre-mobile` と
   同じ版を共有します。
3. Android SDK / NDK（r25+、API 26+）と `cargo-ndk` を用意し、
   `rustup target add aarch64-linux-android` 後にライブラリをビルドします。

   ```bash
   cargo ndk -t arm64-v8a -P 26 build --release --features mobile
   ```

   生成された `libopenrustbooks_gpui_android.so` を
   `android/app/src/main/jniLibs/arm64-v8a/` へ配置します。
4. `android/` で `./gradlew assembleDebug` を実行します。M1 の manifest は
   `android.app.NativeActivity` を使う最小構成です。M2 では日本語 IME と
   SAF 文書選択のため、`gpui-pre-mobile` の README に従って
   `GpuiInputActivity` / `GpuiPathPicker` をホストへ追加します。

## 参照

- [ADR-0372: GPUI Android の並行開発ワークスペース（M1〜M4）](../docs/decisions/0372-gpui-android-parallel-workspace.md)
- [ADR-0370: GPUI の Android アプリ化評価（後継済み）](../docs/decisions/0370-gpui-android-evaluation.md)
- [ADR-0352: Android アプリ版を Tauri 2 の Android target として追加](../docs/decisions/0352-android-app.md)
- [gpui-pre-mobile (crates.io)](https://crates.io/crates/gpui-pre-mobile)
- [gpui-mobile (crates.io)](https://crates.io/crates/gpui-mobile)
