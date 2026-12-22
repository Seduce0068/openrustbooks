use url::Url;

use super::toc::{extract_toc_pagination_urls, looks_like_toc_page_without_body};
use super::*;
use crate::epub::EpubBook;

#[test]
fn converts_aozora_ruby_and_escapes_html() {
    let input = "｜吾輩《わがはい》は猫<script>alert(1)</script>である。";
    let html = convert_aozora_ruby_to_html(input);
    assert_eq!(
        html,
        "<ruby>吾輩<rt>わがはい</rt></ruby>は猫&lt;script&gt;alert(1)&lt;/script&gt;である。"
    );
}

#[test]
fn converts_implicit_kanji_ruby() {
    let html = convert_aozora_ruby_to_html("今日は東京《とうきょう》へ行く。");
    assert_eq!(html, "今日は<ruby>東京<rt>とうきょう</rt></ruby>へ行く。");
}

#[test]
fn builds_valid_epub3_readable_by_core() {
    let meta = NovelMetadata {
        title: "テスト短編".to_string(),
        author: "著者名".to_string(),
        language: "ja".to_string(),
        identifier: "urn:uuid:12345678-1234-1234-1234-1234567890ab".to_string(),
        source_url: Some("https://example.org/novel/1".to_string()),
        direction: WritingDirection::VerticalRtl,
    };
    let chapters = vec![
        NovelChapter {
            title: "第一話".to_string(),
            body_text: "｜羅生門《らしょうもん》の下で。\n\n雨が降っていた。".to_string(),
        },
        NovelChapter {
            title: "第二話".to_string(),
            body_text: "続きの本文。".to_string(),
        },
    ];

    let bytes = build_epub3_bytes(&meta, &chapters).expect("EPUB3 generation should succeed");
    let book = EpubBook::open(&bytes).expect("generated EPUB3 should be readable by EpubBook");
    assert_eq!(book.metadata().title.as_deref(), Some("テスト短編"));
    assert_eq!(book.metadata().creators, vec!["著者名".to_string()]);
    assert_eq!(book.chapters().len(), 2);
}

#[test]
fn rejects_invalid_source_url_and_empty_inputs() {
    let meta = NovelMetadata {
        title: "".to_string(),
        author: String::new(),
        language: "ja".to_string(),
        identifier: String::new(),
        source_url: None,
        direction: WritingDirection::HorizontalLtr,
    };
    assert_eq!(
        build_epub3_bytes(&meta, &[]),
        Err(WebNovelError::EmptyTitle)
    );

    let meta_http = NovelMetadata {
        title: "題名".to_string(),
        source_url: Some("http://insecure.example/1".to_string()),
        ..meta
    };
    let ch = [NovelChapter {
        title: "1".to_string(),
        body_text: "text".to_string(),
    }];
    assert_eq!(
        build_epub3_bytes(&meta_http, &ch),
        Err(WebNovelError::InvalidSourceUrl)
    );
}

#[test]
fn polite_rate_limiter_enforces_interval_opt_in_and_circuit_breaker() {
    let mut disabled = HostRateLimiter::new(PoliteFetchPolicy::default());
    assert_eq!(
        disabled.check("example.org", 10_000),
        FetchDecision::DisabledByPolicy
    );
    disabled.mark_episode_fetched("ep-1");
    assert!(disabled.should_skip_episode("ep-1"));

    let policy = PoliteFetchPolicy::new(100, 2, true);
    assert_eq!(policy.min_interval_ms, MIN_HOST_INTERVAL_MS);

    let mut limiter = HostRateLimiter::new(policy);
    assert_eq!(
        limiter.check("www.pixiv.net", 10_000),
        FetchDecision::DeniedHost
    );
    assert_eq!(limiter.check("example.org", 10_000), FetchDecision::Allow);

    limiter.record_request("example.org", 10_000);
    assert_eq!(
        limiter.check("example.org", 11_000),
        FetchDecision::RateLimited { wait_ms: 2_000 }
    );
    assert_eq!(limiter.check("example.org", 13_000), FetchDecision::Allow);

    limiter.record_response_status("example.org", 429, 13_000, Some(60));
    assert_eq!(
        limiter.check("example.org", 20_000),
        FetchDecision::CircuitOpen {
            retry_after_ms: 53_000
        }
    );

    limiter.record_request("example.org", 75_000);
    assert_eq!(
        limiter.check("example.org", 80_000),
        FetchDecision::SessionLimitReached
    );
}

#[test]
fn polite_rate_limiter_clamps_interval_for_deserialized_and_literal_policies() {
    let deserialized: PoliteFetchPolicy = serde_json::from_str(
        r#"{"min_interval_ms":100,"max_episodes_per_session":5,"circuit_breaker_cooldown_ms":1000,"enabled":true}"#,
    )
    .unwrap();
    assert_eq!(deserialized.min_interval_ms, 100);
    let mut limiter = HostRateLimiter::new(deserialized);
    limiter.record_request("example.org", 10_000);
    assert_eq!(
        limiter.check("example.org", 11_000),
        FetchDecision::RateLimited { wait_ms: 2_000 }
    );

    let literal = PoliteFetchPolicy {
        min_interval_ms: 0,
        max_episodes_per_session: 5,
        circuit_breaker_cooldown_ms: 1_000,
        enabled: true,
    };
    let mut limiter = HostRateLimiter::new(literal);
    limiter.record_request("example.org", 10_000);
    assert_eq!(
        limiter.check("example.org", 10_001),
        FetchDecision::RateLimited { wait_ms: 2_999 }
    );

    let mut limiter = HostRateLimiter::new(PoliteFetchPolicy {
        min_interval_ms: 0,
        max_episodes_per_session: 5,
        circuit_breaker_cooldown_ms: 1_000,
        enabled: true,
    });
    limiter.record_response_status("example.org", 429, 10_000, None);
    assert_eq!(
        limiter.check("example.org", 10_000),
        FetchDecision::CircuitOpen {
            retry_after_ms: 3_000
        }
    );
}

#[test]
fn splits_japanese_markdown_and_prologue_headings() {
    let body = "　プロローグ\nはじめの文。\n\n第一章 出会い\n章の本文。\n\n## 第二章 別れ\n第二章の本文。\n\nエピローグ\n終わりの文。";
    let chapters = split_novel_chapters(body, "短編集");
    assert_eq!(chapters.len(), 4);
    assert_eq!(chapters[0].title, "プロローグ");
    assert_eq!(chapters[0].body_text, "はじめの文。");
    assert_eq!(chapters[1].title, "第一章 出会い");
    assert_eq!(chapters[1].body_text, "章の本文。");
    assert_eq!(chapters[2].title, "第二章 別れ");
    assert_eq!(chapters[2].body_text, "第二章の本文。");
    assert_eq!(chapters[3].title, "エピローグ");
    assert_eq!(chapters[3].body_text, "終わりの文。");
}

#[test]
fn split_keeps_preamble_and_handles_single_or_empty_input() {
    let body = "前書き。\n\n第1章\n本文一。";
    let chapters = split_novel_chapters(body, "作品名");
    assert_eq!(chapters.len(), 2);
    assert_eq!(chapters[0].title, "作品名");
    assert_eq!(chapters[0].body_text, "前書き。");
    assert_eq!(chapters[1].title, "第1章");
    assert_eq!(chapters[1].body_text, "本文一。");

    let single = split_novel_chapters("見出しのない本文だけ。", "作品名");
    assert_eq!(single.len(), 1);
    assert_eq!(single[0].title, "作品名");
    assert_eq!(single[0].body_text, "見出しのない本文だけ。");

    assert!(split_novel_chapters("   \n\t", "作品名").is_empty());
}

#[test]
fn split_ignores_empty_markdown_headings_and_keeps_empty_heading_chapter_safe() {
    let body = "##\n#\n## 第一章\n\n### 見出しでない行";
    let chapters = split_novel_chapters(body, "作品名");
    assert_eq!(chapters.len(), 1);
    assert_eq!(chapters[0].title, "第一章");
    assert_eq!(chapters[0].body_text, "### 見出しでない行");
}

#[test]
fn extracts_local_html_text_and_strips_scripts_styles_and_comments() {
    let html = r#"<!DOCTYPE html>
<html><head><title>題</title><style>body { color: red; }</style></head>
<body>
  <h1>第一章</h1>
  <p>本文 &amp; 続き。</p>
  <!-- コメント -->
  <script>alert("xss");</script>
  <p>二行目 &lt;ok&gt; &#12354;</p>
</body></html>"#;
    let text = extract_text_from_local_html(html);
    assert!(!text.contains("alert"));
    assert!(!text.contains("color: red"));
    assert!(!text.contains("コメント"));
    assert!(text.contains("第一章"));
    assert!(text.contains("本文 & 続き。"));
    assert!(text.contains("二行目 <ok> あ"));
}

#[test]
fn extract_html_body_is_fail_closed_for_unclosed_tags() {
    let html = "<body><p>安全</p><script>alert(1)";
    let text = extract_text_from_local_html(html);
    assert_eq!(text, "安全");

    let body_only = extract_text_from_local_html("<p>のみ</p><style>p{}</style>");
    assert_eq!(body_only, "のみ");
}

#[test]
fn extracts_only_known_novel_body_container_and_skips_site_navigation() {
    let html = r#"<!DOCTYPE html>
<html><body>
<header><nav>小説検索 ログイン</nav></header>
<div class="p-novel__body"><p>合成本文</p><p>次の段落</p></div>
<footer>フッター</footer>
</body></html>"#;
    let text = extract_text_from_local_html(html);
    assert_eq!(text, "合成本文\n\n次の段落");
    assert!(!text.contains("小説検索"));
    assert!(!text.contains("フッター"));

    let with_id = r#"<html><body>
<nav>共通ナビ</nav>
<div id="novel_honbun"><p>ID 本文</p></div>
</body></html>"#;
    assert_eq!(extract_text_from_local_html(with_id), "ID 本文");

    let with_class = r#"<html><body>
<header>ヘッダー</header>
<div class="js-novel-text"><p>JS 本文</p></div>
</body></html>"#;
    assert_eq!(extract_text_from_local_html(with_class), "JS 本文");

    let with_honbun_id = r#"<html><body>
<nav>共通ナビ</nav>
<div id="honbun"><p>汎用本文</p></div>
</body></html>"#;
    assert_eq!(extract_text_from_local_html(with_honbun_id), "汎用本文");
}

#[test]
fn generic_html_fallback_strips_page_chrome_blocks() {
    let html = r#"<!DOCTYPE html>
<html><body>
<header><nav>小説検索 ログイン</nav></header>
<nav>作品一覧 ランキング</nav>
<aside>広告枠</aside>
<main><p>合成本文</p><p>続き本文</p></main>
<form><label>検索</label><input type="search" value="入力"><button>送信</button></form>
<noscript>JavaScript を有効にしてください</noscript>
<footer>サイト共通フッター</footer>
</body></html>"#;
    let text = extract_text_from_local_html(html);
    assert_eq!(text, "合成本文\n\n続き本文");
    for excluded in [
        "小説検索",
        "ログイン",
        "作品一覧",
        "ランキング",
        "広告枠",
        "検索",
        "送信",
        "JavaScript",
        "サイト共通フッター",
    ] {
        assert!(
            !text.contains(excluded),
            "除去対象が残っています: {excluded}"
        );
    }
}

#[test]
fn rejects_source_url_with_embedded_credentials() {
    for bad_url in [
        "https://user:secret@example.org/novel/1",
        "https://user@example.org/novel/1",
    ] {
        let meta = NovelMetadata {
            title: "認証情報テスト".to_string(),
            author: String::new(),
            language: "ja".to_string(),
            identifier: String::new(),
            source_url: Some(bad_url.to_string()),
            direction: WritingDirection::HorizontalLtr,
        };
        let chapters = vec![NovelChapter {
            title: "第一章".to_string(),
            body_text: "本文".to_string(),
        }];
        assert_eq!(
            build_epub3_bytes(&meta, &chapters),
            Err(WebNovelError::InvalidSourceUrl),
            "expected rejection for {bad_url}"
        );
    }
}

#[test]
fn rejects_cumulative_chapter_size_above_total_limit() {
    let meta = NovelMetadata {
        title: "巨大小説".to_string(),
        author: String::new(),
        language: "ja".to_string(),
        identifier: String::new(),
        source_url: None,
        direction: WritingDirection::HorizontalLtr,
    };
    let chunk = "a".repeat(MAX_CHAPTER_BYTES);
    let chapter_count = (MAX_TOTAL_CHAPTER_BYTES / MAX_CHAPTER_BYTES) + 1;
    let chapters: Vec<NovelChapter> = (0..chapter_count)
        .map(|i| NovelChapter {
            title: format!("第{}章", i + 1),
            body_text: chunk.clone(),
        })
        .collect();
    assert_eq!(
        build_epub3_bytes(&meta, &chapters),
        Err(WebNovelError::TotalSizeTooLarge)
    );
}

#[test]
fn validate_public_https_url_blocks_ssrf_and_denied_hosts() {
    for bad_scheme_or_cred in [
        "http://example.org/novel/1",
        "ftp://example.org/novel/1",
        "file:///etc/passwd",
        "https://user:pass@example.org/novel/1",
        "https://user@example.org/novel/1",
        "not-a-url",
    ] {
        assert_eq!(
            validate_public_https_url(bad_scheme_or_cred),
            Err(WebNovelError::InvalidSourceUrl),
            "expected InvalidSourceUrl for {bad_scheme_or_cred}"
        );
    }

    for disallowed in [
        "https://localhost/novel",
        "https://sub.localhost/novel",
        "https://printer.local/novel",
        "https://metadata.internal/novel",
        "https://127.0.0.1/novel",
        "https://10.0.0.1/novel",
        "https://172.16.0.1/novel",
        "https://192.168.1.10/novel",
        "https://169.254.169.254/latest/meta-data",
        "https://0.0.0.0/novel",
        "https://255.255.255.255/novel",
        "https://224.0.0.1/novel",
        "https://100.64.0.1/novel",
        "https://[::1]/novel",
        "https://[::]/novel",
        "https://[fe80::1]/novel",
        "https://[fc00::1]/novel",
        "https://[ff02::1]/novel",
        "https://[::ffff:127.0.0.1]/novel",
        "https://[::ffff:192.168.0.1]/novel",
    ] {
        assert_eq!(
            validate_public_https_url(disallowed),
            Err(WebNovelError::DisallowedAddress),
            "expected DisallowedAddress for {disallowed}"
        );
    }

    assert_eq!(
        validate_public_https_url("https://novel.pixiv.net/12345"),
        Err(WebNovelError::DeniedHost)
    );

    assert!(validate_public_https_url("https://ncode.syosetu.com/n1234ab/").is_ok());
    assert!(validate_public_https_url("https://kakuyomu.jp/works/117735405488").is_ok());
}

#[test]
fn parses_syosetu_and_kakuyomu_toc_and_extracts_ruby_body() {
    let syosetu_url = Url::parse("https://ncode.syosetu.com/n1234ab/").unwrap();
    let syosetu_html = r#"<!DOCTYPE html><html><body>
        <h1 class="p-novel__title">異世界テスト記</h1>
        <div class="p-novel__author">作者：テスト著者</div>
        <div class="p-eplist">
            <a class="p-eplist__subtitle" href="/n1234ab/1/">第一話 はじまり</a>
            <a class="p-eplist__subtitle" href="/n1234ab/2/">第二話 旅立ち</a>
            <a href="https://evil.example/other">外部リンク</a>
        </div>
    </body></html>"#;
    let toc = parse_novel_toc(&syosetu_url, syosetu_html);
    assert_eq!(toc.title, "異世界テスト記");
    assert_eq!(toc.author, "テスト著者");
    assert_eq!(toc.episodes.len(), 2);
    assert_eq!(toc.episodes[0].url, "https://ncode.syosetu.com/n1234ab/1/");
    assert_eq!(toc.episodes[1].title, "第二話 旅立ち");

    let ep_html = r#"<html><body>
        <h1 class="p-novel__title">第一話 はじまり</h1>
        <div class="p-novel__body">
            <p><ruby>魔法<rp>(</rp><rt>まほう</rt><rp>)</rp></ruby>を使った。</p>
            <script>alert(1)</script>
            <p>次の段落。</p>
        </div>
    </body></html>"#;
    let chapter = extract_episode_content(ep_html, "fallback");
    assert_eq!(chapter.title, "第一話 はじまり");
    assert!(chapter.body_text.contains("｜魔法《まほう》を使った。"));
    assert!(chapter.body_text.contains("次の段落。"));
    assert!(!chapter.body_text.contains("alert"));

    let kakuyomu_url = Url::parse("https://kakuyomu.jp/works/999").unwrap();
    let kakuyomu_html = r#"<html><body>
        <h1 id="workTitle">カクヨム作品</h1>
        <meta name="author" content="カクヨム著者" />
        <div class="widget-toc-items">
            <a href="/works/999/episodes/101">エピソード1</a>
            <a href="/works/999/episodes/102">エピソード2</a>
        </div>
    </body></html>"#;
    let k_toc = parse_novel_toc(&kakuyomu_url, kakuyomu_html);
    assert_eq!(k_toc.title, "カクヨム作品");
    assert_eq!(k_toc.author, "カクヨム著者");
    assert_eq!(k_toc.episodes.len(), 2);
    assert_eq!(
        k_toc.episodes[0].url,
        "https://kakuyomu.jp/works/999/episodes/101"
    );
}

#[test]
fn consecutive_5xx_errors_open_circuit_breaker() {
    let policy = PoliteFetchPolicy::new(MIN_HOST_INTERVAL_MS, 10, true);
    let mut limiter = HostRateLimiter::new(policy);
    limiter.record_response_status("example.org", 500, 10_000, None);
    assert_eq!(limiter.check("example.org", 15_000), FetchDecision::Allow);
    limiter.record_response_status("example.org", 502, 15_000, None);
    assert_eq!(limiter.check("example.org", 20_000), FetchDecision::Allow);
    limiter.record_response_status("example.org", 500, 20_000, None);
    assert!(matches!(
        limiter.check("example.org", 25_000),
        FetchDecision::CircuitOpen { .. }
    ));
}

#[test]
fn parse_novel_toc_merges_all_matching_toc_containers() {
    let base = Url::parse("https://ncode.syosetu.com/n0000aa/").unwrap();
    let html = r#"<html><body>
        <h1 class="p-novel__title">合成作品</h1>
        <div class="p-eplist">
            <a href="/n0000aa/1/">第1話 はじまり</a>
            <a href="/n0000aa/2/">第2話 つづき</a>
        </div>
        <div class="index_box">
            <a href="/n0000aa/3/">第3話 さらに</a>
        </div>
        <div class="widget-toc-items">
            <a href="/n0000aa/4/">第4話 後半</a>
        </div>
        <div class="toc-episodes">
            <a href="/n0000aa/5/">第5話 結末</a>
        </div>
    </body></html>"#;
    let toc = parse_novel_toc(&base, html);
    assert_eq!(toc.title, "合成作品");
    let urls: Vec<&str> = toc.episodes.iter().map(|ep| ep.url.as_str()).collect();
    assert_eq!(
        urls,
        vec![
            "https://ncode.syosetu.com/n0000aa/1/",
            "https://ncode.syosetu.com/n0000aa/2/",
            "https://ncode.syosetu.com/n0000aa/3/",
            "https://ncode.syosetu.com/n0000aa/4/",
            "https://ncode.syosetu.com/n0000aa/5/",
        ]
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn extract_toc_pagination_urls_only_keeps_same_work_page_links() {
    let base = Url::parse("https://ncode.syosetu.com/n0000aa/").unwrap();
    let html = r#"<html><body>
        <a href="/n0000aa/?p=3">3</a>
        <a href="/n0000aa/?p=2">2</a>
        <a href="/n0000aa/?p=1">1</a>
        <a href="/n0000aa/1/">1</a>
        <a href="/n9999zz/?p=2">別作品</a>
        <a href="https://127.0.0.1/n0000aa/?p=4">ローカル</a>
    </body></html>"#;
    let pages = extract_toc_pagination_urls(&base, html);
    let urls: Vec<&str> = pages.iter().map(Url::as_str).collect();
    assert_eq!(
        urls,
        vec![
            "https://ncode.syosetu.com/n0000aa/?p=2",
            "https://ncode.syosetu.com/n0000aa/?p=3",
        ]
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn toc_page_without_body_markers_is_detected() {
    assert!(looks_like_toc_page_without_body(
        r#"<html><body><div class="p-eplist"></div></body></html>"#
    ));
    assert!(looks_like_toc_page_without_body(
        r#"<html><body><div id="index_box"><a href="/x/1/">1</a></div></body></html>"#
    ));
    assert!(!looks_like_toc_page_without_body(
        r#"<html><body><div class="p-eplist"></div><div class="p-novel__body"><p>本文</p></div></body></html>"#
    ));
    assert!(!looks_like_toc_page_without_body(
        r#"<html><body><article><p>本文</p></article></body></html>"#
    ));
}

#[cfg(not(target_arch = "wasm32"))]
mod native_fetch_tests {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use async_trait::async_trait;

    use super::*;
    use crate::web_novel::native_fetch::{
        HttpFetchResponse, WebNovelHttpClient, check_web_novel_updates_with_client,
        fetch_web_novel_with_client,
    };

    struct MockHttpClient {
        responses: HashMap<String, HttpFetchResponse>,
        requested_urls: Mutex<Vec<String>>,
    }

    impl MockHttpClient {
        fn new(entries: Vec<(&str, HttpFetchResponse)>) -> Self {
            let responses = entries
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect();
            Self {
                responses,
                requested_urls: Mutex::new(Vec::new()),
            }
        }

        fn requested(&self) -> Vec<String> {
            self.requested_urls.lock().unwrap().clone()
        }
    }

    #[async_trait]
    impl WebNovelHttpClient for MockHttpClient {
        async fn get(&self, url: &Url) -> Result<HttpFetchResponse, WebNovelError> {
            self.requested_urls.lock().unwrap().push(url.to_string());
            self.responses
                .get(url.as_str())
                .cloned()
                .ok_or(WebNovelError::HttpStatus(404))
        }
    }

    fn ok_html(body: &str) -> HttpFetchResponse {
        HttpFetchResponse {
            status: 200,
            body: body.to_string(),
            retry_after_secs: None,
            location: None,
        }
    }

    #[tokio::test]
    async fn fetches_multi_chapter_novel_and_appends_only_new_chapters_on_update() {
        let toc_2 = r#"<html><body>
            <h1 class="p-novel__title">テスト連載</h1>
            <div class="p-novel__author">作者：山田</div>
            <div class="p-eplist">
                <a href="/n9999zz/1/">第1話</a>
                <a href="/n9999zz/2/">第2話</a>
            </div>
        </body></html>"#;
        let ep1 = r#"<html><body><h1 class="p-novel__title">第1話</h1><div class="p-novel__body"><p>一話本文。</p></div></body></html>"#;
        let ep2 = r#"<html><body><h1 class="p-novel__title">第2話</h1><div class="p-novel__body"><p>二話本文。</p></div></body></html>"#;
        let ep3 = r#"<html><body><h1 class="p-novel__title">第3話</h1><div class="p-novel__body"><p>三話の新着本文。</p></div></body></html>"#;

        let initial_client = MockHttpClient::new(vec![
            ("https://ncode.syosetu.com/n9999zz/", ok_html(toc_2)),
            ("https://ncode.syosetu.com/n9999zz/1/", ok_html(ep1)),
            ("https://ncode.syosetu.com/n9999zz/2/", ok_html(ep2)),
        ]);

        let initial = fetch_web_novel_with_client(
            &initial_client,
            "https://ncode.syosetu.com/n9999zz/",
            true,
            Some(10),
            false,
        )
        .await
        .expect("initial fetch should succeed");

        assert_eq!(initial.title, "テスト連載");
        assert_eq!(initial.author, "山田");
        assert_eq!(initial.chapter_count, 2);
        assert_eq!(initial.total_available_chapters, 2);
        let book = EpubBook::open(&initial.epub_bytes).expect("valid EPUB3");
        assert_eq!(book.chapters().len(), 2);

        // 更新なし時は目次のみ取得し、本文リクエストは行わない。
        let no_update_client =
            MockHttpClient::new(vec![("https://ncode.syosetu.com/n9999zz/", ok_html(toc_2))]);
        let no_update = check_web_novel_updates_with_client(
            &no_update_client,
            "https://ncode.syosetu.com/n9999zz/",
            2,
            Some(&initial.epub_bytes),
            true,
            Some(10),
            false,
        )
        .await
        .expect("no-update check should succeed");
        assert!(!no_update.has_updates);
        assert_eq!(no_update.new_chapters_count, 0);
        assert!(no_update.epub_bytes.is_empty());
        assert_eq!(no_update_client.requested().len(), 1);

        // 新着 1 話追加時は目次 + 第3話のみを取得し、既存 2 話へ追記した 3 章 EPUB3 を生成する。
        let toc_3 = r#"<html><body>
            <h1 class="p-novel__title">テスト連載</h1>
            <div class="p-novel__author">作者：山田</div>
            <div class="p-eplist">
                <a href="/n9999zz/1/">第1話</a>
                <a href="/n9999zz/2/">第2話</a>
                <a href="/n9999zz/3/">第3話</a>
            </div>
        </body></html>"#;
        let update_client = MockHttpClient::new(vec![
            ("https://ncode.syosetu.com/n9999zz/", ok_html(toc_3)),
            ("https://ncode.syosetu.com/n9999zz/3/", ok_html(ep3)),
        ]);
        let updated = check_web_novel_updates_with_client(
            &update_client,
            "https://ncode.syosetu.com/n9999zz/",
            2,
            Some(&initial.epub_bytes),
            true,
            Some(10),
            false,
        )
        .await
        .expect("incremental update should succeed");
        assert!(updated.has_updates);
        assert_eq!(updated.new_chapters_count, 1);
        assert_eq!(updated.chapter_count, 3);
        assert_eq!(
            update_client.requested(),
            vec![
                "https://ncode.syosetu.com/n9999zz/".to_string(),
                "https://ncode.syosetu.com/n9999zz/3/".to_string(),
            ]
        );
        let updated_book = EpubBook::open(&updated.epub_bytes).expect("updated EPUB3 valid");
        assert_eq!(updated_book.chapters().len(), 3);
        assert!(
            updated_book
                .chapter_text(2)
                .unwrap()
                .contains("三話の新着本文。")
        );
    }

    #[tokio::test]
    async fn falls_back_to_single_page_extraction_and_blocks_ssrf_redirects() {
        let single_html = r#"<html><head><title>短編タイトル</title></head>
            <body><article><h1>短編タイトル</h1><p>単一ページの本文。</p></article></body></html>"#;
        let single_client = MockHttpClient::new(vec![(
            "https://example.org/short-story",
            ok_html(single_html),
        )]);
        let fetched = fetch_web_novel_with_client(
            &single_client,
            "https://example.org/short-story",
            false,
            Some(5),
            false,
        )
        .await
        .expect("single page fetch should succeed");
        assert_eq!(fetched.chapter_count, 1);
        assert_eq!(fetched.title, "短編タイトル");

        let redirect_ssrf = MockHttpClient::new(vec![(
            "https://example.org/redirect",
            HttpFetchResponse {
                status: 302,
                body: String::new(),
                retry_after_secs: None,
                location: Some("https://127.0.0.1/secret".to_string()),
            },
        )]);
        let err = fetch_web_novel_with_client(
            &redirect_ssrf,
            "https://example.org/redirect",
            false,
            Some(5),
            false,
        )
        .await
        .expect_err("SSRF redirect must fail closed");
        assert_eq!(err, WebNovelError::DisallowedAddress);
    }

    #[tokio::test]
    async fn circuit_breaker_triggers_on_429() {
        let rate_limited = MockHttpClient::new(vec![(
            "https://example.org/busy",
            HttpFetchResponse {
                status: 429,
                body: String::new(),
                retry_after_secs: Some(120),
                location: None,
            },
        )]);
        let err = fetch_web_novel_with_client(
            &rate_limited,
            "https://example.org/busy",
            false,
            Some(5),
            false,
        )
        .await
        .expect_err("429 should trigger circuit breaker");
        assert!(matches!(err, WebNovelError::CircuitOpen { .. }));
    }

    #[tokio::test]
    async fn follows_syosetu_toc_pagination_within_max_episodes() {
        let toc_page1 = r#"<html><body>
            <h1 class="p-novel__title">合成連載</h1>
            <div class="p-novel__author">作者：合成著者</div>
            <div class="p-eplist">
                <a href="/n0000ab/1/">第1話</a>
            </div>
            <a href="/n0000ab/?p=2">2</a>
        </body></html>"#;
        let toc_page2 = r#"<html><body>
            <h1 class="p-novel__title">合成連載</h1>
            <div class="p-eplist">
                <a href="/n0000ab/2/">第2話</a>
                <a href="/n0000ab/3/">第3話</a>
            </div>
        </body></html>"#;
        let ep1 = r#"<html><body><div class="p-novel__body"><p>一話本文。</p></div></body></html>"#;
        let ep2 = r#"<html><body><div class="p-novel__body"><p>二話本文。</p></div></body></html>"#;
        let ep3 = r#"<html><body><div class="p-novel__body"><p>三話本文。</p></div></body></html>"#;
        let client = MockHttpClient::new(vec![
            ("https://ncode.syosetu.com/n0000ab/", ok_html(toc_page1)),
            ("https://ncode.syosetu.com/n0000ab/?p=2", ok_html(toc_page2)),
            ("https://ncode.syosetu.com/n0000ab/1/", ok_html(ep1)),
            ("https://ncode.syosetu.com/n0000ab/2/", ok_html(ep2)),
            ("https://ncode.syosetu.com/n0000ab/3/", ok_html(ep3)),
        ]);
        let fetched = fetch_web_novel_with_client(
            &client,
            "https://ncode.syosetu.com/n0000ab/",
            false,
            Some(10),
            false,
        )
        .await
        .expect("paginated fetch should succeed");
        assert_eq!(fetched.chapter_count, 3);
        assert_eq!(fetched.total_available_chapters, 3);
        assert!(!fetched.truncated);
        assert!(
            client
                .requested()
                .contains(&"https://ncode.syosetu.com/n0000ab/?p=2".to_string())
        );
        let book = EpubBook::open(&fetched.epub_bytes).expect("valid epub");
        assert_eq!(book.chapters().len(), 3);
        assert!(book.chapter_text(2).unwrap().contains("三話本文。"));

        let limited = MockHttpClient::new(vec![
            ("https://ncode.syosetu.com/n0000ab/", ok_html(toc_page1)),
            ("https://ncode.syosetu.com/n0000ab/1/", ok_html(ep1)),
            ("https://ncode.syosetu.com/n0000ab/?p=2", ok_html(toc_page2)),
        ]);
        let limited_fetch = fetch_web_novel_with_client(
            &limited,
            "https://ncode.syosetu.com/n0000ab/",
            false,
            Some(1),
            false,
        )
        .await
        .expect("max episode limited fetch");
        assert_eq!(limited_fetch.chapter_count, 1);
        assert!(limited_fetch.truncated);
        assert!(
            !limited
                .requested()
                .contains(&"https://ncode.syosetu.com/n0000ab/?p=2".to_string())
        );
    }

    #[tokio::test]
    async fn update_check_follows_toc_pagination_for_new_chapters() {
        let toc_page1 = r#"<html><body>
            <h1 class="p-novel__title">合成連載</h1>
            <div class="p-eplist">
                <a href="/n0000ac/1/">第1話</a>
            </div>
            <a href="/n0000ac/?p=2">2</a>
        </body></html>"#;
        let toc_page2 = r#"<html><body>
            <h1 class="p-novel__title">合成連載</h1>
            <div class="p-eplist">
                <a href="/n0000ac/2/">第2話</a>
            </div>
        </body></html>"#;
        let ep1 = r#"<html><body><div class="p-novel__body"><p>既存本文。</p></div></body></html>"#;
        let ep2 = r#"<html><body><div class="p-novel__body"><p>新着本文。</p></div></body></html>"#;
        let initial = MockHttpClient::new(vec![
            ("https://ncode.syosetu.com/n0000ac/", ok_html(toc_page1)),
            ("https://ncode.syosetu.com/n0000ac/1/", ok_html(ep1)),
            ("https://ncode.syosetu.com/n0000ac/?p=2", ok_html(toc_page2)),
            ("https://ncode.syosetu.com/n0000ac/2/", ok_html(ep2)),
        ]);
        let base_epub = fetch_web_novel_with_client(
            &initial,
            "https://ncode.syosetu.com/n0000ac/",
            false,
            Some(1),
            false,
        )
        .await
        .expect("initial paginated fetch")
        .epub_bytes;

        let update_client = MockHttpClient::new(vec![
            ("https://ncode.syosetu.com/n0000ac/", ok_html(toc_page1)),
            ("https://ncode.syosetu.com/n0000ac/?p=2", ok_html(toc_page2)),
            ("https://ncode.syosetu.com/n0000ac/2/", ok_html(ep2)),
        ]);
        let updated = check_web_novel_updates_with_client(
            &update_client,
            "https://ncode.syosetu.com/n0000ac/",
            1,
            Some(&base_epub),
            false,
            Some(10),
            false,
        )
        .await
        .expect("paginated update check");
        assert!(updated.has_updates);
        assert_eq!(updated.new_chapters_count, 1);
        assert_eq!(updated.chapter_count, 2);
        assert_eq!(updated.total_available_chapters, 2);
        assert!(
            update_client
                .requested()
                .contains(&"https://ncode.syosetu.com/n0000ac/?p=2".to_string())
        );
    }

    #[tokio::test]
    async fn update_without_cached_epub_does_not_roll_back_chapter_count() {
        let toc = r#"<html><body>
            <h1 class="p-novel__title">巻き戻し防止連載</h1>
            <div class="p-eplist">
                <a href="/n0000ae/1/">第1話</a>
                <a href="/n0000ae/2/">第2話</a>
                <a href="/n0000ae/3/">第3話</a>
                <a href="/n0000ae/4/">第4話</a>
                <a href="/n0000ae/5/">第5話</a>
                <a href="/n0000ae/6/">第6話</a>
                <a href="/n0000ae/7/">第7話</a>
            </div>
        </body></html>"#;
        let ep1 = r#"<html><body><div class="p-novel__body"><p>一話本文。</p></div></body></html>"#;
        let ep2 = r#"<html><body><div class="p-novel__body"><p>二話本文。</p></div></body></html>"#;
        // 再構築経路に落ちても取得できるよう本文を用意し、巻き戻し自体を検出する。
        let client = MockHttpClient::new(vec![
            ("https://ncode.syosetu.com/n0000ae/", ok_html(toc)),
            ("https://ncode.syosetu.com/n0000ae/1/", ok_html(ep1)),
            ("https://ncode.syosetu.com/n0000ae/2/", ok_html(ep2)),
        ]);
        let result = check_web_novel_updates_with_client(
            &client,
            "https://ncode.syosetu.com/n0000ae/",
            5,
            None,
            false,
            Some(2),
            false,
        )
        .await
        .expect("update check without cached EPUB should succeed");

        // 既存 5 話を下回る 2 話の EPUB を返してはならない。
        assert!(!result.has_updates);
        assert!(result.truncated);
        assert_eq!(result.chapter_count, 5);
        assert_eq!(result.new_chapters_count, 0);
        assert_eq!(result.total_available_chapters, 7);
        assert!(result.epub_bytes.is_empty());
        assert_eq!(
            client.requested(),
            vec!["https://ncode.syosetu.com/n0000ae/".to_string()]
        );
    }

    #[tokio::test]
    async fn toc_html_without_episode_body_returns_parse_failed_instead_of_fallback() {
        let toc_only = r#"<html><body>
            <h1 class="p-novel__title">合成目次</h1>
            <div class="p-eplist"></div>
        </body></html>"#;
        let client = MockHttpClient::new(vec![(
            "https://ncode.syosetu.com/n0000ad/",
            ok_html(toc_only),
        )]);
        let err = fetch_web_novel_with_client(
            &client,
            "https://ncode.syosetu.com/n0000ad/",
            false,
            Some(5),
            false,
        )
        .await
        .expect_err("toc page must not become plain text chapter");
        assert_eq!(err, WebNovelError::ParseFailed);

        let update_client = MockHttpClient::new(vec![(
            "https://ncode.syosetu.com/n0000ad/",
            ok_html(toc_only),
        )]);
        let update_err = check_web_novel_updates_with_client(
            &update_client,
            "https://ncode.syosetu.com/n0000ad/",
            0,
            None,
            false,
            Some(5),
            false,
        )
        .await
        .expect_err("toc page must fail update check too");
        assert_eq!(update_err, WebNovelError::ParseFailed);
    }
}
