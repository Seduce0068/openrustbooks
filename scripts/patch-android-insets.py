#!/usr/bin/env python3
"""Patch Tauri-generated Android MainActivity.kt to apply systemBars/displayCutout insets.

Android 15/16+ (API 35+) enforces edge-to-edge rendering, and Android WebView
may report 0px for CSS env(safe-area-inset-bottom). Applying WindowInsetsCompat
padding directly to android.R.id.content ensures content is never obscured by
the system navigation bar or display cutout when scrolled to the bottom.
"""

from __future__ import annotations

import argparse
from pathlib import Path
import re
import sys
import tempfile
import unittest

MARKER = "openrustbooks-android-insets"

REQUIRED_IMPORTS = (
    "import android.os.Bundle",
    "import android.view.View",
    "import androidx.core.graphics.Insets",
    "import androidx.core.view.ViewCompat",
    "import androidx.core.view.WindowInsetsCompat",
)

HELPER_METHOD = """  // openrustbooks-android-insets
  private fun applySystemBarInsets() {
    val contentView = findViewById<View>(android.R.id.content) ?: return
    ViewCompat.setOnApplyWindowInsetsListener(contentView) { view, windowInsets ->
      val bars = windowInsets.getInsets(
        WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout()
      )
      view.setPadding(bars.left, bars.top, bars.right, bars.bottom)
      WindowInsetsCompat.Builder(windowInsets)
        .setInsets(WindowInsetsCompat.Type.systemBars(), Insets.NONE)
        .setInsets(WindowInsetsCompat.Type.displayCutout(), Insets.NONE)
        .build()
    }
    ViewCompat.requestApplyInsets(contentView)
  }
"""


def _ensure_imports(source: str) -> str:
    missing = [imp for imp in REQUIRED_IMPORTS if imp not in source]
    if not missing:
        return source

    lines = source.splitlines(keepends=True)
    insert_at = 0
    for idx, line in enumerate(lines):
        stripped = line.strip()
        if stripped.startswith("package ") or stripped.startswith("import "):
            insert_at = idx + 1

    import_block = "".join(f"{imp}\n" for imp in missing)
    if insert_at > 0 and lines[insert_at - 1].startswith("package "):
        import_block = "\n" + import_block
    lines.insert(insert_at, import_block)
    return "".join(lines)


def patch_main_activity_source(source: str) -> str:
    if MARKER in source:
        return source

    if "class MainActivity" not in source:
        raise ValueError("MainActivity class declaration not found")

    updated = _ensure_imports(source)

    super_on_create_re = re.compile(
        r"(^[ \t]*super\.onCreate\([^\n]*\)[ \t]*$)", re.MULTILINE
    )
    if super_on_create_re.search(updated):
        updated = super_on_create_re.sub(
            r"\1\n    applySystemBarInsets()", updated, count=1
        )
        last_brace = updated.rfind("}")
        if last_brace == -1:
            raise ValueError("Closing brace for MainActivity class not found")
        prefix = updated[:last_brace]
        if not prefix.endswith("\n"):
            prefix += "\n"
        updated = f"{prefix}\n{HELPER_METHOD}{updated[last_brace:]}"
        return updated

    empty_class_re = re.compile(
        r"(class\s+MainActivity\s*:\s*TauriActivity\(\))(?:\s*\{\s*\})?"
    )
    if not empty_class_re.search(updated):
        raise ValueError("Unsupported MainActivity structure; cannot safely patch")

    replacement = (
        r"\1 {\n"
        "  override fun onCreate(savedInstanceState: Bundle?) {\n"
        "    super.onCreate(savedInstanceState)\n"
        "    applySystemBarInsets()\n"
        "  }\n\n"
        f"{HELPER_METHOD}"
        "}"
    )
    return empty_class_re.sub(replacement, updated, count=1)


def find_default_main_activity(root: Path) -> Path:
    search_root = root / "desktop/gen/android/app/src/main/java"
    matches = sorted(search_root.rglob("MainActivity.kt"))
    if not matches:
        raise FileNotFoundError(
            f"MainActivity.kt not found under {search_root}; run `cargo tauri android init` first"
        )
    if len(matches) > 1:
        raise RuntimeError(f"Multiple MainActivity.kt files found: {matches}")
    return matches[0]


def patch_file(path: Path) -> bool:
    original = path.read_text(encoding="utf-8")
    patched = patch_main_activity_source(original)
    if patched == original:
        return False
    path.write_text(patched, encoding="utf-8")
    return True


class PatchAndroidInsetsTests(unittest.TestCase):
    def test_patches_tauri_edge_to_edge_template(self) -> None:
        src = (
            "package com.openrustbooks.app\n\n"
            "import android.os.Bundle\n"
            "import androidx.activity.enableEdgeToEdge\n\n"
            "class MainActivity : TauriActivity() {\n"
            "  override fun onCreate(savedInstanceState: Bundle?) {\n"
            "    enableEdgeToEdge()\n"
            "    super.onCreate(savedInstanceState)\n"
            "  }\n"
            "}\n"
        )
        patched = patch_main_activity_source(src)
        self.assertIn(MARKER, patched)
        self.assertIn("import androidx.core.view.ViewCompat", patched)
        self.assertIn("import androidx.core.view.WindowInsetsCompat", patched)
        self.assertIn("import androidx.core.graphics.Insets", patched)
        self.assertIn("super.onCreate(savedInstanceState)\n    applySystemBarInsets()", patched)
        self.assertIn("WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout()", patched)
        # Idempotency check
        self.assertEqual(patch_main_activity_source(patched), patched)

    def test_patches_minimal_main_activity(self) -> None:
        src = "package com.openrustbooks.app\n\nclass MainActivity : TauriActivity()\n"
        patched = patch_main_activity_source(src)
        self.assertIn(MARKER, patched)
        self.assertIn("override fun onCreate(savedInstanceState: Bundle?)", patched)
        self.assertIn("applySystemBarInsets()", patched)
        self.assertEqual(patch_main_activity_source(patched), patched)

    def test_rejects_unknown_file(self) -> None:
        with self.assertRaises(ValueError):
            patch_main_activity_source("package foo\nclass Other {}\n")

    def test_patch_file_roundtrip(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            p = Path(tmp) / "MainActivity.kt"
            p.write_text(
                "package com.openrustbooks.app\n\nclass MainActivity : TauriActivity() {}\n",
                encoding="utf-8",
            )
            self.assertTrue(patch_file(p))
            self.assertFalse(patch_file(p))


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Patch Tauri Android MainActivity.kt for systemBars/displayCutout insets"
    )
    parser.add_argument(
        "target",
        nargs="?",
        type=Path,
        help="Path to MainActivity.kt (defaults to desktop/gen/android/.../MainActivity.kt)",
    )
    parser.add_argument(
        "--self-test",
        action="store_true",
        help="Run built-in unit tests and exit",
    )
    args = parser.parse_args(argv)

    if args.self_test:
        suite = unittest.defaultTestLoader.loadTestsFromTestCase(PatchAndroidInsetsTests)
        result = unittest.TextTestRunner(verbosity=2).run(suite)
        return 0 if result.wasSuccessful() else 1

    target = args.target if args.target is not None else find_default_main_activity(Path.cwd())
    changed = patch_file(target)
    state = "patched" if changed else "already patched"
    print(f"android insets ({state}): {target}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
