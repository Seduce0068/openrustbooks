# openrustbooks GPUI Android (M3 reader MVP)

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

## M1〜M3 の範囲

- `openrustbooks-gpui-android` ライブラリ（MSRV 1.95）:
  - `summarize_epub`: `EpubBook` で EPUB を解析し、書誌・章数・目次・
    初章テキストを UI 非依存の `BookSummary` として返す。
  - `Shelf` / `ShelfBook`: 本棚モデルと章進捗、fail-closed のインポートと重複拒否。
  - `AndroidReaderSession`（`src/reader.rs`）: core の EPUB 解析から章一覧・
    現在章本文の抽出・前後章移動・章番号ジャンプ・0–100% の進捗率計算に加え、
    テーマ切替（Dark / Light / Sepia）、段階式文字サイズ増減（上下限クランプ）・
    行間・幅プリセット、現在章内／全章横断の大文字小文字無視検索（ヒット件数・
    前後ヒット移動・章移動を伴う結果）を行う。
  - `AppState` / `Screen`（`src/state.rs`）: `Bookshelf` と `Reader` の画面遷移、
    開く→章移動→本棚の進捗・最終閲覧更新→本棚へ戻る流れを型安全に扱う。
    保存済みの読書位置（章インデックス）がある場合は書籍を開いた時点で自動復元し、
    テーマ・文字サイズ・検索操作と永続化を統合する。
  - `src/persistence.rs`: 書籍 ID ごとの読書位置（章インデックス・進捗率・
    最終閲覧時刻 = Unix epoch 秒）とリーダー設定（テーマ・文字サイズ段階・
    行間・幅プリセット）を単一 JSON に読み書きする。全永続化構造体に
    `#[serde(default)]` を付け、破損 JSON・欠損フィールド・非 UTF-8・
    サイズ上限超過・I/O エラーはパニックせず既定値または明示エラーへ倒す
    （fail-closed）。書き込みは同一ディレクトリ内の一意な一時ファイル
    （Unix は `0o600`）へ書いて flush/sync 後に atomic rename する。
  - `mobile` feature（既定 off）: `src/mobile.rs` の adapter 境界、
    `src/mobile/pre_mobile.rs` の `gpui-pre-mobile` 接続層
    （`GpuiPreMobileAdapter` / `AndroidHostError`）、`src/mobile/entry.rs` の
    ホスト起動入口（Android は `android_main`、ホストは同等の検証用入口）。
    M3 では `src/mobile/insets.rs` に Android 15+ Edge-to-Edge の
    `WindowInsets`（top/bottom/left/right safe-area パディング）モデルと
    ビューポート検証・論理ピクセル変換・`RawWindowInsets` の負値拒否を追加し、
    `src/mobile/saf.rs` に SAF 文書ピッカー結果（`content://` URI・表示名・
    宣言サイズ）の受け渡しモデルと、`epub` 拡張子・256 MiB 上限・
    パストラバーサル（`..`、バックスラッシュ、percent-encoded 形式）拒否の
    検証ヘルパーを追加する。いずれも JNI / Android SDK 非依存でホスト単体テスト可能。
  - `[lib] crate-type = ["rlib", "cdylib"]`: Android 用共有ライブラリと
    ホスト向け rlib / テストを同じ crate から生成する。
- `android/` の最小設定: `com.openrustbooks.gpui` の namespace / applicationId、
  `AndroidManifest.xml`、`strings.xml`。
- 専用 CI `.github/workflows/gpui-android.yml`: 既定 feature と
  `--all-features` の fmt / clippy / test を検証する。

M2 でモバイルホスト接続基盤と本棚・基本リーダー状態を実装し、M3 で読書位置・
設定永続化、テーマ・文字サイズ切替、章内／全章検索、WindowInsets / SAF の
境界モデルと単体テストまでを実装しました。Tauri 2 Android・Web・Desktop・
Linux `gpui/` の既存 CI とリリース経路は変更しません。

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
GPUI アプリへ渡す入口だけを用意しています。M3 の永続化・検索・設定・
WindowInsets / SAF 境界は UI 非依存の契約として実装し、GPUI 描画コンテンツと
JNI / Activity の実接続は M4 評価対象として切り分けています。

## ホスト環境での検証

Rust 1.95.0 以上で次を実行します（2026-12-20 の M3 実装時に
Rust 1.100.1 ホストで下記 5 コマンドとルート `cargo metadata --no-deps --locked`
を通過確認済み。既定 feature 28 テスト、`--all-features` 42 テストが成功）。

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

## M3 の実装内容と M4 評価で比較する未対応範囲

M3 で完了した UI 非依存の実装:

- 読書位置（書籍 ID ごとの章インデックス・進捗率・最終閲覧時刻）と
  リーダー設定（テーマ・文字サイズ段階・行間・幅プリセット）の JSON 永続化、
  fail-closed 読み込み、同一ディレクトリ一時ファイル + atomic rename 書き込み。
- テーマ切替（Light / Dark / Sepia）、文字サイズ増減の上下限クランプ、
  行間・幅プリセット切替、現在章内／全章横断の大文字小文字無視検索
  （ヒット件数・前後ヒット移動）、保存済み章への再オープン自動復元。
- Android 15+ Edge-to-Edge `WindowInsets` の検証・safe-area コンテンツ計算と、
  SAF 文書ピッカー結果の拡張子・サイズ上限・パストラバーサル検証。

M4 評価で Tauri 2 版と比較するために残している未対応範囲（実装・実機確認は
まだ行っていない）:

- **TalkBack / アクセシビリティ**: GPUI 描画内容の semantics ツリー、
  フォーカス順、読み上げラベル、TalkBack 操作の実機検証が未対応。
- **日本語 IME**: `gpui-pre-mobile` の `GpuiInputActivity` / `GpuiPathPicker`
  Java ソースの同梱、manifest Activity 切替、未確定文字列・変換候補・
  ソフトキーボード表示時のリサイズの実機検証が未対応。
- **ルビ・縦書き**: `<ruby>` / `<rt>` のルビレイアウト、`vertical-rl` 縦書き、
  左右ページ送り・段組み・禁則処理が未対応。
- **GPUI 描画接続と実機性能**: GPUI ビューへの状態接続、Android 実機での
  描画性能・メモリ使用量計測、`cargo-ndk` / Gradle debug APK 生成は未実行。

## cargo-ndk + Gradle debug APK ビルド手順（`com.openrustbooks.gpui`）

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

4. **M3 の検証状況（2026-12-20）**:
   - ホスト検証: 上記 fmt / clippy（既定・all-features）/ test（既定・all-features）、
     およびルート `cargo metadata --no-deps --locked` を通過
     （既定 28 テスト / `--all-features` 42 テスト成功）。
   - Android 実機ビルド: この作業環境には `cargo-ndk` / `ANDROID_HOME` /
     `ANDROID_NDK_HOME` が無いため、`cargo ndk` と Gradle の debug APK 生成は
     未実行（手順のみ整備）。CI は Android SDK/NDK を要求しないホスト検証を維持。
   - 日本語 IME / SAF 文書選択: SAF の結果モデルと検証ヘルパーは M3 で実装し
     ホスト単体テスト済みだが、`gpui-pre-mobile` の `GpuiInputActivity` /
     `GpuiPathPicker` Java ソースは crate 配布物に含まれないため未同梱。
     manifest は `android.app.NativeActivity` のまま `com.openrustbooks.gpui` と
     ネイティブライブラリ名を維持する。

## 参照

- [ADR-0372: GPUI Android の並行開発ワークスペース（M1〜M4）](../docs/decisions/0372-gpui-android-parallel-workspace.md)
- [ADR-0370: GPUI の Android アプリ化評価（後継済み）](../docs/decisions/0370-gpui-android-evaluation.md)
- [ADR-0352: Android アプリ版を Tauri 2 の Android target として追加](../docs/decisions/0352-android-app.md)
- [gpui-pre-mobile (crates.io)](https://crates.io/crates/gpui-pre-mobile)
- [gpui-mobile (crates.io)](https://crates.io/crates/gpui-mobile)
