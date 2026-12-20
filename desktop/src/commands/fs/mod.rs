//! File system commands.

use crate::commands::ipc_error;
use crate::state::AppState;
use openrustbooks_core::{
    CoreError, CoreResult,
    document::DocumentFormat,
    io::{
        FileEntry, ListOptions, READ_ONLY_ROOT_MESSAGE, STORAGE_ROOT_OPERATION_MESSAGE,
        StorageBackend, WriteOptions, local::LocalStorage,
    },
};
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, State, command};

/// IPC 境界向けの [`FileEntry`] DTO（ADR-0103）。
///
/// `path` は除外し、表示に必要なフィールドだけを JS へ渡す。
/// core の `FileEntry` は storage の列挙結果として内部で維持する。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileEntryView {
    pub name: String,
    pub is_dir: bool,
    pub size: Option<u64>,
    pub modified: Option<chrono::DateTime<chrono::Utc>>,
    pub format: Option<DocumentFormat>,
    pub mime_type: Option<String>,
}

impl From<FileEntry> for FileEntryView {
    fn from(entry: FileEntry) -> Self {
        Self {
            name: entry.name,
            is_dir: entry.is_dir,
            size: entry.size,
            modified: entry.modified,
            format: entry.format,
            mime_type: entry.mime_type,
        }
    }
}

/// 作成／削除イベントのペイロード。ディレクトリ部分やユーザー名を含めない。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileEventView {
    pub name: String,
}

/// 移動イベントのペイロード。移動元・移動先とも basename のみを渡す。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileRenamedView {
    pub from: String,
    pub to: String,
}

/// 絶対パスから basename だけを取り出す（親ディレクトリ／ユーザー名を出さない）。
fn file_name_of(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// 設定された local root ごとに storage を生成し、`path` と `read_only` を対応付けて保持する。
///
/// 各 `LocalStorage` が `read_only` を保持するため、以降のコマンドは対象パスから
/// root を特定して read_only を強制できる（R3-AU01）。
async fn create_storage(config: &AppState) -> Result<Vec<LocalStorage>, String> {
    let app_config = config.config();
    let mut storages = Vec::with_capacity(app_config.storage.local_roots.len());

    for root in &app_config.storage.local_roots {
        let mut local = LocalStorage::new_with_read_only(root.path.clone(), root.read_only);
        local.initialize().await.map_err(ipc_error)?;
        storages.push(local);
    }

    Ok(storages)
}

/// 既存の最も深い祖先を正規化し、残りを lexical に連結する。
///
/// `desktop/src/commands/document.rs::canonicalize_existing_prefix` と同じ意味論。
/// ファイル本体が未作成でも拒否しないため、新規作成にも使える。
fn canonicalize_existing_prefix(path: &Path) -> CoreResult<PathBuf> {
    let mut ancestor = path;
    let mut tail = Vec::new();
    loop {
        match ancestor.canonicalize() {
            Ok(canonical) => {
                let mut resolved = canonical;
                for name in tail.into_iter().rev() {
                    resolved.push(name);
                }
                return Ok(resolved);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                // dangling symlink は未作成の通常ファイルとして扱わず fail-closed で拒否する（CWE-59）。
                if ancestor
                    .symlink_metadata()
                    .is_ok_and(|meta| meta.file_type().is_symlink())
                {
                    return Err(CoreError::validation("Unable to resolve path"));
                }
                let name = ancestor
                    .file_name()
                    .ok_or_else(|| CoreError::validation("Unable to resolve path"))?;
                tail.push(name.to_os_string());
                ancestor = ancestor
                    .parent()
                    .ok_or_else(|| CoreError::validation("Unable to resolve path"))?;
            }
            // エラー文言にはパスを含めない（ADR-0103）
            Err(_) => return Err(CoreError::validation("Unable to resolve path")),
        }
    }
}

/// 解決済みの対象パスと、それを所有する root の storage。
#[derive(Debug)]
struct ResolvedTarget<'a> {
    storage: &'a LocalStorage,
    /// 親 root を経由せずそのまま IO に渡す絶対パス。
    path: PathBuf,
}

/// 設定済み root を検証し、canonical な root と storage の組を返す。
fn canonicalize_storage_roots(
    storages: &[LocalStorage],
) -> CoreResult<Vec<(PathBuf, &LocalStorage)>> {
    if storages.is_empty() {
        return Err(CoreError::storage("No storage backend available"));
    }

    let mut canonical_roots = Vec::with_capacity(storages.len());
    for storage in storages {
        let root = storage.root();
        if !root.is_absolute() {
            return Err(CoreError::storage("Storage root must be an absolute path"));
        }
        let canonical = root
            .canonicalize()
            .map_err(|_| CoreError::storage("Storage root does not exist"))?;
        if !canonical.is_dir() {
            return Err(CoreError::storage("Storage root is not a directory"));
        }
        canonical_roots.push((canonical, storage));
    }
    Ok(canonical_roots)
}

/// `..` による親ディレクトリ traversal を機械的に拒否する。
fn reject_parent_traversal(path: &Path) -> CoreResult<()> {
    if path
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(CoreError::validation(
            "Parent directory traversal is not allowed",
        ));
    }
    Ok(())
}

/// 対象パスが属し得る root を列挙する（書き込み・読み取り共通）。
///
/// canonical target（symlink の解決先）が別の設定 root に属する場合はその root も候補に含める
/// （R4 再レビュー）。`allow_root_target` が true のときだけ root 自身も一覧対象として受理する。
fn collect_target_candidates<'a>(
    canonical_roots: &[(PathBuf, &'a LocalStorage)],
    path: &Path,
    allow_root_target: bool,
) -> Vec<ResolvedTarget<'a>> {
    let mut candidates: Vec<ResolvedTarget<'a>> = Vec::new();

    for (root, _storage) in canonical_roots {
        let candidate = if path.is_absolute() {
            path.to_path_buf()
        } else {
            root.join(path)
        };

        // read 専用解決では root 自身（`.` / 空文字 / 絶対 root / symlink 経由）を
        // 一覧対象として受理し、canonical な root パスを IO に渡す。
        if allow_root_target && let Ok(canonical) = candidate.canonicalize() {
            let mut matched_root = false;
            for (other_root, other_storage) in canonical_roots {
                if canonical == *other_root {
                    candidates.push(ResolvedTarget {
                        storage: other_storage,
                        path: canonical.clone(),
                    });
                    matched_root = true;
                }
            }
            if matched_root {
                continue;
            }
        }

        let Some(name) = candidate.file_name() else {
            continue;
        };
        let Some(parent) = candidate.parent() else {
            continue;
        };

        let Ok(canonical_parent) = canonicalize_existing_prefix(parent) else {
            continue;
        };
        if !canonical_parent.starts_with(root) {
            continue;
        }
        let resolved = canonical_parent.join(name);

        // canonical target（既存ファイル・symlink の解決先）を採用する。
        // 未作成ファイルは resolved をそのまま使うが、dangling symlink は root 外への
        // 作成経路になり得るため拒否する（CWE-59）。
        let effective = match resolved.canonicalize() {
            Ok(target) => target,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                if resolved
                    .symlink_metadata()
                    .is_ok_and(|meta| meta.file_type().is_symlink())
                {
                    continue;
                }
                resolved.clone()
            }
            Err(_) => continue,
        };

        // canonical target が別の設定 root に属する場合も候補に含める。
        // writable 親 root 内の symlink 経由で read-only 子 root を書き換える
        // 経路を塞ぐため、その root の read_only も必ず検査する（R4 再レビュー high）。
        for (other_root, other_storage) in canonical_roots {
            if effective.starts_with(other_root) {
                candidates.push(ResolvedTarget {
                    storage: other_storage,
                    path: effective.clone(),
                });
            }
        }
    }

    candidates
}

/// 最深（root の component 数が最大）の候補を選ぶ。同深度なら設定順の先頭を保持する。
fn select_deepest_target<'a>(
    candidates: Vec<ResolvedTarget<'a>>,
) -> CoreResult<ResolvedTarget<'a>> {
    candidates
        .into_iter()
        .reduce(|best, candidate| {
            let best_depth = best.storage.root().components().count();
            let candidate_depth = candidate.storage.root().components().count();
            if candidate_depth > best_depth {
                candidate
            } else {
                best
            }
        })
        .ok_or_else(|| CoreError::validation("Path escapes storage root"))
}

/// 対象パスが属する root を解決し、read_only を検査する。
///
/// - root は絶対・存在・ディレクトリのみ受理し、相対／存在しない root は拒否する。
/// - `..` は機械的に拒否する。
/// - 親を canonicalize して root 配下を確認するため、未作成のファイルも許可する。
/// - 候補 root が一つでも read_only なら fail-closed で拒否する。
///   親 root が writable でも子の read-only root 配下へ書ける経路を残さない（R4 指摘）。
/// - canonical target（symlink の解決先）が別の設定 root に属する場合はその root も候補に含め、
///   read_only なら拒否する。`ResolvedTarget.path` には canonical target を使う（R4 再レビュー）。
/// - 残った候補から最長（最深）一致 root を選び、その解決済みパスを IO に使う。
/// - read_only なら `save_document` と同じ固定文言で拒否する（R3-AU01）。
fn resolve_target_storage<'a>(
    storages: &'a [LocalStorage],
    path: &Path,
) -> CoreResult<ResolvedTarget<'a>> {
    let canonical_roots = canonicalize_storage_roots(storages)?;
    reject_parent_traversal(path)?;

    // canonical target が storage root 自身なら専用の固定文言で拒否する（R2-ER01）。
    // root 自身は親ディレクトリが root 外になるため、下の候補探索では
    // "Path escapes storage root" に陥る。候補探索の前に判定する。
    for (root, _storage) in &canonical_roots {
        let candidate = if path.is_absolute() {
            path.to_path_buf()
        } else {
            root.join(path)
        };
        if candidate.canonicalize().is_ok_and(|canonical| {
            canonical_roots
                .iter()
                .any(|(other_root, _)| canonical == *other_root)
        }) {
            return Err(CoreError::validation(STORAGE_ROOT_OPERATION_MESSAGE));
        }
    }

    let candidates = collect_target_candidates(&canonical_roots, path, false);
    if candidates.is_empty() {
        return Err(CoreError::validation("Path escapes storage root"));
    }

    // 候補に read_only root が一つでもあれば拒否する（fail-closed）。
    if candidates
        .iter()
        .any(|candidate| candidate.storage.is_read_only())
    {
        return Err(CoreError::validation(READ_ONLY_ROOT_MESSAGE));
    }

    select_deepest_target(candidates)
}

/// 読み取り専用の root 解決。`resolve_target_storage` と候補収集・最深一致・
/// canonical target の別 root 候補化は同じだが、read_only を拒否しない。
///
/// 一覧の対象として root 自身（`.` / 空文字 / 絶対 root / symlink 経由）も受理し、
/// その root の canonical パスを IO に渡す。読み取りは read-only root からも許可する。
fn resolve_read_target<'a>(
    storages: &'a [LocalStorage],
    path: &Path,
) -> CoreResult<ResolvedTarget<'a>> {
    let canonical_roots = canonicalize_storage_roots(storages)?;
    reject_parent_traversal(path)?;

    let candidates = collect_target_candidates(&canonical_roots, path, true);
    select_deepest_target(candidates)
}

async fn read_directory_impl(
    state: &AppState,
    path: String,
    options: Option<ListOptions>,
) -> Result<Vec<FileEntry>, String> {
    let storages = create_storage(state).await?;
    let path_buf = PathBuf::from(&path);
    let resolved = resolve_read_target(&storages, &path_buf).map_err(ipc_error)?;

    resolved
        .storage
        .list(&resolved.path, options.unwrap_or_default())
        .await
        .map_err(ipc_error)
}

/// Read directory contents（読み取りは read-only root からも許可する）
#[command]
pub async fn read_directory(
    state: State<'_, Arc<AppState>>,
    path: String,
    options: Option<ListOptions>,
) -> Result<Vec<FileEntryView>, String> {
    // 内部の resolves / read_only ロジックは変更せず、境界でのみ View へ変換する。
    let entries = read_directory_impl(state.inner().as_ref(), path, options).await?;
    Ok(entries.into_iter().map(FileEntryView::from).collect())
}

/// command 本体。generic の `AppHandle<R>` を使い、test からも同じ経路で呼べるようにする。
async fn create_file_impl<R: tauri::Runtime>(
    state: &AppState,
    app: &AppHandle<R>,
    path: String,
    content: Option<String>,
) -> Result<FileEntry, String> {
    let path_buf = PathBuf::from(&path);
    let storages = create_storage(state).await?;
    // 対象 root が read-only なら、親ディレクトリ作成の前に拒否する。
    let resolved = resolve_target_storage(&storages, &path_buf).map_err(ipc_error)?;

    // Create parent directories（解決済みの絶対パスを使う）
    if let Some(parent) = resolved.path.parent() {
        resolved
            .storage
            .create_dir(parent, true)
            .await
            .map_err(ipc_error)?;
    }

    // Write file
    let content = content.unwrap_or_default();
    resolved
        .storage
        .write_text(&resolved.path, &content, WriteOptions::default())
        .await
        .map_err(ipc_error)?;

    let entry = resolved
        .storage
        .metadata(&resolved.path)
        .await
        .map_err(ipc_error)?;

    // emit 失敗は黙って捨てず、イベント名だけの固定文言で警告する（パスは出さない）。
    if app
        .emit("file-created", &FileEntryView::from(entry.clone()))
        .is_err()
    {
        log::warn!("file-created event failed");
    }

    Ok(entry)
}

/// Create a new file
#[command]
pub async fn create_file(
    state: State<'_, Arc<AppState>>,
    app: AppHandle,
    path: String,
    content: Option<String>,
) -> Result<FileEntryView, String> {
    create_file_impl(state.inner().as_ref(), &app, path, content)
        .await
        .map(FileEntryView::from)
}

async fn delete_file_impl<R: tauri::Runtime>(
    state: &AppState,
    app: &AppHandle<R>,
    path: String,
    recursive: Option<bool>,
) -> Result<(), String> {
    let path_buf = PathBuf::from(&path);
    let storages = create_storage(state).await?;
    let resolved = resolve_target_storage(&storages, &path_buf).map_err(ipc_error)?;

    resolved
        .storage
        .delete(&resolved.path, recursive.unwrap_or(false))
        .await
        .map_err(ipc_error)?;

    // 削除後は metadata を取れないため、解決済みパスの basename だけを渡す。
    if app
        .emit(
            "file-deleted",
            &FileEventView {
                name: file_name_of(&resolved.path),
            },
        )
        .is_err()
    {
        log::warn!("file-deleted event failed");
    }

    Ok(())
}

/// Delete a file or directory
#[command]
pub async fn delete_file(
    state: State<'_, Arc<AppState>>,
    app: AppHandle,
    path: String,
    recursive: Option<bool>,
) -> Result<(), String> {
    delete_file_impl(state.inner().as_ref(), &app, path, recursive).await
}

async fn rename_file_impl<R: tauri::Runtime>(
    state: &AppState,
    app: &AppHandle<R>,
    from: String,
    to: String,
    overwrite: Option<bool>,
) -> Result<FileEntry, String> {
    let from_buf = PathBuf::from(&from);
    let to_buf = PathBuf::from(&to);
    let storages = create_storage(state).await?;
    // 移動元・移動先の両方が writable root に属することを確認する。
    let from_resolved = resolve_target_storage(&storages, &from_buf).map_err(ipc_error)?;
    let to_resolved = resolve_target_storage(&storages, &to_buf).map_err(ipc_error)?;
    if !std::ptr::eq(from_resolved.storage, to_resolved.storage) {
        return Err(ipc_error(CoreError::storage(
            "Cross-root moves are not supported",
        )));
    }

    from_resolved
        .storage
        .move_item(
            &from_resolved.path,
            &to_resolved.path,
            overwrite.unwrap_or(false),
        )
        .await
        .map_err(ipc_error)?;

    // emit 失敗は黙って捨てず、イベント名だけの固定文言で警告する（パスは出さない）。
    if app
        .emit(
            "file-renamed",
            &FileRenamedView {
                from: file_name_of(&from_resolved.path),
                to: file_name_of(&to_resolved.path),
            },
        )
        .is_err()
    {
        log::warn!("file-renamed event failed");
    }

    from_resolved
        .storage
        .metadata(&to_resolved.path)
        .await
        .map_err(ipc_error)
}

/// Rename/move a file
#[command]
pub async fn rename_file(
    state: State<'_, Arc<AppState>>,
    app: AppHandle,
    from: String,
    to: String,
    overwrite: Option<bool>,
) -> Result<FileEntryView, String> {
    rename_file_impl(state.inner().as_ref(), &app, from, to, overwrite)
        .await
        .map(FileEntryView::from)
}

#[cfg(test)]
mod tests;
