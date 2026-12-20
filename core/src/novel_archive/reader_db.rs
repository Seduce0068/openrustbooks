use std::collections::HashMap;

use crate::sqlite_reader::SqliteDatabase;
use crate::web_novel::{NovelChapter, WritingDirection};

use super::episode_zip::{
    build_archive_epub3_from_chapters, extract_nested_episode_zip, looks_like_toc_text,
};
use super::{
    ArchiveImportLimits, ImportedBackupBook, MAX_BACKUP_BOOKS, MAX_BACKUP_CHAPTERS_PER_BOOK,
    NovelArchiveError,
};

pub(super) fn is_internal_metadata_json_path(clean_path: &str) -> bool {
    let lower = clean_path.to_ascii_lowercase();
    lower.starts_with("__webnovel__/") || lower.starts_with("__macosx/")
}

pub(super) fn is_webnovel_db_path(clean_path: &str) -> bool {
    let lower = clean_path.to_ascii_lowercase();
    lower == "webnovel.db" || lower.ends_with("/webnovel.db")
}

pub(super) fn parse_ep_data_archive_id(clean_path: &str) -> Option<i64> {
    let mut parts = clean_path.split('/');
    let first = parts.next()?;
    let second = parts.next()?;
    let third = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    if !first.eq_ignore_ascii_case("ep_data") || !third.to_ascii_lowercase().ends_with(".zip") {
        return None;
    }
    second.parse::<i64>().ok()
}

#[derive(Clone)]
struct WebNovelDbEpisode {
    id: i64,
    no: Option<i64>,
    order_no: Option<i64>,
    title: String,
    is_read: bool,
    is_visible: bool,
}

fn collect_db_tags(group_name: Option<&str>, raw_tags: Option<&str>) -> Vec<String> {
    let mut tags = Vec::new();
    let mut push_unique = |raw: &str| {
        let trimmed = raw.trim();
        if !trimmed.is_empty()
            && trimmed.chars().count() <= 64
            && !tags.iter().any(|t| t == trimmed)
        {
            tags.push(trimmed.to_string());
        }
    };

    if let Some(group) = group_name {
        push_unique(group);
    }
    if let Some(raw) = raw_tags {
        for part in raw.split(',') {
            push_unique(part);
        }
    }
    tags
}

pub(super) struct WebNovelDbBookPlan {
    pub(super) target_id: i64,
    title: String,
    author: String,
    source_url: Option<String>,
    tags: Vec<String>,
    active_episodes: Vec<WebNovelDbEpisode>,
    progress_percent: u8,
}

pub(super) enum WebNovelDbPlanEntry {
    Book(Box<WebNovelDbBookPlan>),
    Failure(String),
}

pub(super) fn parse_webnovel_reader_db_entries(
    db_bytes: &[u8],
) -> Result<Vec<WebNovelDbPlanEntry>, NovelArchiveError> {
    let db = SqliteDatabase::open(db_bytes)
        .map_err(|e| NovelArchiveError::InvalidDatabase(e.to_string()))?;
    let tables = db
        .list_tables()
        .map_err(|e| NovelArchiveError::InvalidDatabase(e.to_string()))?;

    let Some(fetch_target_table) = tables.get("fetch_target") else {
        return Err(NovelArchiveError::InvalidDatabase(
            "fetch_target テーブルが見つかりません".to_string(),
        ));
    };

    let target_rows = db
        .scan_table(fetch_target_table)
        .map_err(|e| NovelArchiveError::InvalidDatabase(e.to_string()))?;

    if target_rows.len() > MAX_BACKUP_BOOKS {
        return Err(NovelArchiveError::TooManyBooks {
            actual: target_rows.len(),
            max: MAX_BACKUP_BOOKS,
        });
    }

    let mut episodes_by_target: HashMap<i64, Vec<WebNovelDbEpisode>> = HashMap::new();
    if let Some(episode_table) = tables.get("episode") {
        let ep_rows = db
            .scan_table(episode_table)
            .map_err(|e| NovelArchiveError::InvalidDatabase(e.to_string()))?;
        for row in ep_rows {
            let Some(target_id) = episode_table.get_i64(&row, "fetch_target_id") else {
                continue;
            };
            let ep_id = episode_table.get_i64(&row, "_id").unwrap_or(row.rowid);
            let no = episode_table.get_i64(&row, "no");
            let order_no = episode_table.get_i64(&row, "order_no");
            let edit_title = episode_table
                .get_str(&row, "edit_title")
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let base_title = episode_table
                .get_str(&row, "title")
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let title = edit_title.or(base_title).unwrap_or("").to_string();
            let is_read = episode_table.get_i64(&row, "is_read").unwrap_or(0) != 0;
            let is_visible = episode_table.get_i64(&row, "is_visible").unwrap_or(1) != 0;

            episodes_by_target
                .entry(target_id)
                .or_default()
                .push(WebNovelDbEpisode {
                    id: ep_id,
                    no,
                    order_no,
                    title,
                    is_read,
                    is_visible,
                });
        }
    }

    for eps in episodes_by_target.values_mut() {
        eps.sort_by_key(|ep| {
            (
                ep.order_no.unwrap_or(i64::MAX),
                ep.no.unwrap_or(i64::MAX),
                ep.id,
            )
        });
    }

    let mut entries = Vec::with_capacity(target_rows.len());
    for row in target_rows {
        let target_id = fetch_target_table.get_i64(&row, "_id").unwrap_or(row.rowid);
        let title = fetch_target_table
            .get_str(&row, "title")
            .map(str::trim)
            .unwrap_or("");
        if title.is_empty() {
            entries.push(WebNovelDbPlanEntry::Failure(format!(
                "webnovel.db (id={target_id}): タイトルが空の作品をスキップしました"
            )));
            continue;
        }

        let author = fetch_target_table
            .get_str(&row, "user_name")
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        let source_url = fetch_target_table
            .get_str(&row, "url")
            .map(str::trim)
            .filter(|u| u.starts_with("https://"))
            .map(ToOwned::to_owned);
        let group_name = fetch_target_table.get_str(&row, "group_name");
        let raw_tags = fetch_target_table.get_str(&row, "tags");
        let tags = collect_db_tags(group_name, raw_tags);
        let unread_opt = fetch_target_table
            .get_i64(&row, "unread")
            .and_then(|v| u64::try_from(v).ok());

        let db_episodes = episodes_by_target.remove(&target_id).unwrap_or_default();
        let visible_episodes: Vec<&WebNovelDbEpisode> =
            db_episodes.iter().filter(|ep| ep.is_visible).collect();
        let active_episodes: Vec<&WebNovelDbEpisode> = if visible_episodes.is_empty() {
            db_episodes.iter().collect()
        } else {
            visible_episodes
        };

        let total_for_progress = active_episodes.len();
        let read_count = active_episodes.iter().filter(|ep| ep.is_read).count();
        let progress_percent = if read_count > 0 {
            read_count
                .saturating_mul(100)
                .checked_div(total_for_progress)
                .unwrap_or(0)
                .min(100) as u8
        } else if let Some(unread) = unread_opt {
            let total_u64 = total_for_progress as u64;
            total_u64
                .saturating_sub(unread)
                .saturating_mul(100)
                .checked_div(total_u64)
                .unwrap_or(0)
                .min(100) as u8
        } else {
            0
        };

        let active_episodes: Vec<WebNovelDbEpisode> =
            active_episodes.into_iter().cloned().collect();

        entries.push(WebNovelDbPlanEntry::Book(Box::new(WebNovelDbBookPlan {
            target_id,
            title: title.to_string(),
            author,
            source_url,
            tags,
            active_episodes,
            progress_percent,
        })));
    }

    Ok(entries)
}

pub(super) fn build_db_book_from_plan(
    plan: WebNovelDbBookPlan,
    ep_zip_bytes: Option<Vec<u8>>,
    limits: &ArchiveImportLimits,
    direction: WritingDirection,
) -> Result<ImportedBackupBook, String> {
    let target_id = plan.target_id;
    let extracted_result = if let Some(ep_zip_bytes) = ep_zip_bytes {
        let result = extract_nested_episode_zip(&ep_zip_bytes, limits, Some("novel_metadata"));
        drop(ep_zip_bytes);
        Some(result)
    } else {
        None
    };

    let mut chapters = Vec::new();
    if let Some(result) = extracted_result {
        match result {
            Ok(extracted) => {
                let mut body_by_id: HashMap<i64, String> = extracted
                    .into_iter()
                    .map(|(k, v)| (i64::from(k), v))
                    .collect();

                if !plan.active_episodes.is_empty() {
                    for (idx, ep) in plan.active_episodes.iter().enumerate() {
                        if let Some(body) = body_by_id.remove(&ep.id) {
                            let ch_title = if ep.title.is_empty() {
                                format!("第{}話", idx + 1)
                            } else {
                                ep.title.clone()
                            };
                            chapters.push(NovelChapter {
                                title: ch_title,
                                body_text: body,
                            });
                        }
                    }
                }

                if !body_by_id.is_empty() {
                    let mut leftover: Vec<(i64, String)> = body_by_id.into_iter().collect();
                    leftover.sort_by_key(|(id, _)| *id);
                    for (_, body) in leftover {
                        if looks_like_toc_text(&body) {
                            continue;
                        }
                        let ch_no = chapters.len() + 1;
                        chapters.push(NovelChapter {
                            title: format!("第{ch_no}話"),
                            body_text: body,
                        });
                    }
                }
            }
            Err(err) => {
                return Err(format!("ep_data/{target_id}/all.zip: {err}"));
            }
        }
    }

    if chapters.len() > MAX_BACKUP_CHAPTERS_PER_BOOK {
        return Err(format!(
            "ep_data/{target_id}/all.zip: 章数が上限 ({MAX_BACKUP_CHAPTERS_PER_BOOK}) を超えています"
        ));
    }

    let chapter_count = if !chapters.is_empty() {
        chapters.len()
    } else {
        plan.active_episodes.len()
    };

    let epub_bytes = if chapters.is_empty() {
        None
    } else {
        match build_archive_epub3_from_chapters(
            &plan.title,
            &plan.author,
            plan.source_url.as_deref(),
            &chapters,
            direction,
        ) {
            Ok(bytes) => Some(bytes),
            Err(_) => {
                return Err(format!(
                    "webnovel.db (id={target_id}): EPUB3 生成に失敗しました"
                ));
            }
        }
    };

    Ok(ImportedBackupBook {
        title: plan.title,
        author: plan.author,
        source_url: plan.source_url,
        stable_source_key: Some(format!("db:{target_id}")),
        tags: plan.tags,
        favorite: false,
        progress_percent: plan.progress_percent,
        chapter_count,
        epub_bytes,
    })
}
