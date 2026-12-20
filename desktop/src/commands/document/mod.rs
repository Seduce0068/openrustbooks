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
mod tests;
