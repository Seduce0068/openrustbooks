# log

## 2026-12-30

- PR #137 の CI `cargo audit` 失敗（RUSTSEC-2026-0733、`eventsource-stream` の BOM panic）を、
  `async-openai` 依存の除去と `reqwest` による OpenAI 互換クライアントの直接実装で解消（ADR-0374）。

## 2026-12-20

- GPUI Android 並行開発の M1 として、ADR-0370 を後継する ADR-0372 を追加し、
  `gpui-android/` 独立ワークスペース（`com.openrustbooks.gpui`）と専用 CI を整備。
- GPUI Android の M4 として並行配布評価 ADR-0373 を追加し、Tauri 2 Android
  （`com.openrustbooks.app`）を本番リリース正として維持しつつ、`com.openrustbooks.gpui` を
  手動 `workflow_dispatch` 検証ワークフロー（`gpui-android-apk.yml`）の並行実験枠として継続。

## 2026-12-18

- Android の署名付き APK を GitHub Actions（`release-android.yml`）で公開する仕組みと手順を追加（ADR-0369）。

## 2026-12-13

- PWA の Service Worker キャッシュをビルドハッシュ連動にし、CSP を強化（ADR-0364）。
- desktop を lib/main に分離し dead_code の全 package 許可を撤廃（ADR-0365）。
- GPUI の描画割当削減・状態 enum 化・CI 配線（ADR-0366）。
- Android スクリプトの JDK 検出を統一（ADR-0367）。
- Stage 2 のラウンドトリップ WDIO E2E を追加（ADR-0368）。

## 2026-12-04

- README / architecture の陳腐化を更新（ADR 一覧の件数導線、E2E 件数、Tauri 版、
  architecture の ADR 相対リンク）。

## 2026-11-28

- save_document を desktop UI へ接続（ADR-0363、R4 の競合指摘を修正）。
- FileTree から文書編集へ接続（ADR-0362、verify.sh 全ゲート成功）。
- AI generate / refine を desktop UI へ接続（ADR-0361、verify.sh 全ゲート成功）。
- 設計判断 3 件を確定（ADR-0360）。cookie 0.18.3 へ更新し audit rc=0。
- read_directory を FileTree へ接続（ADR-0359、35 passed / verify.sh 全ゲート成功）。
- バックログ 4 件を並列処理（コメント実事実化 / test 専用 API / wasm import / 静的ゲート）。
- general の 3 死設定を読み取り専用化し未配線告知を追加（ADR-0358、WDIO 3 passing）。
- WDIO に設定 UI 保存と秘密マスクのケースを追加（settings 3 passing、CAS は未カバー明示）。
- ブラウザの静的検査ボタンを Wasm lint へ接続（ADR-0357、verify.sh 全ゲート成功）。
- CI 再現性の低優先度項目を解消（wasm-pack 失敗メッセージ、lock 方針、@wdio/types 固定）。
- 低優先度の a11y / 文書不一致を解消（GPUI tab_stop、ADR 外部参照、README の lint / ZIP 記述、未使用プロンプトの扱い）。
- GPUI ビューアで EPUB 読み込み前のサイズ検査を追加（7 passed、clippy rc=0）。
- runbook-webdriver の検証内容を実 spec に追従させ、ツール版の当時値を明記。
- verify.sh の clippy ゲートへ -D clippy::undocumented_unsafe_blocks を追加。
- 未使用直接依存 6 件を削除し、web-sys FileList を明示（native/wasm/gpui の --locked check 成功）。
- 依存 hygiene ゲートへ lock パス引数を追加し、gpui/Cargo.lock も検査対象化（verify-gpui.sh に配線）。
- GPUI 独立 workspace 用のローカルゲート scripts/verify-gpui.sh を追加（6 passed、clippy rc=0）。
- Android instrumented test の teardown で FORTIFY の破棄済み mutex ロックを記録（ADR-0356）。
- capability の実ビルド証跡を追加（ADR-0355）。wdio ビルド 56 件 / 既定ビルド 0 件、静的ゲート rc=0。
- GPUI ビューアに左右キーの章送りを実装し、GPUI テスト（6 passed）と ydotool の実機入力で検証（ADR-0354 追記）。
- GPUI 版に test-support テストと wayland/x11 feature を追加（ADR-0354 追記）。
  cargo test 5 passed、kdotool で Window 検出、spectacle + tesseract で描画文字を確認。
- エージェントの GUI テスト手段を調査しレポートを追加（docs/reports/agent-gui-testing-methods.md）。
- GPUI 版ビューアのプロトタイプを独立 workspace で追加（ADR-0354）。core を再利用し、fmt/check/test/clippy 成功。
- Android instrumented test（Espresso Web）を追加し、package を公開 identifier へ統一。
  AVD API 36 で assertion 成功・teardown クラッシュのため `@Ignore` で一時無効化（runbook-mobile.md）。

## 2026-11-27

- E2E 件数の current 表記を 263 から 273 へ追従（README / docs 索引 / runbook 2 件）。

## 2026-11-23

- EPUB2 NCX の Web E2E を追加（ADR-0329）。

## 2026-11-22

- reader 表示設定の初期値と権威を明確化（ADR-0328）。
- WDIO trunk serve に lock 固定を追加（ADR-0327）。
- wasm-bindgen CLI / runner の版を Cargo.lock 由来で検証（ADR-0326）。
- CONFIG_LOAD_FAILED の web 固定文言を追加（ADR-0325）。
- TableAlignment の未知値を fail-closed 化（ADR-0324）。
- Wasm JS 境界のエラーを redaction（ADR-0323）。
- Config DTO 契約を静的ゲート化（ADR-0322）。
- read_directory を全 root 対応に変更（ADR-0321）。
- config 退避の権限失敗をロールバック（ADR-0320）。
- AI service を confirm 後に再取得し陳腐化を防止（ADR-0319）。
- save_document の世代 CAS を導入（ADR-0318）。
- import JSON に実用上限と構造制限を追加（ADR-0317）。
- EPUB 構造要素数の上限を追加（ADR-0316）。
- desktop 設定画面で API キー設定/削除を接続（ADR-0315）。
- gitleaks を CI 最終ゲートへ移動（ADR-0314）。
- 文書 close の unsaved 検査と削除を原子化（ADR-0313）。
- 文書保存の root 選択を全候補 fail-closed 化（ADR-0312）。
- CI に font/dist/secrets ゲートを追加（ADR-0311）。
- runbook-release / README を現行状態へ追従（ADR-0310）。
- 依存ゲートに cargo tree 実測と期限付き例外を追加（ADR-0309）。
- StorageBackend の競合安全性と未実装契約を整理（ADR-0308）。
- emit 失敗と import 混在状態を可視化（ADR-0307）。
- a11y 文言とリンク表示を改善（ADR-0306）。
- EPUB / ZIP の解釈を core / web で統一（ADR-0305）。
- 未配線設定を DTO から除外しつつ値保持（ADR-0304）。
- 未使用 Tauri plugin / 依存を削除（ADR-0303）。
- 設定インポートの表示設定保持を fixed 文言で告知（ADR-0302）。
- ユーザー入力サイズの fail-closed 境界を追加（ADR-0301）。
- 設定保存と autosave の lost update を防止（ADR-0300）。
- AI service 生成中の設定競合を fail-closed 化（ADR-0299）。
- 文書保存を atomic write へ変更（ADR-0298）。
- front matter の元バイト保持を実装（ADR-0297）。
- WDIO に実 WebView の設定保存往復を追加（ADR-0296）。
- 入口文書を現行状態へ追従、ADR-0295 を追加。
- README / 索引 / runbook を実装へ追従。実 WebView 未検証を ADR-0282 / 0283 の完了へ、
  ドキュメント閲覧を EPUB / ZIP / Markdown 実装済みと PDF / TXT 設計段階へ分離。
  README と docs/index.md に runbook-webdriver.md の導線を追加し、
  runbook-verified-build の E2E 期待値を 256（check 239 + equal 17）へ更新。
  ADR-0273 に Tauri CLI 導入・実 WebView 検証済みの追記を反映。
  ADR-0265 の 255 は履歴値として既に明記済みであることを確認。
  todo.md の重複未着手 3 項目を完了へ移動（範囲外の細部は未着手へ残置）。
  E2E 件数・check 名・コード・Cargo.* は未変更。markdownlint 0 issues / R5-DC01。
- cargo audit advisory DB の鮮度ゲートを追加（ADR-0294）。
- lint feedback が no-op な要求の無駄な AI リトライを停止（ADR-0293）。
- AI provider の空レスポンスを失敗扱いに変更（ADR-0292）。
- E2E 件数ゲートを Checker::new(N) 単一情報源へ変更（ADR-0291）。
- CI / WDIO の再現性と安全性を改善（ADR-0290）。
- desktop ビルド前の frontend dist 生成と検証を明示化（ADR-0289）。
- ホーム画面に Reader/Editor 導線を追加し、未接続 UI を明示（ADR-0288）。
- IPC エラーを固定 code/文言へ統一し、生文字列の露出を防止（ADR-0287）。
- storage root の破壊的操作と move 上書きを fail-closed 化（ADR-0286）。
- fs コマンドで read_only root を fail-closed に強制（ADR-0285）。
- config.toml 読み込み失敗時の退避と保存拒否を実装（ADR-0284）。

## 2026-11-21

- WebdriverIO を導入し、実 WebView の settings E2E を独立ゲート化（ADR-0283）。
- 実 WebView で起動・設定保存を検証し、logger / updater / IPC 引数のブロッカーを修正（ADR-0282）。
- local root flags を server-authoritative 化、権限昇格を fail-closed 化（ADR-0281）。
- Tauri config の無効 plugin scope を削除し、静的ゲートを追加（ADR-0280）。

## 2026-11-20

- updater 静的ゲートの `.check()` 検出漏れを修正（ADR-0279）。
- 最終ドキュメント整合（A05 前提 2 / 実機 255 履歴 / VC-015）。
- 設定画面 IPC を 2 command に固定する静的ゲートを追加、負向 test 11/11 PASS（ADR-0278）。
- updater 死設定の固定表示と保存時 fail-closed を復元、静的ゲートを追加（ADR-0277）。
- R6 ドキュメント運用: `docs/investigation/` を別セッションの一時調査スナップショットとして
  導線に明示（ADR-0276）。未追跡の round-01〜05 / final-report
  （generated.by dsh、2026-11-17、HEAD 38e6dac / ADR 83 件 / E2E 219 件）の
  生ファイルは変更・コミットせず ADR-0083 を維持。数値は当時スナップショットで現行ではない。
  成果は todo / ADR へ吸収済み。却下済み誤検知（capability 不在で全拒否等）は
  現行事実として読まない。追跡昇格と stale 注記手順（ADR-0083 supersede が必要）、
  公開リポジトリでの開発ホストパス除去は未決定。
  decisions / docs 各 index（276 件）、README、todo を追従。
  `docs/investigation/` / E2E 256 件・check 名 / コードは未変更。markdownlint 0 issues（ADR-0276）。
- desktop で browser-only 設定説明を非表示化し、誤解を防止（ADR-0275）。
- R6 A05: 前提別状態のトレーサビリティ整合（ADR-0274）。前提 1 は一部完了
  （経路確定、nonce/hash と meta/config CSP 一本化は未決定）、前提 2 は方針のみで
  完了証跡なし、前提 3 / 5 は完了（ADR-0269 / 0272）、前提 4 は実装完了・実 WebView
  検証未実施（ADR-0272 / 0273）、前提 6 は環境ブロッカー（ADR-0273）。
  A05 全体は完了とせず、JS / IPC 契約レベル達成と実 WebView 未達を分けて記録。
  Tauri mock E2E 256/0 は実 WebView の代替ではない。runbook の既知問題を
  「browser readonly / desktop は mock 経路まで接続済み・実 WebView 未検証」へ更新し、
  README の主な機能に desktop 設定保存を追加。ADR-0253 / 0254 / todo / 各索引を追従。
  コード / E2E 256 件・check 名は未変更。markdownlint 0 issues（ADR-0274）。
- R6 A05: 実 WebView 検証を環境ブロッカーとして記録。`cargo tauri --version` は
  `no such command: tauri`（終了コード 101）で、Tauri CLI 未導入のため
  `cargo tauri dev` を起動できない。DISPLAY=:1 / xdotool / wmctrl は存在するが、
  CDP / Tauri mock は実 WebView の代替ではなく、未実施のまま pass としない。
  Tauri CLI 導入後の検証手順（起動、/settings、get_config、Enable AI 変更、保存、
  固定成功文言、config.toml 更新、再起動永続化、スクリーンリーダー／キーボード a11y）
  と未決定（導入責任者・時期、GTK/WebKitGTK 依存、実 WebView の CSP 挙動、
  `__TAURI__` 形状の更新追従）を記録。ADR-0273 を追加し、ADR-0272 の未決定へ参照を追記。
  decisions / docs 各 index（273 件）、README、todo を追従。
  コード / E2E 256 件・check 名は未変更。markdownlint 0 issues（ADR-0273）。
- Tauri 設定保存 UI を完全 DTO 往復で接続し、E2E を 255→256 件へ拡充（ADR-0272）。
- R6 A05: 設定保存 UI 接続スコープを設計受容。withGlobalTauri / `__TAURI__.core.invoke`
  （ADR-0270）、UI 起点 CAS と構造化エラー（ADR-0269）は完了した一方、web 側
  `SettingsView` は `ConfigPatch` へ Serialize できず `expected` を除く 23 フィールドが不足。
  storage allow-list（path / secret 非開示）、a11y（`for` / `id` / `aria-invalid` /
  `aria-describedby`）、`CommandError.code` → 日本語 status、Tauri mock E2E 成功経路、
  実 WebView は未実装・未検証。今すぐ接続 / 設計受容（採用）/ 読み取り表示も廃止を比較し、
  コード変更なしの設計受容を選択。UI 接続は完全な `ConfigPatch` DTO を web 側へ定義後に行う。
  ADR-0253 に命名ドリフト（`ConfigUpdateRequest.expected` → `ConfigPatch.expected`、
  `window.__TAURI.core.invoke` → `window.__TAURI__.core.invoke`）を追記。
  ADR-0271 を追加し decisions / docs 各 index（271 件）、README、todo を追従。
  コード / E2E は未変更で E2E 255 件・check 名は不変。markdownlint 0 issues（ADR-0271）。
- Tauri の withGlobalTauri と __TAURI__.core.invoke 経路を確定（ADR-0270）。
- ConfigPatch.expected と CommandError で UI 起点 CAS と構造化エラーを実装（ADR-0269）。
- meta / desktop config の CSP 整合を静的ゲート化、負向 test 15/15 PASS（ADR-0268）。
- WASM バンドルを verify.sh 同一条件で実測し、比較可能 before を確立（ADR-0267）。
- 検証済み dist の manifest にブラウザ executable / path / version / ポートを記録（ADR-0266）。
- E2E 255 件を Chrome / Edge で実機実行し 255/0 を確認、他ブラウザの環境ブロッカーを記録（ADR-0265）。
- R6 A05 第一段の設計補強。`web/src/lib.rs:4096-4121` が
  `window.__TAURI.core.invoke` を参照する一方 `desktop/tauri.conf.json` に
  withGlobalTauri が無く、Tauri 公式はグローバル経路に有効化を求めるため、
  desktop も `Err("desktop only")` になる可能性がある（実機未検証）。
  npm / `__TAURI_INTERNALS__` / withGlobalTauri の 3 経路を比較し、
  invoke 経路・Trunk inline script の nonce/hash・meta/config CSP 一本化・
  withGlobalTauri script の CSP 適合・静的ゲート・実 WebView 往路検証・
  internals の upgrade 契約を未決定として残した。
  ADR-0264 を追加し ADR-0253 の背景と未決定を追記、decisions / docs 各 index
  （264 件）、README、todo を追従。コード・CSP・capability・E2E は未変更で
  E2E 255 件は不変。markdownlint 0 issues（ADR-0264）。
- Checker::new(N) と文書 current 値を突き合わせる静的ゲートを追加（ADR-0263）。
- R6 ドキュメント整合: E2E 件数の current 表記をコード出典（255）へ追従。
  `Checker::new(255)`（check 238 + equal 17）と
  `docs/e2e-traceability.md` の 255 件は一致していたが、`todo.md` の CI-H01 と
  `docs/documentation-operations.md` の出自節に 254 件が current 値として残存。
  current は 255 件とし、254 件（check 237 + equal 17）は ADR-0225、
  253 件は ADR-0220 の履歴更新として保持。出典はコードのみ（ADR-0090）、
  同名重複検知は ADR-0182、255 件への更新根拠は ADR-0245。
  ADR-0262 を追加し decisions / docs 各 index（262 件）、README、todo を追従。
  コード / E2E check / E2E 件数は未変更（255 維持）。markdownlint 0 issues（ADR-0262）。
- R6 D05: OS キーチェーン移行を設計受容として記録。平文 config.toml 保存 +
  redaction（REDACTED_SECRET / DTO has_* / Debug マスク）+ Unix 0600 +
  `update_ai_config` の `api_key` のみ IPC 書き込み可を受容済みリスクとして明記。
  keyring（新規直接依存・target feature）/ secret-service（dbus/zbus 再利用だが
  新規直接依存）/ 独自 file（平文残留）/ 設計受容を比較し、設計受容を採用。
  Wasm では config 永続化自体が無いこと、CI は secret 不使用で env 注入不可のため
  実キーストア検証ができないこと、owner-only は Unix のみ（非 Unix fallback は
  ACL 未設定）を根拠に、移行順序と失敗時挙動・ローテーション・プラットフォーム差・
  Wasm / localStorage の平文性・CI 検証・keyring の target/feature 一次確認を
  ADR-0098 / ADR-0261 の未決定へ集約。`core/src/config.rs` の "encrypted" コメントは
  暗号化なし（Unix 0600 のみ）と矛盾することを開示し、コードは未変更。
  ADR-0261 を追加し decisions / docs 各 index（261 件）、README、runbook-release、
  todo を追従。コード / Cargo.toml / Cargo.lock / E2E は未変更で E2E 255 維持。
  markdownlint 0 issues。
- EPUB 本編を opf/navigation/text/xmlutil へ分割し epub.rs を 1884→556 行へ削減（ADR-0260）。
- Wasm バインディング本編を epub/archive/lint へ分割し wasm.rs を 537→134 行へ削減（ADR-0259）。
- R6 R2-crates#5: feature が一致しない chrono / uuid / wasm dev tokio を workspace 化せず
  現状を設計受容。chrono / uuid は member 側が feature を加算し、wasm dev tokio は
  member 側が限定するため、workspace 化すると逆方向へ feature が加算される。
  Cargo の feature は和集合で member 側から削除できないことを根拠に、
  desktop chrono へ wasmbind / uuid js の波及と wasm dev tokio への full 加算を記録。
  rumdl は workspace に無く ADR-0242 / check-rumdl-featureless.sh で除外。
  加算による具体的なビルド影響と MSRV 1.95 の override 制限は未検証の推測として
  断定せず、ADR-0242 / 0246 を継承。ADR-0258 を追加し decisions / docs 各 index
  （258 件）、README、todo を追従。Cargo.toml / Cargo.lock / コードは未変更で
  E2E 255 維持。markdownlint 0 issues。
- WASM binding の 14 tests を wasm/tests.rs へ切り出し、本編を 912→537 行へ削減（ADR-0257）。
- 未使用の Wasm AI cluster（`WasmAiMarkdownService` / `WasmPipelineResult` /
  `WasmDiffResult`）と自己言及 test `ai_methods_fail_closed` を属性ごと削除。
  追跡ソース（web / E2E / wasm test）の参照 0 件、型互換の根拠消滅、
  `WasmDiffResult` は未構築、削除は fail-closed より強いことを根拠とする。
  lint cluster は ADR-0160 実装済みのため維持し、ADR-0156 の AI 部分のみ supersede。
  ADR-0156 / 0227 / 0232 / 0243 / 0244 / 0246 を追従（status は `accepted` 維持）。
  wasm-bindgen-test 15 → 14 件、core 284 維持、E2E 255 維持。
  外部 JS 利用者の有無、deprecation shim、バンドルサイズ実測は未決定（ADR-0256）。
  decisions / docs 各 index（256 件）、README、todo を追従。markdownlint 0 issues。
- EPUB の 92 tests を epub/tests.rs へ切り出し、本編を 3780→1884 行へ削減（ADR-0255）。
- R6 R3-release#4,#5: 運用文書を先行開示し、公開・署名・endpoint は未決定として残す。
  `docs/runbook-release.md` を追加し、現状（公開 installer / updater / 署名済み成果物 /
  公開 endpoint は無い、設定表示は「更新確認: 未配線」、check_updates は死設定）と、
  検証済み Web dist の導入・更新・ロールバック手順、既知問題（updater 未配線 /
  browser AI 無効 / 設定 readonly / 実機 5 ブラウザ未検証 / CI billing /
  OS キーチェーン未配線）を根拠 ADR 付きで開示。
  署名秘密鍵はリポジトリ外 / CI secrets に置き、`.gitignore` での拒否を完了。
  公開鍵設定・署名 secrets・endpoint・billing・Release workflow・
  require_signed_version・実機検証は未決定（ADR-0254 / 0222 / 0219 / 0232）。
  ADR-0254 を追加し decisions / docs 各 index（254 件）、README、todo を追従。
  コード・CSP・tauri.conf・公開鍵・秘密鍵・Release workflow は未変更。
  markdownlint 0 issues。
- R6 A05 残の Tauri 設定保存 UI を段階設計として決定。browser 単体は読み取り専用
  fail-closed を維持し、desktop のみ最小 IPC（get_config + update_config_patch）と
  実装前提 6 段階（withGlobalTauri + CSP / capability 最小権限 /
  ConfigUpdateRequest.expected + 構造化エラー {code,message} + 最新 ConfigView /
  a11y 契約 / E2E 成功経路 +1 / 実 Tauri WebView 検証）を順に満たして接続する。
  reset / clear は別操作、fs / ai / window / updater は設定画面から禁止。
  AI / Lint / format は初版外を維持。ADR-0128 / 0193 は desktop 側のみ supersede し、
  browser 側は維持。decisions / docs 各 index（253 件）、README、todo を追従。
  コード・CSP・capability・E2E は未変更で E2E 255 件は不変（ADR-0253）。

## 2026-11-19

- ZIP パスの深さ上限を追加せず設計受容を記録。normalize_path / resolve_reference の
  無制限なコンポーネント数は、非再帰性・ZIP 名 u16 長・256 MiB 入力 /
  4096 entries / 64 MiB per entry / 256 MiB total / 実展開 AtomicU64 予算・
  fail-closed 検証・サニタイザ深い入れ子テスト前例により受容（ADR-0252）。
  decisions / docs 各 index（252 件）、README、todo を追従。
- ZIP 実展開サイズへ AtomicU64 セッション予算を追加し core を 279→284 件へ拡充（ADR-0251）。
- Document 側の dead な EPUB 型を削除し EPUB 経路を EpubBook へ集約（ADR-0250）。
- 表紙 media-type 契約を unit test で固定し core を 278→279 件へ拡充（ADR-0249）。
- EPUB manifest の id/href 欠落を固定文言の fail-closed エラーへ統一（ADR-0248）。
- EPUB 所有 API へ limits 指定を追加し core を 274→276 件へ拡充（ADR-0247）。
- feature 差分の無い core 依存 18 件を workspace 参照へ統一（ADR-0246）。
- 容量超過時の位置削除へ件数・残件数を通知し E2E を 254→255 件へ拡充（ADR-0245）。
- 未使用 Wasm API 第二段として WasmDocument を削除（ADR-0244）。
- 未使用 Wasm API（greet / detect_format）を属性ごと削除し JS export 面を縮小（ADR-0243）。
- ADR-0003 に rumdl feature の実装状況注記（2026-11-19）を追加。target 別 feature
  選択は廃止され、native / wasm とも `default-features = false` であることを記録。
  ADR-0242 を追加して ADR-0003 を履歴化し、rumdl の workspace 化を行わず
  `wasm` feature は同名 `init` export 衝突で禁止、
  `scripts/check-rumdl-featureless.sh` の完全一致 2 行を維持すると決定。
  decisions / docs 各 index（242 件）、README、todo を追従（ADR-0242 / R2-crates#2）。
- ADR の `generated.at` は生成／正規化時点の記録で作成時刻や決定順ではないことを
  `docs/documentation-operations.md` へ明記。0001 / 0002 の 2026-11-17 は c030537 の
  frontmatter 正規化による付与で、git 作成順は 0001〜0005 が連番どおり（10-11〜10-17）。
  既存 240 件の値は変更せず、規約注記で日付逆転の誤解を解消。
  decisions / docs 各 index（241 件）、README、todo を追従（ADR-0241）。
- 正規化後同名 ZIP エントリを fail-closed で拒否し parser differential を防止（ADR-0240）。
- Cargo workspace をバージョンの単一情報源とし、tauri.conf の version 省略を静的ゲート化（ADR-0239）。
- deflate 圧縮率依存の test を方式／メタデータの直接検証へ変更（ADR-0238）。
- CI / ローカルゲートの整合を監査し、`wasm_targets` は `rustup target add` のみ、
  `extra_gates` が wasm check / wasm-pack test を実行して二重実行ではないと判定。
  `CARGO_PROFILE_DEV_DEBUG` / `TEST_DEBUG` / `INCREMENTAL` は runner の disk 対策として
  CI 側に留め、ローカルへ全局適用しない。`scripts/verify.sh:268` の trunk build へ
  `--offline --locked` を付与し、`ci.yml` / `ci-wasm-test.sh` は不変。
  bash -n OK・verify.sh 全ゲート rc=0・E2E 254/0・Cargo.lock 差分なし・
  markdownlint 0 issues。ADR-0237 を追加し decisions / docs 各 index（237 件）、
  README、GOAL、todo を追従。
- `prefers-contrast: more` で枠線と補助文字を強化。light border `#6b7280`（4.83:1）/
  muted `#374151`（10.31:1）、dark border `#94a3b8`（6.96:1）/ muted `#cbd5e1`（12.02:1）を
  `@media (prefers-contrast: more)` と `(prefers-contrast: more) and (prefers-color-scheme: dark)`
  で適用し、dark は `html.dark` 経路もカバー。forced-colors ブロックは変更せず後方に維持。
  静的コントラストを再計算し、E2E の色非依存（check 名 254 件不変）を確認。
  E2E 254/0・`verify.sh` rc=0・markdownlint 0 issues。ADR-0236 を追加し decisions / docs
  各 index（236 件）、README、GOAL、todo を追従（ADR-0236）。
- swipe の先頭 evaluate（引数未埋め込みの二重 dispatch）を削除し、f-string 版 1 回のみの
  dispatch へ変更。到達条件が明確な章移動・縦 / マルチタッチ・ダーク切替・ファイル選択後の
  DOM / 保存・リセット後を条件待ちへ置換（負向チェックは baseline＋第 1 章本文＋0.3 秒維持）。
  到達条件のない 106 件の sleep は据え置き、`wait_until` の fail-closed は維持。
  E2E check 名・254 件は不変で AST 254/254、`verify.sh` 全ゲート 0、E2E 254/0、
  markdownlint 0 issues。ADR-0235 を追加し decisions / docs 各 index（235 件）、
  README、GOAL、todo、e2e-traceability（概要 1 行）を追従。
- OKF / 索引 / log / lint の運用を `docs/documentation-operations.md` へ明文化し、
  リポジトリ直下に `.markdownlint-cli2.jsonc` を追加（一時ファイル依存を解消）。
  ADR-0234 を追加して decisions / docs の各 index（234 件）、README、todo を追従させ、
  AGENTS.md のグローバル参照を `~/.agents/AGENTS.md`（正本）へ更新。
  `npx markdownlint-cli2 'docs/**/*.md' README.md todo.md` は 0 issues（ADR-0234）。
- E2E トレーサビリティへ REQ / 主要 ADR 列を追加し、未カバー行も含め VC 全件を
  対応付け。VC は ADR-0233 により初版の測定可能な受け入れ基準として参照し、
  要件側の「候補」表記は維持。主要依存の選定根拠をライセンス / 鮮度 /
  既知脆弱性 / Wasm 対応で横断比較（2026-11-19 実測、cargo audit baseline
  10 warnings / 0 vulnerabilities）。E2E check 名 254 件不変、
  AST 254/254・missing / duplicate / extra 0、markdownlint-cli2 --config
  /tmp/mdlint.jsonc（8 ファイル、MD013 tables:false）0 issues（ADR-0233）。
- ADR-0232 の監査指摘（誤引用・TXT 範囲・根拠行番号・Runtime Proof）を修正。
- 初版スコープ ADR を追加し、native desktop / browser / text / AI / 保存・検証の
  実装範囲と初版に含まない項目・未決定を実装証拠（E2E 254 件・core 270 件）付きで
  明示。requirements.md に導線を追加し、各索引を 232 件へ更新（ADR-0232）。
- 未検出 backend / provider の unit test を追加し core を 267→270 件へ拡充（ADR-0231）。
- dark のプライマリボタン文字色を暗色トークンへ変更し WCAG AA を達成（ADR-0230）。
- エラー文言の二重付与と JsValue Debug 露出を解消し、desktop run() を Result 化（ADR-0229）。
- AI 死設定を設計受容し、月間上限/timeout の表示を正直化（ADR-0228）。
- AI クライアント注入点を設計受容（公開注入点は追加せず）。既存の非公開フィールド直接構築による
  モック注入を維持し、クロスクレート要件が出た場合のみ同期 `with_client` を `pub(crate)` から検討。
  コード・E2E 不変、markdownlint 0 issues / ADR-0227。
- Reader status を日本語へ統一し E2E 文言期待を同期（ADR-0226）。
- 壊れた画像の error を記録し失敗画像を待ち対象外にして、章ごとの 2 秒セトリング待ちを解消。
  新規 E2E「壊れた画像を含む章の位置復元が 1.5 秒未満で完了する」を追加し、
  期待総数を 253 → 254（check 237 + equal 17）へ更新（ADR-0225、TD-M10 完了）。
  AST 抽出で expected / found / distinct 254・missing / extra 0 を確認し、
  トレーサビリティ（新規 check を VC-004 の読書位置行へ割り当て）／索引／
  README／TODO／GOAL 契約を追従。markdownlint 0 issues。
- 監査で解消済みと判定した TODO を ADR 実績へ照合し、未着手から完了へ移動。
  D05 は IPC マスク／DTO 境界を完了、OS キーチェーン移行を未決定へ分割。
  A05 + B01 + B02 は CSP を完了、UI 接続を段階 2 として分割。
  CI-H01 は billing 依存の外部要因として低優先度へ移し、E2E を 253 で統一
  （ADR-0224）。README の ADR 0207〜0223 の説明の一行ずれも修正。
- ZIP リーダーを WASM API として公開し、wasm test を 7→14 件へ拡充（ADR-0223）。
- updater の未配線を設計受容とし、設定表示を「更新確認: 未配線」へ正直化。
  本番接続・自動チェック・自動インストールは実装せず、公開鍵 / endpoint /
  署名 secrets / Release workflow は未決定として継続（ADR-0222、TD-M21 完了）。
- OpenAI extra_headers / Ollama options を安全に配線し core を 260→267 件へ拡充（ADR-0221）。
- E2E トレーサビリティを 251 → 253 件へ更新（ADR-0206 の追従漏れを解消）。
  不正 EPUB の固定文言通知を VC-009、reduce の即時フラグメント移動を VC-004 の
  既存行へ割り当て、Python AST で check 236 + equal 17 = 253 件を抽出して
  対応表と完全一致（missing / duplicate / extra 0）。一時ファイル指定を廃し
  AST 抽出を手順化（ADR-0220）。
- `verify.sh --dist` を追加し、全ゲート成功時のみ検証済み dist をリポジトリ外へ保持。
  manifest（commit sha / verified at / rustc / trunk / e2e / source dist / SHA256 5 行）と
  取得・検証・serve・復旧の Runbook を追加（ADR-0219、TD-M16 完了）。
- AI カスタムエンドポイント opt-in を設計受容（見送り）。allowlist の現状契約と
  将来の最小安全設計を記録し、ADR-0101 の未決定を継続（ADR-0218）。
- Editor / Reader の死設定を注記で正直化し DTO 互換を維持（ADR-0217）。
- ストリーミング未接続を設計受容し、設定表示を「未配線」へ正直化（ADR-0216）。
- Dependabot で Cargo / GitHub Actions の patch / minor を週次自動検出（ADR-0215）。
- MSRV を 1.95 と宣言し CI ツールチェーンを固定（ADR-0214）。
- prefers-reduced-motion を尊重し、reduce 時も色 transition と位置復元を維持（ADR-0213、E2E 253）。
- Reader エラー status/console を固定文言化し情報漏洩を防止（ADR-0212、E2E 252）。
- AppConfig / ReaderSettings / SettingsView を権威・寿命が異なるレイヤー分離として設計受容。
  localStorage `openrustbooks:settings` と camelCase 8 項目を互換契約化し、統合を却下（ADR-0211）。
- 設定更新へ revision CAS を導入し lost update を検出（ADR-0210、desktop 74→79）。
- config.toml を tmp + rename で原子保存し、0600 を維持（ADR-0209）。
- 文書削除時に unsaved_changes を削除し、desktop を 72→74 件へ拡充（ADR-0208）。
- AppState を composition root として設計受容し、設定系トランザクションの完了を確認。残リスク 3 件を低優先度 todo へ切り出し（ADR-0207）。
- 検証条件へ VC ID を付与し E2E 251 件の対応表を追加（ADR-0206）。
- 検証条件へ VC-001〜015 を付与し、E2E check（251 件）との対応表を新規作成（R6 TD-L07）。
- WasmConfig と Wasm test 3 件を削除し、wasm テストを 10→7 件へ縮小（ADR-0205）。
- figment env を明示マップ＋生値検証へ変更し core を 248→255 件へ拡充（ADR-0204）。
- CoverImage DTO を href / bytes のみへ縮小し dead_code 警告を解消（ADR-0203）。
- AI コマンドの confirmation / format / alignment を純粋関数化し desktop を 62→72 件へ拡充（ADR-0202）。
- build_app の共通プラグイン設定を 1 関数へ集約し登録順を維持（ADR-0201）。
- send_wrapper を直接依存化し Leptos の doc(hidden) re-export 依存を解消（ADR-0200）。
- 第三者通知へ配布依存 781 件のライセンス ID と出典を追加（ADR-0199）。
- Reader の ARIA 属性を修正し E2E を 250→251 に更新（ADR-0198、ADR-0058 を supersede）。
- 未使用 trait メソッド is_done / available_space を削除（ADR-0197）。
- wasm-pack test を CI extra_gates へ追加し、verify.sh と単一情報源化（ADR-0196）。
- rumdl featureless 検査を独立スクリプト化し verify.sh と CI へ接続（ADR-0195）。
- auto_fix 分岐を lint.rs の共通関数へ集約し core を 246→248 件へ拡充（ADR-0194）。
- 設定フォームを読み取り専用化し、E2E を 249→250 に更新（ADR-0193）。
- Reader アンマウント時に残余 Blob URL を revoke し、SPA 往復のメモリ残存を防止（ADR-0192）。
- Google Fonts の外部送信を削除し verify.sh に静的ゲートを追加（ADR-0191）。
- read の要求サイズへ 256 MiB 上限を fail-closed 適用し core を 241→246 件へ拡充（ADR-0190）。
- Ollama ストリームに行バッファ・fail-closed エラー・timeout 配線を追加し core を 228→241 件へ拡充（ADR-0189）。
- atomic write の tmp 名を PID + counter で一意化し、core を 224→228 件へ拡充（ADR-0188）。
- table 数値属性を fail-closed 検証し core を 220→224 件へ拡充（ADR-0187）。
- 設定 IPC 境界を DTO 正規化へ統一し、extra_headers / 機微値の注入を遮断（ADR-0186）。
- cargo-audit 未インストール時に audit ゲートを fail-closed 化（ADR-0185）。
- image_dimensions に JPEG / WebP / 境界値テストを追加し core を 216→220 件へ拡充（ADR-0184）。
- E2E wait_until の Python 例外を再送出するよう変更し、基盤失敗の隠蔽を防止（ADR-0183）。
- E2E Checker に check 名の一意性検証を追加し、総数ゲートの形骸化を防止（ADR-0182）。
- SVG サニタイズを core の ammonia 共通実装へ一本化し、unit を 212→216 件へ拡充（ADR-0181）。
- エディタ下書きをバックアップの optional `drafts` field へ追加し、E2E を 248→249 に更新（ADR-0180）。
- README の ADR 一覧（0098〜0131）を decisions 索引と整合させ、誤入れ子を解消（R6 PR-H07）。
- エディタ下書きを 800ms デバウンス自動保存へ変更し、E2E を 247→248 に更新（ADR-0179）。
- watch 未実装に合わせ can_watch=false 化と IPC 削除を実施（ADR-0178）。
- 設定保存と AI service 初期化を prepare/commit に分離し、部分コミットを防止（ADR-0177）。
- EPUB 非同期ロードへ独立した世代カウンタを導入し、古い完了の上書きを防止（ADR-0176）。
- 設定リセットの保存失敗通知を成功文言で上書きしないよう修正し、E2E を 246→247 に更新（ADR-0175）。
- `read_text` の不正 UTF-8 を U+FFFD 置換へ変更し、エラー内容漏洩を解消（ADR-0174）。
- `WriteOptions.overwrite=false` の既存ファイル拒否を実装し、unit を 206→208 件へ拡充（ADR-0173）。
- インポート前に確認ダイアログを追加し、E2E を 245→246 に更新（ADR-0172）。
- Clear data に window.confirm() の確認を追加し、E2E を 244→245 に更新（ADR-0171）。
- 1 MiB 超の保存済み下書きを本文保持で復元し固定警告を表示、E2E を 243→244 に更新（ADR-0170）。
- docs/index.md の ADR 件数を 90 → 169 に更新し、実態と整合。
- 全消去／インポートの部分失敗を操作単位で通知し、E2E を 242→243 に更新（ADR-0169）。

## 2026-11-18

- 未使用の workspace.dependencies.rumdl を削除し、default features 復活の罠を排除（ADR-0168）。
- エディタ下書きに 1 MiB の UTF-8 バイト上限を追加し、E2E を 241→242 に更新（ADR-0167）。
- 4 つのイベントリスナーを on_cleanup + SendWrapper で解除し、forget() を 0 件化（ADR-0166）。
- 保存失敗通知を reader / editor 別イベントへ分離し、E2E を 240→241 に更新（ADR-0165）。
- README / architecture の依存一覧を comrak / ammonia / rumdl の実装事実へ更新（ADR-0163 の未決定を解消）。
- 未使用の pulldown-cmark 直接依存を削除し、Cargo.lock も整理（ADR-0163、推移依存は残存）。
- Markdown Preview を comrak + 二段サニタイズで実装し、E2E を 237→238 に更新（ADR-0162）。
- Web エディタを textarea + リアルタイム Preview の最小構成へ配線し、E2E を 235→237 に更新（ADR-0161）。
- WasmMarkdownLinter を featureless rumdl の実 lint へ配線し、wasm テストを 6→10 件に拡充（ADR-0160）。
- 部分設定インポートの false リセット懸念を調査し、現行ガード下では再現しない no-op と記録（ADR-0158）。
- インポート時に現在の設定／履歴を維持する二層マージを実装し、E2E を 233→234 に更新（ADR-0157）。
- Wasm AI/lint の偽成功スタブを明示的エラーへ変更し、wasm テストを 4→6 件に追加（ADR-0156）。
- rumdl を featureless 化して依存 28 個を削減（ADR-0155）。serde_yaml / jemalloc は non-optional のため残存。
- localStorage 保存失敗を固定文言の status と console.error で可視化し、E2E を 232→233 に更新（ADR-0154）。
- About 画面のライセンスと対応形式を実装事実に合わせ、E2E を 231→232 に更新（ADR-0153）。
- 残タスクを 5 観点のエージェントで探索し、成果を ADR-0151 に集約。
- `verify.sh` の WASM パス検査を fail-closed 化（WASM＋JS グルー、ADR-0152）。
- ADR を ADR-0091〜0150 まで追加し、`docs/decisions/index.md` を全 150 件に更新。
- 画像寸法予約: EPUB の HTML へ自然な width/height を埋め込み、img 属性を fail-closed 検証（ADR-0136/0149/0150）。
- E2E 期待総数を 229→231 に変更（寸法予約でチェック 2 件追加、ADR-0149）。
- 画像縮小を安定化: 読込後再チェック・deterministic 化・完了シグナル・連続ベースライン検証（ADR-0141/0148）。
- CDP 接続を安定化: ブラウザ級 WebSocket で対象選択、recv タイムアウト、fail-closed 診断、起動 1 回リトライ（ADR-0142〜0144）。
- 縦書きは見送り: オプトイン縦書きを却下し E2E 軸非依存化を先行、ページ分割は段階方針のみ決定（ADR-0145〜0147）。
- CI 監査ゲート: `cargo audit` を共通ワークフロー入力と `verify.sh` に追加（ADR-0124〜0126）。
- CI は billing issue で実行不可のまま、検証はローカル代替に依存（多数の ADR に重複記載）。
- CSP: Web に CSP meta を追加してブラウザ検証、Desktop は wasm-unsafe-eval で硬化（ADR-0091/0130）。
- 設定: patch コマンド、秘密削除コマンド、削除時の監査ログ（名前のみ）、隠し字段保持の一元化（ADR-0131/0132/0134/0135）。
- セキュリティ: 秘密マスク、AI 既定オフ、ベース URL 許可リスト、redaction、送信同意ダイアログ、パス封じ込め（ADR-0097〜0105）。
- AI パイプライン: rumdl 自動修正・warnings_as_errors・rule_config の配線、retry 設定と env 変数対応、ゼロリトライ回帰テスト。
- その他: ライセンスを AGPL-3.0-or-later に変更、WASM テストゲート、IME/モーダルのショートカットガード、設定フォーム配線、エディタ UI の段階統合。

## 2026-11-17

- `docs/index.md` を追加し、要件・設計・ADR・調査レポートへの導線を整備した。
- `docs/decisions/index.md` を追加し、全 90 件の ADR のタイトル・status・
  description を列挙した（ADR 本体は変更していない）。
- 共通指示の予約文件格式に従い、両ファイルはフロントマター無しの
  単一 `#` 見出しから始める。
