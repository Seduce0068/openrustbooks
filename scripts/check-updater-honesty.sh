#!/usr/bin/env bash
# updater 死設定の正直表示と保存時 fail-closed を静的に検査する（fail-closed）。
# 出典はコードのみ（ADR-0222 / ADR-0277 / GOAL.md「R6 A05 再確認」）。
# 第 1 引数で検査対象の repo root を差し替えられる（負向 test 用）。
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
DEFAULT_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
ROOT="${1:-$DEFAULT_ROOT}"

if [[ ! -d "$ROOT" ]]; then
	echo "ERROR: repo root がディレクトリではありません: $ROOT" >&2
	exit 1
fi

python3 - "$ROOT" <<'PY'
import json
import re
import sys
from pathlib import Path

root = Path(sys.argv[1])
errors: list[str] = []


def read_text(rel: str) -> str | None:
    path = root / rel
    try:
        return path.read_text(encoding="utf-8")
    except (OSError, UnicodeDecodeError) as exc:
        errors.append(f"{rel} を読み込めません: {exc}")
        return None


def read_web_sources() -> str | None:
    web_dir = root / "web/src"
    if not web_dir.is_dir():
        errors.append("web/src はディレクトリではありません")
        return None
    paths = sorted(web_dir.rglob("*.rs"), key=lambda path: path.as_posix())
    if not paths:
        errors.append("web/src 配下に .rs ファイルがありません")
        return None
    chunks: list[str] = []
    for path in paths:
        text = read_text(path.relative_to(root).as_posix())
        if text is not None:
            chunks.append(text)
    return "\n".join(chunks)


# --- desktop/src/main.rs: updater plugin は未登録で check 呼び出しも無い -------------
main_rs = read_text("desktop/src/main.rs")
if main_rs is not None:
    init = "tauri_plugin_updater::Builder::new().build()"
    if init in main_rs:
        errors.append(
            f"desktop/src/main.rs に {init} が残っています（updater は未配線のため登録禁止）"
        )

    # 実際の更新チェック呼び出しは禁止。設定フィールド名 check_updates と誤判定しない
    # よう、呼び出し形式（トレイト修飾 / メソッド呼び出し）のみを検出する。
    # Tauri v2 の `updater.check().await` / `app.updater()?.check().await` は
    # `.check(` なので、`\s*\(` を要求して `.check_updates(` 等と誤爆しないようにする。
    for pattern in (r"UpdaterExt::check", r"\.check_updates?\s*\(", r"\.check\s*\("):
        if re.search(pattern, main_rs) is not None:
            errors.append(
                "desktop/src/main.rs に更新チェック呼び出しがあります "
                f"(pattern={pattern!r})"
            )

# --- desktop/tauri.conf.json: pubkey / endpoints が無い --------------------------
conf_text = read_text("desktop/tauri.conf.json")
if conf_text is not None:
    try:
        conf = json.loads(conf_text)
    except json.JSONDecodeError as exc:
        errors.append(f"desktop/tauri.conf.json の JSON パースに失敗しました: {exc}")
    else:
        plugins = conf.get("plugins") if isinstance(conf, dict) else None
        updater = plugins.get("updater") if isinstance(plugins, dict) else None
        if isinstance(updater, dict):
            for key in ("pubkey", "endpoints"):
                if key in updater:
                    errors.append(
                        f"desktop/tauri.conf.json に plugins.updater.{key} が存在します"
                    )
        elif updater is not None:
            errors.append("desktop/tauri.conf.json の plugins.updater が辞書型ではありません")

# --- web/src/*.rs: 固定文言があり editable input が無い -------------------------
WEB_SOURCES_LABEL = "web/src/*.rs"
web_rs = read_web_sources()
if web_rs is not None:
    if "アプリ内自動更新は未実装" not in web_rs:
        errors.append(
            f"{WEB_SOURCES_LABEL} に固定文言『アプリ内自動更新は未実装』がありません"
        )
    if 'id="settings-check-updates"' in web_rs:
        errors.append(
            f'{WEB_SOURCES_LABEL} に editable な id="settings-check-updates" が存在します'
        )

    # updater の実事実は plugin 未登録（ADR-0282）。旧 ADR-0277 の
    # 「plugin 初期化のみ」という表現は陳腐化しているため、再混入を
    # fail-closed で検出する。表記ゆれ（「の」/ 空白）も誤逃げしない。
    if re.search(r"plugin\s*の?\s*初期化のみ", web_rs) is not None:
        errors.append(
            f"{WEB_SOURCES_LABEL} に陳腐化した updater コメント『plugin 初期化のみ』が"
            "あります（実事実は plugin 未登録）"
        )
    if re.search(r"plugin\s*(?:の|が)?\s*未登録", web_rs) is None:
        errors.append(
            f"{WEB_SOURCES_LABEL} に updater の実事実コメント『plugin 未登録』がありません"
        )

# --- desktop/src/commands/config.rs: 現在値復元が残っている ----------------------
def read_module_sources(rel: str) -> str | None:
    target = root / rel
    if target.is_file():
        return read_text(rel)
    if rel.endswith(".rs"):
        mod_dir = root / rel[:-3]
        if mod_dir.is_dir():
            paths = sorted(mod_dir.rglob("*.rs"), key=lambda path: path.as_posix())
            if not paths:
                errors.append(f"{rel[:-3]} 配下に .rs ファイルがありません")
                return None
            chunks: list[str] = []
            for path in paths:
                text = read_text(path.relative_to(root).as_posix())
                if text is not None:
                    chunks.append(text)
            return "\n".join(chunks)
    return read_text(rel)


config_rs = read_module_sources("desktop/src/commands/config.rs")
if config_rs is not None:
    restore = "merged.general.check_updates = current.general.check_updates;"
    if restore not in config_rs:
        errors.append(
            "desktop/src/commands/config.rs に check_updates の現在値復元がありません"
        )
    # 保存時 fail-closed の回帰を守る単体 test も必須。
    test_name = "fn merge_secrets_preserves_check_updates_value()"
    if test_name not in config_rs:
        errors.append(
            f"desktop/src/commands/config.rs に {test_name} の単体 test がありません"
        )

if errors:
    for error in errors:
        print(f"ERROR: {error}", file=sys.stderr)
    sys.exit(1)

print("OK: updater は未配線のまま、固定表示と check_updates 現在値復元を確認")
PY
