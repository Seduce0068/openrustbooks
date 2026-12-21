#!/usr/bin/env python3
"""Patch Tauri-generated Android project for ACTION_SEND share target support.

The patch adds a text/plain SEND intent filter to MainActivity and forwards
shared URLs to the WebView through ``window.__OPENRUSTBOOKS_SHARED_URL__`` and
the ``openrustbooks:share-url`` custom event.
"""

from __future__ import annotations

import argparse
import importlib.util
from pathlib import Path
import re
import sys
import tempfile
import unittest
import xml.etree.ElementTree as ET

MARKER = "openrustbooks-android-share-intent"

REQUIRED_IMPORTS = (
    "import android.content.Intent",
    "import android.os.Bundle",
    "import android.webkit.WebView",
    "import org.json.JSONObject",
)

ON_CREATE_HEADER_RE = re.compile(
    r"override\s+fun\s+onCreate\s*\(\s*savedInstanceState\s*:\s*Bundle\?\s*\)\s*\{",
    re.MULTILINE,
)
ON_NEW_INTENT_HEADER_RE = re.compile(
    r"override\s+fun\s+onNewIntent\s*\(\s*intent\s*:\s*Intent\s*\)\s*\{",
    re.MULTILINE,
)
ON_WEB_VIEW_CREATE_HEADER_RE = re.compile(
    r"override\s+fun\s+onWebViewCreate\s*\(\s*webView\s*:\s*WebView\s*\)\s*\{",
    re.MULTILINE,
)
SUPER_ON_CREATE_RE = re.compile(
    r"^[ \t]*super\.onCreate\([^\n]*\)[ \t]*$", re.MULTILINE
)
SUPER_ON_NEW_INTENT_RE = re.compile(
    r"^[ \t]*super\.onNewIntent\([^\n]*\)[ \t]*$", re.MULTILINE
)

ON_CREATE_METHOD = """  override fun onCreate(savedInstanceState: Bundle?) {
    super.onCreate(savedInstanceState)
    handleSharedIntent(intent, coldStart = true)
  }
"""

ON_NEW_INTENT_METHOD = """  override fun onNewIntent(intent: Intent) {
    super.onNewIntent(intent)
    setIntent(intent)
    handleSharedIntent(intent, coldStart = false)
  }
"""

ON_WEB_VIEW_CREATE_METHOD = """  override fun onWebViewCreate(webView: WebView) {
    sharedWebView = webView
    dispatchPendingSharedUrl()
  }
"""

SHARE_HELPER_BLOCK = """  // __MARKER__
  private var pendingSharedUrl: String? = null
  private var sharedWebView: WebView? = null
  private var lastDeliveredSharedUrl: String? = null
  private var sharedDeliveryAttempts: Int = 0

  private fun handleSharedIntent(intent: Intent?, coldStart: Boolean) {
    if (intent == null || intent.action != Intent.ACTION_SEND) {
      return
    }
    val sharedText = intent.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString()?.takeIf { it.isNotBlank() }
      ?: intent.getStringExtra(Intent.EXTRA_SUBJECT)?.takeIf { it.isNotBlank() }
      ?: return
    val sharedUrl = extractSharedUrl(sharedText) ?: return
    if (coldStart) {
      pendingSharedUrl = sharedUrl
      sharedDeliveryAttempts = 0
      dispatchPendingSharedUrl()
    } else {
      deliverSharedUrlNow(sharedUrl)
    }
  }

  private fun extractSharedUrl(text: String): String? {
    val match = Regex("https?://[^\\\\s<>]+").find(text) ?: return null
    return match.value.trimEnd(
      '」', '）', ')', '。', '、', '，', ',', '.', ';', ':', '!', '?', '！', '？',
      '"', '\\'', '>', ']', '】', '》', '〕', '］'
    )
  }

  private fun dispatchPendingSharedUrl() {
    val sharedUrl = pendingSharedUrl ?: return
    val webView = sharedWebView ?: return
    webView.post { deliverPendingSharedUrl(webView, sharedUrl) }
  }

  private fun deliverPendingSharedUrl(webView: WebView, sharedUrl: String) {
    if (pendingSharedUrl != sharedUrl || lastDeliveredSharedUrl == sharedUrl) {
      if (lastDeliveredSharedUrl == sharedUrl) {
        pendingSharedUrl = null
      }
      return
    }
    val quoted = JSONObject.quote(sharedUrl)
    val script = "(function(){if(document.readyState!=='complete'||location.href==='about:blank'){return 'wait';}" +
      "window.__OPENRUSTBOOKS_SHARED_URL__ = $quoted;" +
      "window.dispatchEvent(new CustomEvent('openrustbooks:share-url', { detail: $quoted }));" +
      "return 'ok';})()"
    webView.evaluateJavascript(script) { result ->
      if (result != null && result.contains("ok")) {
        lastDeliveredSharedUrl = sharedUrl
        pendingSharedUrl = null
        sharedDeliveryAttempts = 0
      } else if (sharedDeliveryAttempts < 200) {
        sharedDeliveryAttempts += 1
        webView.postDelayed({ deliverPendingSharedUrl(webView, sharedUrl) }, 50L)
      }
    }
  }

  private fun deliverSharedUrlNow(sharedUrl: String) {
    val webView = sharedWebView
    if (webView == null) {
      pendingSharedUrl = sharedUrl
      return
    }
    val quoted = JSONObject.quote(sharedUrl)
    val script = "window.__OPENRUSTBOOKS_SHARED_URL__ = $quoted;" +
      "window.dispatchEvent(new CustomEvent('openrustbooks:share-url', { detail: $quoted }));"
    lastDeliveredSharedUrl = sharedUrl
    if (pendingSharedUrl == sharedUrl) {
      pendingSharedUrl = null
    }
    runOnUiThread {
      webView.evaluateJavascript(script) { _ -> }
    }
  }
""".replace("__MARKER__", MARKER)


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


def _find_matching_brace(source: str, open_index: int) -> int:
    depth = 0
    in_string = False
    in_char = False
    escaped = False
    idx = open_index
    while idx < len(source):
        ch = source[idx]
        if in_string:
            if escaped:
                escaped = False
            elif ch == "\\":
                escaped = True
            elif ch == '"':
                in_string = False
        elif in_char:
            if escaped:
                escaped = False
            elif ch == "\\":
                escaped = True
            elif ch == "'":
                in_char = False
        elif ch == '"':
            in_string = True
        elif ch == "'":
            in_char = True
        elif ch == "{":
            depth += 1
        elif ch == "}":
            depth -= 1
            if depth == 0:
                return idx
        idx += 1
    raise ValueError("Closing brace not found")


def _insert_before_class_close(source: str, block: str) -> str:
    last_brace = source.rfind("}")
    if last_brace == -1:
        raise ValueError("Closing brace for MainActivity class not found")
    prefix = source[:last_brace]
    if not prefix.endswith("\n"):
        prefix += "\n"
    suffix = source[last_brace:]
    return f"{prefix}{block}{suffix}" if suffix.startswith("}") else f"{prefix}{block}\n{suffix}"


def _inject_into_method(
    source: str,
    header_re: re.Pattern[str],
    lines_to_add: list[str],
    super_re: re.Pattern[str] | None,
) -> tuple[str, bool]:
    match = header_re.search(source)
    if match is None:
        return source, False
    open_index = source.find("{", match.start())
    if open_index == -1:
        raise ValueError("Method opening brace not found")
    close_index = _find_matching_brace(source, open_index)
    body = source[open_index + 1 : close_index]
    missing = [line for line in lines_to_add if line not in body]
    if not missing:
        return source, True
    insert_at = 0
    if super_re is not None:
        super_match = super_re.search(body)
        if super_match is not None:
            insert_at = super_match.end()
    addition = "\n" + "\n".join(f"    {line}" for line in missing)
    new_body = body[:insert_at] + addition + body[insert_at:]
    updated = source[: open_index + 1] + new_body + source[close_index:]
    return updated, True


def _ensure_class_body(source: str) -> str:
    class_match = re.search(r"class\s+MainActivity\s*:\s*TauriActivity\(\)", source)
    if class_match is None:
        raise ValueError("MainActivity class declaration not found")
    rest = source[class_match.end() :]
    if re.match(r"\s*\{", rest):
        return source
    return source[: class_match.end()] + " {\n}" + source[class_match.end() :]


def patch_main_activity_source(source: str) -> str:
    if MARKER in source:
        return source
    if "class MainActivity" not in source:
        raise ValueError("MainActivity class declaration not found")

    updated = _ensure_imports(source)
    updated = _ensure_class_body(updated)

    updated, has_on_create = _inject_into_method(
        updated,
        ON_CREATE_HEADER_RE,
        ["handleSharedIntent(intent, coldStart = true)"],
        SUPER_ON_CREATE_RE,
    )
    if not has_on_create:
        updated = _insert_before_class_close(updated, ON_CREATE_METHOD)

    updated, has_on_new_intent = _inject_into_method(
        updated,
        ON_NEW_INTENT_HEADER_RE,
        ["setIntent(intent)", "handleSharedIntent(intent, coldStart = false)"],
        SUPER_ON_NEW_INTENT_RE,
    )
    if not has_on_new_intent:
        updated = _insert_before_class_close(updated, ON_NEW_INTENT_METHOD)

    updated, has_on_web_view_create = _inject_into_method(
        updated,
        ON_WEB_VIEW_CREATE_HEADER_RE,
        ["sharedWebView = webView", "dispatchPendingSharedUrl()"],
        None,
    )
    if not has_on_web_view_create:
        updated = _insert_before_class_close(updated, ON_WEB_VIEW_CREATE_METHOD)

    updated = _insert_before_class_close(updated, SHARE_HELPER_BLOCK)
    return updated


def patch_manifest_source(source: str) -> str:
    try:
        ET.fromstring(source)
    except ET.ParseError as exc:
        raise ValueError(f"AndroidManifest.xml is not valid XML: {exc}") from exc
    if MARKER in source:
        return source

    activity_match = None
    for candidate in re.finditer(r"<activity\b[^>]*>", source):
        tag = candidate.group(0)
        name_match = re.search(r'android:name\s*=\s*"([^"]*)"', tag)
        if name_match is None:
            continue
        if name_match.group(1).rsplit(".", 1)[-1] != "MainActivity":
            continue
        if tag.rstrip().endswith("/>"):
            raise ValueError("Self-closing MainActivity activity tag is not supported")
        activity_match = candidate
        break
    if activity_match is None:
        raise ValueError("MainActivity <activity> element not found")

    open_start, open_end = activity_match.start(), activity_match.end()
    close_start = source.find("</activity>", open_end)
    if close_start == -1:
        raise ValueError("Closing </activity> tag not found")
    open_tag = source[open_start:open_end]

    if not re.search(r"\bandroid:launchMode\s*=", open_tag):
        insert_pos = open_end - 1
        if "\n" in open_tag:
            last_line = open_tag.rsplit("\n", 1)[1]
            indent_match = re.match(r"[ \t]*", last_line)
            indent = indent_match.group(0) if indent_match else "            "
            addition = f"\n{indent}android:launchMode=\"singleTask\""
        else:
            addition = ' android:launchMode="singleTask"'
        source = source[:insert_pos] + addition + source[insert_pos:]
        open_end += len(addition)
        close_start += len(addition)
        open_tag = source[open_start:open_end]

    body = source[open_end:close_start]
    if "android.intent.action.SEND" not in body or 'android:mimeType="text/plain"' not in body:
        line_start = source.rfind("\n", 0, close_start) + 1
        closing_indent = source[line_start:close_start]
        if closing_indent.strip():
            closing_indent = "        "
            line_start = close_start
        child_indent = closing_indent + "    "
        intent_filter = (
            f"{child_indent}<!-- {MARKER} -->\n"
            f"{child_indent}<intent-filter>\n"
            f'{child_indent}    <action android:name="android.intent.action.SEND" />\n'
            f'{child_indent}    <category android:name="android.intent.category.DEFAULT" />\n'
            f'{child_indent}    <data android:mimeType="text/plain" />\n'
            f"{child_indent}</intent-filter>\n"
        )
        source = source[:line_start] + intent_filter + source[line_start:]

    try:
        ET.fromstring(source)
    except ET.ParseError as exc:
        raise ValueError(f"Patched AndroidManifest.xml is not valid XML: {exc}") from exc
    return source


def find_default_main_activity(root: Path) -> Path:
    search_root = root / "desktop/gen/android/app/src/main/java"
    matches = sorted(search_root.rglob("MainActivity.kt"))
    if not matches:
        raise FileNotFoundError(
            f"MainActivity.kt not found under {search_root}; "
            "run `cargo tauri android init` first"
        )
    if len(matches) > 1:
        raise RuntimeError(f"Multiple MainActivity.kt files found: {matches}")
    return matches[0]


def find_default_manifest(root: Path) -> Path:
    manifest = root / "desktop/gen/android/app/src/main/AndroidManifest.xml"
    if not manifest.is_file():
        raise FileNotFoundError(
            f"AndroidManifest.xml not found at {manifest}; "
            "run `cargo tauri android init` first"
        )
    return manifest


def patch_file(path: Path, patcher) -> bool:
    original = path.read_text(encoding="utf-8")
    patched = patcher(original)
    if patched == original:
        return False
    path.write_text(patched, encoding="utf-8")
    return True


def _load_insets_module():
    script_path = Path(__file__).resolve().with_name("patch-android-insets.py")
    spec = importlib.util.spec_from_file_location(
        "patch_android_insets_for_share_tests", script_path
    )
    if spec is None or spec.loader is None:
        raise RuntimeError(f"Unable to load insets patch script: {script_path}")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class PatchAndroidShareIntentTests(unittest.TestCase):
    BASE_MANIFEST = """<?xml version="1.0" encoding="utf-8"?>
<manifest xmlns:android="http://schemas.android.com/apk/res/android">
    <uses-permission android:name="android.permission.INTERNET" />
    <application android:label="openrustbooks">
        <activity
            android:configChanges="orientation|screenSize"
            android:label="main"
            android:name=".MainActivity"
            android:exported="true">
            <intent-filter>
                <action android:name="android.intent.action.MAIN" />
                <category android:name="android.intent.category.LAUNCHER" />
            </intent-filter>
        </activity>
    </application>
</manifest>
"""

    BASE_ACTIVITY = """package com.openrustbooks.app

import android.os.Bundle
import androidx.activity.enableEdgeToEdge

class MainActivity : TauriActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
  }
}
"""

    MINIMAL_ACTIVITY = "package com.openrustbooks.app\n\nclass MainActivity : TauriActivity()\n"

    def test_patches_manifest_adds_launch_mode_and_send_filter(self) -> None:
        patched = patch_manifest_source(self.BASE_MANIFEST)
        self.assertIn('android:launchMode="singleTask"', patched)
        self.assertIn("android.intent.action.SEND", patched)
        self.assertIn("android.intent.category.DEFAULT", patched)
        self.assertIn('android:mimeType="text/plain"', patched)
        self.assertIn(MARKER, patched)
        ET.fromstring(patched)
        self.assertEqual(patch_manifest_source(patched), patched)

    def test_manifest_preserves_existing_launch_mode(self) -> None:
        source = self.BASE_MANIFEST.replace(
            'android:configChanges="orientation|screenSize"',
            'android:configChanges="orientation|screenSize"\n            android:launchMode="singleTask"',
        )
        patched = patch_manifest_source(source)
        self.assertEqual(patched.count('android:launchMode="singleTask"'), 1)
        self.assertIn("android.intent.action.SEND", patched)
        self.assertEqual(patch_manifest_source(patched), patched)

    def test_patches_kotlin_template(self) -> None:
        patched = patch_main_activity_source(self.BASE_ACTIVITY)
        self.assertIn(MARKER, patched)
        self.assertIn("import android.content.Intent", patched)
        self.assertIn("import android.webkit.WebView", patched)
        self.assertIn("import org.json.JSONObject", patched)
        self.assertIn("override fun onCreate(savedInstanceState: Bundle?)", patched)
        self.assertIn("handleSharedIntent(intent, coldStart = true)", patched)
        self.assertIn("override fun onNewIntent(intent: Intent)", patched)
        self.assertIn("setIntent(intent)", patched)
        self.assertIn("handleSharedIntent(intent, coldStart = false)", patched)
        self.assertIn("override fun onWebViewCreate(webView: WebView)", patched)
        self.assertIn("private var pendingSharedUrl: String? = null", patched)
        self.assertIn("Intent.ACTION_SEND", patched)
        self.assertIn("Intent.EXTRA_TEXT", patched)
        self.assertIn("Intent.EXTRA_SUBJECT", patched)
        self.assertIn("JSONObject.quote(sharedUrl)", patched)
        self.assertIn("window.__OPENRUSTBOOKS_SHARED_URL__", patched)
        self.assertIn("openrustbooks:share-url", patched)
        self.assertIn("document.readyState", patched)
        self.assertIn("runOnUiThread", patched)
        self.assertIn("evaluateJavascript", patched)
        self.assertEqual(patch_main_activity_source(patched), patched)

    def test_patches_minimal_main_activity(self) -> None:
        patched = patch_main_activity_source(self.MINIMAL_ACTIVITY)
        self.assertIn(MARKER, patched)
        self.assertIn("override fun onCreate(savedInstanceState: Bundle?)", patched)
        self.assertIn("override fun onNewIntent(intent: Intent)", patched)
        self.assertIn("override fun onWebViewCreate(webView: WebView)", patched)
        self.assertEqual(patch_main_activity_source(patched), patched)

    def test_sequential_application_with_insets_patch(self) -> None:
        insets = _load_insets_module()
        cases = [
            insets.patch_main_activity_source(self.BASE_ACTIVITY),
            self.BASE_ACTIVITY,
        ]
        first = patch_main_activity_source(cases[0])
        second = insets.patch_main_activity_source(patch_main_activity_source(cases[1]))
        for patched in (first, second):
            self.assertIn(MARKER, patched)
            self.assertIn(insets.MARKER, patched)
            self.assertIn("applySystemBarInsets()", patched)
            self.assertIn("handleSharedIntent(intent, coldStart = true)", patched)
            self.assertIn("super.onCreate(savedInstanceState)", patched)
            self.assertIn("override fun onNewIntent(intent: Intent)", patched)
            self.assertIn("override fun onWebViewCreate(webView: WebView)", patched)
            self.assertEqual(patch_main_activity_source(patched), patched)
            self.assertEqual(insets.patch_main_activity_source(patched), patched)

    def test_rejects_unknown_inputs(self) -> None:
        with self.assertRaises(ValueError):
            patch_main_activity_source("package foo\nclass Other {}\n")
        with self.assertRaises(ValueError):
            patch_manifest_source("<manifest><application></application></manifest>")

    def test_spannable_share_text_and_same_url_reshare(self) -> None:
        patched = patch_main_activity_source(self.BASE_ACTIVITY)
        self.assertIn(
            "intent.getCharSequenceExtra(Intent.EXTRA_TEXT)?.toString()?.takeIf { it.isNotBlank() }",
            patched,
        )
        self.assertNotIn("intent.getStringExtra(Intent.EXTRA_TEXT)", patched)
        deliver_now = patched[patched.index("private fun deliverSharedUrlNow"):]
        self.assertNotIn("if (lastDeliveredSharedUrl == sharedUrl)", deliver_now)
        self.assertIn("lastDeliveredSharedUrl = sharedUrl", deliver_now)
        self.assertIn("evaluateJavascript(script)", deliver_now)

    def test_patch_files_roundtrip(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = root / "AndroidManifest.xml"
            activity = root / "MainActivity.kt"
            manifest.write_text(self.BASE_MANIFEST, encoding="utf-8")
            activity.write_text(self.BASE_ACTIVITY, encoding="utf-8")
            self.assertTrue(patch_file(manifest, patch_manifest_source))
            self.assertFalse(patch_file(manifest, patch_manifest_source))
            self.assertTrue(patch_file(activity, patch_main_activity_source))
            self.assertFalse(patch_file(activity, patch_main_activity_source))


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Patch Tauri Android manifest/MainActivity for ACTION_SEND share URLs"
    )
    parser.add_argument(
        "--manifest",
        type=Path,
        help="Path to AndroidManifest.xml (defaults to desktop/gen/android/...)",
    )
    parser.add_argument(
        "--main-activity",
        type=Path,
        help="Path to MainActivity.kt (defaults to desktop/gen/android/...)",
    )
    parser.add_argument(
        "--self-test",
        action="store_true",
        help="Run built-in unit tests and exit",
    )
    args = parser.parse_args(argv)

    if args.self_test:
        suite = unittest.defaultTestLoader.loadTestsFromTestCase(
            PatchAndroidShareIntentTests
        )
        result = unittest.TextTestRunner(verbosity=2).run(suite)
        return 0 if result.wasSuccessful() else 1

    root = Path.cwd()
    manifest = args.manifest if args.manifest is not None else find_default_manifest(root)
    main_activity = (
        args.main_activity
        if args.main_activity is not None
        else find_default_main_activity(root)
    )
    manifest_changed = patch_file(manifest, patch_manifest_source)
    activity_changed = patch_file(main_activity, patch_main_activity_source)
    print(
        f"android share intent manifest "
        f"({'patched' if manifest_changed else 'already patched'}): {manifest}"
    )
    print(
        f"android share intent activity "
        f"({'patched' if activity_changed else 'already patched'}): {main_activity}"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
