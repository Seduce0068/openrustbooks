//! Storage abstraction layer for multiple backends (local, Google Drive, etc.)

use crate::{CoreError, CoreResult, document::DocumentFormat};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// 既定の読み取り上限（256 MiB）。
///
/// `ReadOptions.limit` と `StorageCapabilities.max_file_size` がどちらも
/// `None` のときに適用する。EPUB 側の 256 MiB 上限と揃える（R6 PR-M04）。
pub const DEFAULT_MAX_READ_BYTES: u64 = 256 * 1024 * 1024;

/// read-only root への書き込みを拒否する際の固定文言。
///
/// `desktop/src/commands/document.rs` の `save_document` と同じ文言を使い、
/// fs コマンド経由でも意味論を揃える（R3-AU01）。設定値・パスは含めない。
pub const READ_ONLY_ROOT_MESSAGE: &str = "Storage root is read-only";

/// storage root 自身を delete / move_item / create_dir の対象にしたときの固定文言。
///
/// `resolve_path(".")` は canonical root を返すため、root 配下全体が消える経路を
/// 塞ぐ必要がある（R6 レビュー / R2-ER01）。設定値やパスは含めない。
pub const STORAGE_ROOT_OPERATION_MESSAGE: &str = "Refusing to modify the storage root itself";

/// `move_item(overwrite=false)` で既存宛先を見つけたときの固定文言。
///
/// POSIX `rename` は既存宛先を暗黙上書きするため、チェック後も rename 直前に
/// 再確認して同じ文言で拒否する。呼び出し元の生パスは含めない。
pub const MOVE_DESTINATION_EXISTS_MESSAGE: &str = "Destination already exists";

/// 上書き移動の復元にも失敗したときの固定文言。
///
/// 元と宛先の所在が不確実になったことを fail-closed で伝える。
pub const MOVE_ROLLBACK_FAILED_MESSAGE: &str = "Move failed and destination could not be restored";

/// 解決済みパスが操作直前に変化したときの固定文言。
///
/// `resolve_path` 後に symlink 差し替え等で解決先が別実体へ変わった場合、
/// 意図しない対象を開いたりrename したりしないよう fail-closed で拒否する。
/// 設定値・パス・元内容は含めない。
pub const STORAGE_PATH_CHANGED_MESSAGE: &str = "Resolved path changed during operation";

/// Capabilities of a storage backend
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageCapabilities {
    /// Can list directory contents
    pub can_list: bool,
    /// Can read files
    pub can_read: bool,
    /// Can write files
    pub can_write: bool,
    /// Can create directories
    pub can_create_dir: bool,
    /// Can delete files/directories
    pub can_delete: bool,
    /// Can move/rename files
    pub can_move: bool,
    /// Supports watching for changes
    pub can_watch: bool,
    /// Provides file metadata (size, modified time, etc.)
    pub has_metadata: bool,
    /// Supports partial reads (range requests)
    pub supports_range: bool,
    /// Is the storage local (fast, no network)
    pub is_local: bool,
    /// Requires authentication
    pub requires_auth: bool,
    /// Maximum file size (None = unlimited)
    pub max_file_size: Option<u64>,
    /// Maximum total storage (None = unlimited)
    pub max_total_size: Option<u64>,
}

impl Default for StorageCapabilities {
    fn default() -> Self {
        Self {
            can_list: true,
            can_read: true,
            can_write: true,
            can_create_dir: true,
            can_delete: true,
            can_move: true,
            can_watch: false,
            has_metadata: true,
            supports_range: false,
            is_local: true,
            requires_auth: false,
            max_file_size: None,
            max_total_size: None,
        }
    }
}

/// File entry for directory listings
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileEntry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub size: Option<u64>,
    pub modified: Option<chrono::DateTime<chrono::Utc>>,
    pub format: Option<DocumentFormat>,
    pub mime_type: Option<String>,
}

/// Options for reading files
#[derive(Debug, Clone, Default)]
pub struct ReadOptions {
    /// Byte offset to start reading from
    pub offset: Option<u64>,
    /// Maximum bytes to read
    pub limit: Option<u64>,
    /// Whether to read as text (bytes are decoded as UTF-8; invalid sequences become U+FFFD)
    pub as_text: bool,
}

/// Options for writing files
#[derive(Debug, Clone, Default)]
pub struct WriteOptions {
    /// Create parent directories if they don't exist
    pub create_parents: bool,
    /// Overwrite existing file
    pub overwrite: bool,
    /// Atomic write (write to temp then rename)
    pub atomic: bool,
}

/// Options for listing directories
#[derive(Debug, Clone, Default, serde::Deserialize)]
pub struct ListOptions {
    /// Include hidden files
    pub include_hidden: bool,
    /// Recursive listing
    pub recursive: bool,
    /// Maximum entries to return
    pub max_entries: Option<usize>,
    /// Filter by format
    pub format_filter: Option<DocumentFormat>,
}

/// Main storage backend trait
#[async_trait]
pub trait StorageBackend: Send + Sync {
    /// Unique identifier for this backend
    fn id(&self) -> &str;

    /// Human-readable name
    fn name(&self) -> &str;

    /// Get capabilities
    fn capabilities(&self) -> StorageCapabilities;

    /// Initialize the backend (auth, connections, etc.)
    async fn initialize(&mut self) -> CoreResult<()>;

    /// Check if backend is healthy/available
    async fn health_check(&self) -> CoreResult<bool>;

    /// List directory contents
    async fn list(&self, path: &Path, options: ListOptions) -> CoreResult<Vec<FileEntry>>;

    /// Read a file
    async fn read(&self, path: &Path, options: ReadOptions) -> CoreResult<Vec<u8>>;

    /// Read a file as UTF-8 text, replacing invalid sequences with U+FFFD
    async fn read_text(&self, path: &Path, options: ReadOptions) -> CoreResult<String>;

    /// Write a file
    async fn write(&self, path: &Path, data: &[u8], options: WriteOptions) -> CoreResult<()>;

    /// Write text with encoding
    async fn write_text(&self, path: &Path, text: &str, options: WriteOptions) -> CoreResult<()>;

    /// Create a directory
    async fn create_dir(&self, path: &Path, recursive: bool) -> CoreResult<()>;

    /// Delete a file or directory
    async fn delete(&self, path: &Path, recursive: bool) -> CoreResult<()>;

    /// Move/rename a file or directory
    async fn move_item(&self, from: &Path, to: &Path, overwrite: bool) -> CoreResult<()>;

    /// Get file metadata
    async fn metadata(&self, path: &Path) -> CoreResult<FileEntry>;

    /// Check if path exists
    async fn exists(&self, path: &Path) -> CoreResult<bool>;

    /// Open the path in system file manager (if local)
    async fn open_in_system(&self, path: &Path) -> CoreResult<()>;

    /// Watch for changes (returns a stream of events).
    ///
    /// # 未実装契約（呼び出し禁止）
    ///
    /// 現時点では **すべての backend で未実装** であり、呼び出すと必ず
    /// `CoreError::Storage("Watch not implemented yet")` を返す。
    /// `capabilities().can_watch == false`（既定値）の間は呼び出してはならない。
    /// 型（`StorageWatchStream` / `StorageEvent`）は将来実装のため残してあるが、
    /// 実装が入り `can_watch` が `true` に変わるまでは利用不可とする（ADR-0178）。
    async fn watch(&self, path: &Path) -> CoreResult<Box<dyn StorageWatchStream>>;
}

/// Stream of storage watch events
#[async_trait]
pub trait StorageWatchStream: Send + Sync {
    async fn next(&mut self) -> Option<StorageEvent>;
}

/// Storage change events
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum StorageEvent {
    Created(PathBuf),
    Modified(PathBuf),
    Deleted(PathBuf),
    Moved { from: PathBuf, to: PathBuf },
    Error(String),
}

/// Multi-backend storage manager
pub struct StorageManager {
    backends: Vec<Box<dyn StorageBackend>>,
    default_backend: Option<String>,
}

impl StorageManager {
    pub fn new() -> Self {
        Self {
            backends: Vec::new(),
            default_backend: None,
        }
    }

    pub fn add_backend(&mut self, backend: Box<dyn StorageBackend>) {
        let id = backend.id().to_string();
        if self.default_backend.is_none() {
            self.default_backend = Some(id.clone());
        }
        self.backends.push(backend);
    }

    pub fn get_backend(&self, id: &str) -> Option<&dyn StorageBackend> {
        self.backends
            .iter()
            .find(|b| b.id() == id)
            .map(|b| b.as_ref())
    }

    pub fn get_backend_mut(&mut self, id: &str) -> Option<&mut (dyn StorageBackend + '_)> {
        for b in self.backends.iter_mut() {
            if b.id() == id {
                return Some(b.as_mut());
            }
        }
        None
    }

    pub fn default_backend(&self) -> Option<&dyn StorageBackend> {
        self.default_backend
            .as_ref()
            .and_then(|id| self.get_backend(id))
    }

    pub fn set_default_backend(&mut self, id: &str) -> CoreResult<()> {
        if self.get_backend(id).is_some() {
            self.default_backend = Some(id.to_string());
            Ok(())
        } else {
            Err(CoreError::storage(format!("Backend not found: {}", id)))
        }
    }

    pub fn list_backends(&self) -> Vec<&dyn StorageBackend> {
        self.backends.iter().map(|b| b.as_ref()).collect()
    }
}

impl Default for StorageManager {
    fn default() -> Self {
        Self::new()
    }
}

/// Local filesystem storage backend.
///
/// Native only: relies on `tokio::fs` and OS process spawning, neither of
/// which exists on `wasm32-unknown-unknown`.
#[cfg(not(target_arch = "wasm32"))]
pub mod local;

/// `StorageManager::set_default_backend()` の既定切替テスト（R6 R4-unit#3）。
///
/// `local` モジュール内の `LocalStorage` は id が `"local"` でファイルシステムも
/// 必要なため、`"known"` を返す独立した最小 stub を使う（本番コードは変更しない）。
#[cfg(test)]
mod storage_manager_tests {
    use super::*;

    struct KnownBackend;

    #[async_trait]
    impl StorageBackend for KnownBackend {
        fn id(&self) -> &str {
            "known"
        }

        fn name(&self) -> &str {
            "Known Test Backend"
        }

        fn capabilities(&self) -> StorageCapabilities {
            StorageCapabilities::default()
        }

        async fn initialize(&mut self) -> CoreResult<()> {
            Ok(())
        }

        async fn health_check(&self) -> CoreResult<bool> {
            Ok(true)
        }

        async fn list(&self, _path: &Path, _options: ListOptions) -> CoreResult<Vec<FileEntry>> {
            Err(CoreError::storage("not used in this test"))
        }

        async fn read(&self, _path: &Path, _options: ReadOptions) -> CoreResult<Vec<u8>> {
            Err(CoreError::storage("not used in this test"))
        }

        async fn read_text(&self, _path: &Path, _options: ReadOptions) -> CoreResult<String> {
            Err(CoreError::storage("not used in this test"))
        }

        async fn write(
            &self,
            _path: &Path,
            _data: &[u8],
            _options: WriteOptions,
        ) -> CoreResult<()> {
            Err(CoreError::storage("not used in this test"))
        }

        async fn write_text(
            &self,
            _path: &Path,
            _text: &str,
            _options: WriteOptions,
        ) -> CoreResult<()> {
            Err(CoreError::storage("not used in this test"))
        }

        async fn create_dir(&self, _path: &Path, _recursive: bool) -> CoreResult<()> {
            Err(CoreError::storage("not used in this test"))
        }

        async fn delete(&self, _path: &Path, _recursive: bool) -> CoreResult<()> {
            Err(CoreError::storage("not used in this test"))
        }

        async fn move_item(&self, _from: &Path, _to: &Path, _overwrite: bool) -> CoreResult<()> {
            Err(CoreError::storage("not used in this test"))
        }

        async fn metadata(&self, _path: &Path) -> CoreResult<FileEntry> {
            Err(CoreError::storage("not used in this test"))
        }

        async fn exists(&self, _path: &Path) -> CoreResult<bool> {
            Err(CoreError::storage("not used in this test"))
        }

        async fn open_in_system(&self, _path: &Path) -> CoreResult<()> {
            Err(CoreError::storage("not used in this test"))
        }

        async fn watch(&self, _path: &Path) -> CoreResult<Box<dyn StorageWatchStream>> {
            Err(CoreError::storage("not used in this test"))
        }
    }

    /// 登録済み backend を既定に設定できること（成功経路の維持）。
    #[test]
    fn set_default_backend_with_known_backend_succeeds() {
        let mut manager = StorageManager::new();
        manager.add_backend(Box::new(KnownBackend));

        // add_backend() が最初の backend を既定にすることも併せて確認する。
        assert_eq!(manager.default_backend().map(|b| b.id()), Some("known"));

        manager
            .set_default_backend("known")
            .expect("登録済み backend は既定に設定できる");
        assert_eq!(manager.default_backend().map(|b| b.id()), Some("known"));
    }

    /// 未検出 backend が `CoreError::Storage` になり、固定文言のみで
    /// パス・秘密・本文を含まないこと（R6 R4-unit#3 / GOAL.md）。
    #[test]
    fn set_default_backend_with_missing_backend_returns_storage_error() {
        let mut manager = StorageManager::new();
        manager.add_backend(Box::new(KnownBackend));

        let error = manager
            .set_default_backend("missing")
            .expect_err("未登録 backend は既定に設定できない");
        let rendered = error.to_string();

        assert!(
            rendered.contains("Backend not found: missing"),
            "想定外のエラー: {rendered}"
        );
        // エラー文言は id だけから組み立てられ、それ以外の情報は一切載らない。
        assert_eq!(rendered, "Storage error: Backend not found: missing");

        match error {
            CoreError::Storage(message) => assert_eq!(message, "Backend not found: missing"),
            other => panic!("expected Storage error, got {other:?}"),
        }

        // 失敗しても既定 backend は変化しない。
        assert_eq!(manager.default_backend().map(|b| b.id()), Some("known"));
    }
}
