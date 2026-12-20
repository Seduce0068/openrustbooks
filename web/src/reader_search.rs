//! reader_search module (split from web/src/lib.rs).

#[cfg(test)]
use crate::reader_tap::{
    ReaderTapZone, classify_reader_tap_zone, reader_tap_zones_active, reader_tap_zones_enabled,
};
#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::*;
// Shared crate-level imports used by this module.

/// 章内検索の一致範囲（本文に対する UTF-8 バイト範囲）を非重複で返す。
///
/// ASCII の大文字小文字は無視する。空のクエリは一致なしとする。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn find_reader_search_ranges(text: &str, query: &str) -> Vec<(usize, usize)> {
    let pattern: Vec<char> = query.chars().map(|ch| ch.to_ascii_lowercase()).collect();
    if pattern.is_empty() {
        return Vec::new();
    }
    let m = pattern.len();
    let mut lps = vec![0usize; m];
    let mut prefix_len = 0usize;
    let mut i = 1usize;
    while i < m {
        if pattern[i] == pattern[prefix_len] {
            prefix_len += 1;
            lps[i] = prefix_len;
            i += 1;
        } else if prefix_len > 0 {
            prefix_len = lps[prefix_len - 1];
        } else {
            lps[i] = 0;
            i += 1;
        }
    }

    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut ranges = Vec::new();
    let mut matched = 0usize;
    for (idx, &(_, ch)) in chars.iter().enumerate() {
        let lower = ch.to_ascii_lowercase();
        while matched > 0 && lower != pattern[matched] {
            matched = lps[matched - 1];
        }
        if lower == pattern[matched] {
            matched += 1;
            if matched == m {
                let start_char = idx + 1 - m;
                let start = chars[start_char].0;
                let end = chars
                    .get(idx + 1)
                    .map(|(offset, _)| *offset)
                    .unwrap_or(text.len());
                ranges.push((start, end));
                matched = 0;
            }
        }
    }
    ranges
}

/// 検索結果の前後移動先を折り返しで返す。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn wrapped_search_hit_index(
    current: Option<usize>,
    total: usize,
    forward: bool,
) -> Option<usize> {
    if total == 0 {
        return None;
    }
    Some(match (current, forward) {
        (Some(index), true) => (index % total + 1) % total,
        (Some(index), false) => (index % total + total - 1) % total,
        (None, true) => 0,
        (None, false) => total - 1,
    })
}

/// 検索件数表示の文言を返す。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn search_count_label(query: &str, active: Option<usize>, total: usize) -> String {
    if query.trim().is_empty() {
        return String::new();
    }
    if total == 0 {
        return String::from("0 / 0");
    }
    let position = active.unwrap_or(0).min(total - 1) + 1;
    format!("{position} / {total}")
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn reader_selection_is_non_empty() -> bool {
    let Some(window) = web_sys::window() else {
        return false;
    };
    let Ok(Some(selection)) = window.get_selection() else {
        return false;
    };
    !selection.is_collapsed()
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn clear_reader_search_highlights(document: &web_sys::Document) {
    let Ok(marks) = document.query_selector_all(".reader-search-hit") else {
        return;
    };
    let mut elements = Vec::with_capacity(marks.length() as usize);
    for index in 0..marks.length() {
        if let Some(node) = marks.item(index)
            && let Ok(element) = node.dyn_into::<web_sys::Element>()
        {
            elements.push(element);
        }
    }
    for mark in elements {
        let Some(parent) = mark.parent_node() else {
            continue;
        };
        let text = mark.text_content().unwrap_or_default();
        let text_node = document.create_text_node(&text);
        if parent
            .replace_child(text_node.as_ref(), mark.as_ref())
            .is_ok()
        {
            parent.normalize();
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn collect_reader_text_nodes(node: &web_sys::Node, out: &mut Vec<web_sys::Text>) {
    let mut stack = vec![node.clone()];
    while let Some(current) = stack.pop() {
        if current.node_type() == web_sys::Node::TEXT_NODE {
            let Some(text) = current.dyn_ref::<web_sys::Text>() else {
                continue;
            };
            if text.data().is_empty() {
                continue;
            }
            if let Some(parent) = current.parent_element() {
                let tag = parent.tag_name().to_ascii_uppercase();
                if matches!(tag.as_str(), "SCRIPT" | "STYLE" | "NOSCRIPT" | "TEXTAREA") {
                    continue;
                }
            }
            out.push(text.clone());
            continue;
        }
        let children = current.child_nodes();
        for index in (0..children.length()).rev() {
            if let Some(child) = children.item(index) {
                stack.push(child);
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn highlight_reader_search_text_node(
    document: &web_sys::Document,
    text_node: &web_sys::Text,
    ranges: &[(usize, usize)],
) -> usize {
    if ranges.is_empty() {
        return 0;
    }
    let Some(parent) = text_node.parent_node() else {
        return 0;
    };
    let next_sibling = text_node.next_sibling();
    let content = text_node.data();
    let mut pieces: Vec<web_sys::Node> = Vec::new();
    let mut cursor = 0usize;
    let mut count = 0usize;
    for &(start, end) in ranges {
        if start < cursor
            || start >= end
            || end > content.len()
            || !content.is_char_boundary(start)
            || !content.is_char_boundary(end)
        {
            continue;
        }
        if start > cursor {
            let before = document.create_text_node(&content[cursor..start]);
            let before: web_sys::Node = before.unchecked_into();
            pieces.push(before);
        }
        let Ok(mark) = document.create_element("mark") else {
            continue;
        };
        let _ = mark.set_attribute("class", "reader-search-hit");
        let hit = document.create_text_node(&content[start..end]);
        if mark.append_child(hit.as_ref()).is_err() {
            continue;
        }
        let mark: web_sys::Node = mark.unchecked_into();
        pieces.push(mark);
        count += 1;
        cursor = end;
    }
    if count == 0 {
        return 0;
    }
    if cursor < content.len() {
        let after = document.create_text_node(&content[cursor..]);
        let after: web_sys::Node = after.unchecked_into();
        pieces.push(after);
    }
    if parent.remove_child(text_node.as_ref()).is_err() {
        return 0;
    }
    for piece in pieces {
        let _ = parent.insert_before(&piece, next_sibling.as_ref());
    }
    count
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn apply_reader_search(query: &str) -> usize {
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return 0;
    };
    clear_reader_search_highlights(&document);
    let query = query.trim();
    if query.is_empty() {
        return 0;
    }
    let Ok(Some(root)) = document.query_selector(".reader-html") else {
        return 0;
    };
    let mut text_nodes = Vec::new();
    collect_reader_text_nodes(root.as_ref(), &mut text_nodes);
    let mut total = 0usize;
    for text_node in text_nodes {
        let text = text_node.data();
        let ranges = find_reader_search_ranges(&text, query);
        if ranges.is_empty() {
            continue;
        }
        total += highlight_reader_search_text_node(&document, &text_node, &ranges);
    }
    total
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn activate_reader_search_hit(index: usize) {
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return;
    };
    let Ok(marks) = document.query_selector_all(".reader-search-hit") else {
        return;
    };
    let mut active_mark: Option<web_sys::Element> = None;
    for position in 0..marks.length() {
        let Some(node) = marks.item(position) else {
            continue;
        };
        let Ok(element) = node.dyn_into::<web_sys::Element>() else {
            continue;
        };
        let is_active = position as usize == index;
        let _ = element.set_attribute(
            "class",
            if is_active {
                "reader-search-hit reader-search-hit-active"
            } else {
                "reader-search-hit"
            },
        );
        if is_active {
            active_mark = Some(element);
        }
    }
    let Some(mark) = active_mark else {
        return;
    };
    let Ok(Some(content)) = document.query_selector(".reader-content") else {
        return;
    };
    let content_rect = content.get_bounding_client_rect();
    let mark_rect = mark.get_bounding_client_rect();
    let current = content.scroll_top();
    let target = current + (mark_rect.top() - content_rect.top()) as i32 - 24;
    content.set_scroll_top(target.max(0));
}

#[cfg(test)]
mod reader_search_and_tap_tests {
    use super::{
        ReaderTapZone, classify_reader_tap_zone, find_reader_search_ranges,
        reader_tap_zones_active, reader_tap_zones_enabled, search_count_label,
        wrapped_search_hit_index,
    };

    #[test]
    fn search_ranges_find_non_overlapping_ascii_case_insensitive_matches() {
        assert_eq!(
            find_reader_search_ranges("Hello hello HELLO", "hello"),
            vec![(0, 5), (6, 11), (12, 17)]
        );
        assert_eq!(
            find_reader_search_ranges("あいうあい", "あい"),
            vec![(0, 6), (9, 15)]
        );
        assert!(find_reader_search_ranges("あいう", "").is_empty());
        assert!(find_reader_search_ranges("あいう", "え").is_empty());
    }

    #[test]
    fn search_ranges_skip_overlapping_candidates() {
        assert_eq!(
            find_reader_search_ranges("aaaa", "aa"),
            vec![(0, 2), (2, 4)]
        );
        assert_eq!(find_reader_search_ranges("aaa", "aa"), vec![(0, 2)]);
    }

    #[test]
    fn search_ranges_handle_kmp_fallback_and_adversarial_repetitive_input() {
        assert_eq!(find_reader_search_ranges("aabaaab", "aaab"), vec![(3, 7)]);
        assert_eq!(find_reader_search_ranges("AbAbAbAc", "abac"), vec![(4, 8)]);
        // Worst-case O(N*M) input for naive sliding window completes in linear time with KMP.
        let text = "a".repeat(40_000);
        let query = format!("{}b", "a".repeat(2_000));
        assert!(find_reader_search_ranges(&text, &query).is_empty());

        let text_with_hit = format!("{text}b");
        assert_eq!(
            find_reader_search_ranges(&text_with_hit, &query),
            vec![(38_000, 40_001)]
        );
    }

    #[test]
    fn search_hit_navigation_wraps_in_both_directions() {
        assert_eq!(wrapped_search_hit_index(None, 0, true), None);
        assert_eq!(wrapped_search_hit_index(None, 3, true), Some(0));
        assert_eq!(wrapped_search_hit_index(None, 3, false), Some(2));
        assert_eq!(wrapped_search_hit_index(Some(0), 3, false), Some(2));
        assert_eq!(wrapped_search_hit_index(Some(2), 3, true), Some(0));
        assert_eq!(wrapped_search_hit_index(Some(1), 3, true), Some(2));
        assert_eq!(wrapped_search_hit_index(Some(1), 3, false), Some(0));
    }

    #[test]
    fn search_count_label_reflects_query_and_wrapped_position() {
        assert_eq!(search_count_label("", Some(0), 3), "");
        assert_eq!(search_count_label("  ", None, 0), "");
        assert_eq!(search_count_label("x", None, 0), "0 / 0");
        assert_eq!(search_count_label("x", Some(1), 3), "2 / 3");
        assert_eq!(search_count_label("x", None, 2), "1 / 2");
    }

    #[test]
    fn tap_zones_require_mobile_width_or_touch_support() {
        assert!(reader_tap_zones_active(768.0, 0));
        assert!(reader_tap_zones_active(320.0, 0));
        assert!(!reader_tap_zones_active(769.0, 0));
        assert!(reader_tap_zones_active(1280.0, 1));
        assert!(!reader_tap_zones_active(f64::NAN, 0));
        assert!(!reader_tap_zones_active(0.0, 0));
    }

    #[test]
    fn tap_zones_require_explicit_opt_in() {
        assert!(!reader_tap_zones_enabled(false, 320.0, 1));
        assert!(!reader_tap_zones_enabled(false, 768.0, 0));
        assert!(reader_tap_zones_enabled(true, 320.0, 0));
        assert!(reader_tap_zones_enabled(true, 1280.0, 1));
        assert!(!reader_tap_zones_enabled(true, 769.0, 0));
        assert!(!reader_tap_zones_enabled(true, f64::NAN, 0));
    }

    #[test]
    fn tap_zone_classification_uses_twenty_percent_edges_and_center() {
        assert_eq!(
            classify_reader_tap_zone(1000.0, 0.0, true),
            ReaderTapZone::PrevChapter
        );
        assert_eq!(
            classify_reader_tap_zone(1000.0, 200.0, true),
            ReaderTapZone::PrevChapter
        );
        assert_eq!(
            classify_reader_tap_zone(1000.0, 201.0, true),
            ReaderTapZone::ToggleFocus
        );
        assert_eq!(
            classify_reader_tap_zone(1000.0, 500.0, true),
            ReaderTapZone::ToggleFocus
        );
        assert_eq!(
            classify_reader_tap_zone(1000.0, 799.0, true),
            ReaderTapZone::ToggleFocus
        );
        assert_eq!(
            classify_reader_tap_zone(1000.0, 800.0, true),
            ReaderTapZone::NextChapter
        );
        assert_eq!(
            classify_reader_tap_zone(1000.0, 1000.0, true),
            ReaderTapZone::NextChapter
        );
        assert_eq!(
            classify_reader_tap_zone(1000.0, 100.0, false),
            ReaderTapZone::Ignore
        );
        assert_eq!(
            classify_reader_tap_zone(1000.0, -1.0, true),
            ReaderTapZone::Ignore
        );
        assert_eq!(
            classify_reader_tap_zone(1000.0, 1001.0, true),
            ReaderTapZone::Ignore
        );
        assert_eq!(
            classify_reader_tap_zone(0.0, 0.0, true),
            ReaderTapZone::Ignore
        );
    }
}
