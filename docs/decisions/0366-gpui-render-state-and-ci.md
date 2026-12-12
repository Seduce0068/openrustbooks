---
type: Decision
title: "ADR-0366: GPUI ビューアの描画割当を削減し CI へ配線する"
description: "毎フレームの String 複製を Arc<str>/SharedString で解消し、読み込み状態を enum で分離、Linux 限定依存と paths 絞り CI を導入する決定。"
tags:
  - ADR
  - gpui
  - performance
  - ci
generated:
  by: dsh (lead)
  at: "2026-12-13T01:30:00+09:00"
status: accepted
---

## 背景

`gpui/src/reader.rs` の `render` は毎フレーム `book.title().to_string()` など
4 つの `String` を新規作成して子要素へ渡していた。`gpui/src/book.rs` の表示文字列は
`String` 保持で、`SharedString`（`From<Arc<str>>`）へ変換するには複製が必要だった。
また状態が `book: Option<OpenedBook>` と `status: SharedString` の組み合わせで
表現され、「本は無いが成功文言」のような矛盾した状態を作り得た。

`gpui_platform` の `wayland` / `x11` feature はターゲット無条件で有効化され、
非 Linux でも Linux 用バックエンド依存を引いていた。CI には gpui の検証が無く、
`scripts/verify-gpui.sh` はローカル実行のみだった。

## 決定

- `OpenedBook` の表示文字列を `Arc<str>` で保持し、getter は `&Arc<str>` を返す。
  `render` は `SharedString::from(arc.clone())` で参照カウント複製だけを行う。
- `ReaderState { Missing, Failed(&'static str), Loaded(Box<OpenedBook>) }` を導入し、
  `book()` / `book_mut()` で読み込み済みだけを取り出す。`Loaded` は Box 化して
  enum サイズ差（clippy::large_enum_variant）を解消する。
- `gpui_platform` を `[target.'cfg(target_os = "linux")'.dependencies]` へ移す。
- `.github/workflows/gpui.yml` を追加し、`paths: ['gpui/**', 'core/**',
  'scripts/verify-gpui.sh', 'scripts/check-dependency-hygiene.sh',
  '.github/workflows/gpui.yml']` で絞って `bash scripts/verify-gpui.sh` を実行する。

## 結果・悪い影響

- 描画ごとの文字列アロケーションが無くなり、章移動時の割当が減る。
- 非 Linux では gpui の既定バックエンドを使うため、依存が減る。
- gpui は独立 workspace のため、CI では別ジョブ・別ツールチェーン（1.100）になる。
  paths を絞ることで全 PR でのコスト増を避ける。
