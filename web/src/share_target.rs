//! Shared URL parsing and intake for Android share intents and PWA share_target.

#[cfg(test)]
use crate::storage_bookshelf::validate_web_novel_url_input;

#[cfg(target_arch = "wasm32")]
pub(crate) const SHARED_URL_WINDOW_KEY: &str = "__OPENRUSTBOOKS_SHARED_URL__";
#[cfg(target_arch = "wasm32")]
pub(crate) const SHARE_URL_EVENT: &str = "openrustbooks:share-url";

const SHARE_QUERY_KEYS: [&str; 4] = ["share_url", "share_text", "url", "text"];
const URL_QUERY_KEYS: [&str; 2] = ["share_url", "url"];
const TEXT_QUERY_KEYS: [&str; 2] = ["share_text", "text"];
const TRAILING_URL_PUNCTUATION: &[char] = &[
    '」', '』', '）', ')', '】', '］', '〕', '》', '。', '、', '，', ',', '.', ';', ':', '!', '?',
    '！', '？', '"', '\'', '>', ']', '}',
];

/// 共有テキストから最初の `http(s)://` URL を抽出する。
pub(crate) fn extract_shared_url(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    let start = ["https://", "http://"]
        .into_iter()
        .filter_map(|scheme| lower.find(scheme))
        .min()?;
    let rest = &text[start..];
    let end = rest
        .find(|c: char| c.is_whitespace() || c.is_control())
        .unwrap_or(rest.len());
    let mut candidate = &rest[..end];
    while let Some(ch) = candidate.chars().last() {
        if TRAILING_URL_PUNCTUATION.contains(&ch) {
            candidate = &candidate[..candidate.len() - ch.len_utf8()];
        } else {
            break;
        }
    }
    if candidate.is_empty() {
        None
    } else {
        Some(candidate.to_string())
    }
}

fn decode_query_component(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut idx = 0;
    while idx < bytes.len() {
        match bytes[idx] {
            b'+' => {
                decoded.push(b' ');
                idx += 1;
            }
            b'%' if idx + 2 < bytes.len() => {
                let high = (bytes[idx + 1] as char).to_digit(16);
                let low = (bytes[idx + 2] as char).to_digit(16);
                if let (Some(high), Some(low)) = (high, low) {
                    decoded.push(((high << 4) | low) as u8);
                    idx += 3;
                } else {
                    decoded.push(bytes[idx]);
                    idx += 1;
                }
            }
            byte => {
                decoded.push(byte);
                idx += 1;
            }
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

fn query_pairs(query: &str) -> Vec<(String, String)> {
    let trimmed = query.strip_prefix('?').unwrap_or(query);
    trimmed
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (decode_query_component(key), decode_query_component(value))
        })
        .collect()
}

fn first_non_empty_query_value<'a>(
    pairs: &'a [(String, String)],
    keys: &[&str],
) -> Option<&'a str> {
    keys.iter().find_map(|key| {
        pairs
            .iter()
            .find(|(candidate, _)| candidate == key)
            .map(|(_, value)| value.trim())
            .filter(|value| !value.is_empty())
    })
}

/// クエリ文字列から共有 URL 候補を抽出する（URL パラメータ優先、無ければテキストから抽出）。
pub(crate) fn extract_shared_url_from_query(query: &str) -> Option<String> {
    let pairs = query_pairs(query);
    if let Some(url) = first_non_empty_query_value(&pairs, &URL_QUERY_KEYS) {
        return Some(url.to_string());
    }
    if let Some(text) = first_non_empty_query_value(&pairs, &TEXT_QUERY_KEYS) {
        return extract_shared_url(text);
    }
    None
}

/// クエリ文字列に共有用のパラメータが含まれるか。
pub(crate) fn query_has_share_parameter(query: &str) -> bool {
    let pairs = query_pairs(query);
    pairs
        .iter()
        .any(|(key, _)| SHARE_QUERY_KEYS.contains(&key.as_str()))
}

/// 共有候補を既存の Web 小説 URL 検証へ通す。
#[cfg(test)]
pub(crate) fn validate_shared_url_candidate(raw: &str) -> Result<String, &'static str> {
    let trimmed = raw.trim();
    let candidate = extract_shared_url(trimmed).unwrap_or_else(|| trimmed.to_string());
    validate_web_novel_url_input(&candidate)
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn take_window_shared_url() -> Option<String> {
    use wasm_bindgen::JsValue;

    let window = web_sys::window()?;
    let key = JsValue::from_str(SHARED_URL_WINDOW_KEY);
    let value = js_sys::Reflect::get(&window, &key).ok()?;
    let _ = js_sys::Reflect::set(&window, &key, &JsValue::UNDEFINED);
    let _ = js_sys::Reflect::delete_property(&window, &key);
    let text = value.as_string()?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

#[cfg(target_arch = "wasm32")]
#[derive(Clone, Copy)]
pub(crate) struct SharedUrlInbox {
    pending: leptos::prelude::RwSignal<Option<String>>,
}

#[cfg(target_arch = "wasm32")]
impl SharedUrlInbox {
    pub(crate) fn new() -> Self {
        Self {
            pending: leptos::prelude::RwSignal::new(None),
        }
    }

    pub(crate) fn store(self, raw: String) {
        use leptos::prelude::Set;

        self.pending.set(Some(raw));
    }

    pub(crate) fn take(self) -> Option<String> {
        use leptos::prelude::{Get, Set};

        let current = self.pending.get();
        if current.is_some() {
            self.pending.set(None);
        }
        current
    }
}

#[cfg(target_arch = "wasm32")]
fn is_home_path() -> bool {
    web_sys::window()
        .and_then(|window| window.location().pathname().ok())
        .map(|pathname| pathname.is_empty() || pathname == "/")
        .unwrap_or(false)
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn setup_share_target_bridge() {
    use leptos::prelude::{on_cleanup, use_context};
    use leptos_router::hooks::use_navigate;
    use send_wrapper::SendWrapper;
    use wasm_bindgen::JsCast;
    use wasm_bindgen::closure::Closure;

    let navigate = use_navigate();
    let inbox = use_context::<SharedUrlInbox>();

    if let Some(raw) = take_window_shared_url() {
        if let Some(inbox) = inbox {
            inbox.store(raw);
        }
        if !is_home_path() {
            navigate("/", Default::default());
        }
    }

    if let Some(window) = web_sys::window() {
        let inbox_for_event = inbox;
        let navigate_for_event = navigate.clone();
        let on_share = Closure::wrap(Box::new(move |event: web_sys::Event| {
            let detail = js_sys::Reflect::get(&event, &wasm_bindgen::JsValue::from_str("detail"))
                .ok()
                .and_then(|value| value.as_string())
                .unwrap_or_default();
            let _ = take_window_shared_url();
            if let Some(inbox) = inbox_for_event {
                inbox.store(detail);
            }
            if !is_home_path() {
                navigate_for_event("/", Default::default());
            }
        }) as Box<dyn FnMut(web_sys::Event)>);
        let _ = window
            .add_event_listener_with_callback(SHARE_URL_EVENT, on_share.as_ref().unchecked_ref());
        let listener = SendWrapper::new(Some((window, on_share)));
        on_cleanup(move || {
            if let Some((window, callback)) = listener.take() {
                let _ = window.remove_event_listener_with_callback(
                    SHARE_URL_EVENT,
                    callback.as_ref().unchecked_ref(),
                );
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{
        extract_shared_url, extract_shared_url_from_query, query_has_share_parameter,
        validate_shared_url_candidate,
    };

    #[test]
    fn extract_shared_url_finds_url_from_plain_text_and_title_text() {
        assert_eq!(
            extract_shared_url("https://example.invalid/novel/001"),
            Some("https://example.invalid/novel/001".to_string())
        );
        assert_eq!(
            extract_shared_url("合成タイトル\nhttps://example.invalid/novel/002"),
            Some("https://example.invalid/novel/002".to_string())
        );
        assert_eq!(
            extract_shared_url(
                "合成タイトル\nhttps://example.invalid/first と https://example.invalid/second"
            ),
            Some("https://example.invalid/first".to_string())
        );
        assert_eq!(extract_shared_url("URL を含まない共有テキスト"), None);
    }

    #[test]
    fn extract_shared_url_strips_trailing_punctuation() {
        assert_eq!(
            extract_shared_url("「https://example.invalid/novel/003」"),
            Some("https://example.invalid/novel/003".to_string())
        );
        assert_eq!(
            extract_shared_url("（https://example.invalid/novel/004）。"),
            Some("https://example.invalid/novel/004".to_string())
        );
        assert_eq!(
            extract_shared_url("https://example.invalid/novel/005)"),
            Some("https://example.invalid/novel/005".to_string())
        );
    }

    #[test]
    fn extract_shared_url_from_query_decodes_percent_and_plus() {
        let query = "?share_text=%E5%90%88%E6%88%90%E3%82%BF%E3%82%A4%E3%83%88%E3%83%AB%0Ahttps%3A%2F%2Fexample.invalid%2Fnovel%2F006%E3%80%8D";
        assert_eq!(
            extract_shared_url_from_query(query),
            Some("https://example.invalid/novel/006".to_string())
        );
        assert_eq!(
            extract_shared_url_from_query(
                "share_text=title+text%0Ahttps%3A%2F%2Fexample.invalid%2Fnovel%2F007"
            ),
            Some("https://example.invalid/novel/007".to_string())
        );
        assert!(query_has_share_parameter(query));
    }

    #[test]
    fn extract_shared_url_from_query_prefers_url_parameter_and_supports_fallbacks() {
        assert_eq!(
            extract_shared_url_from_query(
                "?share_text=title%0Ahttps%3A%2F%2Fexample.invalid%2Ffrom-text&share_url=https%3A%2F%2Fexample.invalid%2Ffrom-url"
            ),
            Some("https://example.invalid/from-url".to_string())
        );
        assert_eq!(
            extract_shared_url_from_query(
                "?text=title%0Ahttps%3A%2F%2Fexample.invalid%2Ffallback-text&url=https%3A%2F%2Fexample.invalid%2Ffallback-url"
            ),
            Some("https://example.invalid/fallback-url".to_string())
        );
        assert_eq!(
            extract_shared_url_from_query(
                "?text=title%0Ahttps%3A%2F%2Fexample.invalid%2Ffallback-text"
            ),
            Some("https://example.invalid/fallback-text".to_string())
        );
        assert_eq!(extract_shared_url_from_query("?foo=bar"), None);
        assert!(!query_has_share_parameter("?foo=bar"));
    }

    #[test]
    fn shared_url_validation_rejects_bad_schemes_and_private_hosts() {
        assert_eq!(
            validate_shared_url_candidate("https://example.invalid/novel/008"),
            Ok("https://example.invalid/novel/008".to_string())
        );
        assert!(validate_shared_url_candidate("http://example.invalid/novel").is_err());
        assert!(validate_shared_url_candidate("ftp://example.invalid/novel").is_err());
        assert!(validate_shared_url_candidate("javascript:alert(1)").is_err());
        assert!(validate_shared_url_candidate("https://127.0.0.1/novel").is_err());
        assert!(validate_shared_url_candidate("https://localhost/novel").is_err());
        assert!(validate_shared_url_candidate("URL を含まない共有テキスト").is_err());
    }

    #[test]
    fn share_text_without_url_is_detected_as_share_payload() {
        let query = "?share_text=%E5%90%88%E6%88%90%E3%83%86%E3%82%AD%E3%82%B9%E3%83%88";
        assert!(query_has_share_parameter(query));
        assert_eq!(extract_shared_url_from_query(query), None);
    }
}
