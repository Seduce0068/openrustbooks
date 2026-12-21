//! Synchronous Web novel session with local HTML sources and shelf integration.

use crate::shelf::Shelf;
use crate::web_novel::url::{NovelUrlError, resolve_public_novel_url};
use openrustbooks_core::web_novel::{
    ExtractedNovelToc, FetchDecision, FetchedWebNovel, HostRateLimiter, MAX_CHAPTERS,
    MIN_HOST_INTERVAL_MS, NovelChapter, NovelEpisodeLink, NovelMetadata, PoliteFetchPolicy,
    WebNovelError, WritingDirection, build_epub3_bytes, compute_new_episode_slice,
    extract_episode_content, parse_novel_toc, validate_public_https_url,
};
use openrustbooks_core::{DocumentId, EpubBook};
use std::collections::HashMap;
use std::fmt;

/// Synchronous HTML source consumed by [`WebNovelSession`].
///
/// Production transports can plug an HTTP client here; host tests and offline
/// workflows use [`LocalHtmlNovelSource`] with `https://example.invalid/...`
/// fixtures and never touch the network.
pub trait NovelHtmlSource {
    fn fetch_html(&self, url: &str) -> Result<String, WebNovelError>;
}

/// In-memory local HTML fixture source with fail-closed URL validation.
#[derive(Debug, Clone, Default)]
pub struct LocalHtmlNovelSource {
    pages: HashMap<String, String>,
}

impl LocalHtmlNovelSource {
    pub fn new() -> Self {
        Self::default()
    }

    /// Insert a fixture page keyed by a validated public HTTPS URL.
    pub fn insert(&mut self, raw_url: &str, html: impl Into<String>) -> Result<(), NovelUrlError> {
        let normalized = resolve_public_novel_url(raw_url)?;
        self.pages.insert(normalized, html.into());
        Ok(())
    }

    pub fn len(&self) -> usize {
        self.pages.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pages.is_empty()
    }
}

impl NovelHtmlSource for LocalHtmlNovelSource {
    fn fetch_html(&self, url: &str) -> Result<String, WebNovelError> {
        let validated = validate_public_https_url(url)?;
        let key = validated.to_string();
        self.pages
            .get(&key)
            .cloned()
            .ok_or_else(|| WebNovelError::Network(format!("local fixture not found: {key}")))
    }
}

/// Errors surfaced by the Web novel session before mutating the shelf.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WebNovelSessionError {
    Url(NovelUrlError),
    Core(WebNovelError),
    AlreadyRegistered(String),
    NotRegistered(String),
    ExistingEpubMismatch { expected: usize, actual: usize },
    Store(String),
}

impl fmt::Display for WebNovelSessionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Url(error) => write!(f, "{error}"),
            Self::Core(error) => write!(f, "{error}"),
            Self::AlreadyRegistered(id) => {
                write!(f, "同じ Web 小説が既に登録されています: {id}")
            }
            Self::NotRegistered(id) => {
                write!(f, "Web 小説が本棚に登録されていません: {id}")
            }
            Self::ExistingEpubMismatch { expected, actual } => write!(
                f,
                "既存 EPUB の章数が一致しません（期待: {expected}, 実際: {actual}）"
            ),
            Self::Store(message) => write!(f, "本棚の更新に失敗しました: {message}"),
        }
    }
}

impl std::error::Error for WebNovelSessionError {}

impl From<NovelUrlError> for WebNovelSessionError {
    fn from(error: NovelUrlError) -> Self {
        Self::Url(error)
    }
}

impl From<WebNovelError> for WebNovelSessionError {
    fn from(error: WebNovelError) -> Self {
        Self::Core(error)
    }
}

/// Result of registering one Web novel EPUB3 on the shelf.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebNovelRegistration {
    pub document_id: DocumentId,
    pub fetched: FetchedWebNovel,
}

/// Result of checking/updating one registered Web novel on the shelf.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebNovelUpdateOutcome {
    pub document_id: DocumentId,
    pub fetched: FetchedWebNovel,
}

/// Stable shelf identity derived from the normalized source URL.
pub fn web_novel_document_id(normalized_url: &str) -> DocumentId {
    DocumentId::from_string(format!("web-novel:{normalized_url}"))
}

struct ParsedSourceIndex {
    url: String,
    toc: ExtractedNovelToc,
    index_html: String,
}

/// Offline-capable registration and diff-update session.
///
/// It reuses the core polite-fetch policy/rate limiter, TOC parser, episode
/// extractor, EPUB3 builder, and new-episode slice calculation. Local fixture
/// reads advance a virtual clock by the policy interval instead of sleeping.
pub struct WebNovelSession<S: NovelHtmlSource> {
    source: S,
    policy: PoliteFetchPolicy,
    limiter: HostRateLimiter,
    max_episodes: usize,
    vertical: bool,
    virtual_now_ms: u64,
}

impl<S: NovelHtmlSource> WebNovelSession<S> {
    pub fn new(source: S) -> Self {
        Self::with_options(source, 50, false)
    }

    pub fn with_options(source: S, max_episodes: usize, vertical: bool) -> Self {
        let max_episodes = max_episodes.clamp(1, MAX_CHAPTERS);
        let request_budget = max_episodes.saturating_add(5);
        let policy = PoliteFetchPolicy::new(MIN_HOST_INTERVAL_MS, request_budget, true);
        let limiter = HostRateLimiter::new(policy.clone());
        Self {
            source,
            policy,
            limiter,
            max_episodes,
            vertical,
            virtual_now_ms: 0,
        }
    }

    pub fn source(&self) -> &S {
        &self.source
    }

    pub fn source_mut(&mut self) -> &mut S {
        &mut self.source
    }

    pub fn max_episodes(&self) -> usize {
        self.max_episodes
    }

    fn ensure_polite_request(&mut self, host: &str) -> Result<(), WebNovelSessionError> {
        let interval_ms = self.policy.min_interval_ms.max(MIN_HOST_INTERVAL_MS);
        self.virtual_now_ms = self.virtual_now_ms.saturating_add(interval_ms);
        match self.limiter.check(host, self.virtual_now_ms) {
            FetchDecision::Allow => {
                self.limiter.record_request(host, self.virtual_now_ms);
                Ok(())
            }
            FetchDecision::DisabledByPolicy => Err(WebNovelSessionError::Core(
                WebNovelError::Network("polite fetch policy is disabled".to_string()),
            )),
            FetchDecision::DeniedHost => Err(WebNovelError::DeniedHost.into()),
            FetchDecision::SessionLimitReached => Err(WebNovelError::SessionLimitReached.into()),
            FetchDecision::CircuitOpen { retry_after_ms } => {
                Err(WebNovelError::CircuitOpen { retry_after_ms }.into())
            }
            FetchDecision::RateLimited { wait_ms } => {
                Err(WebNovelError::RateLimited { wait_ms }.into())
            }
        }
    }

    fn fetch_html(&mut self, url: &str) -> Result<String, WebNovelSessionError> {
        let validated = validate_public_https_url(url)?;
        let host = validated
            .host_str()
            .ok_or(WebNovelError::InvalidSourceUrl)?
            .to_string();
        self.ensure_polite_request(&host)?;
        self.source
            .fetch_html(validated.as_str())
            .map_err(WebNovelSessionError::Core)
    }

    fn fetch_index(&mut self, raw_url: &str) -> Result<ParsedSourceIndex, WebNovelSessionError> {
        let normalized = resolve_public_novel_url(raw_url)?;
        let validated = validate_public_https_url(&normalized)?;
        let url = validated.as_str().to_string();
        let index_html = self.fetch_html(&url)?;
        let toc = parse_novel_toc(&validated, &index_html);
        Ok(ParsedSourceIndex {
            url,
            toc,
            index_html,
        })
    }

    fn fetch_chapter(
        &mut self,
        episode: &NovelEpisodeLink,
    ) -> Result<NovelChapter, WebNovelSessionError> {
        let episode_url = validate_public_https_url(&episode.url)?;
        let episode_html = self.fetch_html(episode_url.as_str())?;
        Ok(extract_episode_content(&episode_html, &episode.title))
    }

    fn metadata_for(&self, toc: &ExtractedNovelToc, source_url: &str) -> NovelMetadata {
        NovelMetadata {
            title: toc.title.clone(),
            author: toc.author.clone(),
            language: "ja".to_string(),
            identifier: format!("urn:openrustbooks:web-novel:{source_url}"),
            source_url: Some(source_url.to_string()),
            direction: if self.vertical {
                WritingDirection::VerticalRtl
            } else {
                WritingDirection::HorizontalLtr
            },
        }
    }

    /// Build an EPUB3 registration payload from the source without touching the shelf.
    pub fn build_registration(
        &mut self,
        raw_url: &str,
    ) -> Result<FetchedWebNovel, WebNovelSessionError> {
        let index = self.fetch_index(raw_url)?;
        let (chapters, total_available, new_chapters_count, truncated) =
            if index.toc.episodes.is_empty() {
                let single = extract_episode_content(&index.index_html, &index.toc.title);
                if single.body_text.trim().is_empty() {
                    return Err(WebNovelError::ParseFailed.into());
                }
                (vec![single], 1, 1, false)
            } else {
                let total_available = index.toc.episodes.len();
                let (_, fetch_count, truncated) =
                    compute_new_episode_slice(total_available, 0, self.max_episodes);
                let mut chapters = Vec::with_capacity(fetch_count);
                for episode in index.toc.episodes.iter().take(fetch_count) {
                    chapters.push(self.fetch_chapter(episode)?);
                }
                let count = chapters.len();
                (chapters, total_available, count, truncated)
            };
        let metadata = self.metadata_for(&index.toc, &index.url);
        let epub_bytes = build_epub3_bytes(&metadata, &chapters)?;
        Ok(FetchedWebNovel {
            title: index.toc.title,
            author: index.toc.author,
            source_url: index.url,
            chapter_count: chapters.len(),
            total_available_chapters: total_available,
            new_chapters_count,
            has_updates: true,
            truncated,
            epub_bytes,
        })
    }

    /// Build an incremental EPUB3 payload by appending only newly detected episodes.
    pub fn build_update(
        &mut self,
        raw_url: &str,
        existing_chapters: usize,
        existing_epub_bytes: &[u8],
    ) -> Result<FetchedWebNovel, WebNovelSessionError> {
        let index = self.fetch_index(raw_url)?;
        if index.toc.episodes.is_empty() {
            if existing_chapters >= 1 {
                return Ok(FetchedWebNovel {
                    title: index.toc.title,
                    author: index.toc.author,
                    source_url: index.url,
                    chapter_count: existing_chapters,
                    total_available_chapters: 1,
                    new_chapters_count: 0,
                    has_updates: false,
                    truncated: false,
                    epub_bytes: Vec::new(),
                });
            }
            let single = extract_episode_content(&index.index_html, &index.toc.title);
            if single.body_text.trim().is_empty() {
                return Err(WebNovelError::ParseFailed.into());
            }
            let metadata = self.metadata_for(&index.toc, &index.url);
            let epub_bytes = build_epub3_bytes(&metadata, std::slice::from_ref(&single))?;
            return Ok(FetchedWebNovel {
                title: index.toc.title,
                author: index.toc.author,
                source_url: index.url,
                chapter_count: 1,
                total_available_chapters: 1,
                new_chapters_count: 1,
                has_updates: true,
                truncated: false,
                epub_bytes,
            });
        }

        let total_available = index.toc.episodes.len();
        let (new_total, fetch_count, truncated) =
            compute_new_episode_slice(total_available, existing_chapters, self.max_episodes);
        if new_total == 0 {
            return Ok(FetchedWebNovel {
                title: index.toc.title,
                author: index.toc.author,
                source_url: index.url,
                chapter_count: existing_chapters,
                total_available_chapters: total_available,
                new_chapters_count: 0,
                has_updates: false,
                truncated: false,
                epub_bytes: Vec::new(),
            });
        }

        let mut chapters = extract_existing_chapters(existing_epub_bytes)?;
        if chapters.len() != existing_chapters {
            return Err(WebNovelSessionError::ExistingEpubMismatch {
                expected: existing_chapters,
                actual: chapters.len(),
            });
        }
        for episode in index
            .toc
            .episodes
            .iter()
            .skip(existing_chapters)
            .take(fetch_count)
        {
            chapters.push(self.fetch_chapter(episode)?);
        }
        if chapters.len() > MAX_CHAPTERS {
            chapters.truncate(MAX_CHAPTERS);
        }
        let metadata = self.metadata_for(&index.toc, &index.url);
        let epub_bytes = build_epub3_bytes(&metadata, &chapters)?;
        let chapter_count = chapters.len();
        Ok(FetchedWebNovel {
            title: index.toc.title,
            author: index.toc.author,
            source_url: index.url,
            chapter_count,
            total_available_chapters: total_available,
            new_chapters_count: fetch_count,
            has_updates: true,
            truncated,
            epub_bytes,
        })
    }

    /// Register a new Web novel EPUB3 on the shelf.
    pub fn register_in_shelf(
        &mut self,
        shelf: &mut Shelf,
        raw_url: &str,
    ) -> Result<WebNovelRegistration, WebNovelSessionError> {
        let normalized = resolve_public_novel_url(raw_url)?;
        let document_id = web_novel_document_id(&normalized);
        if shelf.get(&document_id).is_some() {
            return Err(WebNovelSessionError::AlreadyRegistered(
                document_id.as_str().to_string(),
            ));
        }
        let fetched = self.build_registration(&normalized)?;
        shelf
            .import_epub(document_id.clone(), &fetched.epub_bytes)
            .map_err(|error| WebNovelSessionError::Store(error.to_string()))?;
        Ok(WebNovelRegistration {
            document_id,
            fetched,
        })
    }

    /// Append new episodes to an already registered shelf entry.
    pub fn update_in_shelf(
        &mut self,
        shelf: &mut Shelf,
        raw_url: &str,
    ) -> Result<WebNovelUpdateOutcome, WebNovelSessionError> {
        let normalized = resolve_public_novel_url(raw_url)?;
        let document_id = web_novel_document_id(&normalized);
        let (existing_chapters, existing_epub_bytes) = {
            let book = shelf.get(&document_id).ok_or_else(|| {
                WebNovelSessionError::NotRegistered(document_id.as_str().to_string())
            })?;
            let epub_bytes = shelf
                .epub_bytes(&document_id)
                .map_err(|error| WebNovelSessionError::Store(error.to_string()))?
                .to_vec();
            (book.chapter_count, epub_bytes)
        };
        let fetched = self.build_update(&normalized, existing_chapters, &existing_epub_bytes)?;
        if fetched.has_updates {
            shelf
                .replace_epub(document_id.clone(), &fetched.epub_bytes)
                .map_err(|error| WebNovelSessionError::Store(error.to_string()))?;
        }
        Ok(WebNovelUpdateOutcome {
            document_id,
            fetched,
        })
    }
}

fn extract_existing_chapters(epub_bytes: &[u8]) -> Result<Vec<NovelChapter>, WebNovelSessionError> {
    let book = EpubBook::open(epub_bytes)
        .map_err(|error| WebNovelSessionError::Store(error.to_string()))?;
    let count = book.chapters().len();
    let mut chapters = Vec::with_capacity(count);
    for index in 0..count {
        let title = book
            .chapter_title(index)
            .map_err(|error| WebNovelSessionError::Store(error.to_string()))?
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| format!("第{}話", index + 1));
        let full_text = book
            .chapter_text(index)
            .map_err(|error| WebNovelSessionError::Store(error.to_string()))?;
        chapters.push(NovelChapter {
            body_text: strip_generated_heading(&full_text, &title),
            title,
        });
    }
    Ok(chapters)
}

fn strip_generated_heading(full_text: &str, title: &str) -> String {
    let trimmed = full_text.trim_start_matches(['\r', '\n']);
    if let Some(rest) = trimmed.strip_prefix(title)
        && (rest.is_empty() || rest.starts_with('\r') || rest.starts_with('\n'))
    {
        return rest.trim_start_matches(['\r', '\n']).to_string();
    }
    full_text.to_string()
}
