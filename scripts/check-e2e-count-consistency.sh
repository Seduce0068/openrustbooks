#!/usr/bin/env bash
# E2E 期待件数（Checker::new(N)）と ctx.check / ctx.equal 実数の一致を
# 静的に検査する互換ラッパー。Rust 版 check-e2e-count-consistency.rs へ委譲する。
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
DEFAULT_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
ROOT="${1:-$DEFAULT_ROOT}"

if [[ ! -d "$ROOT" ]]; then
	echo "ERROR: repo root がディレクトリではありません: $ROOT" >&2
	exit 1
fi

tmp="$(mktemp -d)"
trap 'rm -rf -- "$tmp"' EXIT
rustc --edition 2021 "$SCRIPT_DIR/check-e2e-count-consistency.rs" -o "$tmp/check-e2e-count-consistency"
RUST_SCRIPT_BASE_PATH="$SCRIPT_DIR" "$tmp/check-e2e-count-consistency" "$ROOT"
