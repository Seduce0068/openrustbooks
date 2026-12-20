//! Web novel URL extraction and fail-closed validation for shared/input text.

use openrustbooks_core::web_novel::{WebNovelError, validate_public_https_url};
use std::fmt;

const TRAILING_URL_PUNCTUATION: &[char] = &[
    '」', '』', '）', ')', '】', '］', '〕', '》', '。', '、', '，', ',', '.', ';', ':', '!', '?',
    '！', '？', '"', '\'', '>', ']', '}',
];

/// URL intake errors for shared text and manual input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NovelUrlError {
    EmptyInput,
    NoHttpUrl,
    Rejected(WebNovelError),
}

impl fmt::Display for NovelUrlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyInput => write!(f, "Web 小説の URL を入力してください"),
            Self::NoHttpUrl => write!(f, "https?:// で始まる URL が見つかりません"),
            Self::Rejected(WebNovelError::DeniedHost) => {
                write!(f, "このサイトは自動取得の対象外（禁止ホスト）です")
            }
            Self::Rejected(WebNovelError::DisallowedAddress) => {
                write!(
                    f,
                    "ローカルまたは非公開ネットワークのアドレスは登録できません"
                )
            }
            Self::Rejected(_) => {
                write!(f, "https:// で始まる正しい公開 URL を入力してください")
            }
        }
    }
}

impl std::error::Error for NovelUrlError {}

/// Extract the first `http(s)://` candidate from arbitrary shared or pasted text.
///
/// Trailing punctuation is stripped and text before the scheme is ignored so a
/// shared title plus URL is accepted without trusting the surrounding text.
pub fn extract_http_url_candidate(text: &str) -> Option<&str> {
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
        Some(candidate)
    }
}

/// Resolve shared/input text into a normalized, validated public HTTPS URL.
///
/// Extraction is only a candidate selector; [`validate_public_https_url`] is the
/// fail-closed authority for HTTPS-only, SSRF, and denied-host rejection.
pub fn resolve_public_novel_url(raw: &str) -> Result<String, NovelUrlError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(NovelUrlError::EmptyInput);
    }
    let candidate = extract_http_url_candidate(trimmed).ok_or(NovelUrlError::NoHttpUrl)?;
    validate_public_https_url(candidate)
        .map(|url| url.to_string())
        .map_err(NovelUrlError::Rejected)
}

/// Validate a manual URL input with the same extraction and public-HTTPS rules.
pub fn validate_novel_url_input(raw: &str) -> Result<String, NovelUrlError> {
    resolve_public_novel_url(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_url_from_plain_title_mixed_and_multiple_text() {
        assert_eq!(
            extract_http_url_candidate("https://example.invalid/novel/001"),
            Some("https://example.invalid/novel/001")
        );
        assert_eq!(
            extract_http_url_candidate("合成タイトル\nhttps://example.invalid/novel/002"),
            Some("https://example.invalid/novel/002")
        );
        assert_eq!(
            extract_http_url_candidate(
                "合成タイトル https://example.invalid/first と https://example.invalid/second"
            ),
            Some("https://example.invalid/first")
        );
        assert_eq!(
            extract_http_url_candidate("URL を含まない共有テキスト"),
            None
        );
        assert_eq!(
            extract_http_url_candidate("HTTPS://EXAMPLE.INVALID/novel/003"),
            Some("HTTPS://EXAMPLE.INVALID/novel/003")
        );
    }

    #[test]
    fn strips_trailing_punctuation_and_whitespace() {
        assert_eq!(
            extract_http_url_candidate("「https://example.invalid/novel/003」"),
            Some("https://example.invalid/novel/003")
        );
        assert_eq!(
            extract_http_url_candidate("（https://example.invalid/novel/004）。"),
            Some("https://example.invalid/novel/004")
        );
        assert_eq!(
            extract_http_url_candidate("https://example.invalid/novel/005),"),
            Some("https://example.invalid/novel/005")
        );
        assert_eq!(
            extract_http_url_candidate("https://example.invalid/novel/006 を参照"),
            Some("https://example.invalid/novel/006")
        );
    }

    #[test]
    fn resolves_public_https_and_rejects_bad_schemes_and_hosts_fail_closed() {
        assert_eq!(
            resolve_public_novel_url("合成タイトル\nhttps://example.invalid/novel/008）"),
            Ok("https://example.invalid/novel/008".to_string())
        );
        for invalid in [
            "",
            "   ",
            "URL を含まない共有テキスト",
            "ftp://example.invalid/novel",
            "javascript:alert(1)",
            "file:///tmp/novel.html",
            "http://example.invalid/novel",
            "https://user@example.invalid/novel",
            "https://user:pass@example.invalid/novel",
            "https://127.0.0.1/novel",
            "https://localhost/novel",
            "https://192.168.0.10/novel",
            "https://[::1]/novel",
            "https://novel.pixiv.net/12345",
        ] {
            assert!(
                resolve_public_novel_url(invalid).is_err(),
                "{invalid:?} must be rejected"
            );
        }
    }
}
