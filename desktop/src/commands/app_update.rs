//! アプリの手動アップデート確認 Tauri コマンド。
//!
//! GitHub Releases API から最新リリースを取得し、現在のアプリバージョンと
//! semver 比較する。外部由来の URL はリポジトリ配下の HTTPS URL のみ許可する。

use serde::Serialize;
use std::cmp::Ordering;
use std::time::Duration;

const GITHUB_LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/Seduce0068/openrustbooks/releases/latest";
const ALLOWED_RELEASE_URL_PREFIX: &str = "https://github.com/Seduce0068/openrustbooks/";
const APK_ASSET_NAME: &str = "app-universal-release.apk";
const REQUEST_TIMEOUT_SECS: u64 = 10;
const CONNECT_TIMEOUT_SECS: u64 = 5;

const UPDATE_FETCH_FAILED_MESSAGE: &str =
    "アップデート情報の取得に失敗しました。ネットワーク接続を確認して再試行してください。";
const UPDATE_RATE_LIMIT_MESSAGE: &str = "GitHub API の利用制限に達したか、アクセスが拒否されました。しばらくしてから再試行してください。";
const UPDATE_INVALID_RESPONSE_MESSAGE: &str =
    "アップデート情報の形式が不正です。しばらくしてから再試行してください。";

/// `check_app_update` の応答 DTO。
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateCheckResponse {
    pub update_available: bool,
    pub current_version: String,
    pub latest_version: String,
    pub release_url: String,
    pub apk_download_url: Option<String>,
}

/// GitHub API の最新リリース JSON から抽出した値。
#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedRelease {
    tag_name: String,
    html_url: String,
    apk_download_url: Option<String>,
}

/// 不正レスポンスの分類。IPC へは固定文言だけを返す。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReleaseParseError {
    InvalidJson,
    MissingField,
    InvalidUrl,
}

fn is_allowed_release_url(url: &str) -> bool {
    url.strip_prefix(ALLOWED_RELEASE_URL_PREFIX)
        .is_some_and(|rest| !rest.is_empty())
        && !url.chars().any(|ch| ch.is_whitespace() || ch.is_control())
}

fn parse_github_release_response(body: &str) -> Result<ParsedRelease, ReleaseParseError> {
    let value: serde_json::Value =
        serde_json::from_str(body).map_err(|_| ReleaseParseError::InvalidJson)?;
    let tag_name = value
        .get("tag_name")
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or(ReleaseParseError::MissingField)?
        .to_string();
    let html_url = value
        .get("html_url")
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or(ReleaseParseError::MissingField)?
        .to_string();
    if !is_allowed_release_url(&html_url) {
        return Err(ReleaseParseError::InvalidUrl);
    }
    let apk_download_url = match value.get("assets") {
        None => None,
        Some(assets) if assets.is_null() => None,
        Some(assets) => {
            let assets = assets.as_array().ok_or(ReleaseParseError::InvalidJson)?;
            match assets.iter().find(|asset| {
                asset.get("name").and_then(|name| name.as_str()) == Some(APK_ASSET_NAME)
            }) {
                None => None,
                Some(asset) => {
                    let url = asset
                        .get("browser_download_url")
                        .and_then(|url| url.as_str())
                        .map(str::trim)
                        .filter(|url| !url.is_empty())
                        .ok_or(ReleaseParseError::MissingField)?;
                    if !is_allowed_release_url(url) {
                        return Err(ReleaseParseError::InvalidUrl);
                    }
                    Some(url.to_string())
                }
            }
        }
    };
    Ok(ParsedRelease {
        tag_name,
        html_url,
        apk_download_url,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PrereleaseId {
    Numeric(u64),
    Alpha(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Semver {
    major: u64,
    minor: u64,
    patch: u64,
    prerelease: Vec<PrereleaseId>,
}

fn parse_numeric_part(part: &str) -> Option<u64> {
    if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    if part.len() > 1 && part.starts_with('0') {
        return None;
    }
    part.parse::<u64>().ok()
}

fn valid_identifier(identifier: &str) -> bool {
    !identifier.is_empty()
        && identifier
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

fn parse_semver(raw: &str) -> Option<Semver> {
    let trimmed = raw.trim();
    let without_prefix = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    if without_prefix.is_empty() {
        return None;
    }
    let without_build = match without_prefix.split_once('+') {
        Some((core_and_pre, build)) => {
            if build
                .split('.')
                .any(|identifier| !valid_identifier(identifier))
            {
                return None;
            }
            core_and_pre
        }
        None => without_prefix,
    };
    let (core, prerelease_raw) = match without_build.split_once('-') {
        Some((core, prerelease)) => (core, Some(prerelease)),
        None => (without_build, None),
    };
    let mut parts = core.split('.');
    let major = parse_numeric_part(parts.next()?)?;
    let minor = parse_numeric_part(parts.next()?)?;
    let patch = parse_numeric_part(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }
    let prerelease = match prerelease_raw {
        None => Vec::new(),
        Some(prerelease) => {
            let mut identifiers = Vec::new();
            for identifier in prerelease.split('.') {
                if !valid_identifier(identifier) {
                    return None;
                }
                if identifier.bytes().all(|byte| byte.is_ascii_digit()) {
                    let numeric = parse_numeric_part(identifier)?;
                    identifiers.push(PrereleaseId::Numeric(numeric));
                } else {
                    identifiers.push(PrereleaseId::Alpha(identifier.to_string()));
                }
            }
            identifiers
        }
    };
    Some(Semver {
        major,
        minor,
        patch,
        prerelease,
    })
}

impl Semver {
    fn cmp_precedence(&self, other: &Self) -> Ordering {
        self.major
            .cmp(&other.major)
            .then_with(|| self.minor.cmp(&other.minor))
            .then_with(|| self.patch.cmp(&other.patch))
            .then_with(|| compare_prerelease(&self.prerelease, &other.prerelease))
    }
}

fn compare_prerelease(left: &[PrereleaseId], right: &[PrereleaseId]) -> Ordering {
    match (left.is_empty(), right.is_empty()) {
        (true, true) => return Ordering::Equal,
        (true, false) => return Ordering::Greater,
        (false, true) => return Ordering::Less,
        (false, false) => {}
    }
    for (left_id, right_id) in left.iter().zip(right.iter()) {
        let ordering = match (left_id, right_id) {
            (PrereleaseId::Numeric(a), PrereleaseId::Numeric(b)) => a.cmp(b),
            (PrereleaseId::Numeric(_), PrereleaseId::Alpha(_)) => Ordering::Less,
            (PrereleaseId::Alpha(_), PrereleaseId::Numeric(_)) => Ordering::Greater,
            (PrereleaseId::Alpha(a), PrereleaseId::Alpha(b)) => a.as_str().cmp(b.as_str()),
        };
        if ordering != Ordering::Equal {
            return ordering;
        }
    }
    left.len().cmp(&right.len())
}

/// 現在バージョンと最新バージョンを semver 比較し、最新側からの順序を返す。
///
/// `Ordering::Greater` は最新バージョンの方が新しい（更新あり）を意味する。
fn compare_semver_versions(current_version: &str, latest_version: &str) -> Option<Ordering> {
    let current = parse_semver(current_version)?;
    let latest = parse_semver(latest_version)?;
    Some(latest.cmp_precedence(&current))
}

fn user_agent() -> String {
    format!(
        "openrustbooks/{} (+https://github.com/Seduce0068/openrustbooks)",
        env!("CARGO_PKG_VERSION")
    )
}

/// GitHub Releases の最新リリースを取得し、現在のアプリとの更新有無を返す。
#[tauri::command]
pub async fn check_app_update() -> Result<AppUpdateCheckResponse, String> {
    let client = reqwest::Client::builder()
        .user_agent(user_agent())
        .timeout(Duration::from_secs(REQUEST_TIMEOUT_SECS))
        .connect_timeout(Duration::from_secs(CONNECT_TIMEOUT_SECS))
        .redirect(reqwest::redirect::Policy::limited(3))
        .build()
        .map_err(|_| UPDATE_FETCH_FAILED_MESSAGE.to_string())?;
    let response = client
        .get(GITHUB_LATEST_RELEASE_URL)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
        .map_err(|_| UPDATE_FETCH_FAILED_MESSAGE.to_string())?;
    let status = response.status();
    if status == reqwest::StatusCode::TOO_MANY_REQUESTS || status == reqwest::StatusCode::FORBIDDEN
    {
        return Err(UPDATE_RATE_LIMIT_MESSAGE.to_string());
    }
    if !status.is_success() {
        return Err(format!(
            "アップデート情報を取得できませんでした（HTTP {}）。しばらくしてから再試行してください。",
            status.as_u16()
        ));
    }
    let body = response
        .text()
        .await
        .map_err(|_| UPDATE_FETCH_FAILED_MESSAGE.to_string())?;
    let parsed = parse_github_release_response(&body)
        .map_err(|_| UPDATE_INVALID_RESPONSE_MESSAGE.to_string())?;
    let ordering = compare_semver_versions(env!("CARGO_PKG_VERSION"), &parsed.tag_name)
        .ok_or_else(|| UPDATE_INVALID_RESPONSE_MESSAGE.to_string())?;
    Ok(AppUpdateCheckResponse {
        update_available: ordering == Ordering::Greater,
        current_version: env!("CARGO_PKG_VERSION").to_string(),
        latest_version: parsed.tag_name,
        release_url: parsed.html_url,
        apk_download_url: parsed.apk_download_url,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const RELEASE_TAG_URL: &str = "https://github.com/Seduce0068/openrustbooks/releases/tag/v0.5.0";
    const RELEASE_APK_URL: &str = "https://github.com/Seduce0068/openrustbooks/releases/download/v0.5.0/app-universal-release.apk";

    #[test]
    fn parse_release_json_extracts_tag_urls_and_optional_apk() {
        let body = r#"{
            "tag_name": "v0.5.0",
            "html_url": "https://github.com/Seduce0068/openrustbooks/releases/tag/v0.5.0",
            "assets": [
                {"name": "checksums.txt", "browser_download_url": "https://github.com/Seduce0068/openrustbooks/releases/download/v0.5.0/checksums.txt"},
                {"name": "app-universal-release.apk", "browser_download_url": "https://github.com/Seduce0068/openrustbooks/releases/download/v0.5.0/app-universal-release.apk"}
            ]
        }"#;
        let parsed = parse_github_release_response(body).unwrap();
        assert_eq!(parsed.tag_name, "v0.5.0");
        assert_eq!(parsed.html_url, RELEASE_TAG_URL);
        assert_eq!(parsed.apk_download_url.as_deref(), Some(RELEASE_APK_URL));

        let without_apk = r#"{
            "tag_name": "v0.5.0",
            "html_url": "https://github.com/Seduce0068/openrustbooks/releases/tag/v0.5.0",
            "assets": [{"name": "notes.txt", "browser_download_url": "https://github.com/Seduce0068/openrustbooks/releases/download/v0.5.0/notes.txt"}]
        }"#;
        let parsed = parse_github_release_response(without_apk).unwrap();
        assert_eq!(parsed.apk_download_url, None);

        let without_assets = r#"{
            "tag_name": "v0.5.0",
            "html_url": "https://github.com/Seduce0068/openrustbooks/releases/tag/v0.5.0"
        }"#;
        assert_eq!(
            parse_github_release_response(without_assets)
                .unwrap()
                .apk_download_url,
            None
        );
    }

    #[test]
    fn parse_release_json_fails_closed_on_invalid_payloads() {
        assert_eq!(
            parse_github_release_response("not json"),
            Err(ReleaseParseError::InvalidJson)
        );
        assert_eq!(
            parse_github_release_response(
                r#"{"html_url":"https://github.com/Seduce0068/openrustbooks/releases/tag/v1"}"#
            ),
            Err(ReleaseParseError::MissingField)
        );
        assert_eq!(
            parse_github_release_response(
                r#"{"tag_name":"v0.5.0","html_url":"https://evil.example/releases/tag/v0.5.0"}"#
            ),
            Err(ReleaseParseError::InvalidUrl)
        );
        assert_eq!(
            parse_github_release_response(
                r#"{"tag_name":"v0.5.0","html_url":"https://github.com/Seduce0068/openrustbooks/releases/tag/v0.5.0","assets":[{"name":"app-universal-release.apk","browser_download_url":"javascript:alert(1)"}]}"#
            ),
            Err(ReleaseParseError::InvalidUrl)
        );
        assert_eq!(
            parse_github_release_response(
                r#"{"tag_name":"v0.5.0","html_url":"https://github.com/Seduce0068/openrustbooks/releases/tag/v0.5.0","assets":"broken"}"#
            ),
            Err(ReleaseParseError::InvalidJson)
        );
    }

    #[test]
    fn semver_comparison_handles_prefixes_and_prereleases() {
        assert_eq!(
            compare_semver_versions("0.4.2", "v0.4.2"),
            Some(Ordering::Equal)
        );
        assert_eq!(
            compare_semver_versions("0.4.2", "v0.5.0"),
            Some(Ordering::Greater)
        );
        assert_eq!(
            compare_semver_versions("0.5.0", "v0.4.2"),
            Some(Ordering::Less)
        );
        assert_eq!(
            compare_semver_versions("0.4.2", "v0.4.10"),
            Some(Ordering::Greater)
        );
        assert_eq!(
            compare_semver_versions("0.5.0", "v0.5.0-rc.1"),
            Some(Ordering::Less)
        );
        assert_eq!(
            compare_semver_versions("0.5.0-rc.1", "v0.5.0"),
            Some(Ordering::Greater)
        );
        assert_eq!(
            compare_semver_versions("0.5.0-alpha.2", "v0.5.0-alpha.10"),
            Some(Ordering::Greater)
        );
        assert_eq!(
            compare_semver_versions("0.5.0-alpha", "v0.5.0-alpha.1"),
            Some(Ordering::Greater)
        );
        assert_eq!(compare_semver_versions("0.4.2", "not-a-version"), None);
        assert_eq!(compare_semver_versions("0.4.2", "v1.2.3.4"), None);
    }

    #[test]
    fn release_urls_are_restricted_to_repository_prefix() {
        assert!(is_allowed_release_url(RELEASE_TAG_URL));
        assert!(is_allowed_release_url(RELEASE_APK_URL));
        assert!(!is_allowed_release_url(
            "https://github.com/Seduce0068/openrustbooks"
        ));
        assert!(!is_allowed_release_url(
            "https://github.com/Seduce0068/openrustbooks/releases\njavascript:alert(1)"
        ));
        assert!(!is_allowed_release_url(
            "https://github.com/Seduce0068/openrustbooks-other/releases"
        ));
    }
}
