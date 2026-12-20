//! reader_navigation module (split from web/src/lib.rs).

// Shared crate-level imports used by this module.

/// core の `has_scheme` と同じ規則でスキーム付き URL かどうかを判定する。
///
/// RFC 3986 の scheme（先頭は英字、以後は英数か `+` `-` `.`）を `:` の前から
/// 検出する。`http://` などの前方一致だけでは `file:` / `data:` / `javascript:`
/// を見逃すため、判定を core と同じ規則に揃える。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn has_external_scheme(value: &str) -> bool {
    let Some((prefix, _)) = value.split_once(':') else {
        return false;
    };
    let mut chars = prefix.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_alphabetic()
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// `#fragment` の `%XX` を復号する。不正な並び・不正な UTF-8 なら `None`。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn decode_fragment(fragment: &str) -> Option<String> {
    let bytes = fragment.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut position = 0;
    while position < bytes.len() {
        if bytes[position] == b'%' {
            if position + 2 >= bytes.len() {
                return None;
            }
            let (Some(high), Some(low)) = (
                hex_digit(bytes[position + 1]),
                hex_digit(bytes[position + 2]),
            ) else {
                return None;
            };
            decoded.push(high * 16 + low);
            position += 3;
        } else {
            decoded.push(bytes[position]);
            position += 1;
        }
    }
    String::from_utf8(decoded).ok()
}

/// 16 進 1 桁を数値にする。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// フラグメント要素の座標からスクロール先の `scrollTop` を飽和加算で計算する。
///
/// 非有限の座標や差分が渡された場合は現在位置を維持し、`i32` 加算のオーバーフローを防ぐ。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn fragment_scroll_target(current: i32, content_top: f64, target_top: f64) -> i32 {
    if !content_top.is_finite() || !target_top.is_finite() {
        return current;
    }
    let delta = target_top - content_top;
    if !delta.is_finite() {
        return current;
    }
    current.saturating_add(delta as i32)
}

/// 章内のフラグメントへスクロールする。
#[cfg(target_arch = "wasm32")]
pub(crate) fn scroll_to_fragment(fragment: &str) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let Some(document) = window.document() else {
        return;
    };
    let Some(element) = document.get_element_by_id(fragment) else {
        return;
    };
    // 同じ id が本文外（ダイアログ等）にも存在し得るため、本文内の要素だけを対象にする。
    let Ok(Some(reader_html)) = document.query_selector(".reader-html") else {
        return;
    };
    if !reader_html.contains(Some(element.as_ref())) {
        return;
    }
    // scrollIntoView / offsetTop はレイアウト未確定のときに 0 を返すことが
    // あるため、getBoundingClientRect() で実座標を求めて scrollTop を設定する。
    if let Ok(Some(content)) = document.query_selector(".reader-content") {
        let content_rect = content.get_bounding_client_rect();
        let target_rect = element.get_bounding_client_rect();
        let target =
            fragment_scroll_target(content.scroll_top(), content_rect.top(), target_rect.top());
        content.set_scroll_top(target);
        return;
    }
    element.scroll_into_view();
}

/// 本文のスクロール位置を先頭に戻す。
#[cfg(target_arch = "wasm32")]
pub(crate) fn scroll_content_to_top() {
    let Some(window) = web_sys::window() else {
        return;
    };
    let Some(document) = window.document() else {
        return;
    };
    let Ok(Some(element)) = document.query_selector(".reader-content") else {
        return;
    };
    element.set_scroll_top(0);
    element.set_scroll_left(0);
}

/// 章フィルター文字列から 1 始まりの章番号（例: `120` / `#120`）を取り出す。
/// 数字のみを章番号として扱い、0 や桁以外を含む文字列はタイトル検索へ回す。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn parse_chapter_number_filter(raw: &str) -> Option<usize> {
    let trimmed = raw.trim();
    let digits = trimmed.strip_prefix('#').unwrap_or(trimmed).trim();
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits.parse::<usize>().ok().filter(|number| *number > 0)
}

/// 章フィルターが章タイトルの部分一致または章番号（1 始まり）に一致するか返す。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn chapter_matches_filter(index: usize, title: &str, raw_filter: &str) -> bool {
    let trimmed = raw_filter.trim();
    if trimmed.is_empty() {
        return true;
    }
    if let Some(number) = parse_chapter_number_filter(trimmed)
        && index.saturating_add(1) == number
    {
        return true;
    }
    let query = trimmed.trim_start_matches('#').to_lowercase();
    !query.is_empty() && title.to_lowercase().contains(&query)
}

/// フィルターに一致する最初の章インデックスを返す。章番号の完全一致を優先する。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn find_chapter_by_filter(
    chapters: &[(usize, String, Option<String>)],
    raw_filter: &str,
) -> Option<usize> {
    let trimmed = raw_filter.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(number) = parse_chapter_number_filter(trimmed)
        && let Some((index, _, _)) = chapters
            .iter()
            .find(|(index, _, _)| index.saturating_add(1) == number)
    {
        return Some(*index);
    }
    chapters
        .iter()
        .find(|(index, title, _)| chapter_matches_filter(*index, title, trimmed))
        .map(|(index, _, _)| *index)
}

#[cfg(test)]
mod epub_link_safety_tests {
    use super::{
        chapter_matches_filter, decode_fragment, find_chapter_by_filter, fragment_scroll_target,
        has_external_scheme, parse_chapter_number_filter,
    };

    #[test]
    fn scheme_detection_matches_core_rules() {
        for value in [
            "https://example.com",
            "http://example.com",
            "mailto:test@example.com",
            "file:///etc/passwd",
            "data:text/html,x",
            "javascript:alert(1)",
            "ftp://example.com/x",
            "a+b-c.d:scheme",
        ] {
            assert!(
                has_external_scheme(value),
                "scheme を検出できません: {value}"
            );
        }
        for value in [
            "ch2.xhtml",
            "ch2.xhtml#part",
            "1abc:not-a-scheme",
            ":no-scheme",
        ] {
            assert!(
                !has_external_scheme(value),
                "相対参照をスキーム付きと誤判定しました: {value}"
            );
        }
    }

    #[test]
    fn fragment_decoding_matches_core_rules() {
        assert_eq!(decode_fragment("part").as_deref(), Some("part"));
        assert_eq!(
            decode_fragment("%E7%AC%AC1%E7%AF%80").as_deref(),
            Some("第1節")
        );
        for value in ["%zz", "%2", "%C3%28"] {
            assert_eq!(
                decode_fragment(value),
                None,
                "復号失敗を検出できません: {value}"
            );
        }
    }

    /// core の公開ヘルパーと web 側の同等実装が同じ規則であることを検証する。
    #[test]
    fn rules_agree_with_core() {
        for value in [
            "https://example.com",
            "http://example.com",
            "mailto:test@example.com",
            "file:///etc/passwd",
            "data:text/html,x",
            "javascript:alert(1)",
            "ftp://example.com/x",
            "a+b-c.d:scheme",
            "ch2.xhtml",
            "ch2.xhtml#part",
            "1abc:not-a-scheme",
            ":no-scheme",
        ] {
            assert_eq!(
                has_external_scheme(value),
                openrustbooks_core::epub::has_scheme(value),
                "スキーム判定が core と一致しません: {value}"
            );
        }
        for value in ["part", "%E7%AC%AC1%E7%AF%80", "100%", "%zz", "%2", "%C3%28"] {
            assert_eq!(
                decode_fragment(value),
                openrustbooks_core::epub::percent_decode(value, "cross-check").ok(),
                "復号結果が core と一致しません: {value}"
            );
        }
    }

    #[test]
    fn fragment_scroll_target_saturates_and_guards_non_finite_coords() {
        assert_eq!(fragment_scroll_target(100, 50.0, 175.0), 225);
        assert_eq!(fragment_scroll_target(100, 150.0, 50.0), 0);
        assert_eq!(fragment_scroll_target(i32::MAX - 5, 0.0, 100.0), i32::MAX);
        assert_eq!(fragment_scroll_target(i32::MIN + 5, 100.0, 0.0), i32::MIN);
        assert_eq!(fragment_scroll_target(42, f64::NAN, 10.0), 42);
        assert_eq!(fragment_scroll_target(42, 10.0, f64::INFINITY), 42);
        assert_eq!(fragment_scroll_target(42, -f64::MAX, f64::MAX), 42);
    }

    #[test]
    fn chapter_filter_parses_optional_hash_and_rejects_non_numbers() {
        assert_eq!(parse_chapter_number_filter("120"), Some(120));
        assert_eq!(parse_chapter_number_filter(" #120 "), Some(120));
        assert_eq!(parse_chapter_number_filter("#007"), Some(7));
        for value in ["", "0", "#0", "120a", "chapter 120", "#"] {
            assert_eq!(
                parse_chapter_number_filter(value),
                None,
                "数値として扱わない入力: {value:?}"
            );
        }
    }

    #[test]
    fn chapter_filter_matches_title_and_number() {
        assert!(chapter_matches_filter(0, "Chapter One", ""));
        assert!(chapter_matches_filter(0, "Chapter One", "one"));
        assert!(chapter_matches_filter(119, "Chapter 119", "120"));
        assert!(chapter_matches_filter(119, "Chapter 119", "#120"));
        assert!(chapter_matches_filter(119, "第120話", "120"));
        assert!(!chapter_matches_filter(119, "Chapter 119", "#121"));
        assert!(!chapter_matches_filter(119, "Chapter 119", "ZZZNOTFOUND"));
    }

    #[test]
    fn find_chapter_by_filter_prefers_exact_chapter_number() {
        let chapters = vec![
            (0, "Intro 120".to_string(), None),
            (119, "Chapter 120".to_string(), Some("part".to_string())),
            (120, "Chapter 121".to_string(), None),
        ];
        assert_eq!(find_chapter_by_filter(&chapters, "120"), Some(119));
        assert_eq!(find_chapter_by_filter(&chapters, "#120"), Some(119));
        assert_eq!(find_chapter_by_filter(&chapters, "chapter 121"), Some(120));
        assert_eq!(find_chapter_by_filter(&chapters, "intro"), Some(0));
        assert_eq!(find_chapter_by_filter(&chapters, "  "), None);
        assert_eq!(find_chapter_by_filter(&chapters, "missing"), None);
    }
}
