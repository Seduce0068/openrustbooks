---
type: Decision
title: "ADR-0373: GPUI Android の並行配布評価と M4 手動検証ワークフロー"
description: "Tauri 2 Android（com.openrustbooks.app）を本番リリース正として維持し、GPUI Android（com.openrustbooks.gpui）を手動 workflow_dispatch 検証枠の並行実験として継続する決定。"
tags:
  - ADR
  - android
  - gpui
  - mobile
  - release
generated:
  by: dsh
  at: "2026-12-20T13:50:00+09:00"
status: accepted
---

## 背景

ADR-0372 は、Tauri 2 Android（`com.openrustbooks.app`）を本番正として維持しつつ、
GPUI Android（`com.openrustbooks.gpui`）を独立 workspace で M1〜M4 の並行開発対象とし、
M4 で並行配布・署名・Tauri 2 版との比較を整理して別 ADR で判断すると定めた。
本 ADR はその M4 の評価結果と決定を記録する。

M1〜M3 は 2026-12-20 時点で main に取り込まれ、ホスト単体テストで検証されている。
一方、GPUI 描画コンテンツの実機表示・日本語 IME・TalkBack・ルビ／縦書き・
Android 実機性能計測はまだ完了していない。

## M1〜M3 の実装結果

- **M1**: ルート workspace から独立した `gpui-android/`（独自 `Cargo.lock`、MSRV 1.95）を
  新設し、`openrustbooks-core` を path 依存で再利用した。EPUB 要約（`BookSummary` /
  `summarize_epub`）と本棚モデル（`Shelf` / `ShelfBook`）、`com.openrustbooks.gpui` の
  最小 Android 設定、専用 CI `.github/workflows/gpui-android.yml` を整備した。
- **M2**: `mobile` feature に `gpui-pre-mobile 0.1.0`（`gpui-pre` / `gpui-pre-wgpu` 0.3.5 固定）を
  optional 依存として追加し、`GpuiPreMobileAdapter` / `AndroidHostError` の adapter 境界、
  `android_main` エントリ、`Shelf` と `AndroidReaderSession` / `AppState` の基本状態を実装した。
  `crate-type` に `cdylib` を追加し、ホストでは Android SDK / NDK なしで契約をテストできるようにした。
- **M3**: 読書位置とリーダー設定の fail-closed JSON 永続化（同一ディレクトリ一時ファイル +
  atomic rename）、テーマ切替、文字サイズの上下限クランプ、行間・幅プリセット、
  現在章内／全章横断の大文字小文字無視検索、再オープン時の章復元を実装した。
  Android 15+ `WindowInsets` の検証・safe-area 計算と、SAF 文書ピッカー結果の
  `content://` URI・拡張子・256 MiB 上限・パストラバーサル検証モデルも追加した。
  2026-12-20 のホスト検証では既定 feature 28 テスト、`--all-features` 42 テストが成功し、
  `cargo fmt` / `clippy -D warnings`（既定・all-features）/ ルート
  `cargo metadata --no-deps --locked` を通過した。

M3 時点でも GPUI の実際の描画接続は空ビュー起動のままで、Android 実機での表示・入力・
性能計測は行っていない。`gpui-android/README.md` に未対応範囲を明記している。

## Tauri 2 Android と GPUI Android の比較

| 観点 | Tauri 2 Android（`com.openrustbooks.app`） | GPUI Android（`com.openrustbooks.gpui`） |
| --- | --- | --- |
| 機能網羅 | `web/` の既存 UI（EPUB 閲覧・目次・検索・テーマ・読書位置・ローカル EPUB3 変換など）を WebView で共有。Android 実機スモークは未実施。 | M1〜M3 で書誌解析・本棚・リーダー状態・永続化・検索・テーマ・WindowInsets / SAF 検証境界まで UI 非依存で実装。GPUI ビュー描画接続は未実装で、実画面はない。 |
| ルビ/縦書き | Web リーダーに縦書き表示、core のローカル変換に `<ruby>` 生成を含む EPUB3 出力がある。Android 実機での表示は未実機検証。 | `<ruby>` / `<rt>` レイアウトと `vertical-rl` 縦書き・段組み・禁則は未実装。 |
| TalkBack/a11y | Web UI にキーボード操作と ARIA 属性（ADR-0021）がある。Android 実機 + TalkBack は未実機検証。 | GPUI semantics ツリー、フォーカス順、読み上げラベル、TalkBack 実機検証は未対応。 |
| 日本語 IME | WebView の標準フォーム入力に依存。Android 実機での日本語 IME 変換・候補・リサイズは未実機検証。 | `gpui-pre-mobile` の `GpuiInputActivity` Java ソース未同梱、manifest は `NativeActivity` のまま。日本語 IME は未実装・未実機検証。 |
| SAF | WebView のファイル選択入力に依存。Android 実機での SAF 文書選択・権限持久化は未実機検証。 | SAF 結果の URI・表示名・拡張子・サイズ・パストラバーサル検証モデルを M3 で実装しホスト単体テスト済み。`GpuiPathPicker` 同梱と実ピッカー接続は未実装・未実機検証。 |
| 配布/署名 | `.github/workflows/release-android.yml` が `v*` タグ / `workflow_dispatch` で署名済み APK を GitHub Releases に公開（ADR-0369）。本番正。 | M4 で `.github/workflows/gpui-android-apk.yml` を追加。`workflow_dispatch` 専用で debug APK を artifact 保存するのみで、公開 Release へはアップロードしない。署名鍵シークレット設定時のみ任意の署名検証を行う。Android 実ビルド・実機確認は未実機検証。 |
| 保守コスト | Web/Desktop/Android で UI コードを共有し、Tauri 2 公式経路・署名リリースの実績がある。WebView 差異と instrumented test の teardown 問題（ADR-0356、`@Ignore`）は残る。 | `gpui-pre-mobile` / `gpui-pre` 固定 fork への追従、Android ツールチェーン（SDK/NDK/Gradle/JNI/Activity）と未実装 UI 機能の自前保守、二重パッケージ ID の説明・サポートコストが生じる。 |
| 実機性能 | WebView 描画の体系的な実機性能計測は未実施（未実機検証）。 | GPUI 実機の描画性能・メモリ使用量計測は未実施（未実機検証）。 |

## 決定

- **本番リリース正は引き続き Tauri 2 Android（`com.openrustbooks.app`）を維持する。**
  `v*` タグ / `workflow_dispatch` の署名付き APK 公開（ADR-0369）、Web / Desktop、
  Linux `gpui/` の CI とビルドパスは変更しない。
- **GPUI Android（`com.openrustbooks.gpui`）は、手動 `workflow_dispatch` 検証枠の
  並行実験ブランチ／独立ワークスペースとして継続する。**
  `gpui-android/` は独立 workspace のまま維持し、`.github/workflows/gpui-android-apk.yml` で
  ホスト検証と Android debug APK ビルド（`cargo-ndk` + Gradle `assembleDebug`）を手動実行し、
  artifact に保存する。`v*` タグや既存 Tauri 2 リリースへ接続せず、公開 Release へは
  アップロードしない。debug APK は `com.openrustbooks.gpui` 専用で、署名鍵シークレットが
  設定されていない場合も debug artifact のみで安全に完了する。設定時のみ任意の署名検証を行う。
- **本番昇格条件**: GPUI 描画接続、日本語 IME、TalkBack、ルビ／縦書き、実機性能計測の
  すべてを完了した後に再評価し、本番昇格の可否は別 ADR で決定する。条件未達の間は
  Tauri 2 Android をリリース正とする。

## 代替案と不採用理由

- **GPUI Android を即時本番昇格する**: 描画接続・日本語 IME・TalkBack・ルビ／縦書き・
  実機性能計測が未完了であり、利用者に届ける品質に達していないため不採用。
- **GPUI Android をアーカイブする**: 将来の GPUI モバイル評価材料を失い、`gpui-pre-mobile` の
  進化を追えないため継続。
- **GPUI Android を既存 Tauri 2 の公開リリース経路へ統合する**: 署名済み APK リリースの
  安定性を損なうリスクがあり、パッケージ ID も異なるため不採用。手動 debug 検証に分離する。
- **GPUI Android を独自の公開 GitHub Releases で配布する**: 機能未達の実験ビルドを正式版と
  誤認させるため不採用。artifact 保存のみに留める。

## 結果・悪い影響

- Tauri 2 Android の公開リリース安定性と既存 CI を守ったまま、GPUI Android の debug APK
  ビルド経路と署名検証手順を手動で確認できる。
- GPUI Android の独立 workspace・experimental fork・Android ツールチェーン保守と、
  二重パッケージ ID の説明コストは残る。Android 実ビルドの成功はワークフロー実行と
  実機確認で別途検証する必要がある。
- 任意の署名検証は既存 Tauri 2 の Repository Secrets を再利用するが、検証用一時 keystore は
  `if: always()` で削除し、公開 Release へは一切アップロードしない。
- 戻し方は `gpui-android/` と `gpui-android-apk.yml` を削除し、本 ADR の参照を取り消すだけで
  完結し、Tauri 2 / Web / Desktop / Linux `gpui/` には影響しない。

## 検証

2026-12-20 時点のローカル検証（Rust 1.100.1 ホスト）:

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

- 結果: fmt 成功、clippy（既定・all-features）成功、test 既定 28 passed /
  `--all-features` 42 passed、ルート `cargo metadata --no-deps --locked` 成功。
- `.github/workflows/gpui-android-apk.yml`: Python `yaml.safe_load` で構文検証し、
  トリガーが `workflow_dispatch` のみ、`permissions: contents: read`、全 `uses` が
  既存ワークフローと同じフルコミット SHA であることを確認した。
- Android 実機ビルド: `cargo-ndk` による実 `.so` 生成とワークフロー実行、Android 実機での
  起動・入力・表示確認は未実機検証。既存 Tauri 2 Android の公開リリースは変更していない。

## 参照

- [ADR-0352: Android アプリ版を Tauri 2 の Android target として追加](0352-android-app.md)
- [ADR-0356: Android instrumented test の teardown クラッシュ](0356-android-teardown-crash.md)
- [ADR-0369: Android 署名付き APK を GitHub Actions で公開する](0369-android-signed-release-workflow.md)
- [ADR-0370: GPUI の Android アプリ化評価と Tauri 2 Android 継続方針](0370-gpui-android-evaluation.md)
- [ADR-0372: GPUI Android を独立ワークスペースとして並行開発する（M1〜M4）](0372-gpui-android-parallel-workspace.md)
- [`gpui-android/README.md`](../../gpui-android/README.md)
- [`docs/runbook-mobile.md`](../runbook-mobile.md)
- [`.github/workflows/gpui-android-apk.yml`](../../.github/workflows/gpui-android-apk.yml)
- [`.github/workflows/release-android.yml`](../../.github/workflows/release-android.yml)
