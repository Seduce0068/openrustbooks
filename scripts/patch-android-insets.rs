#!/usr/bin/env rust-script
#![forbid(unsafe_code)]

// Tauri 生成の Android MainActivity.kt に systemBars / displayCutout の
// WindowInsetsCompat パディングを適用するパッチ。
// 互換元: scripts/patch-android-insets.py

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const MARKER: &str = "openrustbooks-android-insets";

const REQUIRED_IMPORTS: [&str; 5] = [
    "import android.os.Bundle",
    "import android.view.View",
    "import androidx.core.graphics.Insets",
    "import androidx.core.view.ViewCompat",
    "import androidx.core.view.WindowInsetsCompat",
];

const HELPER_METHOD: &str = r#"  // openrustbooks-android-insets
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
"#;

fn is_line_break(ch: char) -> bool {
    matches!(
        ch,
        '\n' | '\r'
            | '\x0b'
            | '\x0c'
            | '\x1c'
            | '\x1d'
            | '\x1e'
            | '\u{85}'
            | '\u{2028}'
            | '\u{2029}'
    )
}

fn split_lines_keepends(source: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut chars = source.char_indices().peekable();
    while let Some((idx, ch)) = chars.next() {
        if is_line_break(ch) {
            let mut end = idx + ch.len_utf8();
            if ch == '\r' {
                if let Some(&(_, '\n')) = chars.peek() {
                    chars.next();
                    end += 1;
                }
            }
            lines.push(&source[start..end]);
            start = end;
        }
    }
    if start < source.len() {
        lines.push(&source[start..]);
    }
    lines
}

fn ensure_imports(source: &str) -> String {
    let missing: Vec<&str> = REQUIRED_IMPORTS
        .iter()
        .copied()
        .filter(|imp| !source.contains(imp))
        .collect();
    if missing.is_empty() {
        return source.to_string();
    }

    let lines = split_lines_keepends(source);
    let mut insert_at = 0usize;
    for (idx, line) in lines.iter().enumerate() {
        let stripped = line.trim();
        if stripped.starts_with("package ") || stripped.starts_with("import ") {
            insert_at = idx + 1;
        }
    }

    let mut import_block = String::new();
    for imp in missing {
        import_block.push_str(imp);
        import_block.push('\n');
    }
    if insert_at > 0 && lines[insert_at - 1].starts_with("package ") {
        import_block.insert(0, '\n');
    }

    let mut out = String::with_capacity(source.len() + import_block.len());
    for (idx, line) in lines.iter().enumerate() {
        if idx == insert_at {
            out.push_str(&import_block);
        }
        out.push_str(line);
    }
    if insert_at == lines.len() {
        out.push_str(&import_block);
    }
    out
}

fn skip_ws(s: &str, mut idx: usize) -> usize {
    while idx < s.len() {
        let ch = match s[idx..].chars().next() {
            Some(c) => c,
            None => break,
        };
        if ch.is_whitespace() {
            idx += ch.len_utf8();
        } else {
            break;
        }
    }
    idx
}

fn find_line_stmt(source: &str, stmt_prefix: &str) -> Option<(usize, usize)> {
    let bytes = source.as_bytes();
    let mut line_start = 0usize;
    loop {
        let line_end = bytes[line_start..]
            .iter()
            .position(|&b| b == b'\n')
            .map(|p| line_start + p)
            .unwrap_or(bytes.len());
        let mut idx = line_start;
        while idx < line_end && (bytes[idx] == b' ' || bytes[idx] == b'\t') {
            idx += 1;
        }
        if source[idx..].starts_with(stmt_prefix) {
            let mut end = line_end;
            while end > idx && (bytes[end - 1] == b' ' || bytes[end - 1] == b'\t') {
                end -= 1;
            }
            let rest_start = idx + stmt_prefix.len();
            if end > rest_start && bytes[end - 1] == b')' {
                return Some((line_start, line_end));
            }
        }
        if line_end == bytes.len() {
            break;
        }
        line_start = line_end + 1;
    }
    None
}

fn match_class_decl_at(s: &str, start: usize) -> Option<(usize, usize)> {
    let mut idx = start;
    if !s[idx..].starts_with("class") {
        return None;
    }
    idx += "class".len();
    let ws = skip_ws(s, idx);
    if ws == idx {
        return None;
    }
    idx = ws;
    if !s[idx..].starts_with("MainActivity") {
        return None;
    }
    idx += "MainActivity".len();
    idx = skip_ws(s, idx);
    if !s[idx..].starts_with(':') {
        return None;
    }
    idx += 1;
    idx = skip_ws(s, idx);
    if !s[idx..].starts_with("TauriActivity()") {
        return None;
    }
    idx += "TauriActivity()".len();
    let base_end = idx;

    let ws1 = skip_ws(s, idx);
    if ws1 < s.len() && s.as_bytes()[ws1] == b'{' {
        let after_brace = skip_ws(s, ws1 + 1);
        if after_brace < s.len() && s.as_bytes()[after_brace] == b'}' {
            return Some((base_end, after_brace + 1));
        }
    }
    Some((base_end, base_end))
}

fn find_class_decl(s: &str) -> Option<(usize, usize, usize)> {
    let mut search_from = 0usize;
    while let Some(rel) = s[search_from..].find("class") {
        let start = search_from + rel;
        if let Some((base_end, match_end)) = match_class_decl_at(s, start) {
            return Some((start, base_end, match_end));
        }
        search_from = start + 1;
    }
    None
}

fn patch_main_activity_source(source: &str) -> Result<String, String> {
    if source.contains(MARKER) {
        return Ok(source.to_string());
    }
    if !source.contains("class MainActivity") {
        return Err("MainActivity class declaration not found".to_string());
    }

    let mut updated = ensure_imports(source);

    if let Some((_, line_end)) = find_line_stmt(&updated, "super.onCreate(") {
        updated.insert_str(line_end, "\n    applySystemBarInsets()");
        let last_brace = updated
            .rfind('}')
            .ok_or_else(|| "Closing brace for MainActivity class not found".to_string())?;
        let mut prefix = updated[..last_brace].to_string();
        if !prefix.ends_with('\n') {
            prefix.push('\n');
        }
        updated = format!("{prefix}\n{HELPER_METHOD}{}", &updated[last_brace..]);
        return Ok(updated);
    }

    let (start, base_end, match_end) = find_class_decl(&updated)
        .ok_or_else(|| "Unsupported MainActivity structure; cannot safely patch".to_string())?;
    let base = &updated[start..base_end];
    let replacement = format!(
        "{base} {{\n  override fun onCreate(savedInstanceState: Bundle?) {{\n    super.onCreate(savedInstanceState)\n    applySystemBarInsets()\n  }}\n\n{HELPER_METHOD}}}"
    );
    let mut out = String::with_capacity(updated.len() + replacement.len());
    out.push_str(&updated[..start]);
    out.push_str(&replacement);
    out.push_str(&updated[match_end..]);
    Ok(out)
}

fn collect_main_activity_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let file_type = match entry.file_type() {
            Ok(ft) => ft,
            Err(_) => continue,
        };
        if file_type.is_dir() {
            collect_main_activity_files(&path, out);
        } else if entry.file_name() == "MainActivity.kt" {
            out.push(path);
        }
    }
}

fn find_default_main_activity(root: &Path) -> Result<PathBuf, String> {
    let search_root = root
        .join("desktop")
        .join("gen")
        .join("android")
        .join("app")
        .join("src")
        .join("main")
        .join("java");
    let mut matches = Vec::new();
    collect_main_activity_files(&search_root, &mut matches);
    matches.sort();
    if matches.is_empty() {
        return Err(format!(
            "MainActivity.kt not found under {}; run `cargo tauri android init` first",
            search_root.display()
        ));
    }
    if matches.len() > 1 {
        let rendered: Vec<String> = matches
            .iter()
            .map(|path| format!("PosixPath('{}')", path.display()))
            .collect();
        return Err(format!(
            "Multiple MainActivity.kt files found: [{}]",
            rendered.join(", ")
        ));
    }
    Ok(matches.remove(0))
}

fn normalize_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

fn patch_file(path: &Path) -> Result<bool, String> {
    let original_raw = fs::read_to_string(path)
        .map_err(|err| format!("failed to read {}: {err}", path.display()))?;
    let original = normalize_newlines(&original_raw);
    let patched = patch_main_activity_source(&original)?;
    if patched == original {
        return Ok(false);
    }
    fs::write(path, patched.as_bytes())
        .map_err(|err| format!("failed to write {}: {err}", path.display()))?;
    Ok(true)
}

struct TestRunner {
    failures: Vec<String>,
    passed: usize,
}

impl TestRunner {
    fn new() -> Self {
        Self {
            failures: Vec::new(),
            passed: 0,
        }
    }

    fn check(&mut self, name: &str, condition: bool) {
        if condition {
            self.passed += 1;
            println!("test {name} ... ok");
        } else {
            println!("test {name} ... FAILED");
            self.failures.push(name.to_string());
        }
    }

    fn finish(self) -> bool {
        if self.failures.is_empty() {
            println!("{} tests passed", self.passed);
            true
        } else {
            println!(
                "{} passed, {} failed",
                self.passed,
                self.failures.len()
            );
            false
        }
    }
}

fn expect_patch_ok(source: &str) -> String {
    match patch_main_activity_source(source) {
        Ok(patched) => patched,
        Err(err) => panic!("unexpected patch error: {err}"),
    }
}

fn run_self_test() -> bool {
    let mut runner = TestRunner::new();

    let edge_to_edge = concat!(
        "package com.openrustbooks.app\n\n",
        "import android.os.Bundle\n",
        "import androidx.activity.enableEdgeToEdge\n\n",
        "class MainActivity : TauriActivity() {\n",
        "  override fun onCreate(savedInstanceState: Bundle?) {\n",
        "    enableEdgeToEdge()\n",
        "    super.onCreate(savedInstanceState)\n",
        "  }\n",
        "}\n",
    );
    let patched = expect_patch_ok(edge_to_edge);
    runner.check(
        "patches_tauri_edge_to_edge_template",
        patched.contains(MARKER)
            && patched.contains("import androidx.core.view.ViewCompat")
            && patched.contains("import androidx.core.view.WindowInsetsCompat")
            && patched.contains("import androidx.core.graphics.Insets")
            && patched.contains("super.onCreate(savedInstanceState)\n    applySystemBarInsets()")
            && patched.contains(
                "WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout()",
            )
            && expect_patch_ok(&patched) == patched,
    );

    let minimal = "package com.openrustbooks.app\n\nclass MainActivity : TauriActivity()\n";
    let patched = expect_patch_ok(minimal);
    runner.check(
        "patches_minimal_main_activity",
        patched.contains(MARKER)
            && patched.contains("override fun onCreate(savedInstanceState: Bundle?)")
            && patched.contains("applySystemBarInsets()")
            && expect_patch_ok(&patched) == patched,
    );

    runner.check(
        "rejects_unknown_file",
        patch_main_activity_source("package foo\nclass Other {}\n").is_err(),
    );

    let tmp = env::temp_dir().join(format!(
        "openrustbooks-patch-insets-test-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&tmp);
    let roundtrip_ok = match fs::create_dir_all(&tmp) {
        Ok(()) => {
            let path = tmp.join("MainActivity.kt");
            let write_ok = fs::write(
                &path,
                "package com.openrustbooks.app\n\nclass MainActivity : TauriActivity() {}\n",
            )
            .is_ok();
            write_ok && patch_file(&path) == Ok(true) && patch_file(&path) == Ok(false)
        }
        Err(_) => false,
    };
    let _ = fs::remove_dir_all(&tmp);
    runner.check("patch_file_roundtrip", roundtrip_ok);

    runner.finish()
}

fn usage(program: &str) {
    eprintln!(
        "usage: {program} [-h] [--self-test] [target]\n\nPatch Tauri Android MainActivity.kt for systemBars/displayCutout insets"
    );
}

fn main() -> ExitCode {
    let mut args = env::args_os();
    let program = args
        .next()
        .map(|arg| arg.to_string_lossy().into_owned())
        .unwrap_or_else(|| "patch-android-insets.rs".to_string());
    let mut self_test = false;
    let mut target: Option<PathBuf> = None;
    let mut positionals_only = false;

    for arg in args {
        let text = arg.to_string_lossy().into_owned();
        if !positionals_only && text == "--" {
            positionals_only = true;
            continue;
        }
        if !positionals_only && (text == "-h" || text == "--help") {
            println!(
                "usage: {program} [-h] [--self-test] [target]\n\nPatch Tauri Android MainActivity.kt for systemBars/displayCutout insets\n\npositional arguments:\n  target      Path to MainActivity.kt (defaults to desktop/gen/android/.../MainActivity.kt)\n\noptions:\n  -h, --help  show this help message and exit\n  --self-test Run built-in unit tests and exit"
            );
            return ExitCode::SUCCESS;
        }
        if !positionals_only && text == "--self-test" {
            self_test = true;
            continue;
        }
        if !positionals_only && text.starts_with('-') {
            eprintln!("{program}: error: unrecognized arguments: {text}");
            usage(&program);
            return ExitCode::from(2);
        }
        if target.is_some() {
            eprintln!("{program}: error: unrecognized arguments: {text}");
            usage(&program);
            return ExitCode::from(2);
        }
        target = Some(PathBuf::from(arg));
    }

    if self_test {
        return if run_self_test() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }

    let target = match target {
        Some(path) => path,
        None => {
            let root = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
            match find_default_main_activity(&root) {
                Ok(path) => path,
                Err(err) => {
                    eprintln!("ERROR: {err}");
                    return ExitCode::FAILURE;
                }
            }
        }
    };

    match patch_file(&target) {
        Ok(changed) => {
            let state = if changed { "patched" } else { "already patched" };
            println!("android insets ({state}): {}", target.display());
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("ERROR: {err}");
            ExitCode::FAILURE
        }
    }
}
