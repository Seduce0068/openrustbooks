//! Offline/local Web novel registration and incremental update session.
//!
//! URL extraction and HTML parsing reuse `openrustbooks_core::web_novel` so the
//! Android host keeps one fail-closed policy and EPUB3 builder. The session is
//! driven by a synchronous [`NovelHtmlSource`] contract; [`LocalHtmlNovelSource`]
//! serves in-memory fixtures and performs no network access, which keeps host
//! tests deterministic while leaving the transport seam explicit.

mod session;
#[cfg(test)]
mod tests;
mod url;

pub use session::{
    LocalHtmlNovelSource, NovelHtmlSource, WebNovelRegistration, WebNovelSession,
    WebNovelSessionError, WebNovelUpdateOutcome, web_novel_document_id,
};
pub use url::{
    NovelUrlError, extract_http_url_candidate, resolve_public_novel_url, validate_novel_url_input,
};
