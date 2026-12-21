use super::*;
use crate::book::summarize_epub;
use crate::shelf::Shelf;
use openrustbooks_core::EpubBook;
use openrustbooks_core::web_novel::WebNovelError;

const BASE_URL: &str = "https://example.invalid/novel/001/";
const FIRST_EP: &str = "https://example.invalid/novel/001/1";
const SECOND_EP: &str = "https://example.invalid/novel/001/2";
const THIRD_EP: &str = "https://example.invalid/novel/001/3";

fn toc_html(episodes: &[(&str, &str)]) -> String {
    let links = episodes
        .iter()
        .map(|(href, title)| format!("<li><a href=\"{href}\">{title}</a></li>"))
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        r#"<!DOCTYPE html><html><head><title>合成作品</title></head><body>
<h1 class="p-novel__title">合成作品</h1>
<div class="p-novel__author">作者：合成著者</div>
<div class="p-eplist">{links}</div>
</body></html>"#
    )
}

fn episode_html(title: &str, body: &str) -> String {
    format!(
        r#"<!DOCTYPE html><html><body>
<h1 class="p-novel__title">{title}</h1>
<div class="p-novel__body"><p>{body}</p></div>
</body></html>"#
    )
}

fn two_episode_source() -> LocalHtmlNovelSource {
    let mut source = LocalHtmlNovelSource::new();
    source
        .insert(
            BASE_URL,
            toc_html(&[("/novel/001/1", "第一話"), ("/novel/001/2", "第二話")]),
        )
        .expect("base fixture URL");
    source
        .insert(FIRST_EP, episode_html("第一話", "第一話の合成本文です。"))
        .expect("first episode fixture URL");
    source
        .insert(SECOND_EP, episode_html("第二話", "第二話の合成本文です。"))
        .expect("second episode fixture URL");
    source
}

struct CountingSource {
    inner: LocalHtmlNovelSource,
    fetches: std::cell::Cell<usize>,
}

impl CountingSource {
    fn new(inner: LocalHtmlNovelSource) -> Self {
        Self {
            inner,
            fetches: std::cell::Cell::new(0),
        }
    }

    fn fetch_count(&self) -> usize {
        self.fetches.get()
    }
}

impl NovelHtmlSource for CountingSource {
    fn fetch_html(&self, url: &str) -> Result<String, WebNovelError> {
        self.fetches.set(self.fetches.get() + 1);
        self.inner.fetch_html(url)
    }
}

#[test]
fn url_extraction_and_validation_fail_closed() {
    assert_eq!(
        extract_http_url_candidate("合成タイトル\nhttps://example.invalid/novel/009」"),
        Some("https://example.invalid/novel/009")
    );
    assert!(matches!(
        resolve_public_novel_url(""),
        Err(NovelUrlError::EmptyInput)
    ));
    assert!(matches!(
        resolve_public_novel_url("https://localhost/novel"),
        Err(NovelUrlError::Rejected(
            openrustbooks_core::web_novel::WebNovelError::DisallowedAddress
        ))
    ));
}

#[test]
fn registration_builds_epub3_and_registers_shelf_entry() {
    let mut session = WebNovelSession::new(two_episode_source());
    let mut shelf = Shelf::new();
    let registration = session
        .register_in_shelf(&mut shelf, BASE_URL)
        .expect("local fixtures should register");

    assert_eq!(
        registration.document_id.as_str(),
        format!("web-novel:{BASE_URL}")
    );
    assert_eq!(registration.fetched.title, "合成作品");
    assert_eq!(registration.fetched.author, "合成著者");
    assert_eq!(registration.fetched.chapter_count, 2);
    assert_eq!(registration.fetched.total_available_chapters, 2);
    assert_eq!(registration.fetched.new_chapters_count, 2);
    assert!(registration.fetched.has_updates);
    assert!(!registration.fetched.truncated);
    assert!(registration.fetched.epub_bytes.starts_with(b"PK"));

    assert_eq!(shelf.len(), 1);
    let book = shelf.get(&registration.document_id).expect("shelf book");
    assert_eq!(book.display_title(), "合成作品");
    assert_eq!(book.display_authors(), "合成著者");
    assert_eq!(book.chapter_count, 2);
    let summary = summarize_epub(&registration.fetched.epub_bytes).expect("valid EPUB3");
    assert_eq!(summary.title.as_deref(), Some("合成作品"));
    assert_eq!(summary.chapter_count, 2);
    assert_eq!(summary.toc[0].title, "第一話");
    assert_eq!(summary.toc[1].title, "第二話");

    assert!(matches!(
        session.register_in_shelf(&mut shelf, BASE_URL),
        Err(WebNovelSessionError::AlreadyRegistered(_))
    ));
    assert_eq!(shelf.len(), 1);
}

#[test]
fn duplicate_registration_checks_shelf_before_fetching_html() {
    let source = CountingSource::new(two_episode_source());
    let mut session = WebNovelSession::new(source);
    let mut shelf = Shelf::new();
    session
        .register_in_shelf(&mut shelf, BASE_URL)
        .expect("initial registration");
    let fetches_after_first = session.source().fetch_count();
    assert!(fetches_after_first > 0);

    assert!(matches!(
        session.register_in_shelf(&mut shelf, BASE_URL),
        Err(WebNovelSessionError::AlreadyRegistered(_))
    ));
    assert_eq!(session.source().fetch_count(), fetches_after_first);
    assert_eq!(shelf.len(), 1);
}

#[test]
fn registration_respects_max_episodes_and_rejects_invalid_urls() {
    let mut session = WebNovelSession::with_options(two_episode_source(), 1, false);
    let mut shelf = Shelf::new();
    let registration = session
        .register_in_shelf(&mut shelf, BASE_URL)
        .expect("first episode should register");
    assert_eq!(registration.fetched.chapter_count, 1);
    assert_eq!(registration.fetched.total_available_chapters, 2);
    assert_eq!(registration.fetched.new_chapters_count, 1);
    assert!(registration.fetched.truncated);

    let invalid_urls = [
        "ftp://example.invalid/novel/001/",
        "http://example.invalid/novel/001/",
        "https://localhost/novel/001/",
        "https://127.0.0.1/novel/001/",
        "https://user:pass@example.invalid/novel/001/",
        "https://novel.pixiv.net/12345",
        "URL を含まない共有テキスト",
    ];
    for raw in invalid_urls {
        let before = shelf.len();
        assert!(
            session.register_in_shelf(&mut shelf, raw).is_err(),
            "{raw:?} must be rejected"
        );
        assert_eq!(shelf.len(), before);
    }

    let mut empty_source = LocalHtmlNovelSource::new();
    let mut empty_session = WebNovelSession::new(empty_source.clone());
    assert!(
        empty_session
            .register_in_shelf(&mut Shelf::new(), BASE_URL)
            .is_err()
    );
    assert!(matches!(
        empty_source.insert("http://example.invalid/novel/001/", "<html></html>"),
        Err(NovelUrlError::Rejected(_))
    ));
}

#[test]
fn update_appends_only_new_episodes_and_preserves_progress() {
    let mut session = WebNovelSession::new(two_episode_source());
    let mut shelf = Shelf::new();
    let registration = session
        .register_in_shelf(&mut shelf, BASE_URL)
        .expect("initial registration");
    let id = registration.document_id.clone();
    shelf.set_chapter_index(&id, 1).expect("progress update");

    let mut updated_source = LocalHtmlNovelSource::new();
    updated_source
        .insert(
            BASE_URL,
            toc_html(&[
                ("/novel/001/1", "第一話"),
                ("/novel/001/2", "第二話"),
                ("/novel/001/3", "第三話"),
            ]),
        )
        .expect("updated toc");
    // Existing episodes are intentionally absent: update must not refetch them.
    updated_source
        .insert(THIRD_EP, episode_html("第三話", "第三話の合成本文です。"))
        .expect("third episode");
    let mut update_session = WebNovelSession::new(updated_source);
    let outcome = update_session
        .update_in_shelf(&mut shelf, BASE_URL)
        .expect("incremental update");
    assert_eq!(outcome.document_id, id);
    assert!(outcome.fetched.has_updates);
    assert_eq!(outcome.fetched.chapter_count, 3);
    assert_eq!(outcome.fetched.total_available_chapters, 3);
    assert_eq!(outcome.fetched.new_chapters_count, 1);

    let book = shelf.get(&id).expect("updated book");
    assert_eq!(book.chapter_count, 3);
    assert_eq!(book.chapter_index, 1, "progress is preserved");

    let epub = shelf.epub_bytes(&id).expect("updated epub bytes");
    let parsed = EpubBook::open(epub).expect("updated EPUB opens");
    assert_eq!(parsed.chapters().len(), 3);
    let third = parsed.chapter_text(2).expect("third chapter text");
    assert!(third.contains("第三話の合成本文です。"));
    let second = parsed.chapter_text(1).expect("second chapter text");
    assert!(second.contains("第二話の合成本文です。"));
    assert!(!second.contains("第二話の合成本文です。第二話"));

    let no_update = update_session
        .update_in_shelf(&mut shelf, BASE_URL)
        .expect("no update");
    assert!(!no_update.fetched.has_updates);
    assert_eq!(no_update.fetched.new_chapters_count, 0);
    assert_eq!(no_update.fetched.chapter_count, 3);
    assert_eq!(shelf.get(&id).expect("book").chapter_count, 3);
}

#[test]
fn update_rejects_unregistered_or_mismatched_epub_fail_closed() {
    let mut session = WebNovelSession::new(two_episode_source());
    let mut shelf = Shelf::new();
    assert!(matches!(
        session.update_in_shelf(&mut shelf, BASE_URL),
        Err(WebNovelSessionError::NotRegistered(_))
    ));

    let registration = session
        .register_in_shelf(&mut shelf, BASE_URL)
        .expect("register");
    let original_epub = shelf
        .epub_bytes(&registration.document_id)
        .expect("epub bytes")
        .to_vec();
    assert!(matches!(
        session.build_update(BASE_URL, 1, &original_epub),
        Err(WebNovelSessionError::ExistingEpubMismatch {
            expected: 1,
            actual: 2
        })
    ));

    let mut updated_source = LocalHtmlNovelSource::new();
    updated_source
        .insert(
            BASE_URL,
            toc_html(&[
                ("/novel/001/1", "第一話"),
                ("/novel/001/2", "第二話"),
                ("/novel/001/3", "第三話"),
            ]),
        )
        .expect("updated toc");
    updated_source
        .insert(THIRD_EP, episode_html("第三話", "第三話の合成本文です。"))
        .expect("third episode");
    let mut updated_session = WebNovelSession::new(updated_source);
    assert!(
        updated_session
            .build_update(BASE_URL, 2, b"not an epub")
            .is_err()
    );
}
