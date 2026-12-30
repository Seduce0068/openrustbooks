---
type: Decision
title: "ADR-0374: RUSTSEC-2026-0733 解消のため async-openai を外し OpenAI 互換クライアントを reqwest へ直接実装する"
description: "eventsource-stream の UTF-8 BOM panic（RUSTSEC-2026-0733、修正版なし）を解消するため async-openai を依存から除去し、OpenAI 互換 chat completions を既存の reqwest と安全な SSE パーサーで直接実装する決定。"
tags:
  - ADR
  - dependencies
  - security
  - ai
generated:
  by: dsh
  at: "2026-12-30T12:10:00+09:00"
status: accepted
---

## 背景

PR #137（`feat/rust-only-scripts-phase3`）の CI `gates / gates` が `cargo audit` の
RUSTSEC-2026-0733（`eventsource-stream` 0.2.3: `Panic when a stream starts with a UTF-8 byte order mark`）
で失敗した。`cargo tree` で原因経路は次の 1 経路のみと確認した。

```text
eventsource-stream v0.2.3
└── async-openai v0.42.2
    └── openrustbooks-core v0.8.1
        ├── openrustbooks-desktop v0.8.1
        └── openrustbooks-web v0.8.1
```

advisory は `patched = []`（修正版なし）で、上流の PR #10 は未リリースである。
`async-openai` 0.43.0 も `eventsource-stream` 0.2 系へ依存し、本アプリが使う
`chat-completion` feature は `_api` を経由して `eventsource-stream` を必須に含むため、
feature 見直しでは除去できない。ユーザー方針により `audit.toml` への ignore 追加は行わない。

## 決定

- workspace および `core` の直接依存から `async-openai` を除去する。
- `core/src/ai_markdown/client/openai.rs` の OpenAI 互換クライアントを、既存依存の
  `reqwest` / `serde_json` で直接実装する。chat completions の非ストリーミングと
  ストリーミング、`/chat/completions` への POST、`Authorization` /
  `OpenAI-Organization` / `extra_headers` の検証、リダイレクト拒否、応答サイズ上限、
  固定文言のエラーを維持する。
- ストリーミング用の SSE パーサーをリポジトリ内に実装し、先頭の UTF-8 BOM を
  char boundary のスライスではなく 3 バイト (`EF BB BF`) 単位で除去する。
  BOM が複数チャンクへ分割される場合、CRLF、複数 `data:` 行、`[DONE]`、
  不正 JSON、上限超過を安全に処理する。
- 不要になった `CoreError::OpenAiError` と `From<async_openai::error::OpenAIError>` を削除する。
- ルートと独立 workspace `gpui/` の `Cargo.lock`、および `THIRD_PARTY_NOTICES.md` から
  到達不能になったクレートを除去する。

## 選択肢と根拠

| 選択肢 | 判断 |
| --- | --- |
| `audit.toml` へ ignore 追加 | ユーザー方針違反かつ修正版なしのため不採用 |
| 上流 PR #10 の git 依存／ローカル fork へパッチ | 未リリース・未マージで、advisory が全 0.2 系に patched なしのため cargo audit も解消しない |
| 別の OpenAI SDK クレートへ置換 | 新しい必須依存と別の脆弱性監査対象を増やすため不採用 |
| `async-openai` の feature 見直し | `chat-completion` が `_api` 経由で `eventsource-stream` を必須化しており回避不可 |
| 既存 `reqwest` で直接実装（採用） | 新規依存なしで `eventsource-stream` を依存ツリーから除去でき、SSE の BOM 処理をテスト可能にできる |

## 結果・悪い影響

- `eventsource-stream` を含む到達不能クレートがルート `Cargo.lock` から 19 件、
  `gpui/Cargo.lock` から 15 件外れ、
  `cargo audit` の対象から RUSTSEC-2026-0733 が消える。新規依存は追加していない。
- OpenAI 互換 API のリクエスト/レスポンス処理と SSE パーサーはリポジトリ内の保守対象になる。
  既存の `AiClient` trait と各プロバイダ公開 API は変えない。
- BOM 付き SSE の回帰テストと、ローカル HTTP サーバーでの complete / stream 配線テストを追加する。

## Revisit Triggers

- `async-openai` または別の OpenAI クレートが `eventsource-stream` を外した版をリリースし、
  typed SDK へ戻す利点が保守コストを上回るとき。
- OpenAI 互換 API の利用範囲が chat completions の枠を超えて拡大し、
  自前実装の保守コストが過大になるとき。

## 検証（Runtime Proof）

- `cargo audit --db <fresh advisory-db> --no-fetch` → rc=0（0 vulnerabilities、既存の allowed warnings 5 件のみ）
- `cargo tree --locked --offline -i eventsource-stream` → 該当パッケージなし
- `cargo metadata --manifest-path gpui/Cargo.toml --locked --offline` → rc=0
- `cargo fmt --all -- --check` → rc=0
- `cargo clippy --all-targets --locked --offline -- -D warnings` → rc=0
- `cargo test --all-targets --locked --offline` → 全テスト成功
  （ローカルの workspace-write サンドボックスでは `XDG_CONFIG_HOME` 等を一時ディレクトリへ分離）
- `cargo check -p openrustbooks-core --target wasm32-unknown-unknown --locked --offline` → rc=0
- `cargo check -p openrustbooks-web --target wasm32-unknown-unknown --locked --offline` → rc=0
- `core` 単体: 478 passed / 0 failed（BOM 付き SSE とヘッダー配線テストを含む）

## 参考

- <https://rustsec.org/advisories/RUSTSEC-2026-0733.html>
- <https://github.com/jpopesculian/eventsource-stream/pull/10>
- [ADR-0002](0002-ai-markdown-pipeline.md) / [ADR-0003](0003-native-wasm-target-split.md)
- [ADR-0221](0221-ai-client-options.md)
