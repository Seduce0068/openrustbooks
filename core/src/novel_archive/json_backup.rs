use serde_json::Value;

use crate::web_novel::{NovelChapter, WritingDirection};

use super::episode_zip::{build_archive_epub3_from_chapters, extract_episode_body_from_html};
use super::session::BackupImportSession;
use super::{
    ArchiveImportLimits, BackupImportReport, ImportedBackupBook, MAX_BACKUP_CHAPTERS_PER_BOOK,
    MAX_BACKUP_JSON_BYTES, NovelArchiveError,
};

/// UI 通知用に保持するエラー要約の最大件数。
const MAX_BACKUP_ERRORS_REPORTED: usize = 20;

/// 安定ソースキーに含めるメタデータ断片の最大文字数。
const MAX_STABLE_KEY_COMPONENT_CHARS: usize = 160;

pub(super) fn push_bounded_error(errors: &mut Vec<String>, message: String) {
    if errors.len() < MAX_BACKUP_ERRORS_REPORTED {
        errors.push(message);
    }
}

fn first_non_empty_str<'a>(
    map: &'a serde_json::Map<String, Value>,
    keys: &[&str],
) -> Option<&'a str> {
    for key in keys {
        if let Some(val) = map.get(*key).and_then(Value::as_str) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Some(trimmed);
            }
        }
    }
    None
}

pub(super) fn stable_key_component(raw: &str) -> String {
    raw.trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_STABLE_KEY_COMPONENT_CHARS)
        .collect()
}

pub(super) fn stable_source_key_for_url(url: &str) -> Option<String> {
    let trimmed = url.trim();
    (!trimmed.is_empty()).then(|| format!("url:{trimmed}"))
}

fn json_backup_stable_source_key(
    map: &serde_json::Map<String, Value>,
    title: &str,
    author: &str,
    source_url: Option<&str>,
) -> Option<String> {
    for key in ["id", "_id", "bookId", "novelId"] {
        let Some(value) = map.get(key) else {
            continue;
        };
        let raw_id = match value {
            Value::String(text) => text.trim().to_string(),
            Value::Number(number) if number.is_i64() || number.is_u64() => number.to_string(),
            _ => continue,
        };
        if !raw_id.is_empty() {
            return Some(format!("json:{}", stable_key_component(&raw_id)));
        }
    }
    if let Some(url) = source_url.and_then(stable_source_key_for_url) {
        return Some(url);
    }
    let title_part = stable_key_component(title);
    if title_part.is_empty() {
        return None;
    }
    let author_part = stable_key_component(author);
    Some(format!("json:title:{title_part}|{author_part}"))
}

fn collect_backup_tags(map: &serde_json::Map<String, Value>) -> Vec<String> {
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

    if let Some(arr) = map.get("tags").and_then(Value::as_array) {
        for item in arr {
            if let Some(tag) = item.as_str() {
                push_unique(tag);
            }
        }
    }
    for key in ["folder", "category", "folderName"] {
        if let Some(folder) = map.get(key).and_then(Value::as_str) {
            push_unique(folder);
        }
    }
    tags
}

fn extract_backup_progress(map: &serde_json::Map<String, Value>) -> u8 {
    for key in [
        "progressPercent",
        "progress_percent",
        "progress",
        "readProgress",
    ] {
        if let Some(num) = map.get(key).and_then(Value::as_f64)
            && num.is_finite()
        {
            let pct = if (0.0..=1.0).contains(&num) && num > 0.0 && num < 1.0 {
                (num * 100.0).round()
            } else {
                num.round()
            };
            return pct.clamp(0.0, 100.0) as u8;
        }
    }
    let page_count = map
        .get("pageCount")
        .or_else(|| map.get("page_count"))
        .or_else(|| map.get("totalChapters"))
        .and_then(Value::as_u64);
    if let Some(total) = page_count
        && total > 0
    {
        if let Some(unread) = map
            .get("unreadCount")
            .or_else(|| map.get("unread_count"))
            .and_then(Value::as_u64)
        {
            let read = total.saturating_sub(unread.min(total));
            return ((read * 100) / total).min(100) as u8;
        }
        if let Some(current) = map
            .get("currentPage")
            .or_else(|| map.get("currentChapter"))
            .and_then(Value::as_u64)
        {
            return ((current.min(total) * 100) / total).min(100) as u8;
        }
    }
    0
}

fn extract_backup_chapters(
    map: &serde_json::Map<String, Value>,
) -> Result<Vec<NovelChapter>, String> {
    let list_opt = map
        .get("chapters")
        .or_else(|| map.get("episodes"))
        .or_else(|| map.get("pages"))
        .and_then(Value::as_array);

    if let Some(items) = list_opt {
        if items.len() > MAX_BACKUP_CHAPTERS_PER_BOOK {
            return Err(format!(
                "章数が上限 ({MAX_BACKUP_CHAPTERS_PER_BOOK}) を超えています"
            ));
        }
        let mut chapters = Vec::new();
        for (idx, item) in items.iter().enumerate() {
            let fallback_title = format!("第{}話", idx + 1);
            match item {
                Value::String(text) => {
                    let body = text.trim();
                    if !body.is_empty() {
                        chapters.push(NovelChapter {
                            title: fallback_title,
                            body_text: body.to_string(),
                        });
                    }
                }
                Value::Object(ch_map) => {
                    let ch_title =
                        first_non_empty_str(ch_map, &["title", "subtitle", "name", "heading"])
                            .unwrap_or(&fallback_title)
                            .to_string();
                    let raw_body =
                        first_non_empty_str(ch_map, &["body", "content", "text", "html"])
                            .unwrap_or("");
                    if raw_body.is_empty() {
                        continue;
                    }
                    let body_text = if raw_body.contains('<') && raw_body.contains('>') {
                        extract_episode_body_from_html(raw_body, Some("novel_metadata"))
                    } else {
                        raw_body.to_string()
                    };
                    if !body_text.trim().is_empty() {
                        chapters.push(NovelChapter {
                            title: ch_title,
                            body_text,
                        });
                    }
                }
                _ => {}
            }
        }
        return Ok(chapters);
    }

    if let Some(raw_body) = first_non_empty_str(map, &["body", "content", "text"]) {
        let body_text = if raw_body.contains('<') && raw_body.contains('>') {
            extract_episode_body_from_html(raw_body, Some("novel_metadata"))
        } else {
            raw_body.to_string()
        };
        if !body_text.trim().is_empty() {
            return Ok(vec![NovelChapter {
                title: "第1話".to_string(),
                body_text,
            }]);
        }
    }

    Ok(Vec::new())
}

pub(super) fn parse_single_backup_book(
    value: &Value,
    direction: WritingDirection,
) -> Result<ImportedBackupBook, String> {
    let Some(map) = value.as_object() else {
        return Err("作品エントリがオブジェクトではありません".to_string());
    };
    let Some(title) = first_non_empty_str(map, &["title", "name", "bookTitle"]) else {
        return Err("タイトルが空の作品をスキップしました".to_string());
    };
    let author = first_non_empty_str(map, &["author", "writer", "creator"])
        .unwrap_or("")
        .to_string();
    let source_url = first_non_empty_str(map, &["sourceUrl", "source_url", "url"])
        .filter(|u| u.starts_with("https://"))
        .map(ToOwned::to_owned);
    let stable_source_key =
        json_backup_stable_source_key(map, title, &author, source_url.as_deref());
    let tags = collect_backup_tags(map);
    let favorite = map
        .get("favorite")
        .or_else(|| map.get("isFavorite"))
        .or_else(|| map.get("bookmarked"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let progress_percent = extract_backup_progress(map);
    let chapters = extract_backup_chapters(map)?;
    let chapter_count = if !chapters.is_empty() {
        chapters.len()
    } else {
        map.get("pageCount")
            .or_else(|| map.get("page_count"))
            .or_else(|| map.get("chapterCount"))
            .and_then(Value::as_u64)
            .and_then(|v| usize::try_from(v).ok())
            .unwrap_or(0)
    };
    let epub_bytes = if chapters.is_empty() {
        None
    } else {
        let bytes = build_archive_epub3_from_chapters(
            title,
            &author,
            source_url.as_deref(),
            &chapters,
            direction,
        )
        .map_err(|_| "EPUB3 生成に失敗しました".to_string())?;
        Some(bytes)
    };

    Ok(ImportedBackupBook {
        title: title.to_string(),
        author,
        source_url,
        stable_source_key,
        tags,
        favorite,
        progress_percent,
        chapter_count,
        epub_bytes,
    })
}

/// バックアップ入力の許容サイズ上限に応じて ZIP 展開上限をスケーリングする。
///
/// `max_bytes` が `None`（無制限）の場合でも `max_entries` とパス検証は維持し、
/// 構造的安全性（パストラバーサル拒否・エントリ数制限）を保つ。
pub(super) fn archive_limits_for_backup_max_bytes(max_bytes: Option<usize>) -> ArchiveImportLimits {
    let default = ArchiveImportLimits::default();
    match max_bytes {
        Some(limit) => {
            let scaled = (limit as u64).saturating_mul(4);
            ArchiveImportLimits {
                max_entries: default.max_entries,
                max_entry_bytes: scaled.max(default.max_entry_bytes),
                max_total_bytes: scaled.max(default.max_total_bytes),
            }
        }
        None => ArchiveImportLimits {
            max_entries: default.max_entries,
            max_entry_bytes: u64::MAX,
            max_total_bytes: u64::MAX,
        },
    }
}

/// WebNovelReader 互換 JSON バックアップを解析し、書籍データと EPUB3 バイト列を返す。
pub fn import_web_novel_backup_json(
    raw: &str,
    vertical: bool,
) -> Result<BackupImportReport, NovelArchiveError> {
    import_web_novel_backup_json_with_limit(raw, vertical, Some(MAX_BACKUP_JSON_BYTES))
}

/// 任意のサイズ上限を指定して WebNovelReader 互換 JSON バックアップを解析する。
///
/// `max_bytes` が `Some(limit)` の場合は `limit` バイト超過を拒否する。
/// `None` の場合はサイズ上限チェックを行わないが、構文・作品数・章数など構造的安全性チェックは維持する。
pub fn import_web_novel_backup_json_with_limit(
    raw: &str,
    vertical: bool,
    max_bytes: Option<usize>,
) -> Result<BackupImportReport, NovelArchiveError> {
    let mut session = BackupImportSession::from_json_str(raw, vertical, max_bytes)?;
    let mut report = BackupImportReport::default();
    while let Some(book) = session.next_book()? {
        report.books.push(book);
    }
    report.failed_count = session.failed_count();
    report.errors = session.errors().to_vec();
    Ok(report)
}
