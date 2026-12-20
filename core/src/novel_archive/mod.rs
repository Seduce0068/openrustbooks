//! 汎用ローカル小説アーカイブ（カタログ CSV + 入れ子 ZIP）の取り込みモジュール。
//!
//! 外部通信は一切行わず、以下の pure Rust（native / wasm32 共通）処理のみを提供する:
//! 1. カタログ CSV（`タイトル,URL,フォルダ,ページ数,未読件数`）の厳密パース
//! 2. 入れ子 ZIP（数値エントリ → HTML または入れ子 ZIP 内 HTML）の安全展開と本文抽出
//! 3. `web_novel::build_epub3_bytes` への変換ブリッジ（fail-closed 上限・パス脱出拒否）

use serde::{Deserialize, Serialize};

use crate::web_novel::WebNovelError;

mod catalog;
mod episode_zip;
mod json_backup;
mod reader_db;
mod session;
#[cfg(test)]
mod tests;

pub use catalog::parse_novel_catalog_csv;
pub use episode_zip::{
    build_archive_epub3_bytes, build_archive_epub3_from_chapters, extract_episode_body_from_html,
    extract_nested_episode_zip,
};
pub use json_backup::{import_web_novel_backup_json, import_web_novel_backup_json_with_limit};
pub use session::{
    BackupImportSession, import_web_novel_backup_zip, import_web_novel_backup_zip_with_limit,
};

/// カタログ CSV 入力の最大バイト数（16 MiB、fail-closed 上限）。
pub const MAX_CATALOG_CSV_BYTES: usize = 16 * 1024 * 1024;

/// WebNovelReader バックアップ JSON 入力の最大バイト数（16 MiB、fail-closed 上限）。
pub const MAX_BACKUP_JSON_BYTES: usize = 16 * 1024 * 1024;

/// WebNovelReader バックアップ ZIP 入力の最大バイト数（64 MiB、fail-closed 上限）。
pub const MAX_BACKUP_ZIP_BYTES: usize = 64 * 1024 * 1024;

/// 1 回のバックアップ取り込みで許容する最大作品数。
pub const MAX_BACKUP_BOOKS: usize = 500;

/// 1 作品あたりの最大章数。
pub const MAX_BACKUP_CHAPTERS_PER_BOOK: usize = 5_000;

/// 入れ子 ZIP 展開時の fail-closed 上限。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArchiveImportLimits {
    /// 外側 ZIP で許容する最大エントリ数。
    pub max_entries: usize,
    /// 単一エントリの最大展開バイト数。
    pub max_entry_bytes: u64,
    /// 1 作品あたりの合計最大展開バイト数。
    pub max_total_bytes: u64,
}

impl Default for ArchiveImportLimits {
    fn default() -> Self {
        Self {
            max_entries: 5_000,
            max_entry_bytes: 8 * 1024 * 1024,
            max_total_bytes: 64 * 1024 * 1024,
        }
    }
}

/// カタログ CSV 1 行分のメタデータ。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NovelCatalogRow {
    pub title: String,
    pub url: String,
    pub folder: String,
    pub page_count: u32,
    pub unread_count: u32,
}

/// ローカル小説アーカイブ取り込み固有のエラー。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NovelArchiveError {
    #[error("CSV が空です")]
    EmptyCsv,
    #[error("CSV のサイズが上限 ({max} bytes) を超えています")]
    CsvTooLarge { max: usize },
    #[error("ZIP 内で重複するエピソード番号を検出しました: {episode}")]
    DuplicateEpisode { episode: u32 },
    #[error("CSV ヘッダが想定形式（タイトル,URL,フォルダ,ページ数,未読件数）と一致しません: {0}")]
    InvalidHeader(String),
    #[error("CSV {line} 行目の列数が不正です（期待: 5, 実際: {count}）")]
    InvalidColumnCount { line: usize, count: usize },
    #[error("CSV {line} 行目の数値列 `{column}` が不正です: {value}")]
    InvalidNumber {
        line: usize,
        column: &'static str,
        value: String,
    },
    #[error("ZIP の読み取りに失敗しました: {0}")]
    Zip(String),
    #[error("ZIP のエントリ数が上限 ({max}) を超えています: {actual}")]
    TooManyEntries { actual: usize, max: usize },
    #[error("ZIP 内の不正なエントリパスを拒否しました: {0}")]
    UnsafePath(String),
    #[error("ZIP エントリ `{name}` の展開サイズが上限 ({max} bytes) を超えています")]
    EntryTooLarge { name: String, max: u64 },
    #[error("ZIP 全体の展開サイズが上限 ({max} bytes) を超えています")]
    TotalTooLarge { max: u64 },
    #[error("取り込めるエピソード本文がありません")]
    EmptyEpisodes,
    #[error("JSON のサイズが上限 ({max} bytes) を超えています")]
    JsonTooLarge { max: usize },
    #[error("ZIP のサイズが上限 ({max} bytes) を超えています")]
    ZipTooLarge { max: usize },
    #[error("JSON の解析に失敗しました: {0}")]
    InvalidJson(String),
    #[error("取り込み対象の作品数が上限 ({max}) を超えています: {actual}")]
    TooManyBooks { actual: usize, max: usize },
    #[error("データベースの解析に失敗しました: {0}")]
    InvalidDatabase(String),
    #[error("EPUB3 生成に失敗しました: {0}")]
    EpubBuild(#[from] WebNovelError),
}

/// WebNovelReader バックアップから取り込んだ 1 作品分のデータ。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportedBackupBook {
    pub title: String,
    pub author: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    /// 同じ作品を再取り込みした際に同一性を保つための安定キー。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stable_source_key: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub favorite: bool,
    #[serde(default)]
    pub progress_percent: u8,
    #[serde(default)]
    pub chapter_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub epub_bytes: Option<Vec<u8>>,
}

/// WebNovelReader バックアップ取り込み結果のサマリ。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupImportReport {
    pub books: Vec<ImportedBackupBook>,
    pub failed_count: usize,
    pub errors: Vec<String>,
}
