//! Diff computation and display for Markdown changes.

use serde::{Deserialize, Serialize};
use similar::{Algorithm, DiffTag, TextDiff};

/// Diff result containing changes between two texts
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffResult {
    pub hunks: Vec<DiffHunk>,
    pub stats: DiffStats,
    pub original_lines: usize,
    pub modified_lines: usize,
}

/// A single diff hunk (contiguous changes)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffHunk {
    pub old_start: usize,
    pub old_lines: usize,
    pub new_start: usize,
    pub new_lines: usize,
    pub lines: Vec<DiffLine>,
}

/// A single line in a diff
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffLine {
    pub tag: DiffTagWrapper,
    pub old_line_number: Option<usize>,
    pub new_line_number: Option<usize>,
    pub content: String,
}

/// Diff line tag (serializable wrapper for similar::DiffTag)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiffTagWrapper {
    Equal,
    Insert,
    Delete,
    Replace,
}

/// Diff statistics
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DiffStats {
    pub additions: usize,
    pub deletions: usize,
    pub modifications: usize,
    pub unchanged: usize,
}

/// Compute diff between two texts
pub fn compute(old: &str, new: &str) -> DiffResult {
    let diff = TextDiff::configure()
        .algorithm(Algorithm::Myers)
        .timeout(std::time::Duration::from_millis(100))
        .diff_lines(old, new);

    let mut hunks = Vec::new();
    let mut stats = DiffStats::default();

    // Use grouped_ops with context of 3 lines
    for group in diff.grouped_ops(3).iter() {
        let mut hunk_lines = Vec::new();
        let mut hunk_old_start = 0;
        let mut hunk_new_start = 0;
        let mut hunk_old_lines = 0;
        let mut hunk_new_lines = 0;
        let mut first = true;

        for op in group {
            let tag = op.tag();
            let old_range = op.old_range();
            let new_range = op.new_range();

            match tag {
                DiffTag::Equal => {
                    let len = old_range.len();

                    for i in 0..len {
                        let old_line_num = old_range.start + i + 1;
                        let new_line_num = new_range.start + i + 1;
                        if first {
                            hunk_old_start = old_line_num;
                            hunk_new_start = new_line_num;
                            first = false;
                        }
                        let line_content = diff.old_slice(old_range.start + i).unwrap_or_default();
                        hunk_old_lines += 1;
                        hunk_new_lines += 1;
                        stats.unchanged += 1;
                        hunk_lines.push(DiffLine {
                            tag: DiffTagWrapper::Equal,
                            old_line_number: Some(old_line_num),
                            new_line_number: Some(new_line_num),
                            content: line_content.to_string(),
                        });
                    }
                }
                DiffTag::Insert => {
                    let len = new_range.len();

                    for i in 0..len {
                        let new_line_num = new_range.start + i + 1;
                        if first {
                            hunk_old_start = old_range.start + 1;
                            hunk_new_start = new_line_num;
                            first = false;
                        }
                        let line_content = diff.new_slice(new_range.start + i).unwrap_or_default();
                        hunk_new_lines += 1;
                        stats.additions += 1;
                        hunk_lines.push(DiffLine {
                            tag: DiffTagWrapper::Insert,
                            old_line_number: None,
                            new_line_number: Some(new_line_num),
                            content: line_content.to_string(),
                        });
                    }
                }
                DiffTag::Delete => {
                    let len = old_range.len();

                    for i in 0..len {
                        let old_line_num = old_range.start + i + 1;
                        if first {
                            hunk_old_start = old_line_num;
                            hunk_new_start = new_range.start + 1;
                            first = false;
                        }
                        let line_content = diff.old_slice(old_range.start + i).unwrap_or_default();
                        hunk_old_lines += 1;
                        stats.deletions += 1;
                        hunk_lines.push(DiffLine {
                            tag: DiffTagWrapper::Delete,
                            old_line_number: Some(old_line_num),
                            new_line_number: None,
                            content: line_content.to_string(),
                        });
                    }
                }
                DiffTag::Replace => {
                    // Replace is a delete + insert pair
                    let old_len = old_range.len();
                    let new_len = new_range.len();

                    if first && (old_len > 0 || new_len > 0) {
                        hunk_old_start = old_range.start + 1;
                        hunk_new_start = new_range.start + 1;
                        first = false;
                    }

                    // Handle as delete
                    for i in 0..old_len {
                        let old_line_num = old_range.start + i + 1;
                        let line_content = diff.old_slice(old_range.start + i).unwrap_or_default();
                        hunk_old_lines += 1;
                        stats.deletions += 1;
                        hunk_lines.push(DiffLine {
                            tag: DiffTagWrapper::Delete,
                            old_line_number: Some(old_line_num),
                            new_line_number: None,
                            content: line_content.to_string(),
                        });
                    }

                    // Handle as insert
                    for i in 0..new_len {
                        let new_line_num = new_range.start + i + 1;
                        hunk_new_lines += 1;
                        stats.additions += 1;
                        hunk_lines.push(DiffLine {
                            tag: DiffTagWrapper::Insert,
                            old_line_number: None,
                            new_line_number: Some(new_line_num),
                            content: diff
                                .new_slice(new_range.start + i)
                                .unwrap_or_default()
                                .to_string(),
                        });
                    }
                    stats.modifications += 1;
                }
            }
        }

        if !hunk_lines.is_empty() {
            hunks.push(DiffHunk {
                old_start: hunk_old_start,
                old_lines: hunk_old_lines,
                new_start: hunk_new_start,
                new_lines: hunk_new_lines,
                lines: hunk_lines,
            });
        }
    }

    DiffResult {
        hunks,
        stats,
        original_lines: old.lines().count(),
        modified_lines: new.lines().count(),
    }
}

/// Render diff as unified diff format (for terminal/debugging)
pub fn render_unified(diff: &DiffResult, _context_lines: usize) -> String {
    let mut output = String::new();

    for hunk in &diff.hunks {
        output.push_str(&format!(
            "@@ -{},{} +{},{} @@\n",
            hunk.old_start, hunk.old_lines, hunk.new_start, hunk.new_lines
        ));

        for line in &hunk.lines {
            let prefix = match line.tag {
                DiffTagWrapper::Equal => " ",
                DiffTagWrapper::Insert => "+",
                DiffTagWrapper::Delete => "-",
                DiffTagWrapper::Replace => "!",
            };
            output.push_str(prefix);
            output.push_str(&line.content);
            if !line.content.ends_with('\n') {
                output.push('\n');
            }
        }
    }

    output
}

/// Render diff as HTML (for web UI)
pub fn render_html(diff: &DiffResult) -> String {
    let mut html = String::new();
    html.push_str("<div class=\"diff\">\n");

    for hunk in &diff.hunks {
        html.push_str("  <div class=\"diff-hunk\">\n");
        html.push_str(&format!(
            "    <div class=\"diff-header\">@@ -{},{} +{},{} @@</div>\n",
            hunk.old_start, hunk.old_lines, hunk.new_start, hunk.new_lines
        ));

        for line in &hunk.lines {
            let (class, prefix) = match line.tag {
                DiffTagWrapper::Equal => ("diff-equal", " "),
                DiffTagWrapper::Insert => ("diff-insert", "+"),
                DiffTagWrapper::Delete => ("diff-delete", "-"),
                DiffTagWrapper::Replace => ("diff-replace", "!"),
            };

            let old_num = line
                .old_line_number
                .map(|n| n.to_string())
                .unwrap_or_else(|| "".to_string());
            let new_num = line
                .new_line_number
                .map(|n| n.to_string())
                .unwrap_or_else(|| "".to_string());

            html.push_str(&format!(
                "    <div class=\"diff-line {}\" data-old=\"{}\" data-new=\"{}\">\n",
                class, old_num, new_num
            ));
            html.push_str(&format!(
                "      <span class=\"diff-prefix\">{}</span>\n",
                prefix
            ));
            html.push_str(&format!(
                "      <span class=\"diff-content\">{}</span>\n",
                html_escape(&line.content)
            ));
            html.push_str("    </div>\n");
        }
        html.push_str("  </div>\n");
    }

    html.push_str("</div>\n");
    html
}

/// Render diff as side-by-side HTML (for split view)
pub fn render_side_by_side(diff: &DiffResult) -> (String, String) {
    let mut left = String::new();
    let mut right = String::new();

    left.push_str("<div class=\"diff-side diff-old\">\n");
    right.push_str("<div class=\"diff-side diff-new\">\n");

    let mut old_line = 0;
    let mut new_line = 0;

    for hunk in &diff.hunks {
        for line in &hunk.lines {
            match line.tag {
                DiffTagWrapper::Equal => {
                    old_line = line.old_line_number.unwrap_or(old_line + 1);
                    new_line = line.new_line_number.unwrap_or(new_line + 1);
                    left.push_str(&format!(
                        "<div class=\"diff-line equal\" data-line=\"{}\"><span class=\"lineno\">{}</span><span class=\"content\">{}</span></div>\n",
                        old_line, old_line, html_escape(&line.content)
                    ));
                    right.push_str(&format!(
                        "<div class=\"diff-line equal\" data-line=\"{}\"><span class=\"lineno\">{}</span><span class=\"content\">{}</span></div>\n",
                        new_line, new_line, html_escape(&line.content)
                    ));
                }
                DiffTagWrapper::Insert => {
                    new_line = line.new_line_number.unwrap_or(new_line + 1);
                    left.push_str("<div class=\"diff-line empty\" data-line=\"\"><span class=\"lineno\"></span><span class=\"content\"></span></div>\n");
                    right.push_str(&format!(
                        "<div class=\"diff-line insert\" data-line=\"{}\"><span class=\"lineno\">{}</span><span class=\"content\">{}</span></div>\n",
                        new_line, new_line, html_escape(&line.content)
                    ));
                }
                DiffTagWrapper::Delete => {
                    old_line = line.old_line_number.unwrap_or(old_line + 1);
                    left.push_str(&format!(
                        "<div class=\"diff-line delete\" data-line=\"{}\"><span class=\"lineno\">{}</span><span class=\"content\">{}</span></div>\n",
                        old_line, old_line, html_escape(&line.content)
                    ));
                    right.push_str("<div class=\"diff-line empty\" data-line=\"\"><span class=\"lineno\"></span><span class=\"content\"></span></div>\n");
                }
                DiffTagWrapper::Replace => {
                    // Show as delete on left, insert on right
                    old_line = line.old_line_number.unwrap_or(old_line + 1);
                    new_line = line.new_line_number.unwrap_or(new_line + 1);
                    left.push_str(&format!(
                        "<div class=\"diff-line delete\" data-line=\"{}\"><span class=\"lineno\">{}</span><span class=\"content\">{}</span></div>\n",
                        old_line, old_line, html_escape(&line.content)
                    ));
                    // Note: Replace is modeled as delete+insert, so next line will be insert
                }
            }
        }
    }

    left.push_str("</div>\n");
    right.push_str("</div>\n");

    (left, right)
}

/// Escape HTML special characters.
///
/// `&` must be replaced first so that entity references produced by the
/// later replacements are not escaped a second time.
fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// Inline diff for small changes (character-level, merged into contiguous runs)
pub fn inline_diff(old: &str, new: &str) -> Vec<InlineDiffSegment> {
    let diff = TextDiff::configure()
        .algorithm(Algorithm::Myers)
        .timeout(std::time::Duration::from_millis(100))
        .diff_chars(old, new);

    let mut merged: Vec<InlineDiffSegment> = Vec::new();

    for op in diff.iter_all_changes() {
        let value = op.value();
        if value.is_empty() {
            continue;
        }
        let tag = match op.tag() {
            similar::ChangeTag::Equal => DiffTagWrapper::Equal,
            similar::ChangeTag::Insert => DiffTagWrapper::Insert,
            similar::ChangeTag::Delete => DiffTagWrapper::Delete,
        };
        if let Some(last) = merged.last_mut()
            && last.tag == tag
        {
            last.content.push_str(value);
        } else {
            merged.push(InlineDiffSegment {
                tag,
                content: value.to_string(),
            });
        }
    }

    merged
}

/// Inline diff segment
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InlineDiffSegment {
    pub tag: DiffTagWrapper,
    pub content: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_escape_escapes_all_special_characters() {
        assert_eq!(html_escape("&<>\"'"), "&amp;&lt;&gt;&quot;&#39;");
    }

    #[test]
    fn html_escape_escapes_ampersand_first() {
        // If `&` were escaped after `<`, the produced `&lt;` would become
        // `&amp;lt;`. This guards the replacement order.
        assert_eq!(html_escape("<"), "&lt;");
        assert_eq!(html_escape("a & b"), "a &amp; b");
    }

    #[test]
    fn html_escape_leaves_plain_text_unchanged() {
        assert_eq!(html_escape("plain text 123"), "plain text 123");
    }

    #[test]
    fn compute_preserves_true_line_numbers_for_mid_file_and_multi_hunk_changes() {
        let old_lines: Vec<String> = (1..=25).map(|i| format!("line {i}")).collect();
        let mut new_lines = old_lines.clone();
        // Two changes far enough apart (> 6 unchanged lines) to produce two hunks,
        // and the first change is well past line 1 so leading lines are skipped.
        new_lines[9] = "line 10 changed".to_string(); // 1-based line 10
        new_lines.insert(20, "inserted before 21".to_string()); // shifts subsequent new lines +1
        new_lines[21] = "line 21 changed".to_string(); // old line 21 -> new line 22
        let old = format!("{}\n", old_lines.join("\n"));
        let new = format!("{}\n", new_lines.join("\n"));

        let result = compute(&old, &new);
        assert_eq!(result.hunks.len(), 2, "expected two separate hunks");

        // First hunk covers 3 context lines before line 10: starts at line 7.
        let first = &result.hunks[0];
        assert_eq!(first.old_start, 7);
        assert_eq!(first.new_start, 7);
        let deleted = first
            .lines
            .iter()
            .find(|l| l.tag == DiffTagWrapper::Delete)
            .expect("delete line in first hunk");
        assert_eq!(deleted.old_line_number, Some(10));
        assert_eq!(deleted.new_line_number, None);
        let inserted = first
            .lines
            .iter()
            .find(|l| l.tag == DiffTagWrapper::Insert)
            .expect("insert line in first hunk");
        assert_eq!(inserted.old_line_number, None);
        assert_eq!(inserted.new_line_number, Some(10));

        // Second hunk covers 3 context lines before old line 21: starts at line 18.
        let second = &result.hunks[1];
        assert_eq!(second.old_start, 18);
        assert_eq!(second.new_start, 18);
        let second_del = second
            .lines
            .iter()
            .find(|l| l.tag == DiffTagWrapper::Delete)
            .expect("delete line in second hunk");
        assert_eq!(second_del.old_line_number, Some(21));
        let trailing_equal = second.lines.last().expect("trailing context");
        assert_eq!(trailing_equal.tag, DiffTagWrapper::Equal);
        assert_eq!(trailing_equal.old_line_number, Some(24));
        assert_eq!(trailing_equal.new_line_number, Some(25));

        // Side-by-side HTML must also carry the true line numbers rather than 1..N.
        let (left, right) = render_side_by_side(&result);
        assert!(left.contains(r#"data-line="7""#));
        assert!(left.contains(r#"data-line="21""#));
        assert!(right.contains(r#"data-line="25""#));
        assert!(!left.contains(r#"data-line="1""#));
    }

    #[test]
    fn render_unified_does_not_double_newlines() {
        let diff = compute("a\nb\n", "a\nc\n");
        let unified = render_unified(&diff, 3);
        assert!(unified.contains("@@ -1,2 +1,2 @@\n"));
        assert!(unified.contains(" a\n-b\n+c\n"));
        assert!(!unified.contains("\n\n"));
    }

    #[test]
    fn render_html_escapes_content_and_sets_line_numbers() {
        let old = (1..=10).map(|i| format!("l{i}\n")).collect::<String>();
        let new = old.replace("l8\n", "<script>&</script>\n");
        let diff = compute(&old, &new);
        let html = render_html(&diff);
        assert!(html.contains("@@ -5,6 +5,6 @@"));
        assert!(html.contains(r#"data-old="8" data-new="""#));
        assert!(html.contains(r#"data-old="" data-new="8""#));
        assert!(html.contains("&lt;script&gt;&amp;&lt;/script&gt;"));
        assert!(!html.contains("<script>"));
    }

    #[test]
    fn inline_diff_merges_adjacent_segments() {
        let segs = inline_diff("hello world", "hello rust");
        assert_eq!(segs[0].tag, DiffTagWrapper::Equal);
        assert_eq!(segs[0].content, "hello ");
        assert!(segs.iter().any(|s| s.tag == DiffTagWrapper::Delete));
        assert!(segs.iter().any(|s| s.tag == DiffTagWrapper::Insert));
        // Adjacent segments must never share the same tag after merging.
        for pair in segs.windows(2) {
            assert_ne!(pair[0].tag, pair[1].tag);
        }
    }

    #[test]
    fn inline_diff_handles_empty_identical_and_multibyte_inputs() {
        assert!(inline_diff("", "").is_empty());

        let same = inline_diff("日本語テスト", "日本語テスト");
        assert_eq!(same.len(), 1);
        assert_eq!(same[0].tag, DiffTagWrapper::Equal);
        assert_eq!(same[0].content, "日本語テスト");

        let changed = inline_diff("第一章 始まり", "第二章 始まり");
        let reconstructed_old: String = changed
            .iter()
            .filter(|s| s.tag != DiffTagWrapper::Insert)
            .map(|s| s.content.as_str())
            .collect();
        let reconstructed_new: String = changed
            .iter()
            .filter(|s| s.tag != DiffTagWrapper::Delete)
            .map(|s| s.content.as_str())
            .collect();
        assert_eq!(reconstructed_old, "第一章 始まり");
        assert_eq!(reconstructed_new, "第二章 始まり");
    }

    #[test]
    fn inline_diff_bounds_large_divergent_inputs() {
        let old = "ab".repeat(4_000);
        let new = "cd".repeat(4_000);
        let segs = inline_diff(&old, &new);
        assert!(!segs.is_empty());
        for pair in segs.windows(2) {
            assert_ne!(pair[0].tag, pair[1].tag);
        }
    }
}
