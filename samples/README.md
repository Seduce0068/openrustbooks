---
type: Reference
title: "フリーライセンス EPUB サンプル書籍カタログ"
description: "openrustbooks の動作検証・UI/UX テストに利用できるパブリックドメイン EPUB3 サンプル 5 冊の取得手順とチェックサム一覧。"
tags:
  - openrustbooks
  - epub
  - samples
  - public-domain
created: "2026-12-18T16:25:00+09:00"
---

# フリーライセンス EPUB サンプル書籍（5 冊）

`openrustbooks`（Web / Desktop / GPUI）の閲覧・目次・画像・日本語表示・長文スクロール検証用に選定した、
Project Gutenberg 配布のパブリックドメイン（Public Domain）EPUB3 サンプル 5 冊です。

バイナリによるリポジトリ肥大化を防ぐため、`samples/*.epub` は `.gitignore` 対象とし、
`scripts/fetch-samples.rs` で SHA-256 検証付きで再現可能に取得する運用とします。

## サンプル一覧

| ファイル名 | 書名 | 著者 | 言語 | 用途・検証観点 | ライセンス | 配布元 |
| --- | --- | --- | --- | --- | --- | --- |
| `rashomon-akutagawa.epub` | 羅生門 | 芥川龍之介 | ja | 日本語 UTF-8・明朝体・縦横レイアウト確認 | Public Domain | [Project Gutenberg #1982](https://www.gutenberg.org/ebooks/1982) |
| `alice-in-wonderland.epub` | Alice's Adventures in Wonderland | Lewis Carroll | en | 挿絵画像・EPUB3 リッチ構造・縮小設定確認 | Public Domain | [Project Gutenberg #11](https://www.gutenberg.org/ebooks/11) |
| `sherlock-holmes.epub` | The Adventures of Sherlock Holmes | Arthur Conan Doyle | en | 多章構成・TOC 絞り込み・章間移動・履歴確認 | Public Domain | [Project Gutenberg #1661](https://www.gutenberg.org/ebooks/1661) |
| `frankenstein.epub` | Frankenstein; Or, The Modern Prometheus | Mary Wollstonecraft Shelley | en | 長編小説・書簡＋章階層・読了進捗バー確認 | Public Domain | [Project Gutenberg #84](https://www.gutenberg.org/ebooks/84) |
| `metamorphosis.epub` | Metamorphosis | Franz Kafka | en | 中編小説・文字サイズ／行間／セピアテーマ確認 | Public Domain | [Project Gutenberg #5200](https://www.gutenberg.org/ebooks/5200) |

## 取得・検証コマンド

```bash
# 5 冊を samples/ へ取得し、SHA-256 を fail-closed で検証する
rust-script scripts/fetch-samples.rs

# 既存ファイルの整合性のみ検証する
rust-script scripts/fetch-samples.rs --verify-only

# 既存の EPUB を上書き再取得する
rust-script scripts/fetch-samples.rs --force
```

## チェックサム（SHA-256）

| ファイル名 | SHA-256 |
| --- | --- |
| `rashomon-akutagawa.epub` | `090f520a4178b3a5575952728e5da718cc5e631de5255130d5ccd6608d11ed94` |
| `alice-in-wonderland.epub` | `8920c32185106b53e7a87c101b7908193ce1ad00048ee77e0aa60f2fa2dbf4ae` |
| `sherlock-holmes.epub` | `1fdda8199d16c4408ceed245cf754c1813a00e2484c0f308cecd754e1e57c244` |
| `frankenstein.epub` | `b6e688812023020349c0ea0810d1932709c56ce8d34a53cc966922da445ddcd1` |
| `metamorphosis.epub` | `81a841cac683831522c7ae24ba6de819f1e360494ed0a122895efe93b4feeb97` |

## ライセンス注記

各 EPUB は米国においてパブリックドメイン（Project Gutenberg License 準拠）で配布されています。
商用再配布を行う場合は、Project Gutenberg の商標規定（Project Gutenberg の名称除去等）に従ってください。
