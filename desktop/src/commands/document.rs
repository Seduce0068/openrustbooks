//! Document management commands.

use crate::commands::ipc_error;
use crate::state::{AppState, DOCUMENT_SAVE_CONFLICT_MESSAGE};
use openrustbooks_core::{
    CoreError, CoreResult,
    config::LocalRootConfig,
    document::{
        Document, DocumentContent, DocumentFormat, DocumentId, DocumentMetadata,
        extract_front_matter_preserving,
    },
    io::{DEFAULT_MAX_READ_BYTES, READ_ONLY_ROOT_MESSAGE},
};
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tauri::{AppHandle, Emitter, State, command};

/// IPC 境界向けの [`Document`] DTO（ADR-0103）。
///
/// `metadata.path` / `url` / `extra` は JS に渡さない。core の `Document` は
/// 保存先の解決に必要なため内部処理用として維持する。
/// `id` は `open_document` で不透明な UUID を採番するため、パスを含まない。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocumentView {
    pub id: DocumentId,
    pub format: DocumentFormat,
    pub title: Option<String>,
    pub author: Option<String>,
    pub created_at: Option<chrono::DateTime<chrono::Utc>>,
    pub modified_at: Option<chrono::DateTime<chrono::Utc>>,
    pub size_bytes: u64,
}

impl From<&Document> for DocumentView {
    fn from(document: &Document) -> Self {
        let metadata = &document.metadata;
        Self {
            id: metadata.id.clone(),
            format: metadata.format,
            title: metadata.title.clone(),
            author: metadata.author.clone(),
            created_at: metadata.created_at,
            modified_at: metadata.modified_at,
            size_bytes: metadata.size_bytes,
        }
    }
}

/// 既存の最も深い祖先を正規化し、残りを lexical に連結する（ADR-0097 と同じ意味論）。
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

/// 解決済みパスと、一致した root の `read_only` フラグ。
#[derive(Debug)]
struct ResolvedPath {
    path: PathBuf,
    read_only: bool,
    /// 最深 root 選択に使う root の深さ（component 数）。
    depth: usize,
}

/// `local_roots[].path` を root として入力パスを検証する。
///
/// - root は絶対・存在・ディレクトリのみ受理し、相対／存在しない root は拒否する。
/// - `local_roots` が空なら fail-closed で拒否する（fs コマンドと一貫）。
/// - `..` は機械的に拒否する。
/// - 親ディレクトリを canonicalize → root 配下確認 → ファイル名を連結する。
///   ファイル本体が未作成でも拒否しない（ADR-0097 と同じ意味論）。
/// - 絶対パスも root 配下なら許可する。
/// - 全候補 root を集め、一つでも `read_only` なら固定文言で拒否する（fail-closed）。
///   writable 親 + read-only 子の入れ子で子の拒否が無視されないようにする。
/// - canonical target（symlink の解決先）が別の設定 root に属する場合も候補に含め、
///   その root の `read_only` も検査する。設定 root 外への symlink は従来どおり拒否する。
/// - 残った候補から最深 root を選び、その解決済みパスを返す。
/// - エラー文言にはパスを含めない（ADR-0103）。
fn resolve_within_roots(roots: &[LocalRootConfig], path: &Path) -> CoreResult<ResolvedPath> {
    if roots.is_empty() {
        return Err(CoreError::storage("No storage root configured"));
    }

    let mut canonical_roots = Vec::with_capacity(roots.len());
    for root in roots {
        if !root.path.is_absolute() {
            return Err(CoreError::storage("Storage root must be an absolute path"));
        }
        let canonical = root
            .path
            .canonicalize()
            .map_err(|_| CoreError::storage("Storage root does not exist"))?;
        if !canonical.is_dir() {
            return Err(CoreError::storage("Storage root is not a directory"));
        }
        canonical_roots.push((canonical, root.read_only));
    }

    if path
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(CoreError::validation(
            "Parent directory traversal is not allowed",
        ));
    }

    let mut candidates: Vec<ResolvedPath> = Vec::new();
    for (root, _read_only) in &canonical_roots {
        let candidate = if path.is_absolute() {
            path.to_path_buf()
        } else {
            root.join(path)
        };
        let Some(name) = candidate.file_name() else {
            continue;
        };
        let Some(parent) = candidate.parent() else {
            continue;
        };

        // 親の既存部分を正規化して root 配下を確認し、ファイル名を連結
        let Ok(canonical_parent) = canonicalize_existing_prefix(parent) else {
            continue;
        };
        if !canonical_parent.starts_with(root) {
            continue;
        }
        let resolved = canonical_parent.join(name);

        // canonical target（既存ファイル・symlink の解決先）を採用する。
        // 未作成ファイルは resolved をそのまま使う。
        // 設定 root の外への symlink は従来どおり拒否する。
        let effective = match resolved.canonicalize() {
            Ok(target) if canonical_roots.iter().any(|(r, _)| target.starts_with(r)) => target,
            Ok(_) => continue,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => resolved.clone(),
            Err(_) => continue,
        };

        // canonical target が別の設定 root に属する場合も候補に含める。
        // writable 親 root 内の symlink 経由で read-only 子 root を書き換える
        // 経路を塞ぐため、その root の read_only も必ず検査する。
        for (other_root, other_read_only) in &canonical_roots {
            if effective.starts_with(other_root) {
                candidates.push(ResolvedPath {
                    path: effective.clone(),
                    read_only: *other_read_only,
                    depth: other_root.components().count(),
                });
            }
        }
    }

    if candidates.is_empty() {
        return Err(CoreError::validation("Path escapes storage root"));
    }

    // 候補に read_only root が一つでもあれば固定文言で拒否する（fail-closed）。
    if candidates.iter().any(|candidate| candidate.read_only) {
        return Err(CoreError::validation(READ_ONLY_ROOT_MESSAGE));
    }

    // 深さは root の component 数で比較する。同深度なら設定順の先頭を保持する。
    candidates
        .into_iter()
        .reduce(|best, candidate| {
            if candidate.depth > best.depth {
                candidate
            } else {
                best
            }
        })
        .ok_or_else(|| CoreError::validation("Path escapes storage root"))
}

/// 読み込んだテキストから Document を構築する。
///
/// `open_document` と往復テストで同じ経路を使うため純粋関数に切り出している。
/// Markdown は front matter の元テキストも保持し、保存時の再シリアライズを避ける。
fn document_from_loaded_text(
    id: DocumentId,
    format: DocumentFormat,
    content: String,
    path: Option<PathBuf>,
    title: Option<String>,
) -> Document {
    let size_bytes = content.len() as u64;
    let content = match format {
        DocumentFormat::Markdown => {
            let (front_matter, body, front_matter_raw) = extract_front_matter_preserving(&content);
            DocumentContent::Markdown {
                content: body,
                front_matter,
                front_matter_raw,
            }
        }
        _ => DocumentContent::Text(content),
    };
    Document {
        metadata: DocumentMetadata {
            id,
            format,
            title,
            author: None,
            created_at: None,
            modified_at: None,
            size_bytes,
            path,
            url: None,
            checksum: None,
            extra: Default::default(),
        },
        content,
    }
}

/// atomic write の一時ファイル名に使うプロセス内カウンタ。
///
/// 固定の `<file>.tmp` では並行書き込みが同じ一時ファイルを同時に開き、
/// 片方の内容が失われる／途中状態が rename される恐れがある。
/// PID と組み合わせることでプロセス間でも名前が衝突しない（core::io::local と同種）。
static ATOMIC_WRITE_ID: AtomicUsize = AtomicUsize::new(0);

/// テスト時のみ一時ファイルへの書き込み失敗を注入する。
///
/// 本番ビルドには存在しない。スレッドローカルにすることで並列テスト間の
/// フラグ消費を防ぐ（`#[tokio::test]` は current-thread runtime で poll される）。
#[cfg(test)]
mod test_hooks {
    use std::cell::Cell;

    thread_local! {
        pub static FAIL_NEXT_ATOMIC_WRITE: Cell<bool> = const { Cell::new(false) };
        pub static FAIL_NEXT_BACKUP_METADATA: Cell<bool> = const { Cell::new(false) };
        pub static FAIL_NEXT_RESTORE_WRITE: Cell<bool> = const { Cell::new(false) };
    }
}

/// `<file>.<pid>.<counter>.tmp` 形式の一時パスを生成する（元ファイルと同一ディレクトリ）。
fn atomic_temp_path(full_path: &Path) -> PathBuf {
    let counter = ATOMIC_WRITE_ID.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let mut file_name = full_path.file_name().unwrap_or_default().to_os_string();
    file_name.push(format!(".{pid}.{counter}.tmp"));
    full_path.with_file_name(file_name)
}

/// 既存の一時ファイルを決して上書きせずに開く。
async fn create_atomic_temp(full_path: &Path) -> CoreResult<(PathBuf, tokio::fs::File)> {
    const MAX_TEMP_ATTEMPTS: usize = 128;

    for _ in 0..MAX_TEMP_ATTEMPTS {
        let candidate = atomic_temp_path(full_path);
        match tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
            .await
        {
            Ok(file) => return Ok((candidate, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(CoreError::Io(error)),
        }
    }

    Err(CoreError::storage(format!(
        "Unable to create a unique temporary file after {MAX_TEMP_ATTEMPTS} attempts"
    )))
}

/// 一時ファイルへ書き込んでから rename する。失敗時は一時ファイルを削除し、元ファイルを保持する。
///
/// Windows 等で rename が既存ファイルを置換できない場合も、旧来の直接書き込みへは
/// フォールバックせず fail-closed とする（元ファイルを破壊しない）。
async fn atomic_write(full_path: &Path, data: &[u8]) -> CoreResult<()> {
    let (temp_path, mut file) = create_atomic_temp(full_path).await?;

    let write_result = async {
        use tokio::io::AsyncWriteExt;
        #[cfg(test)]
        if test_hooks::FAIL_NEXT_ATOMIC_WRITE.replace(false) {
            return Err(std::io::Error::other("injected temporary write failure"));
        }
        file.write_all(data).await?;
        file.flush().await?;
        // 可能ならディスクへ同期する。失敗したら保存失敗として扱う（fail-closed）。
        file.sync_all().await?;
        Ok::<(), std::io::Error>(())
    }
    .await;

    // Windows ではハンドルを開いたまま rename できないため明示的に閉じる。
    drop(file);

    if write_result.is_err() {
        let _ = tokio::fs::remove_file(&temp_path).await;
    }
    write_result?;

    if let Err(error) = tokio::fs::rename(&temp_path, full_path).await {
        let _ = tokio::fs::remove_file(&temp_path).await;
        return Err(CoreError::Io(error));
    }

    Ok(())
}

/// 保存競合時にディスクを書き込み前へ戻すための退避データ。
///
/// 既存ファイルは元バイト列をそのまま保持し、未作成ファイルは `Absent` として
/// 競合時に作成されたファイルを削除する（新規保存を fail-closed で壊さないため）。
#[derive(Debug)]
enum SavedBackup {
    Bytes(Vec<u8>),
    Absent,
}

/// 競合時にディスクを保存前の内容へ戻す。
///
/// 復元自体も atomic write を使う。失敗時は Conflict とは別の固定文言
/// （`CoreError::storage` の code が mapper で固定文言へ変換される）を返し、
/// 固定文言の警告も出す（本文・パスは一切出さない）。
async fn restore_disk_on_conflict(path: &Path, backup: SavedBackup) -> CoreResult<()> {
    let result = async {
        #[cfg(test)]
        if test_hooks::FAIL_NEXT_RESTORE_WRITE.replace(false) {
            return Err(CoreError::storage("injected restore write failure"));
        }
        match backup {
            SavedBackup::Bytes(bytes) => {
                let result = atomic_write(path, bytes.as_slice()).await;
                // 退避バイト列は復元が終わった時点で明示的に解放する。
                drop(bytes);
                result
            }
            SavedBackup::Absent => match tokio::fs::remove_file(path).await {
                Ok(()) => Ok(()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(CoreError::Io(error)),
            },
        }
    }
    .await;

    if result.is_err() {
        log::warn!("document save conflict rollback failed");
        return Err(CoreError::storage("document save conflict rollback failed"));
    }
    Ok(())
}

/// 保存前に元ファイルのバイト列を退避する。
///
/// `NotFound` は新規ファイルとして扱い、それ以外の読み取り失敗は fail-closed で拒否する。
/// 単一の開いたファイルハンドル上で有界読み取りを行い、巨大ファイルや TOCTOU での
/// メモリ超過を防ぐ。
async fn backup_existing_file(path: &Path) -> CoreResult<SavedBackup> {
    #[cfg(test)]
    if test_hooks::FAIL_NEXT_BACKUP_METADATA.replace(false) {
        return Err(CoreError::storage("injected backup metadata failure"));
    }

    match read_bytes_bounded(path, DEFAULT_MAX_READ_BYTES).await {
        Ok(bytes) => Ok(SavedBackup::Bytes(bytes)),
        Err(CoreError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {
            Ok(SavedBackup::Absent)
        }
        Err(error) => Err(error),
    }
}

/// 読み取りサイズ超過を拒否する際の固定文言。
///
/// 生パス・サイズ値・ファイル名は一切出さない（ADR-0103 / R3-IV01）。
const READ_SIZE_EXCEEDED_MESSAGE: &str = "File exceeds the maximum allowed read size";

/// `size` が `limit` を超えた場合に fail-closed で拒否する。
fn validate_read_size(size: u64, limit: u64) -> CoreResult<()> {
    if size > limit {
        Err(CoreError::validation(READ_SIZE_EXCEEDED_MESSAGE))
    } else {
        Ok(())
    }
}

/// 非通常ファイル（FIFO・デバイス・ディレクトリ等）を拒否する際の固定文言。
const NON_REGULAR_FILE_MESSAGE: &str = "Only regular files can be read";

/// 単一の開いたファイルハンドル上でサイズ上限を検査しつつバイト列を読み取る（TOCTOU 対策）。
///
/// `symlink_metadata` で FIFO / デバイス / ディレクトリを open 前に拒否してハングを防ぎ、
/// 開いたハンドルでも `is_file()` と `metadata.len()` を検査したうえで
/// `AsyncReadExt::take(limit.saturating_add(1))` により読み取り量自体を有界化する。
/// 読み取り中にファイルが増大しても上限超のメモリを確保しない。
async fn read_bytes_bounded(path: &Path, limit: u64) -> CoreResult<Vec<u8>> {
    use tokio::io::AsyncReadExt;

    let pre_meta = tokio::fs::symlink_metadata(path)
        .await
        .map_err(CoreError::Io)?;
    if !pre_meta.file_type().is_file() {
        return Err(CoreError::validation(NON_REGULAR_FILE_MESSAGE));
    }

    let file = tokio::fs::File::open(path).await.map_err(CoreError::Io)?;
    let metadata = file.metadata().await.map_err(CoreError::Io)?;
    if !metadata.is_file() {
        return Err(CoreError::validation(NON_REGULAR_FILE_MESSAGE));
    }
    // 内容を 1 バイトも読まずに上限超過を拒否する（fail-closed）。
    validate_read_size(metadata.len(), limit)?;

    let mut bytes = Vec::new();
    let mut limited = file.take(limit.saturating_add(1));
    limited
        .read_to_end(&mut bytes)
        .await
        .map_err(CoreError::Io)?;
    validate_read_size(bytes.len() as u64, limit)?;
    Ok(bytes)
}

/// 単一の開いたファイルハンドル上でサイズ上限を検査しつつ UTF-8 テキストを読み取る。
async fn read_string_bounded(path: &Path, limit: u64) -> CoreResult<String> {
    let bytes = read_bytes_bounded(path, limit).await?;
    String::from_utf8(bytes)
        .map_err(|error| CoreError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, error)))
}

/// `open_document` の本体。generic の `AppHandle<R>` を使い、test からも同じ経路で呼べるようにする。
async fn open_document_impl<R: tauri::Runtime>(
    state: &AppState,
    app: &AppHandle<R>,
    path: &str,
) -> Result<DocumentView, String> {
    let config = state.config();
    // 設定済み root 配下のみ読み取りを許可する
    let path_buf = resolve_within_roots(&config.storage.local_roots, &PathBuf::from(path))
        .map_err(ipc_error)?
        .path;

    // 単一の開いたファイルハンドル上でサイズ上限を検査しつつ有界読み取りする（TOCTOU 対策）。
    let content = read_string_bounded(&path_buf, DEFAULT_MAX_READ_BYTES)
        .await
        .map_err(ipc_error)?;

    // Detect format
    let format =
        DocumentFormat::from_extension(path_buf.extension().and_then(|s| s.to_str()).unwrap_or(""))
            .unwrap_or(DocumentFormat::Txt);

    // Create document。id はパス由来にせず不透明な UUID を採番する（ADR-0103）。
    // metadata.path は保存先の解決用に core 内部へ保持するが、View には出さない。
    let id = DocumentId::new();
    let document = document_from_loaded_text(
        id.clone(),
        format,
        content,
        Some(path_buf.clone()),
        path_buf
            .file_stem()
            .and_then(|s| s.to_str())
            .map(String::from),
    );
    let view = DocumentView::from(&document);

    state.add_document(document);
    state.mark_saved(&id);

    // Emit event to frontend
    // emit 失敗は黙って捨てず、イベント名だけの固定文言で警告する（本文・パスは出さない）。
    if app.emit("document-opened", &view).is_err() {
        log::warn!("document-opened event failed");
    }

    Ok(view)
}

/// Open a document from path
#[command]
pub async fn open_document(
    state: State<'_, Arc<AppState>>,
    app: AppHandle,
    path: String,
) -> Result<DocumentView, String> {
    open_document_impl(state.inner().as_ref(), &app, &path).await
}

/// `save_document` の本体。テストから AppHandle / MockRuntime で直接呼べるように切り出している。
async fn save_document_impl<R: tauri::Runtime>(
    state: &AppState,
    app: &AppHandle<R>,
    id: &str,
    content: Option<String>,
) -> Result<(), String> {
    let doc_id = DocumentId::from_string(id.to_string());
    // 開始時に文書と generation を同じ時点で取得し、比較基準を固定する。
    let (snapshot, expected_generation) = state
        .document_with_generation(&doc_id)
        .ok_or_else(|| ipc_error(CoreError::DocumentNotFound(doc_id.0.to_string())))?;
    // 開始時点の本文（front matter を含む）を競合判定用に残す。保存内容は
    // ローカルな clone にだけ反映し、ここでは state を一切変更しない。
    let start_text = snapshot.full_text();

    // 保存する本文を組み立てる（content=Some なら現在本文を置き換える）。
    let mut to_save = snapshot.clone();
    if let Some(new_content) = content.as_ref()
        && let Some(text) = to_save.as_text_mut()
    {
        *text = new_content.clone();
    }

    // ディスク書き込みが成功した場合にのみメタデータを更新する（fail-closed）。
    // 競合時に元内容へ戻せるよう、書き込み前にディスクの内容を退避しておく。
    let mut disk_backup: Option<(PathBuf, SavedBackup)> = None;
    let mut saved_size: Option<u64> = None;
    if let Some(path) = to_save.metadata.path.clone() {
        let config = state.config();
        // 設定済み root 配下のみ書き込みを許可する
        let resolved =
            resolve_within_roots(&config.storage.local_roots, &path).map_err(ipc_error)?;
        if resolved.read_only {
            // resolve_within_roots の fail-closed 検査が二重ガード。
            return Err(ipc_error(CoreError::validation(READ_ONLY_ROOT_MESSAGE)));
        }
        let text = to_save
            .full_text()
            .ok_or_else(|| ipc_error(CoreError::validation("Document is not text-editable")))?;

        // atomic_write 前に元バイト列を退避する。読み取り失敗は fail-closed で拒否し、
        // ディスクを触らずに抜ける（新規ファイルは Absent として扱う）。
        let backup = backup_existing_file(&resolved.path)
            .await
            .map_err(ipc_error)?;

        // atomic temp + rename で保存する。失敗時は元ファイルを保持し、
        // ここを抜けるため metadata / mark_saved / emit は行われない。
        atomic_write(&resolved.path, text.as_bytes())
            .await
            .map_err(ipc_error)?;

        // 書き込みが成功した時点で初めて退避を保持する。以降の競合で元内容へ戻す。
        disk_backup = Some((resolved.path, backup));

        #[cfg(test)]
        state.invoke_after_atomic_write_hook();

        saved_size = Some(text.len() as u64);
    }

    // await 後に generation と本文を再確認する。割り込み編集があれば
    // 古い snapshot を state へ書き戻さず、固定文言の Conflict を返す。
    let (mut current, current_generation) = match state.document_with_generation(&doc_id) {
        Some(pair) => pair,
        None => {
            // await 中に force close された場合も競合なのでディスクを元内容へ戻す。
            if let Some((path, backup)) = disk_backup.take() {
                restore_disk_on_conflict(&path, backup)
                    .await
                    .map_err(ipc_error)?;
            }
            return Err(ipc_error(CoreError::DocumentNotFound(doc_id.0.to_string())));
        }
    };
    if current_generation != expected_generation || current.full_text() != start_text {
        // 割り込み編集が勝ったため、ディスクへ書いた保存要求の本文を元内容へ戻す。
        if let Some((path, backup)) = disk_backup.take() {
            restore_disk_on_conflict(&path, backup)
                .await
                .map_err(ipc_error)?;
        }
        return Err(ipc_error(CoreError::Conflict(
            DOCUMENT_SAVE_CONFLICT_MESSAGE.to_string(),
        )));
    }

    // content=Some の保存内容で現在本文を置き換える（現在の document をベースに）。
    if let Some(new_content) = content.as_ref()
        && let Some(text) = current.as_text_mut()
    {
        *text = new_content.clone();
    }
    // metadata も現在の document をベースに、ディスク書き込み成功時のみ更新。
    if let Some(size) = saved_size {
        current.metadata.size_bytes = size;
        current.metadata.modified_at = Some(chrono::Utc::now());
    }

    // 再確認後〜コミット直前のテストフック（force close の隔挿入に使う）。
    #[cfg(test)]
    state.invoke_before_commit_saved_hook();

    // 成功時のみ CAS で確定する。比較と文書差し替え・世代前進・unsaved クリアは
    // AppState 側の単一クリティカルセクションで行うため、ここへ至る直前に
    // 別編集が入っても古い snapshot が残ることはない。
    // CAS 失敗（force close 検知を含む）も競合なので、ディスクを元内容へ戻す。
    if let Err(error) = state.commit_saved_document(&doc_id, expected_generation, current.clone()) {
        if let Some((path, backup)) = disk_backup.take() {
            restore_disk_on_conflict(&path, backup)
                .await
                .map_err(ipc_error)?;
        }
        return Err(ipc_error(error));
    }

    // 成功時は退避を捨てる（以降のスコープで参照しないため自動的に解放される）。

    // emit 失敗は黙って捨てず、イベント名だけの固定文言で警告する（本文・パスは出さない）。
    if app
        .emit("document-saved", &DocumentView::from(&current))
        .is_err()
    {
        log::warn!("document-saved event failed");
    }

    Ok(())
}

/// Save a document
#[command]
pub async fn save_document(
    state: State<'_, Arc<AppState>>,
    app: AppHandle,
    id: String,
    content: Option<String>,
) -> Result<(), String> {
    save_document_impl(state.inner().as_ref(), &app, &id, content).await
}

/// `close_document` の本体。テストから AppHandle / MockRuntime で直接呼べるように切り出している。
fn close_document_impl<R: tauri::Runtime>(
    state: &AppState,
    app: &AppHandle<R>,
    id: &str,
    force: bool,
) -> Result<(), String> {
    let doc_id = DocumentId::from_string(id.to_string());

    // unsaved チェックと削除は AppState 側で両ロックを保持して原子的に行う。
    // 拒否は CoreError を ipc_error に通し、固定文言の Tauri String にする
    // （id / path を一切出さない）。
    let document = state
        .close_document_atomic(&doc_id, force)
        .map_err(ipc_error)?;

    if document.is_some() {
        // emit 失敗は黙って捨てず、イベント名だけの固定文言で警告する（id は出さない）。
        if app.emit("document-closed", doc_id.0).is_err() {
            log::warn!("document-closed event failed");
        }
    }

    Ok(())
}

/// Close a document
#[command]
pub async fn close_document(
    state: State<'_, Arc<AppState>>,
    app: AppHandle,
    id: String,
    force: Option<bool>,
) -> Result<(), String> {
    close_document_impl(state.inner().as_ref(), &app, &id, force.unwrap_or(false))
}

/// List all open documents
#[command]
pub fn list_documents(state: State<'_, Arc<AppState>>) -> Vec<DocumentView> {
    state
        .list_documents()
        .iter()
        .map(DocumentView::from)
        .collect()
}

/// Get document content
#[command]
pub fn get_document_content(state: State<'_, Arc<AppState>>, id: String) -> Result<String, String> {
    let doc_id = DocumentId::from_string(id);
    let document = state
        .get_document(&doc_id)
        .ok_or_else(|| ipc_error(CoreError::DocumentNotFound(doc_id.0.to_string())))?;

    document
        .as_text()
        .map(String::from)
        .ok_or_else(|| ipc_error(CoreError::validation("Document is not text-editable")))
}

/// `set_document_content` の本体。テストから AppHandle / MockRuntime で
/// 直接呼べるように切り出している（保存 CAS の競合再現にも使う）。
///
/// 本文更新・世代前進・unsaved=true は `update_document_content_atomic` の
/// 単一クリティカルセクションで行う。旧来のように `add_document` が documents
/// guard を解放した隙間に close が走ると、編集が失われる／孤立フラグが残る。
/// emit は guard 解放後に 1 回だけ行う。
fn set_document_content_impl<R: tauri::Runtime>(
    state: &AppState,
    app: &AppHandle<R>,
    id: &str,
    content: String,
) -> Result<(), String> {
    let doc_id = DocumentId::from_string(id.to_string());
    let document = state
        .update_document_content_atomic(&doc_id, content)
        .map_err(ipc_error)?;

    // emit 失敗は黙って捨てず、イベント名だけの固定文言で警告する（本文・パスは出さない）。
    if app
        .emit("document-changed", &DocumentView::from(&document))
        .is_err()
    {
        log::warn!("document-changed event failed");
    }
    Ok(())
}

/// Set document content
#[command]
pub fn set_document_content(
    state: State<'_, Arc<AppState>>,
    app: AppHandle,
    id: String,
    content: String,
) -> Result<(), String> {
    set_document_content_impl(state.inner().as_ref(), &app, &id, content)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{DOCUMENT_NOT_FOUND_MESSAGE, DOCUMENT_UNSAVED_MESSAGE};
    use openrustbooks_core::AppConfig;
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tauri::{Listener, test::MockRuntime, test::mock_app};

    static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

    struct TempRoot {
        path: PathBuf,
    }

    impl TempRoot {
        fn new() -> Self {
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "openrustbooks-document-test-{}-{}",
                std::process::id(),
                id
            ));
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }

        fn roots(&self) -> Vec<LocalRootConfig> {
            vec![LocalRootConfig {
                id: "test".to_string(),
                name: "Test root".to_string(),
                path: self.path.clone(),
                read_only: false,
                watch: false,
            }]
        }
    }

    impl Drop for TempRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn relative_path_under_root_is_allowed() {
        let temp = TempRoot::new();
        let resolved =
            resolve_within_roots(&temp.roots(), Path::new("sub/nested/file.txt")).unwrap();
        assert_eq!(
            resolved.path,
            temp.path
                .canonicalize()
                .unwrap()
                .join("sub/nested/file.txt")
        );
        assert!(!resolved.read_only);
    }

    #[test]
    fn parent_dir_escape_is_rejected() {
        let temp = TempRoot::new();
        assert!(resolve_within_roots(&temp.roots(), Path::new("../escape")).is_err());
        assert!(resolve_within_roots(&temp.roots(), Path::new("sub/../../escape")).is_err());
    }

    #[test]
    fn absolute_path_outside_root_is_rejected() {
        let temp = TempRoot::new();
        let outside = TempRoot::new();
        let abs = outside.path.canonicalize().unwrap().join("secret.txt");
        assert!(resolve_within_roots(&temp.roots(), &abs).is_err());
    }

    #[test]
    fn absolute_path_under_root_is_allowed() {
        let temp = TempRoot::new();
        let abs = temp.path.canonicalize().unwrap().join("inside.txt");
        fs::write(&abs, b"ok").unwrap();
        let resolved = resolve_within_roots(&temp.roots(), &abs).unwrap();
        assert_eq!(resolved.path, abs);
    }

    #[test]
    fn empty_local_roots_is_rejected() {
        let error = resolve_within_roots(&[], Path::new("file.txt")).unwrap_err();
        assert!(error.to_string().contains("No storage root configured"));
    }

    #[test]
    fn nonexistent_new_file_is_allowed() {
        let temp = TempRoot::new();
        // 親ディレクトリも未作成でも、root 配下なら許可する
        let new_file = temp
            .path
            .canonicalize()
            .unwrap()
            .join("new_dir/new_file.txt");
        let resolved = resolve_within_roots(&temp.roots(), &new_file).unwrap();
        assert_eq!(resolved.path, new_file);
    }

    #[test]
    fn relative_root_is_rejected() {
        let temp = TempRoot::new();
        let mut roots = temp.roots();
        roots[0].path = PathBuf::from("relative/root");
        let error = resolve_within_roots(&roots, Path::new("file.txt")).unwrap_err();
        assert!(error.to_string().contains("absolute"));
    }

    #[test]
    fn nonexistent_root_is_rejected() {
        let temp = TempRoot::new();
        let mut roots = temp.roots();
        roots[0].path = temp.path.join("no-such-root");
        let error = resolve_within_roots(&roots, Path::new("file.txt")).unwrap_err();
        assert!(error.to_string().contains("does not exist"));
    }

    #[test]
    fn file_as_root_is_rejected() {
        let temp = TempRoot::new();
        let file = temp.path.join("not-a-dir.txt");
        fs::write(&file, b"x").unwrap();
        let mut roots = temp.roots();
        roots[0].path = file;
        let error = resolve_within_roots(&roots, Path::new("file.txt")).unwrap_err();
        assert!(error.to_string().contains("not a directory"));
    }

    fn root_config(path: PathBuf, read_only: bool) -> LocalRootConfig {
        LocalRootConfig {
            id: "test".to_string(),
            name: "Test root".to_string(),
            path,
            read_only,
            watch: false,
        }
    }

    /// read-only root 単体は固定文言で拒否する（fail-closed）。
    #[test]
    fn read_only_root_is_rejected_with_fixed_message() {
        let temp = TempRoot::new();
        let abs = temp.path.canonicalize().unwrap().join("inside.txt");
        fs::write(&abs, b"ok").unwrap();
        let mut roots = temp.roots();
        roots[0].read_only = true;
        let error = resolve_within_roots(&roots, &abs).unwrap_err();
        assert_eq!(
            error.to_string(),
            format!("Validation error: {READ_ONLY_ROOT_MESSAGE}")
        );
    }

    /// writable 親 + read-only 子の入れ子では、設定順がどちらでも子の拒否が無視されないこと。
    #[test]
    fn nested_read_only_child_is_rejected_in_both_orders() {
        let parent = TempRoot::new();
        let child = parent.path.join("child");
        fs::create_dir_all(&child).unwrap();
        let file = child.join("note.txt");
        fs::write(&file, b"protected").unwrap();

        let writable_parent = root_config(parent.path.clone(), false);
        let read_only_child = root_config(child, true);
        for roots in [
            vec![writable_parent.clone(), read_only_child.clone()],
            vec![read_only_child, writable_parent],
        ] {
            // 相対パス・絶対パスのどちらでも拒否されること。
            for path in [PathBuf::from("child/note.txt"), file.clone()] {
                let error = resolve_within_roots(&roots, &path).unwrap_err();
                assert_eq!(
                    error.to_string(),
                    format!("Validation error: {READ_ONLY_ROOT_MESSAGE}")
                );
            }
        }
    }

    /// read-only 親 + writable 子でも、親が候補に残るため拒否されること。
    #[test]
    fn read_only_parent_with_writable_child_is_rejected() {
        let parent = TempRoot::new();
        let child = parent.path.join("child");
        fs::create_dir_all(&child).unwrap();
        let file = child.join("note.txt");
        fs::write(&file, b"protected").unwrap();
        let roots = vec![
            root_config(parent.path.clone(), true),
            root_config(child, false),
        ];

        let error = resolve_within_roots(&roots, &file).unwrap_err();
        assert_eq!(
            error.to_string(),
            format!("Validation error: {READ_ONLY_ROOT_MESSAGE}")
        );
    }

    /// 単一の writable root は従来どおり許可され、解決済みパスが返ること。
    #[test]
    fn single_writable_root_is_allowed() {
        let temp = TempRoot::new();
        let file = temp.path.canonicalize().unwrap().join("note.txt");
        fs::write(&file, b"ok").unwrap();

        let resolved = resolve_within_roots(&temp.roots(), &file).unwrap();
        assert_eq!(resolved.path, file);
        assert!(!resolved.read_only);
    }

    /// 複数 root が設定されていても、すべての root の外は拒否されること。
    #[test]
    fn path_outside_all_roots_is_rejected() {
        let parent = TempRoot::new();
        let child = parent.path.join("child");
        fs::create_dir_all(&child).unwrap();
        let outside = TempRoot::new();
        let file = outside.path.join("secret.txt");
        let roots = vec![
            root_config(parent.path.clone(), false),
            root_config(child, false),
        ];

        assert!(resolve_within_roots(&roots, &file).is_err());
        assert!(resolve_within_roots(&roots, Path::new("../escape")).is_err());
    }

    /// writable 親 root 内の symlink で read-only 子 root を指しても拒否されること。
    #[cfg(target_os = "linux")]
    #[test]
    fn symlink_into_read_only_child_root_is_rejected() {
        use std::os::unix::fs::symlink;

        let parent = TempRoot::new();
        let child = parent.path.join("child");
        fs::create_dir_all(&child).unwrap();
        let target = child.join("target.txt");
        fs::write(&target, b"protected").unwrap();
        let link = parent.path.join("link.txt");
        if symlink(&target, &link).is_err() {
            return; // symlink を作成できない環境ではスキップ
        }

        let roots = vec![
            root_config(parent.path.clone(), false),
            root_config(child, true),
        ];
        let error = resolve_within_roots(&roots, &link).unwrap_err();
        assert_eq!(
            error.to_string(),
            format!("Validation error: {READ_ONLY_ROOT_MESSAGE}")
        );
    }

    /// DocumentNotFound の id（path 由来）が IPC 文字列へ漏れないこと。
    #[test]
    fn document_ipc_error_string_never_contains_id_or_path() {
        let secret_id = "/home/user/secret/private.epub";
        let rendered = ipc_error(CoreError::DocumentNotFound(secret_id.to_string()));

        assert_eq!(rendered, "Internal configuration error");
        assert!(!rendered.contains(secret_id));
        assert!(!rendered.contains("private.epub"));
    }

    /// DocumentView の JSON にパス／URL／extra が出ず、表示用フィールドは残ること。
    #[test]
    fn document_view_json_never_exposes_path_or_host_details() {
        use std::collections::BTreeSet;

        let mut metadata = DocumentMetadata::new(
            DocumentId::from_string("opaque-id".to_string()),
            DocumentFormat::Markdown,
        );
        metadata.title = Some("Secret Notes".to_string());
        metadata.size_bytes = 42;
        metadata.path = Some(PathBuf::from("/home/user/secret/private.epub"));
        metadata.extra.insert(
            "host_path".to_string(),
            serde_json::json!("/home/user/secret"),
        );
        let document = Document {
            metadata,
            content: DocumentContent::Text("body".to_string()),
        };

        let json = serde_json::to_value(DocumentView::from(&document)).unwrap();
        assert_eq!(json["id"], "opaque-id");
        assert_eq!(json["format"], "markdown");
        assert_eq!(json["title"], "Secret Notes");
        assert_eq!(json["size_bytes"], 42);
        let keys: BTreeSet<&str> = json
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            BTreeSet::from([
                "id",
                "format",
                "title",
                "author",
                "created_at",
                "modified_at",
                "size_bytes",
            ])
        );

        let raw = json.to_string();
        for forbidden in ["/home", "TEST_USER", "private.epub", "host_path"] {
            assert!(!raw.contains(forbidden), "leaked: {forbidden}");
        }
    }

    /// open_document の返り値と document-opened ペイロードに生 path が出ないこと。
    #[tokio::test]
    async fn open_document_ipc_boundary_never_exposes_raw_path() {
        let root = TempRoot::new();
        let file_path = root.path.join("private-note.md");
        fs::write(&file_path, "# hello").unwrap();
        let state = state_with_roots(vec![(root.path.clone(), false)]);
        let app = mock_app();
        let payloads = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        app.listen("document-opened", {
            let payloads = payloads.clone();
            move |event: tauri::Event| {
                payloads.lock().unwrap().push(event.payload().to_string());
            }
        });

        let view = open_document_impl(&state, app.handle(), file_path.to_string_lossy().as_ref())
            .await
            .expect("root 配下のファイルは開けること");

        let raw_path = file_path.to_string_lossy();
        let returned = serde_json::to_string(&view).unwrap();
        assert!(!returned.contains(raw_path.as_ref()), "返り値に生 path");
        assert!(returned.contains("\"title\":\"private-note\""));
        assert!(returned.contains("\"format\":\"markdown\""));

        let captured = payloads.lock().unwrap();
        assert_eq!(captured.len(), 1, "document-opened は 1 回だけ発火");
        let payload = &captured[0];
        assert!(!payload.contains(raw_path.as_ref()), "emit に生 path");
        assert!(!payload.contains("private-note.md"), "id が path 由来");
        assert!(payload.contains("\"title\":\"private-note\""));
        assert!(payload.contains("\"format\":\"markdown\""));
    }

    #[test]
    fn error_messages_do_not_include_paths() {
        let temp = TempRoot::new();
        let outside = TempRoot::new();
        let root = temp
            .path
            .canonicalize()
            .unwrap()
            .to_string_lossy()
            .to_string();
        let outside_path = outside
            .path
            .canonicalize()
            .unwrap()
            .to_string_lossy()
            .to_string();
        let outside_abs = PathBuf::from(&outside_path).join("secret.txt");

        let errors = [
            resolve_within_roots(&temp.roots(), Path::new("../escape")).unwrap_err(),
            resolve_within_roots(&temp.roots(), Path::new("sub/../../escape")).unwrap_err(),
            resolve_within_roots(&temp.roots(), &outside_abs).unwrap_err(),
        ];
        for error in errors {
            let message = error.to_string();
            assert!(!message.contains(&root));
            assert!(!message.contains(&outside_path));
        }
    }

    /// 上限ちょうどは許可し、1 バイト超だけを固定文言の Validation で拒否する。
    #[test]
    fn read_size_limit_accepts_boundary_and_rejects_one_byte_over() {
        validate_read_size(DEFAULT_MAX_READ_BYTES, DEFAULT_MAX_READ_BYTES)
            .expect("上限ちょうどは許可される");

        let error = validate_read_size(DEFAULT_MAX_READ_BYTES + 1, DEFAULT_MAX_READ_BYTES)
            .expect_err("1 バイト超は拒否される");
        match error {
            CoreError::Validation(message) => assert_eq!(message, READ_SIZE_EXCEEDED_MESSAGE),
            other => panic!("expected Validation error, got {other:?}"),
        }

        let rendered = CoreError::validation(READ_SIZE_EXCEEDED_MESSAGE).to_string();
        assert!(!rendered.contains("268435456"));
        assert!(!rendered.contains("256"));
    }

    /// 実ファイルが上限を超えた場合、単一ハンドル上の有界読み取りでパス・サイズを漏らさず拒否すること。
    #[tokio::test]
    async fn read_string_bounded_rejects_oversized_file_without_path_or_size() {
        let temp = TempRoot::new();
        let file_name = "secret-note.md";
        let path = temp.path.join(file_name);
        fs::write(&path, b"0123456789").unwrap();

        let error = read_string_bounded(&path, 4)
            .await
            .expect_err("4 バイト超のファイルは拒否される");
        let rendered = error.to_string();
        assert!(rendered.contains(READ_SIZE_EXCEEDED_MESSAGE));
        assert!(!rendered.contains(file_name));
        assert!(!rendered.contains(temp.path.to_string_lossy().as_ref()));
        assert!(!rendered.contains("10"));
        assert!(!rendered.contains('4'));

        // 上限ちょうどは許可される。
        let loaded = read_string_bounded(&path, 10)
            .await
            .expect("上限ちょうどは許可される");
        assert_eq!(loaded, "0123456789");

        // 1 バイト超過は拒否される。
        let one_over = read_bytes_bounded(&path, 9)
            .await
            .expect_err("1 バイト超過は拒否される");
        assert!(one_over.to_string().contains(READ_SIZE_EXCEEDED_MESSAGE));
    }

    /// `open_document` と同じ構築経路、`save_document` と同じ `full_text` で
    /// 編集なしの open→save が元バイト列を保持することを固定する。
    fn assert_open_save_round_trip(original: &str) {
        let temp = TempRoot::new();
        let path = temp.path.join("note.md");
        fs::write(&path, original.as_bytes()).unwrap();

        // open: ファイルを読み、本番と同じヘルパーで Document を構築する。
        let loaded = fs::read_to_string(&path).unwrap();
        let document = document_from_loaded_text(
            DocumentId::from_string("note.md".to_string()),
            DocumentFormat::Markdown,
            loaded,
            Some(path.clone()),
            Some("note".to_string()),
        );

        // save: 編集せず full_text を書き出し、バイト単位で一致を確認する。
        let saved = document.full_text().unwrap();
        fs::write(&path, saved.as_bytes()).unwrap();
        assert_eq!(fs::read(&path).unwrap(), original.as_bytes().to_vec());
    }

    #[test]
    fn open_save_round_trip_preserves_crlf_and_trailing_newline() {
        assert_open_save_round_trip("---\r\ntitle: Test\r\n---\r\n\r\n# Hello\r\n");
    }

    #[test]
    fn open_save_round_trip_preserves_yaml_comments_and_key_order() {
        assert_open_save_round_trip(
            "---\n# 元のコメント\nzzz: \"double\"\naaa: 'single'\nn: 001\n---\nbody\n",
        );
    }

    #[test]
    fn open_save_round_trip_preserves_missing_trailing_newline() {
        assert_open_save_round_trip("---\ntitle: Test\n---\n# Hello");
    }

    // --- atomic save のテスト ---

    fn state_with_roots(roots: Vec<(PathBuf, bool)>) -> AppState {
        let mut config = AppConfig::default();
        config.storage.local_roots = roots
            .into_iter()
            .enumerate()
            .map(|(index, (path, read_only))| LocalRootConfig {
                id: format!("root-{index}"),
                name: format!("Root {index}"),
                path,
                read_only,
                watch: false,
            })
            .collect();
        AppState::new(config)
    }

    /// command 本体を実際の AppHandle / MockRuntime で呼び、emit 数を記録する。
    struct SaveHarness {
        app: tauri::App<MockRuntime>,
        state: Arc<AppState>,
        saved: Arc<AtomicUsize>,
    }

    impl SaveHarness {
        fn new(state: AppState) -> Self {
            let app = mock_app();
            let saved = Arc::new(AtomicUsize::new(0));
            app.listen("document-saved", {
                let counter = saved.clone();
                move |_| {
                    counter.fetch_add(1, Ordering::SeqCst);
                }
            });
            Self {
                app,
                state: Arc::new(state),
                saved,
            }
        }

        fn state(&self) -> &AppState {
            self.state.as_ref()
        }

        fn handle(&self) -> tauri::AppHandle<MockRuntime> {
            self.app.handle().clone()
        }
    }

    /// 既存ファイルを open_document と同じ経路で state に登録する。
    fn register_document(state: &AppState, path: &Path, original: &str) -> DocumentId {
        let id = DocumentId::from_string("note.md".to_string());
        let document = document_from_loaded_text(
            id.clone(),
            DocumentFormat::Markdown,
            original.to_string(),
            Some(path.to_path_buf()),
            Some("note".to_string()),
        );
        state.add_document(document);
        id
    }

    /// 一時ファイルが残っていないこと（対象ディレクトリに元ファイル 1 つのみ）。
    fn assert_no_temp_files(dir: &Path) {
        let entries = fs::read_dir(dir).unwrap().collect::<Vec<_>>();
        assert_eq!(entries.len(), 1, "一時ファイルが残っていないこと");
    }

    #[tokio::test]
    async fn atomic_write_replaces_existing_file_and_leaves_no_temp() {
        let temp = TempRoot::new();
        let path = temp.path.join("note.md");
        fs::write(&path, b"original").unwrap();

        atomic_write(&path, b"updated").await.unwrap();

        assert_eq!(fs::read(&path).unwrap(), b"updated".to_vec());
        assert_no_temp_files(&temp.path);
    }

    /// 一時ファイル作成後・rename 前に失敗した場合、元内容が残り temp も消えること。
    #[tokio::test]
    async fn atomic_write_failure_preserves_original_and_removes_temp() {
        let temp = TempRoot::new();
        let path = temp.path.join("note.md");
        fs::write(&path, b"original").unwrap();

        test_hooks::FAIL_NEXT_ATOMIC_WRITE.set(true);
        assert!(atomic_write(&path, b"updated").await.is_err());

        assert_eq!(fs::read(&path).unwrap(), b"original".to_vec());
        assert_no_temp_files(&temp.path);
    }

    #[tokio::test]
    async fn command_save_document_success_updates_metadata_and_emits() {
        let writable = TempRoot::new();
        let path = writable.path.join("note.md");
        let original = "---\ntitle: Test\n---\n# Old\n";
        fs::write(&path, original.as_bytes()).unwrap();
        let harness = SaveHarness::new(state_with_roots(vec![(writable.path.clone(), false)]));
        let id = register_document(harness.state(), &path, original);
        harness.state().mark_unsaved(&id);

        save_document_impl(
            harness.state(),
            &harness.handle(),
            &id.0,
            Some("# New\n".to_string()),
        )
        .await
        .expect("writable root への保存は成功する");

        let expected = b"---\ntitle: Test\n---\n# New\n".to_vec();
        assert_eq!(fs::read(&path).unwrap(), expected);
        assert_no_temp_files(&writable.path);
        let saved = harness.state().get_document(&id).unwrap();
        assert_eq!(saved.metadata.size_bytes, expected.len() as u64);
        assert!(saved.metadata.modified_at.is_some());
        assert!(!harness.state().is_unsaved(&id));
        assert_eq!(harness.saved.load(Ordering::SeqCst), 1);
    }

    /// 保存失敗時は元ファイル・metadata・unsaved・emit のすべてが不変であること。
    #[tokio::test]
    async fn command_save_document_failure_preserves_original_and_skips_state_updates() {
        let writable = TempRoot::new();
        let path = writable.path.join("note.md");
        let original = "---\ntitle: Test\n---\n# Old\n";
        fs::write(&path, original.as_bytes()).unwrap();
        let harness = SaveHarness::new(state_with_roots(vec![(writable.path.clone(), false)]));
        let id = register_document(harness.state(), &path, original);
        harness.state().mark_unsaved(&id);
        let generation_before = harness.state().document_generation(&id);

        test_hooks::FAIL_NEXT_ATOMIC_WRITE.set(true);
        assert!(
            save_document_impl(
                harness.state(),
                &harness.handle(),
                &id.0,
                Some("# New\n".to_string()),
            )
            .await
            .is_err()
        );

        assert_eq!(fs::read(&path).unwrap(), original.as_bytes().to_vec());
        assert_no_temp_files(&writable.path);
        let unchanged = harness.state().get_document(&id).unwrap();
        assert_eq!(unchanged.metadata.size_bytes, original.len() as u64);
        assert!(unchanged.metadata.modified_at.is_none());
        assert!(harness.state().is_unsaved(&id));
        assert_eq!(harness.state().document_generation(&id), generation_before);
        assert_eq!(harness.saved.load(Ordering::SeqCst), 0);
    }

    /// 退避用の読み取りが失敗した場合は fail-closed で保存を拒否し、
    /// ディスク・state・emit のすべてを不変に保つこと（R4 指摘対応）。
    #[tokio::test]
    async fn command_save_document_fails_closed_when_backup_read_fails() {
        let writable = TempRoot::new();
        let path = writable.path.join("note.md");
        let original = "---\ntitle: Test\n---\n# Old\n";
        fs::write(&path, original.as_bytes()).unwrap();
        let harness = SaveHarness::new(state_with_roots(vec![(writable.path.clone(), false)]));
        let id = register_document(harness.state(), &path, original);
        harness.state().mark_unsaved(&id);
        let generation_before = harness.state().document_generation(&id);

        test_hooks::FAIL_NEXT_BACKUP_METADATA.set(true);
        let error = save_document_impl(
            harness.state(),
            &harness.handle(),
            &id.0,
            Some("# New\n".to_string()),
        )
        .await
        .expect_err("退避読み取り失敗は保存を拒否する");

        assert_eq!(error, ipc_error(CoreError::storage("injected")));
        assert_eq!(fs::read(&path).unwrap(), original.as_bytes().to_vec());
        assert_no_temp_files(&writable.path);
        let unchanged = harness.state().get_document(&id).unwrap();
        assert_eq!(unchanged.metadata.size_bytes, original.len() as u64);
        assert!(unchanged.metadata.modified_at.is_none());
        assert!(harness.state().is_unsaved(&id));
        assert_eq!(harness.state().document_generation(&id), generation_before);
        assert_eq!(harness.saved.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn command_save_document_rejects_read_only_root_without_side_effects() {
        let read_only = TempRoot::new();
        let path = read_only.path.join("note.md");
        let original = "original";
        fs::write(&path, original.as_bytes()).unwrap();
        let harness = SaveHarness::new(state_with_roots(vec![(read_only.path.clone(), true)]));
        let id = register_document(harness.state(), &path, original);
        harness.state().mark_unsaved(&id);
        let generation_before = harness.state().document_generation(&id);

        assert!(
            save_document_impl(
                harness.state(),
                &harness.handle(),
                &id.0,
                Some("updated".to_string()),
            )
            .await
            .is_err()
        );

        assert_eq!(fs::read(&path).unwrap(), original.as_bytes().to_vec());
        assert_no_temp_files(&read_only.path);
        let unchanged = harness.state().get_document(&id).unwrap();
        assert_eq!(unchanged.metadata.size_bytes, original.len() as u64);
        assert!(unchanged.metadata.modified_at.is_none());
        assert!(harness.state().is_unsaved(&id));
        assert_eq!(harness.state().document_generation(&id), generation_before);
        assert_eq!(harness.saved.load(Ordering::SeqCst), 0);
    }

    /// writable 親 + read-only 子の入れ子で save_document が子 root を書き換えないこと。
    #[tokio::test]
    async fn command_save_document_rejects_nested_read_only_child_root() {
        let parent = TempRoot::new();
        let child = parent.path.join("child");
        fs::create_dir_all(&child).unwrap();
        let path = child.join("note.md");
        let original = "original";
        fs::write(&path, original.as_bytes()).unwrap();
        let harness = SaveHarness::new(state_with_roots(vec![
            (parent.path.clone(), false),
            (child, true),
        ]));
        let id = register_document(harness.state(), &path, original);
        harness.state().mark_unsaved(&id);
        let generation_before = harness.state().document_generation(&id);

        let error = save_document_impl(
            harness.state(),
            &harness.handle(),
            &id.0,
            Some("updated".to_string()),
        )
        .await
        .unwrap_err();
        assert_eq!(
            error,
            ipc_error(CoreError::validation(READ_ONLY_ROOT_MESSAGE))
        );

        assert_eq!(fs::read(&path).unwrap(), original.as_bytes().to_vec());
        let unchanged = harness.state().get_document(&id).unwrap();
        assert_eq!(unchanged.metadata.size_bytes, original.len() as u64);
        assert!(harness.state().is_unsaved(&id));
        assert_eq!(harness.state().document_generation(&id), generation_before);
        assert_eq!(harness.saved.load(Ordering::SeqCst), 0);
    }

    /// read-only 親 + writable 子でも save_document が拒否されること。
    #[tokio::test]
    async fn command_save_document_rejects_read_only_parent_with_writable_child() {
        let parent = TempRoot::new();
        let child = parent.path.join("child");
        fs::create_dir_all(&child).unwrap();
        let path = child.join("note.md");
        let original = "original";
        fs::write(&path, original.as_bytes()).unwrap();
        let harness = SaveHarness::new(state_with_roots(vec![
            (parent.path.clone(), true),
            (child, false),
        ]));
        let id = register_document(harness.state(), &path, original);
        harness.state().mark_unsaved(&id);
        let generation_before = harness.state().document_generation(&id);

        let error = save_document_impl(
            harness.state(),
            &harness.handle(),
            &id.0,
            Some("updated".to_string()),
        )
        .await
        .unwrap_err();
        assert_eq!(
            error,
            ipc_error(CoreError::validation(READ_ONLY_ROOT_MESSAGE))
        );

        assert_eq!(fs::read(&path).unwrap(), original.as_bytes().to_vec());
        assert!(harness.state().is_unsaved(&id));
        assert_eq!(harness.state().document_generation(&id), generation_before);
        assert_eq!(harness.saved.load(Ordering::SeqCst), 0);
    }

    /// writable 親 root 内の symlink 経由でも read-only 子 root は書き換えられないこと。
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn command_save_document_rejects_symlink_into_read_only_child_root() {
        use std::os::unix::fs::symlink;

        let parent = TempRoot::new();
        let child = parent.path.join("child");
        fs::create_dir_all(&child).unwrap();
        let target = child.join("note.md");
        let original = "protected";
        fs::write(&target, original.as_bytes()).unwrap();
        let link = parent.path.join("link.md");
        if symlink(&target, &link).is_err() {
            return;
        }

        let harness = SaveHarness::new(state_with_roots(vec![
            (parent.path.clone(), false),
            (child, true),
        ]));
        let id = register_document(harness.state(), &link, original);
        harness.state().mark_unsaved(&id);
        let generation_before = harness.state().document_generation(&id);

        let error = save_document_impl(
            harness.state(),
            &harness.handle(),
            &id.0,
            Some("updated".to_string()),
        )
        .await
        .unwrap_err();
        assert_eq!(
            error,
            ipc_error(CoreError::validation(READ_ONLY_ROOT_MESSAGE))
        );

        assert_eq!(fs::read(&target).unwrap(), original.as_bytes().to_vec());
        assert!(harness.state().is_unsaved(&id));
        assert_eq!(harness.state().document_generation(&id), generation_before);
        assert_eq!(harness.saved.load(Ordering::SeqCst), 0);
    }

    /// CRLF・コメント・キー順を含む front matter 原文が保存後も保持されること。
    #[tokio::test]
    async fn command_save_document_preserves_front_matter_raw() {
        let writable = TempRoot::new();
        let path = writable.path.join("note.md");
        let original =
            "---\r\n# 元のコメント\r\nzzz: \"double\"\r\naaa: 'single'\r\n---\r\n# Old\r\n";
        fs::write(&path, original.as_bytes()).unwrap();
        let harness = SaveHarness::new(state_with_roots(vec![(writable.path.clone(), false)]));
        let id = register_document(harness.state(), &path, original);

        save_document_impl(
            harness.state(),
            &harness.handle(),
            &id.0,
            Some("# Changed\r\n".to_string()),
        )
        .await
        .unwrap();

        let expected =
            "---\r\n# 元のコメント\r\nzzz: \"double\"\r\naaa: 'single'\r\n---\r\n# Changed\r\n";
        assert_eq!(fs::read(&path).unwrap(), expected.as_bytes().to_vec());
    }

    /// atomic_write 完了直後に別スレッドから set_document_content を割り込ませ、
    /// 保存が Conflict になる状況を決定論的に作る共通ヘルパ。
    async fn save_with_interleaved_edit(
        harness: &SaveHarness,
        id: &DocumentId,
        content: Option<String>,
        edited_text: &str,
    ) -> String {
        let barrier = Arc::new(std::sync::Barrier::new(2));
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let done_rx = Arc::new(std::sync::Mutex::new(done_rx));

        let editor_state = harness.state.clone();
        let editor_app = harness.handle();
        let editor_id = id.clone();
        let editor_text = edited_text.to_string();
        let editor_barrier = barrier.clone();
        let editor = std::thread::spawn(move || {
            editor_barrier.wait();
            set_document_content_impl(&editor_state, &editor_app, &editor_id.0, editor_text)
                .expect("割り込み編集が成功する");
            done_tx.send(()).unwrap();
        });

        let hook_barrier = barrier.clone();
        harness.state().set_after_atomic_write_hook(move || {
            hook_barrier.wait();
            // 割り込み編集の完了を待ってから保存側の再確認を走らせる。
            done_rx
                .lock()
                .unwrap()
                .recv_timeout(std::time::Duration::from_secs(2))
                .expect("割り込みスレッドが編集を完了すること");
        });

        let error = save_document_impl(harness.state(), &harness.handle(), &id.0, content)
            .await
            .expect_err("並行編集があれば Conflict になる");
        editor.join().unwrap();
        error
    }

    /// 競合後の復元が失敗した場合は Conflict とは別の固定文言を返し、
    /// 復元できなかったディスクの状態をそのまま残すこと（R4 指摘対応）。
    #[tokio::test]
    async fn command_save_document_returns_rollback_error_when_restore_fails() {
        let writable = TempRoot::new();
        let path = writable.path.join("note.md");
        let original = "---\ntitle: Test\n---\n# Old\n";
        fs::write(&path, original.as_bytes()).unwrap();
        let harness = SaveHarness::new(state_with_roots(vec![(writable.path.clone(), false)]));
        let id = register_document(harness.state(), &path, original);
        harness.state().mark_unsaved(&id);
        let generation_before = harness.state().document_generation(&id);

        test_hooks::FAIL_NEXT_RESTORE_WRITE.set(true);
        let error = save_with_interleaved_edit(
            &harness,
            &id,
            Some("# New\n".to_string()),
            "# Interleaved\n",
        )
        .await;

        // 復元失敗は Conflict ではなく storage の固定文言（本文/パスなし）。
        assert_eq!(error, ipc_error(CoreError::storage("injected")));
        assert_ne!(
            error,
            ipc_error(CoreError::Conflict(
                DOCUMENT_SAVE_CONFLICT_MESSAGE.to_string()
            ))
        );
        assert!(!error.contains("note.md"));
        assert!(!error.contains("New"));

        // 復元が失敗したので保存要求の本文がディスクに残る。
        assert_eq!(
            fs::read(&path).unwrap(),
            b"---\ntitle: Test\n---\n# New\n".to_vec()
        );
        assert_no_temp_files(&writable.path);
        // state は割り込み編集の内容のまま（競合時と同じ）。
        let current = harness.state().get_document(&id).unwrap();
        assert_eq!(current.as_text(), Some("# Interleaved\n"));
        assert!(harness.state().is_unsaved(&id));
        assert_eq!(
            harness.state().document_generation(&id),
            generation_before.map(|generation| generation + 1)
        );
        assert_eq!(harness.saved.load(Ordering::SeqCst), 0);
    }

    /// content=Some の保存中に別編集が入ると、古い snapshot を書き戻さず
    /// 固定文言の Conflict を返す（第2cycle R6 / R2-RC01 の回帰 test）。
    #[tokio::test]
    async fn command_save_document_conflicts_when_edit_interleaves_during_write() {
        let writable = TempRoot::new();
        let path = writable.path.join("note.md");
        let original = "---\ntitle: Test\n---\n# Old\n";
        fs::write(&path, original.as_bytes()).unwrap();
        let harness = SaveHarness::new(state_with_roots(vec![(writable.path.clone(), false)]));
        let id = register_document(harness.state(), &path, original);
        harness.state().mark_unsaved(&id);
        let generation_before = harness.state().document_generation(&id);

        let error = save_with_interleaved_edit(
            &harness,
            &id,
            Some("# New\n".to_string()),
            "# Interleaved\n",
        )
        .await;

        // IPC は固定文言のみ（id / path / 本文は出ない）。
        assert_eq!(
            error,
            ipc_error(CoreError::Conflict(
                DOCUMENT_SAVE_CONFLICT_MESSAGE.to_string()
            ))
        );
        assert!(!error.contains("note.md"));
        assert!(!error.contains("Interleaved"));

        // 最新本文が残り、unsaved も維持され、document-saved は発火しない。
        let current = harness.state().get_document(&id).unwrap();
        assert_eq!(current.as_text(), Some("# Interleaved\n"));
        assert!(harness.state().is_unsaved(&id));
        assert_eq!(
            harness.state().document_generation(&id),
            generation_before.map(|generation| generation + 1),
            "割り込み編集のみが世代を進め、競合保存は進めない"
        );
        assert_eq!(harness.saved.load(Ordering::SeqCst), 0);
        // 競合時はディスクも元内容へ戻り、保存要求の本文は残らない。
        assert_eq!(fs::read(&path).unwrap(), original.as_bytes().to_vec());
        assert_no_temp_files(&writable.path);
    }

    /// content=None でも await 中の別編集は競合として扱うこと。
    #[tokio::test]
    async fn command_save_document_without_content_conflicts_on_interleaved_edit() {
        let writable = TempRoot::new();
        let path = writable.path.join("note.md");
        let original = "---\ntitle: Test\n---\n# Old\n";
        fs::write(&path, original.as_bytes()).unwrap();
        let harness = SaveHarness::new(state_with_roots(vec![(writable.path.clone(), false)]));
        let id = register_document(harness.state(), &path, original);
        harness.state().mark_unsaved(&id);
        let generation_before = harness.state().document_generation(&id);

        let error = save_with_interleaved_edit(&harness, &id, None, "# Interleaved\n").await;

        assert_eq!(
            error,
            ipc_error(CoreError::Conflict(
                DOCUMENT_SAVE_CONFLICT_MESSAGE.to_string()
            ))
        );
        let current = harness.state().get_document(&id).unwrap();
        assert_eq!(current.as_text(), Some("# Interleaved\n"));
        assert!(harness.state().is_unsaved(&id));
        assert_eq!(
            harness.state().document_generation(&id),
            generation_before.map(|generation| generation + 1)
        );
        assert_eq!(harness.saved.load(Ordering::SeqCst), 0);
        // content=None でも競合時はディスクを元内容へ戻す。
        assert_eq!(fs::read(&path).unwrap(), original.as_bytes().to_vec());
        assert_no_temp_files(&writable.path);
    }

    /// 保存前に存在しなかったファイルは、競合時に作成したファイルを削除すること。
    #[tokio::test]
    async fn command_save_document_conflict_removes_newly_created_file() {
        let writable = TempRoot::new();
        let path = writable.path.join("new.md");
        let original = "# Placeholder\n";
        let harness = SaveHarness::new(state_with_roots(vec![(writable.path.clone(), false)]));
        let id = register_document(harness.state(), &path, original);
        harness.state().mark_unsaved(&id);
        assert!(!path.exists(), "保存前はファイルが存在しない");

        let error = save_with_interleaved_edit(
            &harness,
            &id,
            Some("# New\n".to_string()),
            "# Interleaved\n",
        )
        .await;

        assert_eq!(
            error,
            ipc_error(CoreError::Conflict(
                DOCUMENT_SAVE_CONFLICT_MESSAGE.to_string()
            ))
        );
        assert!(!path.exists(), "競合時は作成したファイルを削除する");
        let entries = fs::read_dir(&writable.path).unwrap().collect::<Vec<_>>();
        assert!(entries.is_empty(), "一時ファイルも残らないこと");
        assert_eq!(harness.saved.load(Ordering::SeqCst), 0);
    }

    /// content=None の通常保存は本文を保ったまま commit され emit されること。
    #[tokio::test]
    async fn command_save_document_without_content_keeps_body_and_commits() {
        let writable = TempRoot::new();
        let path = writable.path.join("note.md");
        let original = "---\ntitle: Test\n---\n# Old\n";
        fs::write(&path, original.as_bytes()).unwrap();
        let harness = SaveHarness::new(state_with_roots(vec![(writable.path.clone(), false)]));
        let id = register_document(harness.state(), &path, original);
        harness.state().mark_unsaved(&id);

        save_document_impl(harness.state(), &harness.handle(), &id.0, None)
            .await
            .expect("content=None でも保存できる");

        let current = harness.state().get_document(&id).unwrap();
        assert_eq!(current.as_text(), Some("# Old\n"));
        assert_eq!(current.metadata.size_bytes, original.len() as u64);
        assert!(current.metadata.modified_at.is_some());
        assert_eq!(fs::read(&path).unwrap(), original.as_bytes().to_vec());
        assert!(!harness.state().is_unsaved(&id));
        assert_eq!(harness.saved.load(Ordering::SeqCst), 1);
    }

    /// 再確認後〜コミット直前に force close が割り込んでも、古い保存が
    /// 削除済み文書を復活させないこと（R4 high の回帰 test）。
    #[tokio::test]
    async fn command_save_document_does_not_resurrect_document_closed_before_commit() {
        let writable = TempRoot::new();
        let path = writable.path.join("note.md");
        let original = "---\ntitle: Test\n---\n# Old\n";
        fs::write(&path, original.as_bytes()).unwrap();
        let harness = SaveHarness::new(state_with_roots(vec![(writable.path.clone(), false)]));
        let id = register_document(harness.state(), &path, original);
        harness.state().mark_unsaved(&id);
        let generation_before = harness.state().document_generation(&id).unwrap();

        let barrier = Arc::new(std::sync::Barrier::new(2));
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let done_rx = Arc::new(std::sync::Mutex::new(done_rx));

        let closer_state = harness.state.clone();
        let closer_id = id.clone();
        let closer_barrier = barrier.clone();
        let closer = std::thread::spawn(move || {
            closer_barrier.wait();
            closer_state
                .close_document_atomic(&closer_id, true)
                .expect("force close が成功する");
            done_tx.send(()).unwrap();
        });

        let hook_barrier = barrier.clone();
        harness.state().set_before_commit_saved_hook(move || {
            hook_barrier.wait();
            done_rx
                .lock()
                .unwrap()
                .recv_timeout(std::time::Duration::from_secs(2))
                .expect("force close スレッドが完了すること");
        });

        let error = save_document_impl(
            harness.state(),
            &harness.handle(),
            &id.0,
            Some("# New\n".to_string()),
        )
        .await
        .expect_err("閉じられた文書への保存は Conflict になる");

        assert_eq!(
            error,
            ipc_error(CoreError::Conflict(
                DOCUMENT_SAVE_CONFLICT_MESSAGE.to_string()
            ))
        );
        closer.join().unwrap();

        assert!(
            harness.state().get_document(&id).is_none(),
            "文書は復活しない"
        );
        assert_eq!(
            harness.state().document_generation(&id),
            Some(generation_before + 1),
            "close で 1 回だけ世代が進み、競合保存は進めない"
        );
        assert!(
            !harness.state().is_unsaved(&id),
            "close が孤立フラグを掃除する"
        );
        assert_eq!(harness.saved.load(Ordering::SeqCst), 0);
        // CAS 失敗（force close 検知）でもディスクを元内容へ戻す。
        assert_eq!(fs::read(&path).unwrap(), original.as_bytes().to_vec());
        assert_no_temp_files(&writable.path);
    }

    /// 書き込み直後に force close が割り込み、再確認前に文書が消えても
    /// ディスクを元内容へ戻すこと。
    #[tokio::test]
    async fn command_save_document_restores_disk_when_closed_after_write() {
        let writable = TempRoot::new();
        let path = writable.path.join("note.md");
        let original = "---\ntitle: Test\n---\n# Old\n";
        fs::write(&path, original.as_bytes()).unwrap();
        let harness = SaveHarness::new(state_with_roots(vec![(writable.path.clone(), false)]));
        let id = register_document(harness.state(), &path, original);
        harness.state().mark_unsaved(&id);

        let close_state = harness.state.clone();
        let close_id = id.clone();
        harness.state().set_after_atomic_write_hook(move || {
            close_state
                .close_document_atomic(&close_id, true)
                .expect("force close が成功する");
        });

        let error = save_document_impl(
            harness.state(),
            &harness.handle(),
            &id.0,
            Some("# New\n".to_string()),
        )
        .await
        .expect_err("閉じられた文書への保存は失敗する");

        assert_eq!(
            error,
            ipc_error(CoreError::DocumentNotFound(
                DOCUMENT_NOT_FOUND_MESSAGE.to_string()
            ))
        );
        assert!(harness.state().get_document(&id).is_none());
        assert_eq!(fs::read(&path).unwrap(), original.as_bytes().to_vec());
        assert_no_temp_files(&writable.path);
        assert_eq!(harness.saved.load(Ordering::SeqCst), 0);
    }

    // --- close_document のテスト ---

    /// close コマンドの emit を記録するハーネス（SaveHarness と同じ mock_app 機構）。
    struct CloseHarness {
        app: tauri::App<MockRuntime>,
        state: Arc<AppState>,
        closed: Arc<AtomicUsize>,
    }

    impl CloseHarness {
        fn new(state: AppState) -> Self {
            let app = mock_app();
            let closed = Arc::new(AtomicUsize::new(0));
            app.listen("document-closed", {
                let counter = closed.clone();
                move |_| {
                    counter.fetch_add(1, Ordering::SeqCst);
                }
            });
            Self {
                app,
                state: Arc::new(state),
                closed,
            }
        }

        fn state(&self) -> &AppState {
            self.state.as_ref()
        }

        fn handle(&self) -> tauri::AppHandle<MockRuntime> {
            self.app.handle().clone()
        }
    }

    /// close テスト用の単純なテキスト文書。
    fn close_test_document(id: &str) -> Document {
        Document {
            metadata: DocumentMetadata::new(
                DocumentId::from_string(id.to_string()),
                DocumentFormat::Txt,
            ),
            content: DocumentContent::Text("close target".to_string()),
        }
    }

    /// unsaved 文書を force=false で閉じると固定文言で拒否され、
    /// 削除も emit も起きないこと。
    #[test]
    fn command_close_document_rejects_unsaved_without_removal_or_emit() {
        let harness = CloseHarness::new(AppState::new(AppConfig::default()));
        let document = close_test_document("close-unsaved");
        let id = document.metadata.id.clone();
        harness.state().add_document(document);
        harness.state().mark_unsaved(&id);

        let error = close_document_impl(harness.state(), &harness.handle(), &id.0, false)
            .expect_err("unsaved 文書は拒否される");
        assert_eq!(
            error,
            ipc_error(CoreError::validation(DOCUMENT_UNSAVED_MESSAGE))
        );
        // IPC には固定文言のみで、文書 id は出ない。
        assert!(!error.contains("close-unsaved"));
        assert!(harness.state().get_document(&id).is_some());
        assert!(harness.state().is_unsaved(&id));
        assert_eq!(harness.closed.load(Ordering::SeqCst), 0);
    }

    /// 保存済み文書の通常 close は削除され、document-closed は 1 回だけ発火する。
    #[test]
    fn command_close_document_emits_once_for_saved_document() {
        let harness = CloseHarness::new(AppState::new(AppConfig::default()));
        let document = close_test_document("close-saved");
        let id = document.metadata.id.clone();
        harness.state().add_document(document);
        harness.state().mark_saved(&id);

        close_document_impl(harness.state(), &harness.handle(), &id.0, false)
            .expect("保存済み文書は閉じられる");

        assert!(harness.state().get_document(&id).is_none());
        assert!(!harness.state().is_unsaved(&id));
        assert_eq!(harness.closed.load(Ordering::SeqCst), 1);
    }

    /// force=true なら unsaved でも削除され、emit 回数は従来どおり 1 回。
    #[test]
    fn command_close_document_force_removes_and_emits_once() {
        let harness = CloseHarness::new(AppState::new(AppConfig::default()));
        let document = close_test_document("close-force");
        let id = document.metadata.id.clone();
        harness.state().add_document(document);
        harness.state().mark_unsaved(&id);

        close_document_impl(harness.state(), &harness.handle(), &id.0, true)
            .expect("force なら閉じられる");

        assert!(harness.state().get_document(&id).is_none());
        assert!(!harness.state().is_unsaved(&id));
        assert_eq!(harness.closed.load(Ordering::SeqCst), 1);
    }

    /// 存在しない文書は emit せず、force=true なら孤立フラグだけ掃除する。
    #[test]
    fn command_close_document_nonexistent_cleans_orphan_without_emit() {
        let harness = CloseHarness::new(AppState::new(AppConfig::default()));
        let id = DocumentId::from_string("close-orphan".to_string());
        harness.state().mark_unsaved(&id);

        close_document_impl(harness.state(), &harness.handle(), &id.0, true)
            .expect("force なら孤立フラグを掃除できる");

        assert!(!harness.state().is_unsaved(&id));
        assert_eq!(harness.closed.load(Ordering::SeqCst), 0);
    }

    // --- set_document_content のテスト ---

    /// 編集コマンドの emit を記録するハーネス（SaveHarness と同じ mock_app 機構）。
    struct ChangeHarness {
        app: tauri::App<MockRuntime>,
        state: Arc<AppState>,
        changed: Arc<AtomicUsize>,
    }

    impl ChangeHarness {
        fn new(state: AppState) -> Self {
            let app = mock_app();
            let changed = Arc::new(AtomicUsize::new(0));
            app.listen("document-changed", {
                let counter = changed.clone();
                move |_| {
                    counter.fetch_add(1, Ordering::SeqCst);
                }
            });
            Self {
                app,
                state: Arc::new(state),
                changed,
            }
        }

        fn state(&self) -> &AppState {
            self.state.as_ref()
        }

        fn handle(&self) -> tauri::AppHandle<MockRuntime> {
            self.app.handle().clone()
        }
    }

    /// 編集テスト用の単純なテキスト文書（path なし）。
    fn edit_test_document(id: &str, text: &str) -> Document {
        Document::new_text(DocumentId::from_string(id.to_string()), text.to_string())
    }

    /// 通常更新で本文・unsaved・世代が更新され、document-changed が 1 回だけ発火すること。
    #[test]
    fn command_set_document_content_updates_content_marks_unsaved_and_emits_once() {
        let harness = ChangeHarness::new(AppState::new(AppConfig::default()));
        let document = edit_test_document("set-content-ok", "old");
        let id = document.metadata.id.clone();
        harness.state().add_document(document);
        harness.state().mark_saved(&id);
        let generation_before = harness.state().document_generation(&id).unwrap();

        set_document_content_impl(harness.state(), &harness.handle(), &id.0, "new".to_string())
            .expect("通常更新は成功する");

        let current = harness.state().get_document(&id).unwrap();
        assert_eq!(current.as_text(), Some("new"));
        assert!(harness.state().is_unsaved(&id));
        assert_eq!(
            harness.state().document_generation(&id),
            Some(generation_before + 1)
        );
        assert_eq!(harness.changed.load(Ordering::SeqCst), 1);
    }

    /// 既に閉じられた文書は固定文言で拒否され、復活も孤立フラグも生じないこと。
    #[test]
    fn command_set_document_content_does_not_resurrect_closed_document() {
        let harness = ChangeHarness::new(AppState::new(AppConfig::default()));
        let document = edit_test_document("set-content-closed", "old");
        let id = document.metadata.id.clone();
        harness.state().add_document(document);
        harness.state().mark_saved(&id);
        harness.state().close_document_atomic(&id, true).unwrap();
        let generation_after_close = harness.state().document_generation(&id);

        let error =
            set_document_content_impl(harness.state(), &harness.handle(), &id.0, "new".to_string())
                .expect_err("閉じた文書は更新できない");
        assert_eq!(
            error,
            ipc_error(CoreError::DocumentNotFound(
                DOCUMENT_NOT_FOUND_MESSAGE.to_string()
            ))
        );
        // IPC には固定文言のみで、文書 id は出ない。
        assert!(!error.contains("set-content-closed"));
        assert!(harness.state().get_document(&id).is_none());
        assert!(!harness.state().is_unsaved(&id));
        assert_eq!(
            harness.state().document_generation(&id),
            generation_after_close
        );
        assert_eq!(harness.changed.load(Ordering::SeqCst), 0);
    }

    /// 2 つの同時更新では、世代は両方前進し unsaved も維持されること。
    ///
    /// 本文は last-write-wins（最後に更新したスレッドの内容が残る）を意図仕様
    /// とする。両方の編集をマージして保持する設計ではないため、世代と
    /// unsaved が失われないことをここで固定する。
    #[test]
    fn command_set_document_content_concurrent_updates_advance_both_generations_with_last_write_wins()
     {
        let harness = ChangeHarness::new(AppState::new(AppConfig::default()));
        let document = edit_test_document("set-content-concurrent", "old");
        let id = document.metadata.id.clone();
        harness.state().add_document(document);
        harness.state().mark_saved(&id);
        let generation_before = harness.state().document_generation(&id).unwrap();

        let barrier = Arc::new(std::sync::Barrier::new(3));
        let mut threads = Vec::new();
        for text in ["first", "second"] {
            let state = harness.state.clone();
            let app = harness.handle();
            let id_for_thread = id.clone();
            let thread_barrier = barrier.clone();
            threads.push(std::thread::spawn(move || {
                thread_barrier.wait();
                set_document_content_impl(&state, &app, &id_for_thread.0, text.to_string())
                    .expect("同時更新も成功する");
            }));
        }
        barrier.wait();
        for thread in threads {
            thread.join().unwrap();
        }

        let current = harness.state().get_document(&id).unwrap();
        // 最後に書いた内容が残る（last-write-wins）。どちらかであることは保証される。
        assert!(matches!(current.as_text(), Some("first") | Some("second")));
        assert!(harness.state().is_unsaved(&id));
        assert_eq!(
            harness.state().document_generation(&id),
            Some(generation_before + 2),
            "2 回の更新それぞれで世代が進む"
        );
        assert_eq!(harness.changed.load(Ordering::SeqCst), 2);
    }

    /// 編集コマンドと close コマンドを競合させたとき、旧 `add_document` の
    /// guard 解放後の隙間（本文更新後・unsaved 設定前）に close が走っても
    /// unsaved 拒否され、本文・フラグ・世代が残ること。
    ///
    /// 旧実装では close がその隙間で文書とフラグを削除し、その後の
    /// `mark_unsaved` が孤立フラグを残していた。新実装では atomic API が
    /// 全 guard を保持するため close は更新完了までブロックされ、解放後に
    /// unsaved を見て拒否される。
    #[test]
    fn command_set_content_and_close_race_preserves_edit_and_rejects_close() {
        let app = mock_app();
        let changed = Arc::new(AtomicUsize::new(0));
        let closed = Arc::new(AtomicUsize::new(0));
        app.listen("document-changed", {
            let counter = changed.clone();
            move |_| {
                counter.fetch_add(1, Ordering::SeqCst);
            }
        });
        app.listen("document-closed", {
            let counter = closed.clone();
            move |_| {
                counter.fetch_add(1, Ordering::SeqCst);
            }
        });
        let state = Arc::new(AppState::new(AppConfig::default()));
        let document = edit_test_document("set-content-close-race", "old");
        let id = document.metadata.id.clone();
        state.add_document(document);
        state.mark_saved(&id);
        let generation_before = state.document_generation(&id).unwrap();

        let barrier = Arc::new(std::sync::Barrier::new(2));
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (result_tx, result_rx) = std::sync::mpsc::channel();
        let started_rx = Arc::new(std::sync::Mutex::new(started_rx));
        let result_rx = Arc::new(std::sync::Mutex::new(result_rx));

        let closer_state = state.clone();
        let closer_app = app.handle().clone();
        let closer_id = id.clone();
        let closer_barrier = barrier.clone();
        let closer = std::thread::spawn(move || {
            closer_barrier.wait();
            started_tx.send(()).unwrap();
            let result = close_document_impl(&closer_state, &closer_app, &closer_id.0, false);
            result_tx.send(result).unwrap();
        });

        let hook_barrier = barrier.clone();
        let hook_result_rx = result_rx.clone();
        state.set_after_content_update_hook(move || {
            hook_barrier.wait();
            started_rx
                .lock()
                .unwrap()
                .recv_timeout(std::time::Duration::from_secs(2))
                .expect("close スレッドが開始すること");
            // guard を保持している間は close が完了しないこと。
            assert!(
                hook_result_rx
                    .lock()
                    .unwrap()
                    .recv_timeout(std::time::Duration::from_millis(100))
                    .is_err(),
                "close は編集が完了するまでブロックされる"
            );
        });

        set_document_content_impl(&state, app.handle(), &id.0, "edited".to_string())
            .expect("編集コマンドは成功する");

        let close_result = result_rx
            .lock()
            .unwrap()
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("編集後に close が完了する");
        assert_eq!(
            close_result,
            Err(ipc_error(CoreError::validation(DOCUMENT_UNSAVED_MESSAGE)))
        );
        closer.join().unwrap();

        let current = state.get_document(&id).expect("本文が残る");
        assert_eq!(current.as_text(), Some("edited"));
        assert!(state.is_unsaved(&id), "フラグが残る");
        assert_eq!(
            state.document_generation(&id),
            Some(generation_before + 1),
            "編集のみが世代を進め、拒否された close は進めない"
        );
        assert_eq!(changed.load(Ordering::SeqCst), 1);
        assert_eq!(
            closed.load(Ordering::SeqCst),
            0,
            "拒否された close は emit しない"
        );
    }

    /// 本文編集不能な文書は拒否され、状態も emit も変化しないこと。
    #[test]
    fn command_set_document_content_non_text_is_rejected_without_emit() {
        let harness = ChangeHarness::new(AppState::new(AppConfig::default()));
        let id = DocumentId::from_string("set-content-binary".to_string());
        let document = Document {
            metadata: DocumentMetadata::new(id.clone(), DocumentFormat::Txt),
            content: DocumentContent::Binary(vec![1, 2, 3]),
        };
        harness.state().add_document(document);
        let generation_before = harness.state().document_generation(&id);

        let error =
            set_document_content_impl(harness.state(), &harness.handle(), &id.0, "new".to_string())
                .expect_err("バイナリ文書は編集できない");
        assert_eq!(
            error,
            ipc_error(CoreError::validation("Document is not text-editable"))
        );
        assert_eq!(harness.state().document_generation(&id), generation_before);
        assert!(!harness.state().is_unsaved(&id));
        assert_eq!(harness.changed.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn read_bytes_bounded_rejects_directory() {
        let root = TempRoot::new();
        let dir = root.path.join("subdir");
        fs::create_dir(&dir).unwrap();

        let err = read_bytes_bounded(&dir, DEFAULT_MAX_READ_BYTES)
            .await
            .expect_err("ディレクトリは読み取れない");
        assert!(matches!(err, CoreError::Validation(_)));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn read_bytes_bounded_and_open_document_reject_fifo_without_hanging() {
        let root = TempRoot::new();
        let fifo = root.path.join("named.fifo");
        let status = std::process::Command::new("mkfifo").arg(&fifo).status();
        let Ok(status) = status else {
            return;
        };
        if !status.success() {
            return;
        }

        let bounded = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            read_bytes_bounded(&fifo, DEFAULT_MAX_READ_BYTES),
        )
        .await
        .expect("FIFO の read_bytes_bounded はハングせず即座に返ること");
        assert!(matches!(bounded, Err(CoreError::Validation(_))));

        let mut config = AppConfig::default();
        config.storage.local_roots = root.roots();
        let state = AppState::new(config);
        let app = mock_app();
        let opened = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            open_document_impl(&state, app.handle(), "named.fifo"),
        )
        .await
        .expect("FIFO の open_document はハングせず即座に返ること");
        assert!(opened.is_err());
    }
}
