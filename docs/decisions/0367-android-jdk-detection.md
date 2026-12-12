---
type: Decision
title: "ADR-0367: Android スクリプトの JDK 検出を単一規則へ統一する"
description: "run-android-instrumented-tests.sh の固定 JDK パスを廃止し、build-android.sh と同じ「JAVA_HOME 優先・jdk-* 一意検出・曖昧なら停止」規則へ揃える決定。"
tags:
  - ADR
  - android
  - tooling
generated:
  by: dsh (lead)
  at: "2026-12-13T01:30:00+09:00"
status: accepted
---

## 背景

`scripts/run-android-instrumented-tests.sh` は
`JAVA_HOME="${JAVA_HOME:-$HOME/.local/share/dsh-android-tools/jdk-zulu-25.38.201}"`
と固定パスを埋め込んでいた。一方 `scripts/build-android.sh` は `jdk-*` を一意に
検出し、0 個または 2 個以上なら停止する。`docs/runbook-mobile.md` は Temurin 21 を
正として記載しており、実環境に複数 JDK があると 3 者の挙動が食い違っていた。

## 決定

- `run-android-instrumented-tests.sh` の JDK 解決を `build-android.sh` と同一に
  する（`JAVA_HOME` が有効ならそれを使い、未設定なら `$DSH_ANDROID_TOOLS_HOME`
  配下の `jdk-*` がちょうど 1 個のときだけ採用、それ以外は fail-closed）。
- `docs/runbook-mobile.md` に統一規則と「2 個以上あるときは `JAVA_HOME` を
  明示する」旨を追記する。
- `android-test/androidTest/WebViewSmokeTest.kt` の `@Ignore` は ADR-0356 の
  未解決事項（teardown の FORTIFY クラッシュ）が続くため維持する。

## 結果・悪い影響

- 複数 JDK が入っている環境では、`JAVA_HOME` を明示しない限り両スクリプトが
  停止する（従来は run 側だけが特定パスで動いていた）。挙動の一貫性を優先する。
