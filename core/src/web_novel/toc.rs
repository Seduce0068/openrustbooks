use std::collections::HashSet;

use url::Url;

#[cfg(any(not(target_arch = "wasm32"), test))]
use super::html::contains_element_attr_token;
use super::html::{
    LOCAL_HTML_BODY_ATTRS, clean_single_line_text, convert_html_ruby_to_aozora,
    extract_all_elements_by_attr, extract_anchor_links, extract_element_by_attr,
    extract_first_tag_inner, extract_meta_content, extract_text_from_local_html,
    strip_html_comments, strip_tag_block,
};
use super::policy::validate_public_https_url;
use super::{ExtractedNovelToc, NovelChapter, NovelEpisodeLink};

fn clean_author_label(raw: &str) -> String {
    let trimmed = raw.trim();
    for prefix in ["作者：", "作者:", "著者：", "著者:"] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            return rest.trim().to_string();
        }
    }
    trimmed.to_string()
}

fn is_syosetu_episode_path(base_path: &str, candidate_path: &str) -> bool {
    let base_trimmed = base_path.trim_matches('/');
    let cand_trimmed = candidate_path.trim_matches('/');
    if base_trimmed.is_empty() {
        return false;
    }
    let Some(rest) = cand_trimmed.strip_prefix(base_trimmed) else {
        return false;
    };
    let rest = rest.trim_matches('/');
    !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit())
}

fn is_kakuyomu_episode_path(base_path: &str, candidate_path: &str) -> bool {
    let base_trimmed = base_path.trim_matches('/');
    let cand_trimmed = candidate_path.trim_matches('/');
    if !cand_trimmed.contains("/episodes/") {
        return false;
    }
    if base_trimmed.starts_with("works/") {
        let work_prefix = base_trimmed
            .split("/episodes/")
            .next()
            .unwrap_or(base_trimmed);
        return cand_trimmed.starts_with(&format!("{work_prefix}/episodes/"));
    }
    true
}

const TOC_CONTAINER_ATTRS: [(&str, &str); 8] = [
    ("class", "p-eplist"),
    ("class", "index_box"),
    ("class", "widget-toc-items"),
    ("class", "toc-episodes"),
    ("id", "p-eplist"),
    ("id", "index_box"),
    ("id", "widget-toc-items"),
    ("id", "toc-episodes"),
];

const EPISODE_BODY_ATTRS: [(&str, &str); 12] = LOCAL_HTML_BODY_ATTRS;

/// 目次ページの特徴（目次コンテナあり・本文コンテナなし）を判定する。
#[cfg(any(not(target_arch = "wasm32"), test))]
pub(super) fn looks_like_toc_page_without_body(html: &str) -> bool {
    let cleaned = strip_html_comments(&strip_tag_block(&strip_tag_block(html, "script"), "style"));
    let has_toc = TOC_CONTAINER_ATTRS
        .into_iter()
        .any(|(attr, token)| contains_element_attr_token(&cleaned, attr, token));
    let has_body = EPISODE_BODY_ATTRS
        .into_iter()
        .any(|(attr, token)| contains_element_attr_token(&cleaned, attr, token));
    has_toc && !has_body
}

/// 同一作品パスの `?p=2` 以降の目次ページネーション URL を page 番号順で抽出する。
#[cfg(any(not(target_arch = "wasm32"), test))]
pub(super) fn extract_toc_pagination_urls(base_url: &Url, html: &str) -> Vec<Url> {
    let cleaned = strip_html_comments(&strip_tag_block(&strip_tag_block(html, "script"), "style"));
    let mut pages = Vec::new();
    let mut seen = HashSet::new();
    for (href, _) in extract_anchor_links(&cleaned) {
        let href_trimmed = href.trim();
        if href_trimmed.is_empty() || href_trimmed.starts_with('#') {
            continue;
        }
        let Ok(mut resolved) = base_url.join(href_trimmed) else {
            continue;
        };
        resolved.set_fragment(None);
        let Ok(validated) = validate_public_https_url(resolved.as_str()) else {
            continue;
        };
        if validated.host_str() != base_url.host_str() {
            continue;
        }
        if validated.path().trim_end_matches('/') != base_url.path().trim_end_matches('/') {
            continue;
        }
        let page_no = validated.query_pairs().find_map(|(key, value)| {
            if key == "p" {
                value.parse::<u32>().ok()
            } else {
                None
            }
        });
        let Some(page_no) = page_no.filter(|page| *page > 1) else {
            continue;
        };
        let key = validated.to_string();
        if seen.insert(key) {
            pages.push((page_no, validated));
        }
    }
    pages.sort_by_key(|(page_no, _)| *page_no);
    pages.into_iter().map(|(_, url)| url).collect()
}

/// Web 小説の目次 HTML からタイトル・著者・エピソードリンク一覧を抽出する（オフライン純粋関数）。
pub fn parse_novel_toc(base_url: &Url, html: &str) -> ExtractedNovelToc {
    let cleaned = strip_html_comments(&strip_tag_block(&strip_tag_block(html, "script"), "style"));

    let title = [
        ("class", "p-novel__title"),
        ("class", "novel_title"),
        ("class", "widget-workTitle"),
        ("class", "work-title"),
        ("id", "workTitle"),
    ]
    .into_iter()
    .find_map(|(attr, token)| extract_element_by_attr(&cleaned, attr, token))
    .or_else(|| extract_first_tag_inner(&cleaned, "h1"))
    .or_else(|| extract_first_tag_inner(&cleaned, "title"))
    .map(|frag| clean_single_line_text(&frag))
    .filter(|t| !t.is_empty())
    .unwrap_or_else(|| base_url.host_str().unwrap_or("Web小説").to_string());

    let author = [
        ("class", "p-novel__author"),
        ("class", "novel_writername"),
        ("class", "widget-workAuthor"),
        ("id", "workAuthor-activityName"),
    ]
    .into_iter()
    .find_map(|(attr, token)| extract_element_by_attr(&cleaned, attr, token))
    .map(|frag| clean_author_label(&clean_single_line_text(&frag)))
    .or_else(|| extract_meta_content(&cleaned, "author").map(|a| clean_author_label(&a)))
    .unwrap_or_default();

    let host = base_url.host_str().unwrap_or("").to_ascii_lowercase();
    let is_syosetu = host == "ncode.syosetu.com" || host == "novel18.syosetu.com";
    let is_kakuyomu = host == "kakuyomu.jp" || host.ends_with(".kakuyomu.jp");

    // 目次専用コンテナがあれば、一致するすべての目次コンテナからリンクを抽出する。
    let toc_fragments: Vec<String> = TOC_CONTAINER_ATTRS
        .into_iter()
        .flat_map(|(attr, token)| extract_all_elements_by_attr(&cleaned, attr, token))
        .collect();
    let toc_found = !toc_fragments.is_empty();
    let raw_links = if toc_found {
        toc_fragments
            .iter()
            .flat_map(|fragment| extract_anchor_links(fragment))
            .collect()
    } else {
        extract_anchor_links(&cleaned)
    };

    let base_normalized = base_url.as_str().trim_end_matches('/');
    let mut seen = HashSet::new();
    let mut episodes = Vec::new();

    for (href, label) in raw_links {
        let href_trimmed = href.trim();
        if href_trimmed.is_empty()
            || href_trimmed.starts_with('#')
            || href_trimmed.starts_with("javascript:")
            || href_trimmed.starts_with("mailto:")
        {
            continue;
        }
        let Ok(mut resolved) = base_url.join(href_trimmed) else {
            continue;
        };
        resolved.set_fragment(None);
        let Ok(validated) = validate_public_https_url(resolved.as_str()) else {
            continue;
        };
        if validated.host_str() != base_url.host_str() {
            continue;
        }
        if validated.as_str().trim_end_matches('/') == base_normalized {
            continue;
        }

        let matched = if is_syosetu {
            is_syosetu_episode_path(base_url.path(), validated.path())
        } else if is_kakuyomu {
            is_kakuyomu_episode_path(base_url.path(), validated.path())
        } else if toc_found {
            true
        } else {
            is_syosetu_episode_path(base_url.path(), validated.path())
                || is_kakuyomu_episode_path(base_url.path(), validated.path())
                || validated.path().contains("/episodes/")
                || validated.path().contains("/chapters/")
        };

        if !matched {
            continue;
        }
        let url_str = validated.to_string();
        if !seen.insert(url_str.clone()) {
            continue;
        }
        let ep_title = if label.trim().is_empty() {
            format!("第{}話", episodes.len() + 1)
        } else {
            label
        };
        episodes.push(NovelEpisodeLink {
            title: ep_title,
            url: url_str,
        });
    }

    ExtractedNovelToc {
        title,
        author,
        episodes,
    }
}

/// エピソード HTML から章タイトル・本文テキスト（ルビは青空文庫記法へ保持）を抽出する。
pub fn extract_episode_content(html: &str, fallback_title: &str) -> NovelChapter {
    let cleaned = strip_html_comments(&strip_tag_block(&strip_tag_block(html, "script"), "style"));

    let title = [
        ("class", "p-novel__title"),
        ("class", "novel_subtitle"),
        ("class", "widget-episodeTitle"),
        ("class", "episode-title"),
    ]
    .into_iter()
    .find_map(|(attr, token)| extract_element_by_attr(&cleaned, attr, token))
    .or_else(|| extract_first_tag_inner(&cleaned, "h1"))
    .map(|frag| clean_single_line_text(&frag))
    .filter(|t| !t.is_empty())
    .unwrap_or_else(|| {
        let fb = fallback_title.trim();
        if fb.is_empty() {
            "本文".to_string()
        } else {
            fb.to_string()
        }
    });

    let body_fragment = EPISODE_BODY_ATTRS
        .into_iter()
        .find_map(|(attr, token)| extract_element_by_attr(&cleaned, attr, token))
        .or_else(|| extract_first_tag_inner(&cleaned, "article"))
        .or_else(|| extract_first_tag_inner(&cleaned, "main"))
        .unwrap_or(cleaned);

    let with_aozora_ruby = convert_html_ruby_to_aozora(&body_fragment);
    let body_text = extract_text_from_local_html(&with_aozora_ruby);

    NovelChapter { title, body_text }
}
