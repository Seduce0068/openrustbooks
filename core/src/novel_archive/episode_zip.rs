use std::collections::HashSet;
use std::io::{Cursor, Read};

use serde_json::Value;
use zip::ZipArchive;

use crate::web_novel::{
    NovelChapter, NovelMetadata, WritingDirection, build_epub3_bytes, extract_text_from_local_html,
};

use super::{ArchiveImportLimits, NovelArchiveError};

pub(super) fn validate_entry_path(name: &str) -> Result<&str, NovelArchiveError> {
    if name.contains('\\') || name.chars().any(|c| c.is_control()) {
        return Err(NovelArchiveError::UnsafePath(name.to_string()));
    }
    let trimmed = name.trim_start_matches('/');
    if trimmed.is_empty()
        || trimmed
            .split('/')
            .any(|segment| segment == ".." || segment.is_empty())
    {
        return Err(NovelArchiveError::UnsafePath(name.to_string()));
    }
    Ok(trimmed)
}

pub(super) fn read_bounded_bytes<R: Read>(
    reader: R,
    name: &str,
    max_entry_bytes: u64,
    remaining_total: &mut u64,
    max_total_bytes: u64,
) -> Result<Vec<u8>, NovelArchiveError> {
    let limit = max_entry_bytes.min(*remaining_total);
    let mut buf = Vec::new();
    let mut limited = reader.take(limit.saturating_add(1));
    limited
        .read_to_end(&mut buf)
        .map_err(|e| NovelArchiveError::Zip(format!("{name}: {e}")))?;

    let actual = buf.len() as u64;
    if actual > max_entry_bytes {
        return Err(NovelArchiveError::EntryTooLarge {
            name: name.to_string(),
            max: max_entry_bytes,
        });
    }
    if actual > *remaining_total {
        return Err(NovelArchiveError::TotalTooLarge {
            max: max_total_bytes,
        });
    }
    *remaining_total -= actual;
    Ok(buf)
}

fn decode_basic_html_entities(input: &str) -> String {
    input
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

fn extract_episode_metadata_content(
    html: &str,
    metadata_element_id: Option<&str>,
) -> Option<String> {
    if let Some(element_id) = metadata_element_id.map(str::trim).filter(|s| !s.is_empty()) {
        let double_quoted = format!("id=\"{element_id}\"");
        let single_quoted = format!("id='{element_id}'");
        let marker_pos = html
            .find(&double_quoted)
            .or_else(|| html.find(&single_quoted));

        if let Some(pos) = marker_pos
            && let Some(tag_end_rel) = html[pos..].find('>')
        {
            let content_start = pos + tag_end_rel + 1;
            if let Some(close_rel) = html[content_start..].find("</div>") {
                let raw_json = html[content_start..content_start + close_rel].trim();
                let decoded = decode_basic_html_entities(raw_json);
                let parsed = serde_json::from_str::<Value>(raw_json)
                    .or_else(|_| serde_json::from_str::<Value>(&decoded));
                if let Ok(value) = parsed
                    && let Some(body) = value.get("content").and_then(Value::as_str)
                {
                    let normalized = body.replace("\r\n", "\n").replace('\r', "\n");
                    if !normalized.trim().is_empty() {
                        return Some(normalized);
                    }
                }
            }
        }
    }
    None
}

fn looks_like_toc_page_html(html: &str) -> bool {
    let lower = html.to_ascii_lowercase();
    if lower.contains("p-eplist") || lower.contains("index_box") {
        return true;
    }
    let text = extract_text_from_local_html(html);
    text.lines().filter(|line| line.contains("改：")).count() >= 2
}

pub(super) fn looks_like_toc_text(body: &str) -> bool {
    body.lines().filter(|line| line.contains("改：")).count() >= 2
}

pub(super) fn extract_episode_body_skipping_toc(
    html: &str,
    metadata_element_id: Option<&str>,
) -> Option<String> {
    if let Some(content) = extract_episode_metadata_content(html, metadata_element_id) {
        return Some(content);
    }
    if looks_like_toc_page_html(html) {
        return None;
    }
    let body = extract_text_from_local_html(html);
    (!body.trim().is_empty()).then_some(body)
}

/// HTML からエピソード本文を抽出する。
///
/// `metadata_element_id` が指定された場合、該当 ID を持つ要素内の JSON（`"content"` キー）を
/// 優先抽出し、見つからないか解析不能な場合は通常のローカル HTML テキスト抽出へフォールバックする。
pub fn extract_episode_body_from_html(html: &str, metadata_element_id: Option<&str>) -> String {
    if let Some(content) = extract_episode_metadata_content(html, metadata_element_id) {
        return content;
    }

    extract_text_from_local_html(html)
}

pub(super) fn extract_nested_html(
    bytes: &[u8],
    outer_name: &str,
    limits: &ArchiveImportLimits,
    remaining_total: &mut u64,
) -> Result<String, NovelArchiveError> {
    let is_zip = bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"PK\x05\x06");
    if !is_zip {
        return Ok(String::from_utf8_lossy(bytes).into_owned());
    }

    let mut inner = ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| NovelArchiveError::Zip(format!("nested {outer_name}: {e}")))?;
    if inner.is_empty() {
        return Err(NovelArchiveError::Zip(format!(
            "nested {outer_name}: empty zip"
        )));
    }
    if inner.len() > limits.max_entries {
        return Err(NovelArchiveError::TooManyEntries {
            actual: inner.len(),
            max: limits.max_entries,
        });
    }

    let mut chosen_index = None;
    for i in 0..inner.len() {
        let entry = inner
            .by_index(i)
            .map_err(|e| NovelArchiveError::Zip(format!("nested {outer_name}[{i}]: {e}")))?;
        if entry.is_dir() {
            continue;
        }
        let raw_name = entry
            .name()
            .map_err(|e| NovelArchiveError::Zip(format!("nested {outer_name}[{i}]: {e}")))?;
        let clean = validate_entry_path(&raw_name)?;
        if clean == outer_name {
            chosen_index = Some(i);
            break;
        }
        if chosen_index.is_none() {
            chosen_index = Some(i);
        }
    }

    let Some(idx) = chosen_index else {
        return Err(NovelArchiveError::Zip(format!(
            "nested {outer_name}: no file entry"
        )));
    };

    let entry = inner
        .by_index(idx)
        .map_err(|e| NovelArchiveError::Zip(format!("nested {outer_name}[{idx}]: {e}")))?;
    let entry_name = entry
        .name()
        .map_err(|e| NovelArchiveError::Zip(format!("nested {outer_name}[{idx}]: {e}")))?
        .into_owned();
    let html_bytes = read_bounded_bytes(
        entry,
        &entry_name,
        limits.max_entry_bytes,
        remaining_total,
        limits.max_total_bytes,
    )?;
    Ok(String::from_utf8_lossy(&html_bytes).into_owned())
}

/// 数値エントリを含むローカル ZIP（入れ子 ZIP 対応）を安全に展開し、`(episode_key, 本文テキスト)` を昇順で返す。
pub fn extract_nested_episode_zip(
    archive_bytes: &[u8],
    limits: &ArchiveImportLimits,
    metadata_element_id: Option<&str>,
) -> Result<Vec<(u32, String)>, NovelArchiveError> {
    let mut archive = ZipArchive::new(Cursor::new(archive_bytes))
        .map_err(|e| NovelArchiveError::Zip(e.to_string()))?;

    if archive.len() > limits.max_entries {
        return Err(NovelArchiveError::TooManyEntries {
            actual: archive.len(),
            max: limits.max_entries,
        });
    }

    let mut remaining_total = limits.max_total_bytes;
    let mut episodes = Vec::new();
    let mut seen_episodes = HashSet::new();

    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| NovelArchiveError::Zip(format!("entry[{i}]: {e}")))?;
        if entry.is_dir() {
            continue;
        }
        let raw_name = entry
            .name()
            .map_err(|e| NovelArchiveError::Zip(format!("entry[{i}]: {e}")))?;
        let clean = validate_entry_path(&raw_name)?.to_string();
        let Ok(ep_no) = clean.parse::<u32>() else {
            continue;
        };
        if !seen_episodes.insert(ep_no) {
            return Err(NovelArchiveError::DuplicateEpisode { episode: ep_no });
        }

        let raw = read_bounded_bytes(
            entry,
            &clean,
            limits.max_entry_bytes,
            &mut remaining_total,
            limits.max_total_bytes,
        )?;
        let html = extract_nested_html(&raw, &clean, limits, &mut remaining_total)?;
        if let Some(body) = extract_episode_body_skipping_toc(&html, metadata_element_id) {
            episodes.push((ep_no, body));
        }
    }

    episodes.sort_by_key(|(no, _)| *no);
    Ok(episodes)
}

/// タイトル・出典 URL（`https://` のみ採用）・話数順本文から EPUB3 バイト列を生成する。
pub fn build_archive_epub3_bytes(
    title: &str,
    author: &str,
    source_url: Option<&str>,
    episodes: &[(u32, String)],
    direction: WritingDirection,
) -> Result<Vec<u8>, NovelArchiveError> {
    if episodes.is_empty() {
        return Err(NovelArchiveError::EmptyEpisodes);
    }

    let chapters: Vec<NovelChapter> = episodes
        .iter()
        .map(|(no, body)| NovelChapter {
            title: format!("第{no}話"),
            body_text: body.clone(),
        })
        .collect();

    build_archive_epub3_from_chapters(title, author, source_url, &chapters, direction)
}

/// 話タイトルを明示指定して EPUB3 バイト列を生成する。
pub fn build_archive_epub3_from_chapters(
    title: &str,
    author: &str,
    source_url: Option<&str>,
    chapters: &[NovelChapter],
    direction: WritingDirection,
) -> Result<Vec<u8>, NovelArchiveError> {
    if chapters.is_empty() {
        return Err(NovelArchiveError::EmptyEpisodes);
    }

    let valid_source = source_url
        .map(str::trim)
        .filter(|u| u.starts_with("https://"))
        .map(ToOwned::to_owned);

    let meta = NovelMetadata {
        title: title.trim().to_string(),
        author: author.trim().to_string(),
        language: "ja".to_string(),
        identifier: String::new(),
        source_url: valid_source,
        direction,
    };

    Ok(build_epub3_bytes(&meta, chapters)?)
}
