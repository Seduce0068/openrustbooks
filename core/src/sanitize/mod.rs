//! EPUB の XHTML を表示用にサニタイズする。
//!
//! 許可リスト方式で要素と属性を絞り、スクリプト・イベントハンドラ・
//! スタイル・外部画像を除去する。CSS は適用しない。画像の相対 URL は
//! 保持し、表示側が `chapter_resource` で解決する。
//!
//! サニタイズは表示の前提であり、EPUB の内容を書き換えない。読み取り
//! 専用の方針（ADR-0005）を維持する。

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use ammonia::Builder;

use crate::image_dimensions::MAX_DIMENSION;

mod svg;

pub use svg::sanitize_svg_xml;

#[cfg(test)]
mod tests;

/// table 関連の数値属性（colspan/rowspan/start/value/span）の上限。
const MAX_TABLE_NUMBER: u32 = 1000;

/// サニタイズ対象の入力バイト数上限（4 MiB）。
///
/// EPUB の 1 entry 上限 64 MiB より小さく設定し、巨大な章がサニタイザで
/// 長時間消費することを防ぐ。
const MAX_SANITIZE_INPUT_BYTES: usize = 4 * 1024 * 1024;

/// サニタイズ対象のタグ深度上限。
///
/// 深い入れ子は HTML パーサのスタック消費を増やすため、軽量スキャンで
/// この深さを超えた入力は ammonia に渡さず拒否する。
const MAX_SANITIZE_TAG_DEPTH: usize = 128;

/// 上限超過時に返す固定の安全な文字列。
///
/// 入力内容を一切含めないため、EPUB の章テキストがログやエラーへ
/// 流出することがない。
const SANITIZE_LIMIT_REJECTED: &str = "";

/// 表示を許可する要素。
///
/// `script`・`style`・`iframe`・`object`・`form` などの実行・埋め込み・
/// 入力要素は含めない。`svg` と `math` もインラインでは許可しない。
const ALLOWED_TAGS: &[&str] = &[
    "a",
    "abbr",
    "article",
    "aside",
    "b",
    "blockquote",
    "br",
    "caption",
    "cite",
    "code",
    "col",
    "colgroup",
    "dd",
    "del",
    "dfn",
    "div",
    "dl",
    "dt",
    "em",
    "figcaption",
    "figure",
    "footer",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hr",
    "i",
    "img",
    "ins",
    "kbd",
    "li",
    "main",
    "mark",
    "nav",
    "ol",
    "p",
    "pre",
    "q",
    "rp",
    "rt",
    "ruby",
    "s",
    "samp",
    "section",
    "small",
    "span",
    "strong",
    "sub",
    "summary",
    "sup",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "time",
    "tr",
    "u",
    "ul",
    "var",
];

/// すべての要素で許可する属性。
const GENERIC_ATTRIBUTES: &[&str] = &["id", "class", "lang", "dir", "title", "role"];

/// 要素ごとに許可する属性。
fn tag_attributes() -> HashMap<&'static str, HashSet<&'static str>> {
    HashMap::from([
        ("a", HashSet::from(["href"])),
        ("img", HashSet::from(["src", "alt", "width", "height"])),
        (
            "td",
            HashSet::from(["colspan", "rowspan", "headers", "scope", "abbr"]),
        ),
        (
            "th",
            HashSet::from(["colspan", "rowspan", "headers", "scope", "abbr"]),
        ),
        ("ol", HashSet::from(["start", "type", "reversed"])),
        ("li", HashSet::from(["value"])),
        ("time", HashSet::from(["datetime"])),
        ("del", HashSet::from(["cite", "datetime"])),
        ("ins", HashSet::from(["cite", "datetime"])),
        ("blockquote", HashSet::from(["cite"])),
        ("q", HashSet::from(["cite"])),
        ("col", HashSet::from(["span"])),
        ("colgroup", HashSet::from(["span"])),
        ("table", HashSet::from(["summary"])),
    ])
}

/// EPUB の XHTML を表示用の HTML 断片に変換する。
///
/// 許可した要素と属性だけを残し、`script` などの実行要素、イベント
/// ハンドラ、`style` 属性、外部画像を除去する。相対 URL の画像は
/// そのまま残すため、呼び出し側が `EpubBook::chapter_resource` で
/// 解決する。`html` と `body` の外枠は落とし、本文の断片を返す。
///
/// 入力が [`MAX_SANITIZE_INPUT_BYTES`] または [`MAX_SANITIZE_TAG_DEPTH`] を
/// 超える場合は ammonia に渡さず、入力を含まない固定文字列を返す
/// （fail-closed）。シグネチャは変更しない。
pub fn sanitize_epub_html(html: &str) -> String {
    if exceeds_input_limits(html) {
        return SANITIZE_LIMIT_REJECTED.to_string();
    }
    let mut builder = Builder::default();
    builder
        .tags(ALLOWED_TAGS.iter().copied().collect())
        .clean_content_tags(HashSet::from([
            "script", "style", "title", "template", "noscript",
        ]))
        .generic_attributes(GENERIC_ATTRIBUTES.iter().copied().collect())
        .tag_attributes(tag_attributes())
        .url_schemes(HashSet::from(["http", "https", "mailto"]))
        .link_rel(Some("noopener noreferrer"))
        .attribute_filter(|element, attribute, value| {
            let reject = (element == "img"
                && ((attribute == "src" && !is_local_reference(value))
                    || (matches!(attribute, "width" | "height") && !is_valid_dimension(value))))
                || (matches!(element, "td" | "th")
                    && matches!(attribute, "colspan" | "rowspan")
                    && !is_valid_table_number(value))
                || (element == "ol" && attribute == "start" && !is_valid_table_number(value))
                || (element == "li" && attribute == "value" && !is_valid_table_number(value))
                || (matches!(element, "col" | "colgroup")
                    && attribute == "span"
                    && !is_valid_table_number(value));
            if reject {
                None
            } else {
                Some(Cow::Borrowed(value))
            }
        });
    builder.clean(html).to_string()
}

/// 入力がサイズまたはタグ深度の上限を超えるか判定する。
///
/// サイズ判定を先に行うため、巨大な入力を深度走査せずに拒否できる。
fn exceeds_input_limits(html: &str) -> bool {
    html.len() > MAX_SANITIZE_INPUT_BYTES || exceeds_tag_depth(html)
}

/// タグ深度が [`MAX_SANITIZE_TAG_DEPTH`] を超えるかを軽量スキャンで判定する。
///
/// 開始タグはタグ名をスタックへ積み、終了タグはスタック先頭と名前が一致した
/// 場合だけ pop する。そのため `<div></x>` のような未対応の終了タグで深度が
/// 減ることはない。`br` などの void 要素と `/>` の自己閉じタグは積まない。
///
/// 開始タグ名は ASCII 英字で始まる必要があり、`1 < 2` のようなテキストは
/// タグ開始として数えない。タグ終端の `>` は引用符の内外を区別して探し、
/// 属性値内の `<` や `>` はタグ開始／終端として扱わない。
/// コメント・DOCTYPE・処理命令は終端まで読み飛ばす。
fn exceeds_tag_depth(html: &str) -> bool {
    let bytes = html.as_bytes();
    let mut stack: Vec<&[u8]> = Vec::with_capacity(MAX_SANITIZE_TAG_DEPTH + 1);
    let mut i = 0usize;

    while i < bytes.len() {
        let Some(offset) = bytes[i..].iter().position(|&byte| byte == b'<') else {
            break;
        };
        i += offset;
        let Some(&next) = bytes.get(i + 1) else {
            break;
        };

        if next == b'/' {
            // HTML5 では `</` の直後が ASCII 英字の場合のみ終了タグとなり、
            // それ以外（`</ div>` 等）は bogus comment として最初の `>` で閉じる。
            let Some(&after_slash) = bytes.get(i + 2) else {
                break;
            };
            if !after_slash.is_ascii_alphabetic() {
                let Some(after) = advance_past(bytes, i + 2, b">") else {
                    break;
                };
                i = after;
                continue;
            }
            let name = read_tag_name(bytes, i + 2);
            let Some(end) = find_tag_end(bytes, i + 2 + name.len()) else {
                // 終端 `>` が存在しない（または未閉じ引用符が EOF まで続く）ため
                // これ以降に新しいタグは閉じられない。O(N^2) 再走査を防ぐため打ち切る。
                break;
            };
            if stack
                .last()
                .is_some_and(|open| open.eq_ignore_ascii_case(name))
            {
                stack.pop();
            }
            i = end + 1;
            continue;
        }

        if next == b'!' || next == b'?' {
            let terminator: &[u8] = if next == b'!'
                && bytes.get(i + 2) == Some(&b'-')
                && bytes.get(i + 3) == Some(&b'-')
            {
                b"-->"
            } else if next == b'?' {
                b"?>"
            } else {
                b">"
            };
            let Some(after) = advance_past(bytes, i + 2, terminator) else {
                break;
            };
            i = after;
            continue;
        }

        // `<` の直後が英字でない場合はテキスト（例: `1 < 2`）として扱う。
        if !next.is_ascii_alphabetic() {
            i += 1;
            continue;
        }

        let name = read_tag_name(bytes, i + 1);
        let name_end = i + 1 + name.len();
        let Some(end) = find_tag_end(bytes, name_end) else {
            // 終端 `>` が存在しない（または未閉じ引用符が EOF まで続く）ため
            // HTML5 でも EOF まで消費される。O(N^2) 再走査を防ぐため打ち切る。
            break;
        };

        // '/>' のみを自己閉じとみなす。引用なし属性の末尾 '/' (href=x/) は
        // 属性値の一部なので開始タグとして数える。
        let mut last_is_self_close_slash = false;
        let mut saw_significant = false;
        let mut j = name_end;
        let mut quote = None::<u8>;
        while j < end {
            let byte = bytes[j];
            if let Some(active) = quote {
                if byte == active {
                    quote = None;
                }
            } else {
                match byte {
                    b'"' | b'\'' => quote = Some(byte),
                    b'/' => {
                        saw_significant = true;
                        last_is_self_close_slash =
                            j > i + 1 && (bytes[j - 1].is_ascii_whitespace() || j - 1 < name_end);
                    }
                    _ if byte.is_ascii_whitespace() => {}
                    _ => {
                        saw_significant = true;
                        last_is_self_close_slash = false;
                    }
                }
            }
            j += 1;
        }
        let self_closing = saw_significant && last_is_self_close_slash;

        if !self_closing && !is_void_tag(name) {
            stack.push(name);
            if stack.len() > MAX_SANITIZE_TAG_DEPTH {
                return true;
            }
        }
        i = end + 1;
    }
    false
}

/// タグ名を読み取る。ASCII 英字で始まり、英数字・'-'・':' が続く。
fn read_tag_name(bytes: &[u8], start: usize) -> &[u8] {
    let mut end = start;
    while end < bytes.len()
        && (bytes[end].is_ascii_alphanumeric() || matches!(bytes[end], b'-' | b':'))
    {
        end += 1;
    }
    &bytes[start..end]
}

/// タグ終端の '>' を引用符の内外を区別して探す。
fn find_tag_end(bytes: &[u8], mut i: usize) -> Option<usize> {
    let mut quote = None::<u8>;
    while i < bytes.len() {
        let byte = bytes[i];
        if let Some(active) = quote {
            if byte == active {
                quote = None;
            }
        } else {
            match byte {
                b'"' | b'\'' => quote = Some(byte),
                b'>' => return Some(i),
                _ => {}
            }
        }
        i += 1;
    }
    None
}

/// `i` 以降で最初に `needle` が現れる位置の直後を返す。見つからなければ None。
fn advance_past(bytes: &[u8], i: usize, needle: &[u8]) -> Option<usize> {
    bytes[i..]
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|offset| i + offset + needle.len())
}

/// HTML の void 要素か判定する（開始タグだけでは深度を増やさない）。
///
/// HTML のタグ名は大文字小文字を区別しないため、比較は ASCII 非依存で行う。
fn is_void_tag(name: &[u8]) -> bool {
    const VOID_TAGS: &[&[u8]] = &[
        b"area", b"base", b"br", b"col", b"embed", b"hr", b"img", b"input", b"link", b"meta",
        b"param", b"source", b"track", b"wbr",
    ];
    VOID_TAGS.iter().any(|void| void.eq_ignore_ascii_case(name))
}

/// 画像の width/height 属性が安全な整数か判定する。
///
/// ASCII 数字 1〜5 桁だけを許し、`1..=MAX_DIMENSION` に収める。
/// 単位・負数・全角数字・上限超えは fail-closed で拒否する。
fn is_valid_dimension(value: &str) -> bool {
    if value.is_empty() || value.len() > 5 || !value.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    value
        .parse::<u32>()
        .is_ok_and(|dimension| (1..=MAX_DIMENSION).contains(&dimension))
}

/// table 関連の数値属性が安全な整数か判定する。
///
/// ASCII 数字 1〜4 桁だけを許し、`1..=MAX_TABLE_NUMBER` に収める。
/// 単位・負数・全角数字・上限超えは fail-closed で拒否する。
/// `len()` による桁数チェックで超長い入力は `parse` 前に弾く。
fn is_valid_table_number(value: &str) -> bool {
    if value.is_empty() || value.len() > 4 || !value.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    value
        .parse::<u32>()
        .is_ok_and(|number| (1..=MAX_TABLE_NUMBER).contains(&number))
}

/// 画像として表示してよい参照か判定する。
///
/// 相対パスだけを許可する。スキーム付き URL とプロトコル相対 URL
/// (`//host/...`) は外部参照として拒否する。判定の前に
/// [`normalize_reference`] でブラウザの URL 正規化に合わせる。
fn is_local_reference(value: &str) -> bool {
    let value = normalize_reference(value);
    !value.is_empty()
        && !value.starts_with('/')
        && !value.chars().any(char::is_control)
        && !has_url_scheme(&value)
}

/// 参照をブラウザが URL を解釈する前の正規化に合わせる。
///
/// 前後の C0 制御文字と空白を除き、残るタブ・LF・CR を除き、
/// バックスラッシュを `/` に読み替える。特殊スキームの URL では
/// バックスラッシュが `/` として扱われるため、`\\host` のような
/// プロトコル相対 URL の抜け道を塞ぐ。
fn normalize_reference(value: &str) -> Cow<'_, str> {
    let trimmed = value.trim_matches(|character: char| character <= ' ');
    if !trimmed
        .chars()
        .any(|character| matches!(character, '\t' | '\n' | '\r' | '\\'))
    {
        return Cow::Borrowed(trimmed);
    }
    let mut normalized = String::with_capacity(trimmed.len());
    for character in trimmed.chars() {
        match character {
            '\t' | '\n' | '\r' => {}
            '\\' => normalized.push('/'),
            other => normalized.push(other),
        }
    }
    Cow::Owned(normalized)
}

/// 値がスキーム付き URL か判定する。
fn has_url_scheme(value: &str) -> bool {
    let Some((scheme, _)) = value.split_once(':') else {
        return false;
    };
    let mut chars = scheme.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_alphabetic()
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}
