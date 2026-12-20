//! Bookshelf localStorage persistence, in-memory EPUB cache, and IndexedDB helpers.

#[cfg(target_arch = "wasm32")]
use super::{
    BOOKSHELF_KEY, MAX_BOOKSHELF_BYTES,
    query::{
        filename_from_position_key, find_bookshelf_match_index, parse_bookshelf_json,
        strip_extension, upsert_bookshelf_item, upsert_bookshelf_item_with_outcome,
    },
};
use super::{BackupImportLimit, BookshelfItem, BookshelfViewMode};
#[cfg(target_arch = "wasm32")]
use crate::epub_store::EpubPersistenceError;
#[cfg(target_arch = "wasm32")]
use crate::errors::{SaveErrorTarget, report_save_failure};
#[cfg(target_arch = "wasm32")]
use crate::storage::{POSITION_KEY_PREFIX, SavedPosition, now_millis};

/// 本棚の表示モード（カード／リスト）を保存する localStorage キー。
#[cfg(target_arch = "wasm32")]
const BOOKSHELF_VIEW_MODE_KEY: &str = "openrustbooks:bookshelf:viewMode";

/// バックアップ取り込みサイズ上限設定を保存する localStorage キー。
#[cfg(target_arch = "wasm32")]
const BACKUP_IMPORT_LIMIT_KEY: &str = "openrustbooks:bookshelf:backupImportLimit";

/// 本棚一覧を localStorage から読み込む。既存の読書位置（`openrustbooks:position:*`）も自動反映する。
#[cfg(target_arch = "wasm32")]
pub(crate) fn load_bookshelf() -> Vec<BookshelfItem> {
    let Some(window) = web_sys::window() else {
        return Vec::new();
    };
    let Ok(Some(storage)) = window.local_storage() else {
        return Vec::new();
    };
    let mut items = storage
        .get_item(BOOKSHELF_KEY)
        .ok()
        .flatten()
        .map(|raw| parse_bookshelf_json(&raw))
        .unwrap_or_default();

    let Ok(length) = storage.length() else {
        return items;
    };
    let mut changed = false;
    for index in 0..length {
        let Ok(Some(key)) = storage.key(index) else {
            continue;
        };
        if !key.starts_with(POSITION_KEY_PREFIX) {
            continue;
        }
        if items.iter().any(|item| item.position_key == key) {
            continue;
        }
        let Some(filename) = filename_from_position_key(&key) else {
            continue;
        };
        let saved_at = storage
            .get_item(&key)
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str::<SavedPosition>(&raw).ok())
            .map(|pos| pos.saved_at)
            .unwrap_or(0.0);
        let title = strip_extension(&filename);
        let id = format!("pos-{}", uuid::Uuid::new_v4());
        upsert_bookshelf_item(
            &mut items,
            BookshelfItem {
                id,
                title,
                author: String::new(),
                filename,
                position_key: key,
                favorite: false,
                tags: Vec::new(),
                progress_percent: 0,
                last_opened_at: saved_at,
                added_at: if saved_at > 0.0 {
                    saved_at
                } else {
                    now_millis()
                },
                chapter_count: 0,
                source_url: None,
                stable_source_key: None,
            },
        );
        changed = true;
    }

    if changed {
        let _ = save_bookshelf(&items);
    }
    items
}

/// 本棚一覧を localStorage へ保存する。
#[cfg(target_arch = "wasm32")]
pub(crate) fn save_bookshelf(items: &[BookshelfItem]) -> bool {
    let Some(window) = web_sys::window() else {
        report_save_failure("本棚", SaveErrorTarget::Reader);
        return false;
    };
    let Ok(Some(storage)) = window.local_storage() else {
        report_save_failure("本棚", SaveErrorTarget::Reader);
        return false;
    };
    let Ok(raw) = serde_json::to_string(items) else {
        return false;
    };
    if raw.len() > MAX_BOOKSHELF_BYTES {
        report_save_failure("本棚", SaveErrorTarget::Reader);
        return false;
    }
    if storage.set_item(BOOKSHELF_KEY, &raw).is_err() {
        report_save_failure("本棚", SaveErrorTarget::Reader);
        return false;
    }
    true
}

/// 本棚アイテムを localStorage へ追加・更新する。
/// 既存項目と一致した場合は既存の ID を保つため、解決後の ID を返す。
#[cfg(target_arch = "wasm32")]
pub(crate) fn upsert_bookshelf_in_storage(item: BookshelfItem) -> String {
    let mut items = load_bookshelf();
    let resolved_id = find_bookshelf_match_index(&items, &item)
        .map(|idx| items[idx].id.clone())
        .unwrap_or_else(|| item.id.clone());
    let mut incoming = item;
    incoming.id = resolved_id.clone();
    let _ = upsert_bookshelf_item_with_outcome(&mut items, incoming);
    let _ = save_bookshelf(&items);
    resolved_id
}

/// 読書位置キーに一致する本棚アイテムの進捗率・最終閲覧日時を更新する。
#[cfg(target_arch = "wasm32")]
pub(crate) fn update_bookshelf_progress_by_position_key(pos_key: &str, progress_percent: u8) {
    if pos_key.is_empty() {
        return;
    }
    let mut items = load_bookshelf();
    let mut updated = false;
    let now = now_millis();
    for item in &mut items {
        if item.position_key == pos_key {
            item.progress_percent = progress_percent.min(100);
            item.last_opened_at = now;
            updated = true;
        }
    }
    if updated {
        let _ = save_bookshelf(&items);
    }
}

/// 表示モードを読み込む。
#[cfg(target_arch = "wasm32")]
pub(crate) fn load_bookshelf_view_mode() -> BookshelfViewMode {
    web_sys::window()
        .and_then(|w| w.local_storage().ok().flatten())
        .and_then(|s| s.get_item(BOOKSHELF_VIEW_MODE_KEY).ok().flatten())
        .map(|raw| BookshelfViewMode::from_str(&raw))
        .unwrap_or(BookshelfViewMode::Card)
}

/// 表示モードを保存する。
#[cfg(target_arch = "wasm32")]
pub(crate) fn save_bookshelf_view_mode(mode: BookshelfViewMode) {
    if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
        let _ = storage.set_item(BOOKSHELF_VIEW_MODE_KEY, mode.as_str());
    }
}

/// バックアップ取り込みサイズ上限を読み込む（既定: 64 MiB）。
#[cfg(target_arch = "wasm32")]
pub(crate) fn load_backup_import_limit() -> BackupImportLimit {
    web_sys::window()
        .and_then(|w| w.local_storage().ok().flatten())
        .and_then(|s| s.get_item(BACKUP_IMPORT_LIMIT_KEY).ok().flatten())
        .map(|raw| BackupImportLimit::from_storage_str(&raw))
        .unwrap_or_default()
}

/// バックアップ取り込みサイズ上限を保存する。
#[cfg(target_arch = "wasm32")]
pub(crate) fn save_backup_import_limit(limit: BackupImportLimit) {
    if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
        let _ = storage.set_item(BACKUP_IMPORT_LIMIT_KEY, &limit.to_storage_string());
    }
}

#[cfg(target_arch = "wasm32")]
struct CachedEpubEntry {
    filename: String,
    bytes: Vec<u8>,
}

#[cfg(target_arch = "wasm32")]
thread_local! {
    static BOOKSHELF_EPUB_CACHE: std::cell::RefCell<std::collections::HashMap<String, CachedEpubEntry>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

#[cfg(target_arch = "wasm32")]
thread_local! {
    static PERSISTED_EPUB_IDS: std::cell::RefCell<std::collections::HashSet<String>> =
        std::cell::RefCell::new(std::collections::HashSet::new());
}

/// インポート済み・閲覧済みの EPUB バイト列をセッション内メモリへ保持する（下限 64 MiB・取り込み上限連動）。
#[cfg(target_arch = "wasm32")]
pub(crate) fn cache_bookshelf_epub(id: &str, filename: String, bytes: Vec<u8>) {
    let cache_limit = load_backup_import_limit().effective_cache_limit_bytes();
    if bytes.is_empty() || bytes.len() > cache_limit {
        return;
    }
    BOOKSHELF_EPUB_CACHE.with(|cache| {
        let mut map = cache.borrow_mut();
        let current_total: usize = map.values().map(|e| e.bytes.len()).sum();
        if current_total.saturating_add(bytes.len()) > cache_limit {
            map.clear();
        }
        map.insert(id.to_string(), CachedEpubEntry { filename, bytes });
    });
}

/// セッション内メモリに保持された EPUB バイト列を取得する。
#[cfg(target_arch = "wasm32")]
pub(crate) fn get_cached_bookshelf_epub(id: &str) -> Option<(String, Vec<u8>)> {
    BOOKSHELF_EPUB_CACHE.with(|cache| {
        cache
            .borrow()
            .get(id)
            .map(|entry| (entry.filename.clone(), entry.bytes.clone()))
    })
}

/// セッション内キャッシュに EPUB が存在するか確認する。
#[cfg(target_arch = "wasm32")]
pub(crate) fn has_cached_bookshelf_epub(id: &str) -> bool {
    BOOKSHELF_EPUB_CACHE.with(|cache| cache.borrow().contains_key(id))
}

/// セッション内キャッシュから指定書籍を削除する。
#[cfg(target_arch = "wasm32")]
pub(crate) fn remove_cached_bookshelf_epub(id: &str) {
    BOOKSHELF_EPUB_CACHE.with(|cache| {
        cache.borrow_mut().remove(id);
    });
}

/// メモリキャッシュまたは IndexedDB 永続化のいずれかで EPUB を開けるか返す。
#[cfg(target_arch = "wasm32")]
pub(crate) fn has_bookshelf_epub_available(id: &str) -> bool {
    has_cached_bookshelf_epub(id) || PERSISTED_EPUB_IDS.with(|ids| ids.borrow().contains(id))
}

#[cfg(target_arch = "wasm32")]
fn mark_persisted_bookshelf_epub_id(id: &str) {
    PERSISTED_EPUB_IDS.with(|ids| {
        ids.borrow_mut().insert(id.to_string());
    });
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn unmark_persisted_bookshelf_epub_id(id: &str) {
    PERSISTED_EPUB_IDS.with(|ids| {
        ids.borrow_mut().remove(id);
    });
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn replace_persisted_bookshelf_epub_ids(ids: Vec<String>) {
    PERSISTED_EPUB_IDS.with(|current| {
        *current.borrow_mut() = ids.into_iter().collect();
    });
}

/// EPUB バイト列を IndexedDB へ永続化する（成功時は永続化済み ID としても記録する）。
#[cfg(target_arch = "wasm32")]
pub(crate) async fn persist_bookshelf_epub(
    id: &str,
    bytes: &[u8],
) -> Result<(), EpubPersistenceError> {
    crate::epub_store::put_epub(id, bytes).await?;
    mark_persisted_bookshelf_epub_id(id);
    Ok(())
}

/// メモリキャッシュを優先し、無ければ IndexedDB から EPUB バイト列を復元する。
#[cfg(target_arch = "wasm32")]
pub(crate) async fn load_bookshelf_epub(id: &str) -> Result<Option<Vec<u8>>, EpubPersistenceError> {
    if let Some((_, bytes)) = get_cached_bookshelf_epub(id) {
        return Ok(Some(bytes));
    }
    let bytes = crate::epub_store::get_epub(id).await?;
    if bytes.is_some() {
        mark_persisted_bookshelf_epub_id(id);
    } else {
        unmark_persisted_bookshelf_epub_id(id);
    }
    Ok(bytes)
}

/// IndexedDB から EPUB バイト列を削除する。
#[cfg(target_arch = "wasm32")]
pub(crate) async fn delete_bookshelf_epub(id: &str) -> Result<(), EpubPersistenceError> {
    unmark_persisted_bookshelf_epub_id(id);
    crate::epub_store::delete_epub(id).await
}

/// IndexedDB に永続化済みの EPUB キー一覧を取得する。
#[cfg(target_arch = "wasm32")]
pub(crate) async fn load_persisted_bookshelf_epub_ids() -> Result<Vec<String>, EpubPersistenceError>
{
    crate::epub_store::get_all_keys().await
}

#[cfg(not(target_arch = "wasm32"))]
#[allow(dead_code)]
pub(crate) fn load_bookshelf() -> Vec<BookshelfItem> {
    Vec::new()
}

#[cfg(not(target_arch = "wasm32"))]
#[allow(dead_code)]
pub(crate) fn save_bookshelf(_items: &[BookshelfItem]) -> bool {
    false
}

#[cfg(not(target_arch = "wasm32"))]
#[allow(dead_code)]
pub(crate) fn load_bookshelf_view_mode() -> BookshelfViewMode {
    BookshelfViewMode::Card
}

#[cfg(not(target_arch = "wasm32"))]
#[allow(dead_code)]
pub(crate) fn save_bookshelf_view_mode(_mode: BookshelfViewMode) {}

#[cfg(not(target_arch = "wasm32"))]
#[allow(dead_code)]
pub(crate) fn load_backup_import_limit() -> BackupImportLimit {
    BackupImportLimit::default()
}

#[cfg(not(target_arch = "wasm32"))]
#[allow(dead_code)]
pub(crate) fn save_backup_import_limit(_limit: BackupImportLimit) {}

#[cfg(not(target_arch = "wasm32"))]
#[allow(dead_code)]
pub(crate) fn cache_bookshelf_epub(_id: &str, _filename: String, _bytes: Vec<u8>) {}

#[cfg(not(target_arch = "wasm32"))]
#[allow(dead_code)]
pub(crate) fn get_cached_bookshelf_epub(_id: &str) -> Option<(String, Vec<u8>)> {
    None
}

#[cfg(not(target_arch = "wasm32"))]
#[allow(dead_code)]
pub(crate) fn has_cached_bookshelf_epub(_id: &str) -> bool {
    false
}

#[cfg(not(target_arch = "wasm32"))]
#[allow(dead_code)]
pub(crate) fn remove_cached_bookshelf_epub(_id: &str) {}

#[cfg(not(target_arch = "wasm32"))]
#[allow(dead_code)]
pub(crate) fn has_bookshelf_epub_available(_id: &str) -> bool {
    false
}
