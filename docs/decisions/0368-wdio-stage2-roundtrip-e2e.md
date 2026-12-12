---
type: Decision
title: "ADR-0368: Stage 2 の FileTree→編集→保存ラウンドトリップを WDIO E2E で検証する"
description: "FileTree の root 設定が IPC の DTO に露出していない制約を、セッション前の config 退避・注入・復元で吸収し、実 WebView でラウンドトリップを検証する決定。"
tags:
  - ADR
  - e2e
  - desktop
  - testing
generated:
  by: dsh (lead)
  at: "2026-12-13T01:30:00+09:00"
status: accepted
---

## 背景

Stage 2 は `read_directory` → `open_document` → `save_document` を UI へ接続したが、
E2E は設定画面（`e2e/specs/settings.e2e.ts`）のみで、ファイル一覧から文書を開いて
編集し保存する経路は実 WebView で検証されていなかった。

制約: `FileTree` は `AppConfig.storage.local_roots` を読むが、`LocalRootView`
（ConfigPatch の DTO）は `path` を公開しない。したがって一時 root を IPC から
設定することはできず、アプリは起動時にしか config.toml を読まない。

## 決定

- `e2e/specs/editor-roundtrip.e2e.ts` を追加し、FileTree 行のクリック →
  `/editor/<uuid>` 遷移 → textarea 編集 → 「ディスクに保存」→ 成功文言 →
  Node 側でファイル内容を読み戻す、を通しで検証する。
- 前提の注入は `e2e/wdio.conf.ts` の `beforeSession` で行う。対象 spec のときだけ
  `config.toml` を退避し、`[[storage.local_roots]]` を追記して一時ディレクトリと
  サンプル Markdown を用意する。`afterSession` で元の内容へ戻し、一時ディレクトリを
  削除する。
- 他の spec の設定を汚さないよう、退避・復元は spec 名で判定して条件付きにする。

## 結果・悪い影響

- 実 WebView 上で Stage 2 の主要経路が回帰検出できる。
- テストは実行ホストの `XDG_CONFIG_HOME` 配下の設定を一時的に書き換える。
  中断時は `afterSession` が走らない可能性があり、その場合は
  `config.wdio-backup.toml` が残る（手動復元が必要）。
