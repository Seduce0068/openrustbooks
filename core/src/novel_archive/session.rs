use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Cursor;

use serde_json::Value;
use zip::ZipArchive;

use crate::web_novel::WritingDirection;

use super::catalog::parse_novel_catalog_csv;
use super::episode_zip::{
    build_archive_epub3_bytes, extract_episode_body_skipping_toc, extract_nested_episode_zip,
    extract_nested_html, read_bounded_bytes, validate_entry_path,
};
use super::json_backup::{
    archive_limits_for_backup_max_bytes, parse_single_backup_book, push_bounded_error,
    stable_key_component, stable_source_key_for_url,
};
use super::reader_db::{
    WebNovelDbBookPlan, WebNovelDbPlanEntry, build_db_book_from_plan,
    is_internal_metadata_json_path, is_webnovel_db_path, parse_ep_data_archive_id,
    parse_webnovel_reader_db_entries,
};
use super::{
    ArchiveImportLimits, BackupImportReport, ImportedBackupBook, MAX_BACKUP_BOOKS,
    MAX_BACKUP_JSON_BYTES, MAX_BACKUP_ZIP_BYTES, NovelArchiveError, NovelCatalogRow,
};

fn record_backup_failure(failed_count: &mut usize, errors: &mut Vec<String>, message: String) {
    *failed_count += 1;
    push_bounded_error(errors, message);
}

fn parse_json_backup_items(raw: &str) -> Result<Vec<Value>, NovelArchiveError> {
    let parsed: Value = serde_json::from_str(raw)
        .map_err(|_| NovelArchiveError::InvalidJson("JSON 構文が不正です".to_string()))?;

    let items: Vec<Value> = match parsed {
        Value::Array(arr) => arr,
        Value::Object(mut map) => {
            let list_key = ["novels", "books", "items", "library"]
                .into_iter()
                .find(|key| map.get(*key).is_some_and(|value| value.is_array()));
            if let Some(key) = list_key {
                match map.remove(key) {
                    Some(Value::Array(arr)) => arr,
                    _ => {
                        return Err(NovelArchiveError::InvalidJson(
                            "作品一覧（novels / books / items）が見つかりません".to_string(),
                        ));
                    }
                }
            } else if map.contains_key("title")
                || map.contains_key("name")
                || map.contains_key("bookTitle")
            {
                vec![Value::Object(map)]
            } else {
                return Err(NovelArchiveError::InvalidJson(
                    "作品一覧（novels / books / items）が見つかりません".to_string(),
                ));
            }
        }
        _ => {
            return Err(NovelArchiveError::InvalidJson(
                "JSON のルートは配列またはオブジェクトである必要があります".to_string(),
            ));
        }
    };

    if items.len() > MAX_BACKUP_BOOKS {
        return Err(NovelArchiveError::TooManyBooks {
            actual: items.len(),
            max: MAX_BACKUP_BOOKS,
        });
    }
    Ok(items)
}

enum BackupWork {
    ImmediateFailure(String),
    JsonItem(Value),
    CsvRow { name: String, row: NovelCatalogRow },
    DbBook(Box<WebNovelDbBookPlan>),
    EpDataFallback { target_id: i64, entry_index: usize },
    NumericEntries,
}

enum WorkOutcome {
    Book(ImportedBackupBook),
    Failed(String),
    Skipped,
}

/// バックアップを取り込み単位（1 冊ごと）に分割して返すセッション。
///
/// `next_book` は 1 冊分だけ EPUB3 を生成して返すため、呼び出し側は
/// 1 冊ごとにイベントループへ譲り、IndexedDB へ保存してバイト列を解放できる。
pub struct BackupImportSession {
    archive: Option<ZipArchive<Cursor<Vec<u8>>>>,
    remaining_total: u64,
    ep_data_by_target: HashMap<i64, usize>,
    numeric_entries: Vec<(usize, String)>,
    fallback_title: String,
    direction: WritingDirection,
    limits: ArchiveImportLimits,
    work: VecDeque<BackupWork>,
    total_books: usize,
    processed_books: usize,
    successful_books: usize,
    failed_count: usize,
    errors: Vec<String>,
    reject_empty: bool,
    finished: bool,
}

impl BackupImportSession {
    /// JSON バックアップから 1 冊ずつ取り込むセッションを作る。
    pub fn from_json_str(
        raw: &str,
        vertical: bool,
        max_bytes: Option<usize>,
    ) -> Result<Self, NovelArchiveError> {
        if let Some(limit) = max_bytes
            && raw.len() > limit
        {
            return Err(NovelArchiveError::JsonTooLarge { max: limit });
        }
        let items = parse_json_backup_items(raw)?;
        let total_books = items.len();
        let work = items.into_iter().map(BackupWork::JsonItem).collect();
        Ok(Self {
            archive: None,
            remaining_total: u64::MAX,
            ep_data_by_target: HashMap::new(),
            numeric_entries: Vec::new(),
            fallback_title: String::new(),
            direction: writing_direction(vertical),
            limits: ArchiveImportLimits::default(),
            work,
            total_books,
            processed_books: 0,
            successful_books: 0,
            failed_count: 0,
            errors: Vec::new(),
            reject_empty: false,
            finished: false,
        })
    }

    /// ZIP バックアップから 1 冊ずつ取り込むセッションを作る。
    pub fn from_zip_bytes(
        bytes: Vec<u8>,
        fallback_title: &str,
        vertical: bool,
        max_bytes: Option<usize>,
    ) -> Result<Self, NovelArchiveError> {
        if let Some(limit) = max_bytes
            && bytes.len() > limit
        {
            return Err(NovelArchiveError::ZipTooLarge { max: limit });
        }

        let limits = archive_limits_for_backup_max_bytes(max_bytes);
        let inner_json_limit =
            max_bytes.map(|limit| limit.saturating_mul(4).max(MAX_BACKUP_JSON_BYTES));
        let direction = writing_direction(vertical);

        let mut archive = ZipArchive::new(Cursor::new(bytes))
            .map_err(|e| NovelArchiveError::Zip(e.to_string()))?;
        if archive.len() > limits.max_entries {
            return Err(NovelArchiveError::TooManyEntries {
                actual: archive.len(),
                max: limits.max_entries,
            });
        }

        let mut remaining_total = limits.max_total_bytes;
        let mut declared_total: u64 = 0;
        let mut db_bytes: Option<Vec<u8>> = None;
        let mut ep_data_by_target: HashMap<i64, usize> = HashMap::new();
        let mut json_payloads: Vec<(String, Vec<u8>)> = Vec::new();
        let mut csv_payloads: Vec<(String, Vec<u8>)> = Vec::new();
        let mut numeric_entries: Vec<(usize, String)> = Vec::new();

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
            if clean.parse::<u32>().is_ok() {
                numeric_entries.push((i, clean));
                continue;
            }
            if is_internal_metadata_json_path(&clean) {
                continue;
            }

            let lower = clean.to_ascii_lowercase();
            let is_db = is_webnovel_db_path(&clean);
            let ep_data_id = parse_ep_data_archive_id(&clean);
            let is_json = lower.ends_with(".json");
            let is_csv = lower.ends_with(".csv");
            if is_db || ep_data_id.is_some() || is_json || is_csv {
                let declared = entry.size();
                if declared > limits.max_entry_bytes {
                    return Err(NovelArchiveError::EntryTooLarge {
                        name: clean,
                        max: limits.max_entry_bytes,
                    });
                }
                declared_total = declared_total.saturating_add(declared);
                if declared_total > limits.max_total_bytes {
                    return Err(NovelArchiveError::TotalTooLarge {
                        max: limits.max_total_bytes,
                    });
                }
            }

            if is_db {
                let data = read_bounded_bytes(
                    entry,
                    &clean,
                    limits.max_entry_bytes,
                    &mut remaining_total,
                    limits.max_total_bytes,
                )?;
                db_bytes = Some(data);
                continue;
            }
            if let Some(target_id) = ep_data_id {
                ep_data_by_target.insert(target_id, i);
                continue;
            }
            if is_json {
                let data = read_bounded_bytes(
                    entry,
                    &clean,
                    limits.max_entry_bytes,
                    &mut remaining_total,
                    limits.max_total_bytes,
                )?;
                json_payloads.push((clean, data));
            } else if is_csv {
                let data = read_bounded_bytes(
                    entry,
                    &clean,
                    limits.max_entry_bytes,
                    &mut remaining_total,
                    limits.max_total_bytes,
                )?;
                csv_payloads.push((clean, data));
            }
        }

        let mut work = VecDeque::new();
        if let Some(db_bytes) = db_bytes {
            let entries = parse_webnovel_reader_db_entries(&db_bytes)?;
            for entry in entries {
                match entry {
                    WebNovelDbPlanEntry::Book(plan) => work.push_back(BackupWork::DbBook(plan)),
                    WebNovelDbPlanEntry::Failure(message) => {
                        work.push_back(BackupWork::ImmediateFailure(message));
                    }
                }
            }
        } else if !ep_data_by_target.is_empty() {
            if ep_data_by_target.len() > MAX_BACKUP_BOOKS {
                return Err(NovelArchiveError::TooManyBooks {
                    actual: ep_data_by_target.len(),
                    max: MAX_BACKUP_BOOKS,
                });
            }
            let mut sorted: Vec<(i64, usize)> = ep_data_by_target
                .iter()
                .map(|(target_id, entry_index)| (*target_id, *entry_index))
                .collect();
            sorted.sort_by_key(|(target_id, _)| *target_id);
            for (target_id, entry_index) in sorted {
                work.push_back(BackupWork::EpDataFallback {
                    target_id,
                    entry_index,
                });
            }
        }

        for (name, data) in json_payloads {
            if let Some(limit) = inner_json_limit
                && data.len() > limit
            {
                work.push_back(BackupWork::ImmediateFailure(format!(
                    "{name}: {}",
                    NovelArchiveError::JsonTooLarge { max: limit }
                )));
                continue;
            }
            let Ok(text) = std::str::from_utf8(&data) else {
                work.push_back(BackupWork::ImmediateFailure(format!(
                    "{name}: UTF-8 として読み取れません"
                )));
                continue;
            };
            match parse_json_backup_items(text) {
                Ok(items) => {
                    for item in items {
                        work.push_back(BackupWork::JsonItem(item));
                    }
                }
                Err(err) => {
                    work.push_back(BackupWork::ImmediateFailure(format!("{name}: {err}")));
                }
            }
        }

        for (name, data) in csv_payloads {
            let Ok(text) = std::str::from_utf8(&data) else {
                work.push_back(BackupWork::ImmediateFailure(format!(
                    "{name}: UTF-8 として読み取れません"
                )));
                continue;
            };
            match parse_novel_catalog_csv(text) {
                Ok(rows) => {
                    if rows.len() > MAX_BACKUP_BOOKS {
                        return Err(NovelArchiveError::TooManyBooks {
                            actual: rows.len(),
                            max: MAX_BACKUP_BOOKS,
                        });
                    }
                    for row in rows {
                        work.push_back(BackupWork::CsvRow {
                            name: name.clone(),
                            row,
                        });
                    }
                }
                Err(err) => {
                    work.push_back(BackupWork::ImmediateFailure(format!("{name}: {err}")));
                }
            }
        }

        if !numeric_entries.is_empty() {
            work.push_back(BackupWork::NumericEntries);
        }

        let total_books = work.len();
        let archive_needed = !numeric_entries.is_empty()
            || work.iter().any(|item| match item {
                BackupWork::EpDataFallback { .. } => true,
                BackupWork::DbBook(plan) => ep_data_by_target.contains_key(&plan.target_id),
                _ => false,
            });
        Ok(Self {
            archive: if archive_needed { Some(archive) } else { None },
            remaining_total,
            ep_data_by_target,
            numeric_entries,
            fallback_title: fallback_title.to_string(),
            direction,
            limits,
            work,
            total_books,
            processed_books: 0,
            successful_books: 0,
            failed_count: 0,
            errors: Vec::new(),
            reject_empty: true,
            finished: false,
        })
    }

    /// 取り込み対象として計画された冊数（失敗分を含む）を返す。
    pub fn total_books(&self) -> usize {
        self.total_books
    }

    /// これまでに処理した冊数（成功・失敗を含む）を返す。
    pub fn processed_books(&self) -> usize {
        self.processed_books
    }

    /// 失敗した冊数・ペイロード数を返す。
    pub fn failed_count(&self) -> usize {
        self.failed_count
    }

    /// 失敗理由の要約（上限件数）を返す。
    pub fn errors(&self) -> &[String] {
        &self.errors
    }

    /// 次の 1 冊を取り込む。全件処理済みなら `Ok(None)` を返す。
    pub fn next_book(&mut self) -> Result<Option<ImportedBackupBook>, NovelArchiveError> {
        if self.finished {
            return Ok(None);
        }
        while let Some(work) = self.work.pop_front() {
            self.processed_books = self.processed_books.saturating_add(1);
            match self.process_work(work)? {
                WorkOutcome::Book(book) => {
                    if self.successful_books >= MAX_BACKUP_BOOKS {
                        return Err(NovelArchiveError::TooManyBooks {
                            actual: self.successful_books.saturating_add(1),
                            max: MAX_BACKUP_BOOKS,
                        });
                    }
                    self.successful_books += 1;
                    return Ok(Some(book));
                }
                WorkOutcome::Failed(message) => {
                    record_backup_failure(&mut self.failed_count, &mut self.errors, message);
                }
                WorkOutcome::Skipped => {}
            }
        }
        self.finished = true;
        if self.reject_empty && self.successful_books == 0 && self.failed_count == 0 {
            return Err(NovelArchiveError::EmptyEpisodes);
        }
        Ok(None)
    }

    fn process_work(&mut self, work: BackupWork) -> Result<WorkOutcome, NovelArchiveError> {
        let limits = self.limits;
        let direction = self.direction;
        match work {
            BackupWork::ImmediateFailure(message) => Ok(WorkOutcome::Failed(message)),
            BackupWork::JsonItem(value) => match parse_single_backup_book(&value, direction) {
                Ok(book) => Ok(WorkOutcome::Book(book)),
                Err(reason) => Ok(WorkOutcome::Failed(reason)),
            },
            BackupWork::CsvRow { name, row } => {
                if row.title.trim().is_empty() {
                    return Ok(WorkOutcome::Failed(format!(
                        "{name}: タイトルが空の行をスキップしました"
                    )));
                }
                let tags = if row.folder.trim().is_empty() {
                    Vec::new()
                } else {
                    vec![row.folder.trim().to_string()]
                };
                let progress_percent = if row.page_count > 0 {
                    let read = row
                        .page_count
                        .saturating_sub(row.unread_count.min(row.page_count));
                    ((u64::from(read) * 100) / u64::from(row.page_count)).min(100) as u8
                } else {
                    0
                };
                let source_url = (!row.url.trim().is_empty()
                    && row.url.trim().starts_with("https://"))
                .then(|| row.url.trim().to_string());
                let stable_source_key = source_url
                    .as_deref()
                    .and_then(stable_source_key_for_url)
                    .or_else(|| {
                        let title_part = stable_key_component(&row.title);
                        (!title_part.is_empty()).then(|| {
                            format!(
                                "csv:title:{title_part}|{}",
                                stable_key_component(&row.folder)
                            )
                        })
                    });
                Ok(WorkOutcome::Book(ImportedBackupBook {
                    title: row.title,
                    author: String::new(),
                    source_url,
                    stable_source_key,
                    tags,
                    favorite: false,
                    progress_percent,
                    chapter_count: row.page_count as usize,
                    epub_bytes: None,
                }))
            }
            BackupWork::DbBook(plan) => {
                let ep_index = self.ep_data_by_target.get(&plan.target_id).copied();
                let ep_zip_bytes = match ep_index {
                    Some(index) => {
                        let Some(archive) = self.archive.as_mut() else {
                            return Err(NovelArchiveError::Zip(
                                "archive is unavailable".to_string(),
                            ));
                        };
                        Some(read_archive_entry_bounded(
                            archive,
                            index,
                            &mut self.remaining_total,
                            &limits,
                        )?)
                    }
                    None => None,
                };
                match build_db_book_from_plan(*plan, ep_zip_bytes, &limits, direction) {
                    Ok(book) => Ok(WorkOutcome::Book(book)),
                    Err(message) => Ok(WorkOutcome::Failed(message)),
                }
            }
            BackupWork::EpDataFallback {
                target_id,
                entry_index,
            } => {
                let extracted = {
                    let Some(archive) = self.archive.as_mut() else {
                        return Err(NovelArchiveError::Zip("archive is unavailable".to_string()));
                    };
                    let ep_zip_bytes = read_archive_entry_bounded(
                        archive,
                        entry_index,
                        &mut self.remaining_total,
                        &limits,
                    )?;
                    extract_nested_episode_zip(&ep_zip_bytes, &limits, Some("novel_metadata"))
                };
                match extracted {
                    Ok(episodes) if !episodes.is_empty() => {
                        let base_title = if self.fallback_title.trim().is_empty() {
                            "インポート小説"
                        } else {
                            self.fallback_title.trim()
                        };
                        let title = format!("{base_title} ({target_id})");
                        let epub_bytes =
                            build_archive_epub3_bytes(&title, "", None, &episodes, direction)?;
                        Ok(WorkOutcome::Book(ImportedBackupBook {
                            title,
                            author: String::new(),
                            source_url: None,
                            stable_source_key: Some(format!("ep_data:{target_id}")),
                            tags: vec!["WebNovelReader".to_string()],
                            favorite: false,
                            progress_percent: 0,
                            chapter_count: episodes.len(),
                            epub_bytes: Some(epub_bytes),
                        }))
                    }
                    Ok(_) => Ok(WorkOutcome::Skipped),
                    Err(err) => Ok(WorkOutcome::Failed(format!(
                        "ep_data/{target_id}/all.zip: {err}"
                    ))),
                }
            }
            BackupWork::NumericEntries => {
                let numeric_entries = self.numeric_entries.clone();
                let title = if self.fallback_title.trim().is_empty() {
                    "インポート小説"
                } else {
                    self.fallback_title.trim()
                }
                .to_string();
                let episodes = {
                    let Some(archive) = self.archive.as_mut() else {
                        return Err(NovelArchiveError::Zip("archive is unavailable".to_string()));
                    };
                    extract_numeric_entries_from_archive(archive, &numeric_entries, &limits)?
                };
                if episodes.is_empty() {
                    return Ok(WorkOutcome::Skipped);
                }
                let epub_bytes = build_archive_epub3_bytes(&title, "", None, &episodes, direction)?;
                Ok(WorkOutcome::Book(ImportedBackupBook {
                    title: title.clone(),
                    author: String::new(),
                    source_url: None,
                    stable_source_key: Some(format!("zip:title:{}", stable_key_component(&title))),
                    tags: vec!["WebNovelReader".to_string()],
                    favorite: false,
                    progress_percent: 0,
                    chapter_count: episodes.len(),
                    epub_bytes: Some(epub_bytes),
                }))
            }
        }
    }
}

fn writing_direction(vertical: bool) -> WritingDirection {
    if vertical {
        WritingDirection::VerticalRtl
    } else {
        WritingDirection::HorizontalLtr
    }
}

fn read_archive_entry_bounded(
    archive: &mut ZipArchive<Cursor<Vec<u8>>>,
    index: usize,
    remaining_total: &mut u64,
    limits: &ArchiveImportLimits,
) -> Result<Vec<u8>, NovelArchiveError> {
    let entry = archive
        .by_index(index)
        .map_err(|e| NovelArchiveError::Zip(format!("entry[{index}]: {e}")))?;
    let name = entry
        .name()
        .map_err(|e| NovelArchiveError::Zip(format!("entry[{index}]: {e}")))?
        .to_string();
    read_bounded_bytes(
        entry,
        &name,
        limits.max_entry_bytes,
        remaining_total,
        limits.max_total_bytes,
    )
}

fn extract_numeric_entries_from_archive(
    archive: &mut ZipArchive<Cursor<Vec<u8>>>,
    numeric_entries: &[(usize, String)],
    limits: &ArchiveImportLimits,
) -> Result<Vec<(u32, String)>, NovelArchiveError> {
    let mut remaining_total = limits.max_total_bytes;
    let mut episodes = Vec::new();
    let mut seen_episodes = HashSet::new();
    for (index, clean) in numeric_entries {
        let Ok(ep_no) = clean.parse::<u32>() else {
            continue;
        };
        if !seen_episodes.insert(ep_no) {
            return Err(NovelArchiveError::DuplicateEpisode { episode: ep_no });
        }
        let entry = archive
            .by_index(*index)
            .map_err(|e| NovelArchiveError::Zip(format!("entry[{index}]: {e}")))?;
        let raw = read_bounded_bytes(
            entry,
            clean,
            limits.max_entry_bytes,
            &mut remaining_total,
            limits.max_total_bytes,
        )?;
        let html = extract_nested_html(&raw, clean, limits, &mut remaining_total)?;
        if let Some(body) = extract_episode_body_skipping_toc(&html, Some("novel_metadata")) {
            episodes.push((ep_no, body));
        }
    }
    episodes.sort_by_key(|(no, _)| *no);
    Ok(episodes)
}

/// WebNovelReader 互換 ZIP バックアップを解析し、書籍データと EPUB3 バイト列を返す。
///
/// 以下の ZIP 構造を自動判別して処理する（fail-closed 上限・パス脱出拒否を適用）:
/// 1. WebNovelReader 実バックアップ形式（`webnovel.db` + `ep_data/<id>/all.zip`、`__webnovel__/` メタデータ除外）
/// 2. 入れ子 ZIP / 数値エピソード形式（`1`, `2`, ...）
/// 3. ZIP 内の `.json` バックアップファイル
/// 4. ZIP 内のカタログ `.csv`（`タイトル,URL,フォルダ,ページ数,未読件数`）
pub fn import_web_novel_backup_zip(
    bytes: &[u8],
    fallback_title: &str,
    vertical: bool,
) -> Result<BackupImportReport, NovelArchiveError> {
    import_web_novel_backup_zip_with_limit(
        bytes,
        fallback_title,
        vertical,
        Some(MAX_BACKUP_ZIP_BYTES),
    )
}

/// 任意のサイズ上限を指定して WebNovelReader 互換 ZIP バックアップを解析する。
///
/// `max_bytes` に連動して ZIP 展開上限（`ArchiveImportLimits` の `max_total_bytes` /
/// `max_entry_bytes`）および内包 JSON のサイズ上限をスケーリングする。
/// `None` の場合はサイズ制限を解除するが、パストラバーサル拒否・エントリ数制限など構造的安全性チェックは維持する。
pub fn import_web_novel_backup_zip_with_limit(
    bytes: &[u8],
    fallback_title: &str,
    vertical: bool,
    max_bytes: Option<usize>,
) -> Result<BackupImportReport, NovelArchiveError> {
    let mut session =
        BackupImportSession::from_zip_bytes(bytes.to_vec(), fallback_title, vertical, max_bytes)?;
    let mut report = BackupImportReport::default();
    while let Some(book) = session.next_book()? {
        report.books.push(book);
    }
    report.failed_count = session.failed_count();
    report.errors = session.errors().to_vec();
    Ok(report)
}
