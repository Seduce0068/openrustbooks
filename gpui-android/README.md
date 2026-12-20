# openrustbooks GPUI Android（M4 並行検証ワークスペース）

openrustbooks の GPUI Android 版（`com.openrustbooks.gpui`）を、既存の Tauri 2 Android
（`com.openrustbooks.app`）と並行して検証するための独立ワークスペースです。
**本番リリース正は引き続き Tauri 2 Android（`com.openrustbooks.app`）**であり、
GPUI Android は手動 `workflow_dispatch` 検証枠（`.github/workflows/gpui-android-apk.yml`）
で debug APK をビルドして artifact を確認する並行実験です。公開 GitHub Releases へは
アップロードしません。パッケージ ID は `com.openrustbooks.gpui` とし、既存 Tauri 版と
別アプリとして共存できる構成にします。判断と M1〜M4 の計画は
[ADR-0372](../docs/decisions/0372-gpui-android-parallel-workspace.md) と
[ADR-0373](../docs/decisions/0373-gpui-android-m4-parallel-distribution-decision.md)
を参照してください。

## 独立ワークスペースである理由

- ルート workspace（Tauri 2 Android / Web / Desktop）と Linux `gpui/` の
  ビルド・CI・MSRV を変更しないため、`gpui-android/` はルートの
  `workspace.members` に追加せず独自の `Cargo.lock` を持ちます。
- 共有ロジックは `openrustbooks-core = { path = "../core" }` 経由で再利用します。
  EPUB 解析・サニタイズ・書誌モデルを UI 非依存のまま共有します。

## M1〜M4 の範囲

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
- M4（並行配布評価）: ADR-0373 で本番リリース正を Tauri 2 Android に維持し、
  GPUI Android を手動 `workflow_dispatch` 検証枠で継続する決定を記録した。
  手動検証ワークフロー `.github/workflows/gpui-android-apk.yml` を追加し、
  ホスト検証と Android debug APK ビルド／artifact 保存（`com.openrustbooks.gpui`）を整備した。

M2 でモバイルホスト接続基盤と本棚・基本リーダー状態を実装し、M3 で読書位置・
設定永続化、テーマ・文字サイズ切替、章内／全章検索、WindowInsets / SAF の
境界モデルと単体テストまでを実装しました。M4 では並行配布方針を ADR-0373 に確定し、
手動検証ワークフローを追加しました。Tauri 2 Android・Web・Desktop・Linux `gpui/` の
既存 CI とリリース経路は変更しません。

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
JNI / Activity の実接続は M4 評価でも未完了の本番昇格条件として切り分けています。

## ホスト環境での検証

Rust 1.95.0 以上で次を実行します（2026-12-21 の Phase 1 実装時に
Rust 1.100.1 ホストで下記 5 コマンドとルート `cargo metadata --no-deps --locked`
を通過確認済み。既定 feature 56 テスト、`--all-features` 56 テストが成功）。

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

## M3 の実装内容と M4 評価時点の未対応範囲（本番昇格条件）

M3 で完了した UI 非依存の実装:

- 読書位置（書籍 ID ごとの章インデックス・進捗率・最終閲覧時刻）と
  リーダー設定（テーマ・文字サイズ段階・行間・幅プリセット）の JSON 永続化、
  fail-closed 読み込み、同一ディレクトリ一時ファイル + atomic rename 書き込み。
- テーマ切替（Light / Dark / Sepia）、文字サイズ増減の上下限クランプ、
  行間・幅プリセット切替、現在章内／全章横断の大文字小文字無視検索
  （ヒット件数・前後ヒット移動）、保存済み章への再オープン自動復元。
- Android 15+ Edge-to-Edge `WindowInsets` の検証・safe-area コンテンツ計算と、
  SAF 文書ピッカー結果の拡張子・サイズ上限・パストラバーサル検証。

ADR-0373 の本番昇格条件として残している未対応範囲（実装・実機確認は
まだ行っていない）:

- **TalkBack / アクセシビリティ**: GPUI 描画内容の semantics ツリー、
  フォーカス順、読み上げラベル、TalkBack 操作の実機検証が未対応。
- **日本語 IME**: `gpui-pre-mobile` の `GpuiInputActivity` / `GpuiPathPicker`
  Java ソースの同梱、manifest Activity 切替、未確定文字列・変換候補・
  ソフトキーボード表示時のリサイズの実機検証が未対応。
- **ルビ・縦書き**: `<ruby>` / `<rt>` のルビレイアウト、`vertical-rl` 縦書き、
  左右ページ送り・段組み・禁則処理が未対応。
- **GPUI 描画接続と実機性能**: GPUI ビューへの状態接続、Android 実機での
  描画性能・メモリ使用量計測、実 `.so` 生成を伴う手動検証ワークフローの実行と
  実機確認は未実機検証（ワークフロー自体は M4 で追加）。

## Phase 1 実装内容と検証結果（UI shell / ViewModel / Activity・JNI bridge）

2026-12-21 に Phase 1 を実装しました。独立 workspace・パッケージ ID
（`com.openrustbooks.gpui`）・ネイティブライブラリ名
（`openrustbooks_gpui_android`）は維持し、ルート workspace や既存の
Tauri 2 Android / Web / Desktop / リリース経路は変更していません。

- **UI 非依存の描画モデル / ViewModel（`src/ui/`）**
  - `mod.rs`・`bookshelf_view.rs`・`reader_view.rs`・`theme_palette.rs`・
    `view_model.rs` を新設。`AppViewModel` が既存の `AppState` / `Screen` /
    `Shelf` / `AndroidReaderSession` / `WindowInsets` / `PersistedState` を駆動し、
    アクション（`UiAction`）と表示スナップショット（`UiSnapshot`）を返します。
  - 本棚: 書籍一覧・空状態・章位置と進捗%・SAF 取り込みボタン要求
    （`UiEffect::OpenEpubPicker`）・ステータス/エラー表示。
  - リーダー: 章タイトル・本文・前後章移動・目次ジャンプ・テーマ切替
    （Light / Dark / Sepia）・文字サイズ増減・現在章/全章検索バーとヒット移動・
    本棚へ戻る。SafeArea は検証済み `WindowInsets` と IME 高さからルート余白
    （bottom は `max(insets.bottom, ime_bottom)`）を算出します。
  - SAF 取り込みアクションは `saf.rs` の URI/拡張子/サイズ/トラバーサル検証と
    実バイト長検証を通してから `AppState` へ渡します。
- **Android GPUI View（`src/ui/gpui_view.rs`）**
  - `#[cfg(all(target_os = "android", feature = "mobile"))]` でのみコンパイル。
    `gpui-pre` 0.3.5 / `gpui-pre-mobile` 0.1.0 の公開 crate ソース（crates.io 配布物）
    の API に合わせて `Render` ルートビューを実装し、本棚／リーダーと各操作、
    検索バー、安全余白パディングを描画します。
  - `src/mobile/entry.rs` の空クロージャを置き換え、
    `Application::with_platform(...).run(|cx| ...)` から
    `open_root_window(cx)` でルート View を開き、JNI bridge のイベントを
    ポーリングして ViewModel へ反映します。
  - ホスト CI では `gpui-pre` をコンパイルしないため、ホスト単体テストは
    ViewModel のスナップショット契約を検証します。
- **Kotlin Activity / Manifest / Gradle（`android/`）**
  - `android/app/src/main/java/com/openrustbooks/gpui/MainActivity.kt` を新設。
    `NativeActivity` を継承し、`ViewCompat.setOnApplyWindowInsetsListener` で
    `systemBars() | displayCutout() | ime()` を取得して
    `nativeOnWindowInsetsChanged(top, bottom, left, right, imeBottom)` を呼び出します。
  - SAF は `Intent.ACTION_OPEN_DOCUMENT` + `application/epub+zip` の
    `openEpubPicker()`、`onActivityResult` での `content://` URI・表示名・サイズ取得
    → `nativeOnEpubPicked(uri, displayName, sizeBytes)`、および上限付きの
    `copyEpubToCache` / `readEpubBytes` ヘルパーを実装。
    `showSoftInput` / `hideSoftInput` ヘルパーも追加しました。
  - `AndroidManifest.xml` を `android:hasCode="true"` と `.MainActivity` に更新
    （`com.openrustbooks.gpui` / `openrustbooks_gpui_android` 契約維持）。
  - `build.gradle.kts` に Kotlin Android プラグイン 2.2.10 と
    `androidx.core:core-ktx:1.20.0`、JVM 17 設定を追加。
- **JNI bridge（`src/mobile/jni_bridge.rs`）**
  - UI 非依存でスレッドセーフな有界 FIFO キュー（`JniBridge`）。Insets・IME 高さ・
    SAF 選択結果を `insets.rs` / `saf.rs` で検証し、不正値（負値・外部スキーム・
    パストラバーサル・非 EPUB・サイズ超過・キュー満杯）は fail-closed で拒否します。
  - `#[cfg(target_os = "android")]` の `extern "system"` JNI エントリポイント
    （`Java_com_openrustbooks_gpui_MainActivity_nativeOnWindowInsetsChanged` 等）
    からキューへ配送し、Android 側ヘルパーで `openEpubPicker` /
    `showSoftInput` / `hideSoftInput` を呼び出します。
- **検証結果（2026-12-21、Rust 1.100.1 ホスト）**
  - `cargo fmt --all -- --check`: PASS
  - `cargo clippy --workspace --all-targets -- -D warnings`: PASS
  - `cargo clippy --workspace --all-targets --all-features -- -D warnings`: PASS
  - `cargo test --workspace`: PASS（56 tests）
  - `cargo test --workspace --all-features`: PASS（56 tests）
  - ルート `cargo metadata --no-deps --locked`: PASS
  - 追加確認として Android target 向け
    `cargo check --lib --target aarch64-linux-android --features mobile` も
    NDK r27c で通過（既存 `android_main` の FFI 警告 1 件のみ）。
  - 追加・変更した全 `.rs` ファイルが 50,000 B 未満であることを確認。
- **未実機検証（正直な切り分け）**
  - Android 実 `.so` 生成（`cargo-ndk`）・debug APK ビルド・実機インストールは
    この環境では未実行です。`AndroidManifest` / Kotlin / Gradle 設定は静的整備と
    ホスト契約テスト・Android target 型チェックまでで、GPUI ルート View の
    実機描画・WindowInsets 反映・IME キーボード表示・SAF ピッカー実動作は
    未実機確認です。
  - `gpui-pre-mobile` が完全な日本語 IME composition に案内する
    `GpuiInputActivity` は同梱していません。検索バーはスナップショットと
    `showSoftInput` / `hideSoftInput` 接続基盤までで、EditText 経由の本文入力は
    実機検証と併せて未対応です。
  - 既存の M4 未対応範囲（TalkBack、ルビ・縦書き、実機性能計測）は継続して
    ADR-0373 の本番昇格条件です。

## Phase 2 実装内容と検証結果（Web 小説登録・EPUB3 生成・差分更新・ACTION_SEND 共有）

2026-12-21 に `origin/master`（`ab1a47d`: PR #100 Phase 1 マージ後）から
Phase 2 を実装しました。独立ワークスペース・パッケージ ID
（`com.openrustbooks.gpui`）・ネイティブライブラリ名
（`openrustbooks_gpui_android`）は維持し、ルート workspace や既存の
Tauri 2 Android / Web / Desktop / リリース経路は変更していません。

- **Web 小説取り込み・差分更新・EPUB3 生成（`src/web_novel/`）**
  - `url.rs`: 共有テキスト／入力文字列から最初の `https?://` 候補を抽出
    （タイトル混在テキスト対応、末尾の句読点・括弧を除去）し、
    `openrustbooks_core::web_novel::validate_public_https_url` で
    HTTPS のみ・userinfo 禁止・SSRF/ローカルアドレス・禁止ホストを
    fail-closed に拒否します。
  - `session.rs`: `NovelHtmlSource` 契約とオフライン用の
    `LocalHtmlNovelSource`（`https://example.invalid/...` の合成 HTML
    フィクスチャ、外部通信なし）を追加しました。`WebNovelSession` は core の
    `PoliteFetchPolicy` / `HostRateLimiter` / `parse_novel_toc` /
    `extract_episode_content` / `build_epub3_bytes` /
    `compute_new_episode_slice` を再利用し、目次／話数 HTML から EPUB3 を
    生成して `Shelf` へ登録します。既存登録には `compute_new_episode_slice` で
    新着話だけを差分追加し、`Shelf::replace_epub` で読書進捗を保ったまま
    更新します。ローカル検証では実時間スリープの代わりにポリシー間隔ぶんの
    仮想時計を進めます。
- **ViewModel / 本棚スナップショット / GPUI 配線**
  - `src/ui/view_model.rs`: `SetWebNovelUrlInput`、`RegisterWebNovel`、
    `RegisterWebNovelFromInput`、`UpdateWebNovel`、
    `UpdateWebNovelFromInput`、`ReceiveSharedText` の `UiAction` を追加し、
    URL 検証・登録・差分更新・共有テキスト受信時の登録トリガー
    （登録済み URL の再共有時は差分更新）を実装しました。
  - `src/ui/bookshelf_view.rs`: `WebNovelView` スナップショット（URL 入力、
    プレースホルダ、登録／更新ラベル、共有 URL・登録済み ID・更新済み ID）を
    `BookshelfView` に追加しました。
  - `src/ui/gpui_view.rs`: Android＋`mobile` feature 限定で JNI
    `BridgeEvent::SharedText` を `ReceiveSharedText` へ配送し、本棚の
    Web 小説 URL 登録ボタンと Web 小説カードの新着確認ボタンを最小限で配線
    しました。
- **Android 共有インテント `ACTION_SEND` 連携**
  - `AndroidManifest.xml`: `.MainActivity` の既存
    `android:launchMode="singleTask"` を維持し、`ACTION_SEND` /
    `CATEGORY_DEFAULT` / `mimeType="text/plain"` の `<intent-filter>` を追加。
  - `MainActivity.kt`: `onCreate` / `onNewIntent` から
    `EXTRA_TEXT`（空・欠落時は `EXTRA_SUBJECT`）を読み取り、
    同一テキストの二重配送を抑制して `nativeOnSharedTextReceived(text)` を
    呼び出します。
  - `src/mobile/jni_bridge.rs`: `BridgeEvent::SharedText(String)` と
    `push_shared_text` を追加。16 KiB 上限、空白のみ・`https?://` 不在・
    不正スキーム・非 HTTPS・SSRF・禁止ホストを検証前に拒否し、有界 FIFO
    （256 件）の上限超過も fail-closed で拒否します。
    `#[cfg(target_os = "android")]` の
    `Java_com_openrustbooks_gpui_MainActivity_nativeOnSharedTextReceived`
    エントリポイントを追加しました。
- **検証結果（2026-12-21、Rust 1.100.1 ホスト）**
  - `cargo fmt --all -- --check`: PASS
  - `cargo clippy --workspace --all-targets -- -D warnings`: PASS
  - `cargo clippy --workspace --all-targets --all-features -- -D warnings`: PASS
    （`~/.cargo/registry` 書き込み制限のため `CARGO_HOME=/tmp/cargo-home` を使用）
  - `cargo test --workspace`: PASS（71 tests）
  - `cargo test --workspace --all-features`: PASS（71 tests）
  - ルート `cargo metadata --no-deps --locked >/dev/null`: PASS
  - `BETTERLEAKS_CONFIG=.betterleaks.toml betterleaks git --staged --no-banner --redact`: PASS
  - 変更・追加した全 `.rs` ファイルが 50,000 バイト未満であることを確認。
  - 追加テスト: URL 抽出（タイトル混在・末尾記号）／HTTPS・SSRF・禁止ホスト
    拒否／EPUB3 生成と Shelf 登録／差分追加と進捗保持／`Shelf::replace_epub` の
    fail-closed／`push_shared_text` の上限・FIFO・不正入力拒否／ViewModel の
    共有 URL 受信フロー。
- **未実機検証**
  - 実際の HTTP 取得クライアントは Phase 2 ではオフライン／ローカルの
    `NovelHtmlSource` 契約までとし、外部ネットワーク取得・Android 実機での
    `ACTION_SEND` 共有受信・debug APK 再ビルドは未検証です。
  - Kotlin / Manifest は静的整備と XML 構文確認までで、Android target の
    `cargo check` は環境の registry 書き込み制限により再実行できていません。

## Phase 3 実装内容と検証結果（しおり／読書履歴・TTS 制御・Android TextToSpeech JNI）

2026-12-21 に `origin/master`（`09c32ca`: PR #102 Phase 2 マージ後）から
Phase 3 を実装しました。独立ワークスペース・パッケージ ID
（`com.openrustbooks.gpui`）・ネイティブライブラリ名
（`openrustbooks_gpui_android`）は維持し、ルート workspace や既存の
Tauri 2 Android / Web / Desktop / リリース経路は変更していません。

- **しおり・読書履歴・TTS 設定の永続化（`src/bookmarks.rs` / `src/persistence.rs` / `src/state.rs`）**
  - `PersistedState` に `bookmarks`（書籍 ID・章番号・短いラベル、最大
    `MAX_BOOKMARKS` 件）、`tts_settings`（速度 `0.5..=2.0`・ピッチ
    `0.5..=2.0`・自動次章送り ON/OFF）、`reading_history`（書籍 ID の
    重複除去・上限 `MAX_READING_HISTORY` 件）を `#[serde(default)]` 付きで
    追加し、既存の保存 JSON が既定値補完で読み込める後方互換を維持しました。
  - しおりは同じ書籍 ID・章番号の重複をラベル更新として扱い、空 ID・空ラベル・
    章範囲外・上限超過を fail-closed に拒否します。ジャンプは本棚／リーダー
    状態をまたいで対象書籍を開き、対象章へ移動します。
  - 読書履歴は書籍を開くたびに先頭へ移動し、重複を除去して上限で切り詰めます。
- **TTS コントローラ（`src/tts.rs`）**
  - JNI / Android 非依存の `TtsState` / `TtsCommand`
    （`Speak { text, rate, pitch }` / `Pause` / `Stop`）を追加しました。
    文字数上限（`MAX_TTS_TEXT_CHARS`）、速度・ピッチの fail-closed クランプ
    （非有限値は既定値 1.0、範囲外は 0.5..=2.0 へクランプ）、
    Idle / Playing / Paused の状態遷移（Idle での Pause 拒否、Stop で Idle 復帰）
    をホスト単体テストで検証します。
- **ViewModel / スナップショット / 最小 GPUI 配線（`src/ui/`）**
  - `src/ui/bookmark_tts.rs`・`src/ui/bookmark_tts_tests.rs` へ新規ロジックと
    テストを分割し、`view_model.rs` は 50,000 バイト未満を維持しました。
    `UiAction` にしおり追加・削除・ジャンプ、TTS 設定更新・保存、再生
    （Speak / Pause / Stop / プラットフォーム状態同期）を追加し、
    `UiSnapshot` に `bookmarks`・`reading_history`・`tts`（速度・ピッチ・
    自動次章送り・再生状態）を追加しました。
  - `src/ui/gpui_view.rs` は `target_os = "android"` かつ `feature = "mobile"`
    限定で、しおり追加／一覧からの移動・削除、TTS 再生／一時停止／停止の
    最小操作と `BridgeEvent::TtsStatus` の反映を配線しました。
- **Android TextToSpeech JNI ブリッジ（`src/mobile/jni_bridge.rs` / `MainActivity.kt`）**
  - `BridgeEvent::TtsStatus(TtsPlaybackStatus)` と `push_tts_status(status_code)` を
    追加し、状態コード `0 = Idle` / `1 = Playing` / `2 = Paused` のみを受け付け、
    負値・範囲外コードを fail-closed で拒否します。既存の有界 FIFO
    （`MAX_PENDING_BRIDGE_EVENTS`）と reject 件数計測を共有します。
  - `#[cfg(target_os = "android")]` の
    `Java_com_openrustbooks_gpui_MainActivity_nativeOnTtsStatusChanged` と、
    Kotlin `speakText(text, rate, pitch)` / `pauseSpeaking()` / `stopSpeaking()`
    呼び出しヘルパーを追加しました。
  - `MainActivity.kt` は Android 標準 `android.speech.tts.TextToSpeech` を遅延
    初期化し、`speakText(text, rate, pitch)`（文字数上限・速度／ピッチクランプ・
    初期化待ちの保留）、`pauseSpeaking()` / `stopSpeaking()`、`onDestroy` での
    `stop()` と `shutdown()` 解放、`nativeOnTtsStatusChanged(status)` 通知を実装しました。
- **検証結果（2026-12-21、Rust 1.100.1 ホスト）**
  - `cargo fmt --all -- --check`: PASS
  - `cargo clippy --workspace --all-targets -- -D warnings`: PASS
  - `cargo clippy --workspace --all-targets --all-features -- -D warnings`: PASS
  - `cargo test --workspace`: PASS（83 tests）
  - `cargo test --workspace --all-features`: PASS（83 tests）
  - ルート `cargo metadata --no-deps --locked >/dev/null`: PASS
  - `BETTERLEAKS_CONFIG=.betterleaks.toml betterleaks git --staged --no-banner --redact`: PASS
  - 変更・追加した全 `.rs` ファイルが 50,000 バイト未満であることを確認
    （最大は `src/ui/view_model.rs` の 39,063 B）。
  - 追加テスト: 旧版 `PersistedState` JSON の後方互換読込／しおり上限・重複・
    削除・ジャンプ／読書履歴の重複除去と上限／TTS 速度・ピッチのクランプと
    非有限値フォールバック／`Speak`・`Pause`・`Stop` 遷移／
    `push_tts_status` の境界値と有界キュー／設定の永続化と再読込。
- **未実機検証**
  - Android 実 `.so` 生成（`cargo-ndk`）・debug APK ビルド・実機での
    `TextToSpeech` 発話・一時停止・停止・`onDestroy` 解放は未実行です。
    Kotlin / JNI は静的整備とホスト契約テストまでで、実機 TTS 音声出力は
    未確認です。

## Phase 4 実装内容と検証結果（ロックファイル同期・ドキュメント統合）

2026-12-21 に `origin/master`（`d598436`: PR #103 Phase 3 マージ後）から
Phase 4 を実装しました。独立ワークスペース・パッケージ ID
（`com.openrustbooks.gpui`）・ネイティブライブラリ名
（`openrustbooks_gpui_android`）は維持し、ルート workspace のソースコードや
Tauri 2 Android / Web / Desktop のリリース経路は変更していません。変更対象は
`gpui-android/` と `gpui/Cargo.lock` のみです。

- **Cargo.lock バージョン同期**
  - `gpui/Cargo.lock` の `openrustbooks-core` を `0.6.2` から `0.7.0` へ
    最小差分（1 行）で更新し、ルート `Cargo.toml` / `Cargo.lock` と整合させました。
    他の外部クレートの版・依存は変更していません。
  - `gpui-android/Cargo.lock` は既に `openrustbooks-core 0.7.0` と一致しており
    変更なしです（`cargo metadata --locked` 通過）。
  - `gpui-android/src/` と `gpui/src/` の全 `.rs` は 50,000 バイト未満
    （最大は `gpui-android/src/ui/view_model.rs` の 39,063 B）で、未整理コメントも
    ないため既存 `.rs` は無変更です。
- **ドキュメント統合・APK CI 整合**
  - `gpui-android/README.md` に Phase 1〜4 の完了一覧、APK CI
    （`.github/workflows/gpui-android-apk.yml`）との整合、残る実機確認項目を
    集約しました。APK CI ワークフロー定義は変更していません。
  - APK CI の host 検証 5 コマンドと Android の `--locked` ビルド
    （`cargo ndk ... build --release --features mobile --locked`）は、同期済み
    `gpui-android/Cargo.lock` とルート workspace に影響しない構成で整合しています。
- **検証結果（2026-12-21、Rust 1.100.1 ホスト）**
  - `cargo fmt --all -- --check`: PASS
  - `cargo clippy --workspace --all-targets -- -D warnings`: PASS
  - `cargo clippy --workspace --all-targets --all-features -- -D warnings`: PASS
    （`CARGO_HOME=/tmp/cargo-home`）
  - `cargo test --workspace`: PASS（83 tests）
  - `cargo test --workspace --all-features`: PASS（83 tests、`CARGO_HOME=/tmp/cargo-home`）
  - `gpui/` とルートの `cargo metadata --no-deps --locked >/dev/null`: PASS
  - `BETTERLEAKS_CONFIG=.betterleaks.toml betterleaks git --staged --no-banner --redact`: PASS
- **未実機検証**
  - Android 実 `.so` 生成（`cargo-ndk`）、debug APK ビルド・実機インストール、
    手動検証ワークフローの実行は未実行です。ワークフロー定義とロックファイル整合は
    確認済みですが、実機での APK 起動確認は残っています。

## Phase 1〜4 完了一覧と残る実機確認項目

| Phase | 実装完了内容 |
| --- | --- |
| Phase 1 | UI shell / `AppViewModel`（本棚・リーダー・テーマ・検索・SafeArea）、Android GPUI View、Kotlin `MainActivity`、JNI bridge（WindowInsets / SAF / IME）、Gradle / Manifest 整備 |
| Phase 2 | Web 小説 URL 抽出・検証・登録、EPUB3 生成、差分更新、ViewModel / 本棚スナップショット / GPUI 配線、`ACTION_SEND` 共有テキスト受信 JNI |
| Phase 3 | しおり・読書履歴・TTS 設定の後方互換永続化、TTS コントローラ、GPUI 最小操作配線、Android `TextToSpeech` JNI ブリッジ |
| Phase 4 | `gpui/Cargo.lock` の `openrustbooks-core 0.7.0` 同期、`gpui-android` ロックファイル整合確認、APK CI 整合確認、Phase 1〜4 ドキュメント統合 |

残る実機確認項目:

- **Android 実ビルド・実行**: `cargo-ndk` による `libopenrustbooks_gpui_android.so`
  生成、debug APK ビルド、手動検証ワークフローの実行、実機インストールと起動。
- **GPUI 描画とモバイル機能**: 実機での GPUI ルート View 描画・WindowInsets /
  Edge-to-Edge・日本語 IME（現状 `GpuiInputActivity` 未同梱）・SAF EPUB
  ピッカー/取り込み・`ACTION_SEND` 共有受信。
- **TTS**: 実機 `TextToSpeech` の発話・一時停止・停止・`onDestroy` 解放、
  速度／ピッチ反映。
- **Web 小説**: 実機での外部 HTTP 取得クライアント接続（Phase 2 は
  `LocalHtmlNovelSource` 契約までのため）と差分更新の実動確認。
- **本番昇格条件（ADR-0373）**: TalkBack / アクセシビリティ、日本語 IME
  composition、ルビ・縦書き、実機描画性能・メモリ使用量計測。

## 本番アプリとの役割分担

| 項目 | 本番 Tauri 2 Android | 並行 GPUI Android |
| --- | --- | --- |
| パッケージ ID | `com.openrustbooks.app` | `com.openrustbooks.gpui` |
| 位置づけ | 本番リリース正（ADR-0372 / ADR-0373） | 手動 `workflow_dispatch` 検証枠の並行実験 |
| ビルド・リリース | `.github/workflows/release-android.yml` が `v*` タグ / `workflow_dispatch` で署名済み APK を GitHub Releases に公開 | `.github/workflows/gpui-android-apk.yml` が手動で debug APK を生成し artifact 保存のみ。公開 Release へはアップロードしない |
| 署名 | 既存署名鍵で本番 APK を署名（ADR-0369） | debug APK は debug 署名。署名鍵シークレット設定時のみ任意の署名検証、未設定時は debug artifact のみで完了 |

## 手動検証ワークフロー（`.github/workflows/gpui-android-apk.yml`）

`workflow_dispatch` 専用の手動検証経路です。`v*` タグや既存 Tauri 2 の公開リリースへは
接続せず、`com.openrustbooks.gpui` の debug APK を artifact に保存するだけです。

1. **host ジョブ**: `gpui-android/` で `cargo fmt --all -- --check`、
   `cargo clippy --workspace --all-targets -- -D warnings`、
   `cargo clippy --workspace --all-targets --all-features -- -D warnings`、
   `cargo test --workspace`、`cargo test --workspace --all-features` を実行します。
2. **android-debug ジョブ**: JDK 21、Android SDK（`platforms;android-37.0` /
   `build-tools;37.0.0` / `platform-tools`）、NDK `29.0.14206865`、
   Rust 1.95.0 + `aarch64-linux-android`、`cargo-ndk 4.1.2` を用意し、
   `cargo ndk -t arm64-v8a -P 26 -o android/app/src/main/jniLibs build --release --features mobile --locked`
   で `libopenrustbooks_gpui_android.so` を生成します。続けて Gradle 9.6.1（SHA-256 固定）で
   `assembleDebug` を実行し、`com.openrustbooks.gpui` の `app-debug.apk` を検証して
   artifact `gpui-android-debug-apk` に `app-debug.apk`・`aapt2-badging.txt`・
   `apksigner-verify-debug.txt`・`SHA256SUMS.txt` を保存します。
3. **任意の署名検証**: `ANDROID_KEYSTORE_BASE64` / `ANDROID_KEYSTORE_PASSWORD` /
   `ANDROID_KEY_ALIAS` / `ANDROID_KEY_PASSWORD` のすべてが設定されている場合のみ、
   debug APK の検証用コピーを既存鍵で再署名して `apksigner` で検証します。
   一時 keystore は `if: always()` で削除し、検証結果は artifact 内のログにのみ含めます。
   未設定時は署名検証をスキップし、debug APK artifact のみで安全に完了します。
   いずれの場合も公開 GitHub Releases へはアップロードしません。

実行例（GitHub Actions の画面から `Run workflow` を選ぶか、`gh` CLI で実行）:

```bash
gh workflow run gpui-android-apk.yml --ref <branch>
gh run watch
gh run download <run-id> -n gpui-android-debug-apk
```

## cargo-ndk + Gradle debug APK ビルド手順（ローカル）

1. Android SDK / NDK（r25+、API 26+、`ANDROID_HOME` / `ANDROID_NDK_HOME`）と
   `cargo-ndk` を用意し、Rust の Android ターゲットを追加します。

   ```bash
   rustup target add aarch64-linux-android
   cargo install cargo-ndk --version 4.1.2 --locked
   ```

2. `gpui-android/` で `mobile` feature 付きの cdylib をビルドし、
   `android/app/src/main/jniLibs/arm64-v8a/` へ配置します。

   ```bash
   cd gpui-android
   cargo ndk -t arm64-v8a -P 26 \
     -o android/app/src/main/jniLibs \
     build --release --features mobile --locked
   ```

   生成物: `android/app/src/main/jniLibs/arm64-v8a/libopenrustbooks_gpui_android.so`

3. `android/` で debug APK を生成します。手動検証ワークフローは Gradle 9.6.1 を
   導入して同じタスクを実行します。

   ```bash
   cd gpui-android/android
   gradle --no-daemon assembleDebug
   ```

   APK は `android/app/build/outputs/apk/debug/app-debug.apk`、application ID は
   `com.openrustbooks.gpui`、`minSdk = 26` / `targetSdk = 37` です。
   インストール確認例:

   ```bash
   adb install -r app/build/outputs/apk/debug/app-debug.apk
   adb shell pm list packages | grep com.openrustbooks.gpui
   ```

4. **M4 の検証状況（2026-12-20）**:
   - ホスト検証: 上記 fmt / clippy（既定・all-features）/ test（既定・all-features）、
     およびルート `cargo metadata --no-deps --locked` を通過
     （既定 28 テスト / `--all-features` 42 テスト成功）。
   - 手動検証ワークフロー: `.github/workflows/gpui-android-apk.yml` を追加し、
     Python `yaml.safe_load` で構文（`workflow_dispatch` 専用、`contents: read`、
     `uses` のフルコミット SHA 固定）を検証済み。ワークフロー実行と Android 実機確認は
     未実機検証。
   - Android 実機ビルド: この作業環境には `cargo-ndk` が無いため、実 `.so` 生成・
     ワークフロー実行・debug APK の実機インストール確認は未実行（手順とワークフローを整備）。
     既存 CI は Android SDK/NDK を要求しないホスト検証を維持。
   - 日本語 IME / SAF 文書選択: SAF の結果モデルと検証ヘルパーは M3 で実装し
     ホスト単体テスト済みだが、`gpui-pre-mobile` の `GpuiInputActivity` /
     `GpuiPathPicker` Java ソースは crate 配布物に含まれないため未同梱。
     manifest は M4 時点では `android.app.NativeActivity` で
     `com.openrustbooks.gpui` とネイティブライブラリ名を維持していた
     （Phase 1 で `MainActivity` へ更新。上記 Phase 1 参照）。

## 参照

- [ADR-0373: GPUI Android の並行配布評価と M4 手動検証ワークフロー](../docs/decisions/0373-gpui-android-m4-parallel-distribution-decision.md)
- [ADR-0372: GPUI Android の並行開発ワークスペース（M1〜M4）](../docs/decisions/0372-gpui-android-parallel-workspace.md)
- [ADR-0370: GPUI の Android アプリ化評価（後継済み）](../docs/decisions/0370-gpui-android-evaluation.md)
- [ADR-0352: Android アプリ版を Tauri 2 の Android target として追加](../docs/decisions/0352-android-app.md)
- [`.github/workflows/gpui-android-apk.yml`](../.github/workflows/gpui-android-apk.yml)
- [gpui-pre-mobile (crates.io)](https://crates.io/crates/gpui-pre-mobile)
- [gpui-mobile (crates.io)](https://crates.io/crates/gpui-mobile)
