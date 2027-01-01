#!/usr/bin/env bash
# Service Worker のキャッシュ名をビルド成果物の内容ハッシュへ連動させる（ADR-0364）。
#
# 使い方:
#   bash scripts/stamp-sw-version.sh <dist-dir>     # dist を明示
#   bash scripts/stamp-sw-version.sh                # $TRUNK_STAGING_DIR / web/dist を自動検出
#
# Trunk の `[[hooks]] stage = "post_build"` から呼ばれる。post_build は
# staging へ成果物を書き出した後・dist へ差し替える前に走るため、
# `TRUNK_STAGING_DIR` 側の sw.js を書き換える必要がある。
#
# ハッシュ対象は dist 直下の .js / .wasm のファイル名（Trunk の filehash が
# 内容ハッシュを含む）。内容が変わらなければ同じ版数になり、不要な再取得を
# 起こさない。sw.js 自身は対象外（自己参照を避ける）。
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root_dir="$(cd "$script_dir/.." && pwd)"

dist="${1:-}"
if [[ -z "$dist" ]]; then
	if [[ -n "${TRUNK_STAGING_DIR:-}" && -d "${TRUNK_STAGING_DIR}" ]]; then
		dist="$TRUNK_STAGING_DIR"
	elif [[ -d "$root_dir/web/dist" ]]; then
		dist="$root_dir/web/dist"
	else
		echo "ERROR: dist ディレクトリを特定できません（引数か TRUNK_STAGING_DIR が必要）" >&2
		exit 2
	fi
fi

sw_file="$dist/sw.js"
if [[ ! -f "$sw_file" ]]; then
	echo "ERROR: sw.js が見つかりません: $sw_file" >&2
	exit 2
fi

# .js / .wasm のファイル名を安定順で並べ、その一覧の sha256 先頭 12 桁を使う。
# 1 件も無い場合は「ビルド前」と判断して失敗させる（fail-closed）。
assets=()
while IFS= read -r _asset; do
	assets+=("$_asset")
done < <(
	find "$dist" -maxdepth 1 -type f \( -name '*.js' -o -name '*.wasm' \) -print | sed 's|.*/||' | LC_ALL=C sort
)
if [[ ${#assets[@]} -eq 0 ]]; then
	echo "ERROR: ハッシュ対象の .js / .wasm が dist にありません: $dist" >&2
	exit 1
fi

version="$(printf '%s\n' "${assets[@]}" | sha256sum | cut -c1-12)"

python3 - "$sw_file" "$version" <<'PY'
import sys
from pathlib import Path

path = Path(sys.argv[1])
version = sys.argv[2]
placeholder = "__ORB_SW_VERSION__"
text = path.read_text(encoding="utf-8")
if placeholder not in text:
    # 既に注入済みなら置換せず終了する（post_build の再実行を冪等にする）。
    print(f"sw.js は既に版数注入済みのためスキップ: {path}")
    sys.exit(0)
path.write_text(text.replace(placeholder, version), encoding="utf-8")
print(f"sw.js のキャッシュ版数を注入: {version} ({path})")
PY
