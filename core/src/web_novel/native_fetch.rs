//! ネイティブ環境専用のレート制限付き Web 小説フェッチャー（ADR-0371）。

use std::collections::{HashSet, VecDeque};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use url::Url;

use crate::epub::EpubBook;

use super::html::convert_html_ruby_to_aozora;
use super::toc::{extract_toc_pagination_urls, looks_like_toc_page_without_body};
use super::{
    DEFAULT_FETCH_TIMEOUT_SECS, DEFAULT_MAX_EPISODES_PER_SESSION, ExtractedNovelToc, FetchDecision,
    FetchedWebNovel, HostRateLimiter, MAX_CHAPTERS, MAX_REDIRECTS, MAX_RESPONSE_BYTES,
    MIN_HOST_INTERVAL_MS, NovelChapter, NovelMetadata, PoliteFetchPolicy, USER_AGENT,
    WebNovelError, WritingDirection, build_epub3_bytes, compute_new_episode_slice,
    extract_episode_content, extract_text_from_local_html, is_disallowed_ip, parse_novel_toc,
    validate_public_https_url,
};

/// HTTP GET の抽象レスポンス。
#[derive(Debug, Clone)]
pub struct HttpFetchResponse {
    pub status: u16,
    pub body: String,
    pub retry_after_secs: Option<u64>,
    pub location: Option<String>,
}

/// 外部通信とオフラインモックを切り替える HTTP クライアント抽象。
#[async_trait]
pub trait WebNovelHttpClient: Send + Sync {
    async fn get(&self, url: &Url) -> Result<HttpFetchResponse, WebNovelError>;
}

/// 本番用 `reqwest` ベースの fail-closed HTTP クライアント。
pub struct ReqwestWebNovelClient {
    client: reqwest::Client,
}

impl ReqwestWebNovelClient {
    pub fn new() -> Result<Self, WebNovelError> {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(DEFAULT_FETCH_TIMEOUT_SECS))
            .user_agent(USER_AGENT)
            .build()
            .map_err(|e| WebNovelError::Network(e.to_string()))?;
        Ok(Self { client })
    }
}

#[async_trait]
impl WebNovelHttpClient for ReqwestWebNovelClient {
    async fn get(&self, url: &Url) -> Result<HttpFetchResponse, WebNovelError> {
        let host = url.host_str().ok_or(WebNovelError::InvalidSourceUrl)?;
        let port = url.port_or_known_default().unwrap_or(443);

        // DNS 解決先 IP に対しても SSRF 検査を適用する（fail-closed）。
        let resolved = tokio::net::lookup_host((host, port))
            .await
            .map_err(|e| WebNovelError::Network(e.to_string()))?;
        let mut saw_any = false;
        for addr in resolved {
            saw_any = true;
            if is_disallowed_ip(addr.ip()) {
                return Err(WebNovelError::DisallowedAddress);
            }
        }
        if !saw_any {
            return Err(WebNovelError::DisallowedAddress);
        }

        let mut response = self
            .client
            .get(url.clone())
            .send()
            .await
            .map_err(|e| WebNovelError::Network(e.to_string()))?;

        let status = response.status().as_u16();
        let retry_after_secs = response
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok());
        let location = response
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);

        if let Some(content_len) = response.content_length()
            && content_len > MAX_RESPONSE_BYTES as u64
        {
            return Err(WebNovelError::ResponseTooLarge);
        }

        let mut buf = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|e| WebNovelError::Network(e.to_string()))?
        {
            if buf.len().saturating_add(chunk.len()) > MAX_RESPONSE_BYTES {
                return Err(WebNovelError::ResponseTooLarge);
            }
            buf.extend_from_slice(&chunk);
        }

        let body = String::from_utf8_lossy(&buf).into_owned();
        Ok(HttpFetchResponse {
            status,
            body,
            retry_after_secs,
            location,
        })
    }
}

fn current_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

struct PoliteSession<'a, C: WebNovelHttpClient> {
    client: &'a C,
    limiter: HostRateLimiter,
    enforce_sleep: bool,
    virtual_now_ms: u64,
    total_waited_ms: u64,
}

impl<'a, C: WebNovelHttpClient> PoliteSession<'a, C> {
    fn new(client: &'a C, max_requests: usize, enforce_sleep: bool) -> Self {
        let policy = PoliteFetchPolicy::new(MIN_HOST_INTERVAL_MS, max_requests, true);
        Self {
            client,
            limiter: HostRateLimiter::new(policy),
            enforce_sleep,
            virtual_now_ms: if enforce_sleep {
                current_epoch_ms()
            } else {
                10_000
            },
            total_waited_ms: 0,
        }
    }

    fn now_ms(&self) -> u64 {
        if self.enforce_sleep {
            current_epoch_ms()
        } else {
            self.virtual_now_ms
        }
    }

    fn remaining_requests(&self) -> usize {
        self.limiter.remaining_session_requests()
    }

    async fn fetch_html(&mut self, initial_url: &Url) -> Result<(Url, String), WebNovelError> {
        let mut current = validate_public_https_url(initial_url.as_str())?;

        for redirect_step in 0..=MAX_REDIRECTS {
            let host = current
                .host_str()
                .ok_or(WebNovelError::InvalidSourceUrl)?
                .to_string();

            let mut now = self.now_ms();
            match self.limiter.check(&host, now) {
                FetchDecision::Allow => {}
                FetchDecision::RateLimited { wait_ms } => {
                    self.total_waited_ms = self.total_waited_ms.saturating_add(wait_ms);
                    if self.enforce_sleep {
                        tokio::time::sleep(Duration::from_millis(wait_ms)).await;
                        now = current_epoch_ms();
                    } else {
                        self.virtual_now_ms = self.virtual_now_ms.saturating_add(wait_ms);
                        now = self.virtual_now_ms;
                    }
                }
                FetchDecision::DisabledByPolicy => {
                    return Err(WebNovelError::DeniedHost);
                }
                FetchDecision::DeniedHost => {
                    return Err(WebNovelError::DeniedHost);
                }
                FetchDecision::SessionLimitReached => {
                    return Err(WebNovelError::SessionLimitReached);
                }
                FetchDecision::CircuitOpen { retry_after_ms } => {
                    return Err(WebNovelError::CircuitOpen { retry_after_ms });
                }
            }

            self.limiter.record_request(&host, now);
            let resp = self.client.get(&current).await?;
            self.limiter
                .record_response_status(&host, resp.status, now, resp.retry_after_secs);

            if matches!(resp.status, 301 | 302 | 303 | 307 | 308) {
                if redirect_step == MAX_REDIRECTS {
                    return Err(WebNovelError::TooManyRedirects);
                }
                let Some(location) = resp.location.as_deref() else {
                    return Err(WebNovelError::HttpStatus(resp.status));
                };
                let next = current
                    .join(location.trim())
                    .map_err(|_| WebNovelError::InvalidSourceUrl)?;
                current = validate_public_https_url(next.as_str())?;
                continue;
            }

            if !(200..300).contains(&resp.status) {
                if let FetchDecision::CircuitOpen { retry_after_ms } =
                    self.limiter.check(&host, now)
                {
                    return Err(WebNovelError::CircuitOpen { retry_after_ms });
                }
                return Err(WebNovelError::HttpStatus(resp.status));
            }

            return Ok((current, resp.body));
        }

        Err(WebNovelError::TooManyRedirects)
    }
}

fn extract_chapters_from_existing_epub(epub_bytes: &[u8]) -> Option<Vec<NovelChapter>> {
    let book = EpubBook::open(epub_bytes).ok()?;
    let count = book.chapters().len();
    if count == 0 {
        return None;
    }
    let mut chapters = Vec::with_capacity(count);
    for idx in 0..count {
        let title = book
            .chapter_title(idx)
            .ok()
            .flatten()
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| format!("第{}話", idx + 1));
        let body_text = match book.chapter_html(idx) {
            Ok(html) => extract_text_from_local_html(&convert_html_ruby_to_aozora(&html)),
            Err(_) => book.chapter_text(idx).unwrap_or_default(),
        };
        chapters.push(NovelChapter { title, body_text });
    }
    Some(chapters)
}

async fn collect_toc_with_pagination<C: WebNovelHttpClient>(
    session: &mut PoliteSession<'_, C>,
    resolved_url: &Url,
    index_html: &str,
    max_ep: usize,
    target_episodes: usize,
) -> Result<(ExtractedNovelToc, bool), WebNovelError> {
    let mut toc = parse_novel_toc(resolved_url, index_html);
    let mut seen_episode_urls: HashSet<String> =
        toc.episodes.iter().map(|ep| ep.url.clone()).collect();
    let mut visited_pages: HashSet<String> = HashSet::from([resolved_url.to_string()]);
    let mut pending: VecDeque<Url> = extract_toc_pagination_urls(resolved_url, index_html).into();
    let mut has_more_pages = false;

    while toc.episodes.len() < target_episodes {
        let next_page = loop {
            let Some(candidate) = pending.pop_front() else {
                break None;
            };
            if visited_pages.insert(candidate.to_string()) {
                break Some(candidate);
            }
        };
        let Some(page_url) = next_page else {
            break;
        };
        // 話本文取得用の予算を必ず残し、目次ページ取得はその範囲内に収める。
        if session.remaining_requests() <= max_ep {
            has_more_pages = true;
            break;
        }
        let (page_resolved, page_html) = match session.fetch_html(&page_url).await {
            Ok(value) => value,
            Err(WebNovelError::SessionLimitReached) => {
                has_more_pages = true;
                break;
            }
            Err(error) => return Err(error),
        };
        let page_toc = parse_novel_toc(&page_resolved, &page_html);
        for episode in page_toc.episodes {
            if seen_episode_urls.insert(episode.url.clone()) {
                toc.episodes.push(episode);
            }
        }
        for next_page in extract_toc_pagination_urls(&page_resolved, &page_html) {
            let key = next_page.to_string();
            if !visited_pages.contains(&key) && !pending.iter().any(|url| url.as_str() == key) {
                pending.push_back(next_page);
            }
        }
    }

    if toc.episodes.len() >= target_episodes && !pending.is_empty() {
        has_more_pages = true;
    }
    Ok((toc, has_more_pages))
}

/// URL から Web 小説を取得し、EPUB3 を生成する（本番用）。
pub async fn fetch_web_novel_from_url(
    url: &str,
    vertical: bool,
    max_episodes: Option<usize>,
) -> Result<FetchedWebNovel, WebNovelError> {
    let client = ReqwestWebNovelClient::new()?;
    fetch_web_novel_with_client(&client, url, vertical, max_episodes, true).await
}

/// 登録済み Web 小説の新着話を確認し、新着があれば追記した最新 EPUB3 を生成する（本番用）。
pub async fn check_web_novel_updates(
    source_url: &str,
    existing_chapters: usize,
    existing_epub_bytes: Option<&[u8]>,
    vertical: bool,
    max_episodes: Option<usize>,
) -> Result<FetchedWebNovel, WebNovelError> {
    let client = ReqwestWebNovelClient::new()?;
    check_web_novel_updates_with_client(
        &client,
        source_url,
        existing_chapters,
        existing_epub_bytes,
        vertical,
        max_episodes,
        true,
    )
    .await
}

/// 任意の `WebNovelHttpClient` を用いて Web 小説を取得・EPUB3 化する（テスト可能）。
pub async fn fetch_web_novel_with_client<C: WebNovelHttpClient>(
    client: &C,
    url: &str,
    vertical: bool,
    max_episodes: Option<usize>,
    enforce_sleep: bool,
) -> Result<FetchedWebNovel, WebNovelError> {
    let validated = validate_public_https_url(url)?;
    let max_ep = max_episodes
        .unwrap_or(DEFAULT_MAX_EPISODES_PER_SESSION)
        .clamp(1, MAX_CHAPTERS);
    // 目次 + 最大話数 + リダイレクト余裕分をセッション上限に設定する。
    let session_budget = max_ep.saturating_add(MAX_REDIRECTS).saturating_add(2);
    let mut session = PoliteSession::new(client, session_budget, enforce_sleep);

    let (resolved_url, index_html) = session.fetch_html(&validated).await?;
    let (toc, has_more_toc_pages) =
        collect_toc_with_pagination(&mut session, &resolved_url, &index_html, max_ep, max_ep)
            .await?;

    let direction = if vertical {
        WritingDirection::VerticalRtl
    } else {
        WritingDirection::HorizontalLtr
    };

    let mut chapters = Vec::new();
    let total_available;
    let truncated;

    if toc.episodes.is_empty() {
        if looks_like_toc_page_without_body(&index_html) {
            return Err(WebNovelError::ParseFailed);
        }
        // 単一ページ小説（短編・汎用 HTML）のフォールバック抽出。
        let single = extract_episode_content(&index_html, &toc.title);
        if single.body_text.trim().is_empty() {
            return Err(WebNovelError::ParseFailed);
        }
        chapters.push(single);
        total_available = 1;
        truncated = false;
    } else {
        total_available = toc.episodes.len();
        let (_, fetch_count, is_truncated) = compute_new_episode_slice(total_available, 0, max_ep);
        truncated = is_truncated || has_more_toc_pages;
        for ep in toc.episodes.iter().take(fetch_count) {
            let ep_url = validate_public_https_url(&ep.url)?;
            let (_, ep_html) = session.fetch_html(&ep_url).await?;
            let chapter = extract_episode_content(&ep_html, &ep.title);
            chapters.push(chapter);
        }
    }

    let metadata = NovelMetadata {
        title: toc.title.clone(),
        author: toc.author.clone(),
        language: "ja".to_string(),
        identifier: format!("urn:openrustbooks:web-novel:{}", resolved_url),
        source_url: Some(resolved_url.to_string()),
        direction,
    };
    let epub_bytes = build_epub3_bytes(&metadata, &chapters)?;
    let chapter_count = chapters.len();

    Ok(FetchedWebNovel {
        title: toc.title,
        author: toc.author,
        source_url: resolved_url.to_string(),
        chapter_count,
        total_available_chapters: total_available,
        new_chapters_count: chapter_count,
        has_updates: true,
        truncated,
        epub_bytes,
    })
}

/// 任意の `WebNovelHttpClient` を用いて新着話チェック＋差分追記 EPUB3 を生成する（テスト可能）。
pub async fn check_web_novel_updates_with_client<C: WebNovelHttpClient>(
    client: &C,
    source_url: &str,
    existing_chapters: usize,
    existing_epub_bytes: Option<&[u8]>,
    vertical: bool,
    max_episodes: Option<usize>,
    enforce_sleep: bool,
) -> Result<FetchedWebNovel, WebNovelError> {
    let validated = validate_public_https_url(source_url)?;
    let max_ep = max_episodes
        .unwrap_or(DEFAULT_MAX_EPISODES_PER_SESSION)
        .clamp(1, MAX_CHAPTERS);
    let session_budget = max_ep.saturating_add(MAX_REDIRECTS).saturating_add(2);
    let mut session = PoliteSession::new(client, session_budget, enforce_sleep);

    let (resolved_url, index_html) = session.fetch_html(&validated).await?;
    let target_episodes = existing_chapters.saturating_add(max_ep);
    let (toc, has_more_toc_pages) = collect_toc_with_pagination(
        &mut session,
        &resolved_url,
        &index_html,
        max_ep,
        target_episodes,
    )
    .await?;

    if toc.episodes.is_empty() {
        if looks_like_toc_page_without_body(&index_html) {
            return Err(WebNovelError::ParseFailed);
        }
        // 単一ページ作品: 既存章数が 1 以上なら新着なし扱い。
        if existing_chapters >= 1 {
            return Ok(FetchedWebNovel {
                title: toc.title,
                author: toc.author,
                source_url: resolved_url.to_string(),
                chapter_count: existing_chapters,
                total_available_chapters: 1,
                new_chapters_count: 0,
                has_updates: false,
                truncated: has_more_toc_pages,
                epub_bytes: Vec::new(),
            });
        }
        let single = extract_episode_content(&index_html, &toc.title);
        if single.body_text.trim().is_empty() {
            return Err(WebNovelError::ParseFailed);
        }
        let direction = if vertical {
            WritingDirection::VerticalRtl
        } else {
            WritingDirection::HorizontalLtr
        };
        let metadata = NovelMetadata {
            title: toc.title.clone(),
            author: toc.author.clone(),
            language: "ja".to_string(),
            identifier: format!("urn:openrustbooks:web-novel:{}", resolved_url),
            source_url: Some(resolved_url.to_string()),
            direction,
        };
        let epub_bytes = build_epub3_bytes(&metadata, &[single])?;
        return Ok(FetchedWebNovel {
            title: toc.title,
            author: toc.author,
            source_url: resolved_url.to_string(),
            chapter_count: 1,
            total_available_chapters: 1,
            new_chapters_count: 1,
            has_updates: true,
            truncated: false,
            epub_bytes,
        });
    }

    let total_available = toc.episodes.len();
    let (new_total, fetch_count, truncated) =
        compute_new_episode_slice(total_available, existing_chapters, max_ep);

    if new_total == 0 {
        return Ok(FetchedWebNovel {
            title: toc.title,
            author: toc.author,
            source_url: resolved_url.to_string(),
            chapter_count: existing_chapters,
            total_available_chapters: total_available,
            new_chapters_count: 0,
            has_updates: false,
            truncated: has_more_toc_pages,
            epub_bytes: Vec::new(),
        });
    }

    let direction = if vertical {
        WritingDirection::VerticalRtl
    } else {
        WritingDirection::HorizontalLtr
    };

    // 既存 EPUB が利用可能かつ章数が一致する場合は新着分だけ追加取得して追記する。
    let mut chapters = if let Some(existing_bytes) = existing_epub_bytes
        && let Some(parsed_existing) = extract_chapters_from_existing_epub(existing_bytes)
        && parsed_existing.len() == existing_chapters
    {
        let mut merged = parsed_existing;
        for ep in toc
            .episodes
            .iter()
            .skip(existing_chapters)
            .take(fetch_count)
        {
            let ep_url = validate_public_https_url(&ep.url)?;
            let (_, ep_html) = session.fetch_html(&ep_url).await?;
            merged.push(extract_episode_content(&ep_html, &ep.title));
        }
        merged
    } else {
        // 既存 EPUB が未キャッシュの場合は先頭から最大話数まで取得して最新 EPUB3 を構成する。
        let target_total = total_available.min(max_ep);
        // 再構築後の章数が既存章数を下回ると、呼び出し側が chapter_count を巻き戻して
        // 既存章と読書位置を失う。その場合は取得せず新着なしとして返す。
        if existing_chapters > target_total {
            return Ok(FetchedWebNovel {
                title: toc.title,
                author: toc.author,
                source_url: resolved_url.to_string(),
                chapter_count: existing_chapters,
                total_available_chapters: total_available,
                new_chapters_count: 0,
                has_updates: false,
                truncated: true,
                epub_bytes: Vec::new(),
            });
        }
        let mut rebuilt = Vec::with_capacity(target_total);
        for ep in toc.episodes.iter().take(target_total) {
            let ep_url = validate_public_https_url(&ep.url)?;
            let (_, ep_html) = session.fetch_html(&ep_url).await?;
            rebuilt.push(extract_episode_content(&ep_html, &ep.title));
        }
        rebuilt
    };

    if chapters.is_empty() {
        return Err(WebNovelError::EmptyChapters);
    }
    if chapters.len() > MAX_CHAPTERS {
        chapters.truncate(MAX_CHAPTERS);
    }

    let metadata = NovelMetadata {
        title: toc.title.clone(),
        author: toc.author.clone(),
        language: "ja".to_string(),
        identifier: format!("urn:openrustbooks:web-novel:{}", resolved_url),
        source_url: Some(resolved_url.to_string()),
        direction,
    };
    let epub_bytes = build_epub3_bytes(&metadata, &chapters)?;
    let chapter_count = chapters.len();

    Ok(FetchedWebNovel {
        title: toc.title,
        author: toc.author,
        source_url: resolved_url.to_string(),
        chapter_count,
        total_available_chapters: total_available,
        new_chapters_count: fetch_count,
        has_updates: true,
        truncated: truncated || has_more_toc_pages,
        epub_bytes,
    })
}
