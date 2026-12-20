---
type: Runbook
title: "Android ビルド手順: ローカルツールチェーンと APK/AAB 生成"
description: "Tauri 2 Android（com.openrustbooks.app）のビルドと署名付き APK 公開、GPUI Android（com.openrustbooks.gpui）の手動検証ワークフロー、既知制約。"
tags:
  - runbook
  - android
  - tauri
  - mobile
generated:
  by: dsh (mob-android-implementer)
  at: "2026-11-23T15:26:44+09:00"
---

## 概要

本 Runbook は Android 向けの 2 アプリを区別して扱う。

- **本番: Tauri 2 Android（`com.openrustbooks.app`）** — 本番リリース正。`desktop` crate を
  Tauri 2 の Android target としてビルドする。ローカルの `scripts/build-android.sh` は
  開発用の未署名 APK を生成し、公開用の署名済み APK は
  `.github/workflows/release-android.yml` が生成する（ADR-0352 / ADR-0369 / ADR-0373）。
- **並行実験: GPUI Android（`com.openrustbooks.gpui`）** — `gpui-android/` の独立 workspace
  で検証する実験枠。本番リリースには接続せず、手動 `workflow_dispatch` 専用の
  `.github/workflows/gpui-android-apk.yml` で debug APK artifact を生成する
  （ADR-0372 / ADR-0373）。

判断の経緯は [ADR-0352](decisions/0352-android-app.md)、
[ADR-0369](decisions/0369-android-signed-release-workflow.md)、
[ADR-0372](decisions/0372-gpui-android-parallel-workspace.md)、
[ADR-0373](decisions/0373-gpui-android-m4-parallel-distribution-decision.md) を参照。

### 対応範囲

- Android: アプリ版（本手順）と PWA の両方に対応する。
- iOS: アプリ版は提供せず、PWA のみ対応する。
- Kubuntu: メイン開発環境。macOS は実機検証を行わない。

## 前提

### ローカル導入済みツール（2026-11-23 時点）

| コンポーネント | バージョン | 配置先 |
| --- | --- | --- |
| Temurin JDK | 21.0.13.1+2 (LTS) | `$HOME/.local/share/dsh-android-tools/jdk-21.0.13.1+2` |
| Android cmdline-tools | 15859902 (sdkmanager 22.0) | `$HOME/.local/share/android-sdk/cmdline-tools/latest` |
| platform-tools | 37.0.3 | `$HOME/.local/share/android-sdk/platform-tools` |
| Android platform | 36, 37.0 | `$HOME/.local/share/android-sdk/platforms` |
| Build-Tools | 36.0.0, 37.0.0 | `$HOME/.local/share/android-sdk/build-tools` |
| NDK | 29.0.13846066 (r29-beta3) | `$HOME/.local/share/android-sdk/ndk/29.0.13846066` |
| Rust target | aarch64 / armv7 / i686 / x86_64 linux-android | rustup |
| Tauri CLI | 2.12.6 | cargo |
| trunk | 0.22.2 | cargo |

一切 `sudo` を使わず、すべてユーザー管理下の `$HOME/.local/share` 配下へ導入する。
グローバルな環境変数設定や Android Studio のインストールは行わない。

### チェックサム

公式が公表する SHA-256 とローカル計算値の一致を確認済み。

```text
bb8a93f9ae6e7a693b2b721e85dbeff26ae1a77447985a8d7afcdd9c7cf6222e
  OpenJDK21U-jdk_x64_linux_hotspot_21.0.13.1_2.tar.gz
4e4c464f145a7512b57d088ac6c278c03c9eea610886b35a5e0804e74eedf583
  commandlinetools-linux-15859902_latest.zip
```

JDK は Adoptium API の `checksum` フィールド、cmdline-tools は
Android Developers のダウンロード表 `SHA-256 checksum` を出典とする。

### 環境変数

`scripts/build-android.sh` が不足時に補うため、手動 `export` は必須ではない。
`scripts/build-android.sh` と `scripts/run-android-instrumented-tests.sh` は同じ規則で
JDK を解決する（ADR-0367）。両スクリプトは `JAVA_HOME` が有効ならそれを使い、
未設定なら `$DSH_ANDROID_TOOLS_HOME`（既定 `$HOME/.local/share/dsh-android-tools`）配下の
`jdk-*` が**ちょうど 1 個**のときだけ採用する。0 個または 2 個以上のときは
`JAVA_HOME` を明示しないと fail-closed で停止する。

```bash
JAVA_HOME=$HOME/.local/share/dsh-android-tools/jdk-21.0.13.1+2
ANDROID_HOME=$HOME/.local/share/android-sdk
ANDROID_SDK_ROOT=$HOME/.local/share/android-sdk
NDK_HOME=$HOME/.local/share/android-sdk/ndk/29.0.13846066
```

## 手順

### 初回セットアップ（再現手順）

JDK 21 と cmdline-tools を導入し、チェックサム検証後に関連コンポーネントを入れる。

```bash
set -euo pipefail
tools=$HOME/.local/share/dsh-android-tools
sdk=$HOME/.local/share/android-sdk
mkdir -p "$tools/downloads" "$sdk/cmdline-tools"

curl -fL -o "$tools/downloads/jdk.tar.gz" \
  'https://api.adoptium.net/v3/binary/latest/21/ga/linux/x64/jdk/hotspot/normal/eclipse'
echo 'bb8a93f9ae6e7a693b2b721e85dbeff26ae1a77447985a8d7afcdd9c7cf6222e  jdk.tar.gz' \
  | (cd "$tools/downloads" && sha256sum -c -)
tar -xzf "$tools/downloads/jdk.tar.gz" -C "$tools"

curl -fL -o /tmp/cmdline-tools.zip \
  'https://dl.google.com/android/repository/commandlinetools-linux-15859902_latest.zip'
echo '4e4c464f145a7512b57d088ac6c278c03c9eea610886b35a5e0804e74eedf583  /tmp/cmdline-tools.zip' \
  | sha256sum -c -
unzip -q /tmp/cmdline-tools.zip -d /tmp
mv /tmp/cmdline-tools "$sdk/cmdline-tools/latest"

export JAVA_HOME="$tools/jdk-21.0.13.1+2"
export PATH="$JAVA_HOME/bin:$sdk/cmdline-tools/latest/bin:$PATH"
yes | sdkmanager --sdk_root="$sdk" --licenses > /dev/null 2>&1 || true
sdkmanager --sdk_root="$sdk" --install \
  platform-tools 'platforms;android-37.0' 'platforms;android-36' \
  'build-tools;37.0.0' 'build-tools;36.0.0' 'ndk;29.0.13846066'
rustup target add aarch64-linux-android armv7-linux-androideabi \
  i686-linux-android x86_64-linux-android
```

その後、Android Studio プロジェクトを生成する。

```bash
cd <repo>
export JAVA_HOME=$HOME/.local/share/dsh-android-tools/jdk-21.0.13.1+2
export ANDROID_HOME=$HOME/.local/share/android-sdk
export NDK_HOME="$ANDROID_HOME/ndk/29.0.13846066"
export PATH="$JAVA_HOME/bin:$ANDROID_HOME/cmdline-tools/latest/bin:$PATH"
cargo tauri android init --ci --skip-targets-install
```

### 日次ビルド

```bash
cd <repo>
./scripts/build-android.sh release
./scripts/build-android.sh debug
```

引数は `debug` または `release` のいずれか。省略時は `release`。
スクリプトは成功実績のある `--ci --target aarch64` を既定で渡し、
設定マージで `beforeBuildCommand` を無効化して既存の検証済み `web/dist` を使用する。
不正な引数、JDK / SDK / NDK / `gen/android` / `web/dist` の欠落は
すべて fail-closed で終了する。

### 生成物

```text
desktop/gen/android/app/build/outputs/apk/<variant>/*.apk
desktop/gen/android/app/build/outputs/bundle/<variant>/*.aab
```

`tauri android build` は既定で APK と AAB の両方を生成する。
`--target aarch64` 等で ABI を絞れる。

実測例（`--target aarch64`、2026-11-23）:

```text
apk/universal/release/app-universal-release-unsigned.apk  40,831,720 bytes
bundle/universalRelease/app-universal-release.aab         22,707,533 bytes
```

成果物名は `universal` だが、ビルド対象は arm64-v8a のみ。
全 ABI（armv7 / i686 / x86_64）のビルドと検証は未実施。
`aapt2 dump badging` で package / minSdk / targetSdk / permission を確認できる。

### GitHub Actions による署名付きリリース

`.github/workflows/release-android.yml` が、`v*` タグの push または
`workflow_dispatch`（入力: `tag` / `dry_run`）を起点に署名済み APK を公開する。
詳細な運用手順とロールバックは [runbook-release.md](runbook-release.md) を参照する。

- トリガ: `v*` タグ push。形式は `vX.Y.Z` のみを許可し、Cargo workspace の
  `version` と一致しなければ停止する。`desktop/tauri.conf.json` は version を
  持たず、Android の `versionName` / `versionCode` はビルド時だけ `-c` で注入する
  （`scripts/check-version-consistency.sh` の契約は維持）。
- 事前検証: ブランチ上で `workflow_dispatch` を `tag` 空・`dry_run=true` で実行すると、
  Cargo の版を対象にビルドと署名検証だけを行い Release は公開しない。
- ビルド環境: `ubuntu-latest`、Rust 1.95.0（`aarch64-linux-android` /
  `wasm32-unknown-unknown`）、Temurin JDK 21、Android SDK
  `platforms;android-37.0` / `build-tools;37.0.0` / `ndk;29.0.14206865`。
  trunk 0.22.2 と tauri-cli 2.12.6 は公式リリースを SHA-256 で照合して導入する。
- Web は `trunk build --release --locked` で生成する。`web/index.html` の
  `data-wasm-opt-params` が wasm-opt の target features を明示する。
- APK は `cargo tauri android build --ci --target aarch64 --apk` で生成し、
  `$RUNNER_TEMP/android-release` へ展開した keystore で `zipalign` →
  `apksigner sign` する。`apksigner verify --print-certs` の証明書 SHA-256 と
  `aapt2 dump badging` の package / versionCode / versionName を照合し、
  `if: always()` で一時署名材料を削除する。
- 署名済み `app-universal-release.apk` と `SHA256SUMS.txt` を非ドラフトの
  GitHub Release に添付する。既存 Release（ドラフトを含む）は asset を
  上書きして公開状態にする。

登録済みの GitHub Repository Secrets（値はリポジトリへ書かない）:

| Secret 名 | 内容 |
| --- | --- |
| `ANDROID_KEYSTORE_BASE64` | PKCS12 keystore の base64（1 行） |
| `ANDROID_KEYSTORE_PASSWORD` | keystore のパスワード |
| `ANDROID_KEY_ALIAS` | 署名鍵の alias（`upload`） |
| `ANDROID_KEY_PASSWORD` | 秘密鍵のパスワード（keystore と同一） |

署名鍵のローカル控えは `$HOME/.local/share/openrustbooks-signing/`
（ディレクトリ 700、ファイル 600）のみに置く。証明書 SHA-256 は
`2c65719bf0a9a0231753b503b9c022889d9b5a92e319cc0d05d3a424bd9873e5`。
鍵のローテーションとバックアップは [runbook-release.md](runbook-release.md) に従う。

## GPUI Android（並行実験）の手動検証ワークフロー

`com.openrustbooks.gpui` は本番配布しない並行実験枠であり、Tauri 2 Android
（`com.openrustbooks.app`）の `v*` タグ・公開リリース経路には接続しない。
debug APK の確認は `.github/workflows/gpui-android-apk.yml` を手動で実行する
（`workflow_dispatch` 専用、`permissions: contents: read`、全 `uses` をフルコミット SHA 固定）。

1. GitHub Actions の画面で `GPUI Android APK (Manual Verification)` の `Run workflow` を
   対象ブランチに対して実行するか、`gh` CLI で起動する。

   ```bash
   gh workflow run gpui-android-apk.yml --ref <branch>
   gh run watch
   ```

2. `host` ジョブが `gpui-android/` で `cargo fmt --all -- --check`、
   `cargo clippy --workspace --all-targets -- -D warnings`、
   `cargo clippy --workspace --all-targets --all-features -- -D warnings`、
   `cargo test --workspace`、`cargo test --workspace --all-features` を実行する。
3. `android-debug` ジョブが JDK 21、Android SDK（`platforms;android-37.0` /
   `build-tools;37.0.0` / `platform-tools`）、NDK `29.0.14206865`、Rust 1.95.0 +
   `aarch64-linux-android`、`cargo-ndk 4.1.2` を用意し、
   `cargo ndk -t arm64-v8a -P 26 -o android/app/src/main/jniLibs build --release --features mobile --locked`
   で `libopenrustbooks_gpui_android.so` を生成する。続けて Gradle 9.6.1（SHA-256 固定）で
   `assembleDebug` を実行し、`com.openrustbooks.gpui` の package と arm64-v8a ネイティブ
   ライブラリ、debug 署名を検証する。
4. 成功時は artifact `gpui-android-debug-apk` に `app-debug.apk`、`aapt2-badging.txt`、
   `apksigner-verify-debug.txt`、`SHA256SUMS.txt` を保存する。取得例:

   ```bash
   gh run download <run-id> -n gpui-android-debug-apk
   ```

5. 署名鍵シークレット（`ANDROID_KEYSTORE_BASE64` / `ANDROID_KEYSTORE_PASSWORD` /
   `ANDROID_KEY_ALIAS` / `ANDROID_KEY_PASSWORD`）のすべてが設定されている場合のみ、
   debug APK の検証用コピーを既存鍵で再署名して `apksigner` で検証し、結果を
   `optional-signing-verify.txt` に残す。一時 keystore は `if: always()` で削除する。
   未設定または一部未設定の場合は署名検証をスキップし、debug APK artifact のみで安全に
   完了する。いずれの場合も公開 GitHub Releases や既存 Tauri 2 リリースへはアップロードしない。
   ローカルビルド手順と検証状況は
   [`gpui-android/README.md`](../gpui-android/README.md) を参照する。

## Android instrumented test（Espresso Web）

実 WebView の DOM を Espresso Web で検証する。Tauri の WebDriver はデスクトップ向けのため
Android では使用しない。テスト本体は `android-test/androidTest/WebViewSmokeTest.kt`、
ランナーは `scripts/run-android-instrumented-tests.sh` に置く。

`desktop/gen/android` は生成物のため追跡しない。`cargo tauri android init` で再生成した直後は
`android-test/` への sourceSets が無いため、`app/build.gradle.kts` の `android { ... }` 内に
次を追加する（ランナーは配線の有無を検査する）。

```kotlin
sourceSets {
    getByName("test") {
        kotlin.srcDirs("../../../../android-test/unit")
    }
    getByName("androidTest") {
        kotlin.srcDirs("../../../../android-test/androidTest")
    }
}
```

再生成後は `app/build.gradle.kts` の `dependencies` に Espresso Web と runner も追加する。

```kotlin
androidTestImplementation("androidx.test.espresso:espresso-web:3.5.0")
androidTestImplementation("androidx.test:runner:1.5.2")
```

生成プロジェクトの `namespace` と `desktop/tauri.conf.json` の `identifier` が不一致の場合、
古い `gen/android` を退避してから `cargo tauri android init` を再実行する。
ランナーは不一致・未配線・options server 欠落を fail-closed で拒否する。

実行には、接続済みエミュレータと Tauri CLI の `android dev` / `android build`
セッション（options server）が存続していることが必要である。セッションが終了すると
`cli-options-server.json` が削除され、ランナーは fail-closed で拒否する。
エミュレータ以外の接続端末はランナーが切断する。

```bash
./scripts/run-android-instrumented-tests.sh
```

現状は AVD（API 36 / x86_64）で assertion 自体は成功するが、instrumentation の
teardown で `Process crashed` となるため、テストは `@Ignore` で一時無効化している。
`adb logcat -d -b crash` には `FORTIFY: pthread_mutex_lock called on a destroyed mutex`
が記録された（ADR-0356）。mutex の所有者は未確認で、ネイティブ lifecycle の可能性を残す。
原因の切り分けが終わるまで `@Ignore` を継続する。

再現時は `web/` で `trunk serve --port 1420` を起動し `adb forward tcp:1420 tcp:1420`
を設定してからランナーを実行する。フロントエンドが配信されないと assertion 自体が
失敗し、teardown クラッシュとは別事象になる。

### WebViewSmokeTest.kt 再有効化の判断条件

`android-test/androidTest/WebViewSmokeTest.kt` は ADR-0356 の方針により現時点でも
`@Ignore` を継続する。次の条件をすべて満たした場合に限り、別 PR で `@Ignore` を外して
再有効化を判断する。

- 破棄済み mutex ロック（`FORTIFY: pthread_mutex_lock called on a destroyed mutex`）の
  原因が特定され、上流または追跡対象コードの修正として取り込まれている
  （`desktop/gen/android` の未追跡生成物への場当たり修正や `unsafe` 追加では判断しない）。
- AVD API 36 / x86_64 で `./scripts/run-android-instrumented-tests.sh` を `@Ignore` を外して
  連続 3 回以上実行し、assertion が成功し、`Process crashed` と
  `adb logcat -d -b crash` の FORTIFY ログが再現しない。
- tear down の安定性がテスト順序・Activity 再起動の有無に依存しないことを確認し、
  `forceJavascriptEnabled()` の重複呼び出しなどテスト側要因も切り分け済みである。
- エミュレータだけでなく、可能であれば実機 1 台以上でも同じ smoke テストまたは
  同等の手動確認を行い、クラッシュ・ハングがない。
- 再有効化時の変更内容と検証結果を ADR-0356 または後継 ADR / Runbook に記録する。

## 新リーダー UI の手動スモーク確認（Android 実機 / エミュレータ）

共通のリーダー UI とローカル変換パネルは Web / Desktop / Android 共通の Web コードで
提供される。Android では Tauri WebView 上で次の項目を手動確認する。
実機または AVD へ debug APK をインストールし、サンプル EPUB をリーダーで開いた状態で
実施する。各項目は実行日・端末 / AVD・Android 版・結果（pass / fail / 制約）を
記録し、fail 時は `adb logcat` と再現手順を併記する。

- [ ] **起動とホーム**: ホームの `h1`（`openrustbooks`）とナビゲーションリンクが表示され、
      タップでリーダー / 設定へ遷移できる。
- [ ] **セピアテーマ**: リーダーの `reader-sepia` で背景・文字色がセピアへ切り替わり、
      `aria-pressed="true"` になる。解除・表示設定リセットで元に戻る。
- [ ] **縦書きと進捗バー**: `reader-writing-mode` で縦書きへ切り替え、本文が右から左へ
      読める。スクロールで `reader-progress-bar` の `aria-valuenow` が 0〜100% の範囲で
      追従し、章移動時も矛盾しない（縦書きは横スクロール量から算出される）。
- [ ] **目次サイドバー**: `reader-toc-toggle` で目次サイドバー（`reader-toc-list`）を開閉でき、
      `aria-expanded` が状態と一致する。項目タップで該当章へジャンプし、選択状態が追従する。
- [ ] **集中（没入）モード**: `reader-focus-mode` または本文中央タップで集中モードへ入り、
      ツールバー類が隠れて `reader-focus-exit` から戻れる。章位置・スクロール位置が
      退出後も保持される。
- [ ] **章内検索**: `reader-search-input` に語句を入力すると `reader-search-count` が
      `現在/件数` を表示し、`前へ` / `次へ` でヒット間を移動できる。0 件時は件数 0 で
      ボタンが無効になり、章をまたいだ検索は現在章内に限定される。
- [ ] **モバイルタップゾーン**: 画面幅 768px 以下またはタッチ入力で、本文左端 20% タップは
      前の章へ、右端 20% タップは次の章へ移動し、中央タップは集中モードを切り替える。
      1 章のみの EPUB では章移動せず、ボタン・入力欄・リンク上の操作と競合しない。
- [ ] **ローカル変換パネル**: `<details id="web-novel-converter">` を展開し、テキスト貼り付け
      から EPUB3 を生成できる。縦書き出力を切り替えられ、外部通信なしで
      「ダウンロード」と「すぐに開く」が動作する（機内モードでも変換できることを確認）。
      生成物がリーダーで開き、章立て・ルビ・書字方向が期待どおりである。
- [ ] **既存 UI の非回帰**: 戻る / 進む、章選択、文字サイズ、行間、設定リセット、
      読書位置の保存・復元に退行がない。端末回転または pausing / resuming 後に
      リーダー状態が破綻しない。

## 検証

- `bash -n` / `shellcheck` / `shfmt -d` が `scripts/build-android.sh` に対して成功する。
- `cargo check -p openrustbooks-desktop --locked` が成功する。
- `cargo clippy -p openrustbooks-desktop --all-targets --locked -- -D warnings` が成功する。
- `cargo tauri android init` が `desktop/gen/android` を生成する。
- Markdown は `markdownlint-cli2` で警告ゼロ。

## トラブルシューティング

### wasm-opt が bulk memory で失敗する

`trunk build --release` の `wasm-opt` が `memory.copy operations require bulk memory
operations [--enable-bulk-memory-opt]` を報告する場合、Web 前方の最適化段階の問題であり、
Android ツールチェーンの問題ではない。`web/index.html` の rust リンクに次の属性を
設定して恒久対応済みであり、通常は再現しない。再発時はこの属性と trunk が使う
wasm-opt の版を確認する。

```html
<link data-trunk rel="rust" data-wasm-opt="z"
      data-wasm-opt-params="--enable-bulk-memory --enable-mutable-globals --enable-sign-ext --enable-nontrapping-float-to-int"/>
```

CI と同じく、既存の `web/dist` を使う場合は build 時の `beforeBuildCommand` を
設定マージで置き換える。

```bash
cargo tauri android build --ci \
  -c '{"build":{"beforeBuildCommand":"true"}}'
```

### `platforms;android-37` が見つからない

Tauri CLI 2.12.6 は `platforms;android-37` を要求するが、現行 sdkmanager の
パッケージ名は `platforms;android-37.0` である。`37.0` と `36` を導入して回避する。

### NDK が不完全

ネットワーク切断時に `$ANDROID_HOME/ndk/<version>` に `.installer` だけが残る。
`source.properties` の有無で完全性を判定し、欠落時は該当ディレクトリを削除して
`sdkmanager --install 'ndk;29.0.13846066'` を再実行する。

## 既知制約

- ローカルビルドの APK は未署名（開発用）。公開配布用の署名済み APK は
  GitHub Actions（前述）が生成する。Google Play 登録は未実施。
- 全 ABI（armv7 / i686 / x86_64）は未検証。`universal` という成果物名でも
  arm64-v8a のみをビルドしている。
- 実機（汎用の Android 端末）へのインストールと動作確認は未実施。
- `compileSdk` と `targetSdk` は 37。端末側 Android 16 との互換性は未検証。
- Android 固有の permission / capability 監査は未実施。Manifest は
  Tauri テンプレート既定（`INTERNET` のみ）を使用する。
- GPUI Android（`com.openrustbooks.gpui`）は本番配布せず、手動検証ワークフローの
  debug APK artifact のみ。GPUI 描画接続・日本語 IME・TalkBack・ルビ／縦書き・
  実機性能計測は未実機検証（ADR-0373）。Android 実ビルドのワークフロー実行も未実施。

## 参照

- Tauri prerequisites: `https://v2.tauri.app/start/prerequisites/`
- Android Studio command line tools: `https://developer.android.com/studio#command-tools`
- Adoptium API: `https://api.adoptium.net/v3/info/available_releases`
- [ADR-0352: Android アプリ版を Tauri 2 の Android target として追加](decisions/0352-android-app.md)
- [ADR-0369: Android 署名付き APK を GitHub Actions で公開する](decisions/0369-android-signed-release-workflow.md)
- [ADR-0372: GPUI Android を独立ワークスペースとして並行開発する（M1〜M4）](decisions/0372-gpui-android-parallel-workspace.md)
- [ADR-0373: GPUI Android の並行配布評価と M4 手動検証ワークフロー](decisions/0373-gpui-android-m4-parallel-distribution-decision.md)
- [`gpui-android/README.md`](../gpui-android/README.md)
- [Runbook: リリース運用](runbook-release.md)
