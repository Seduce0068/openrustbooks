//! Local filesystem storage backend.
//!
//! Native only: relies on `tokio::fs` and OS process spawning, neither of
//! which exists on `wasm32-unknown-unknown`.

use super::*;
use std::path::Component;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::fs as tokio_fs;

/// atomic write の一時ファイル名に使うプロセス内カウンタ。
///
/// 固定の `<file>.tmp` では並行書き込みが同じ一時ファイルを同時に開いて
/// 上書きし合い、片方の内容が失われる／途中状態が rename される恐れがある
/// （R6 PR-M06）。PID と組み合わせることでプロセス間でも名前が衝突しない。
static ATOMIC_WRITE_ID: AtomicUsize = AtomicUsize::new(0);

/// `<file>.<pid>.<counter>.tmp` 形式の一時パスを生成する。
fn atomic_temp_path(full_path: &Path) -> PathBuf {
    let counter = ATOMIC_WRITE_ID.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let mut file_name = full_path.file_name().unwrap_or_default().to_os_string();
    file_name.push(format!(".{pid}.{counter}.tmp"));
    full_path.with_file_name(file_name)
}

/// 既存の一時ファイルを決して上書きせずに開く。
/// 同名が残っていた場合はカウンタを進めて再試行する。
async fn create_atomic_temp(full_path: &Path) -> CoreResult<(PathBuf, tokio_fs::File)> {
    const MAX_TEMP_ATTEMPTS: usize = 128;

    for _ in 0..MAX_TEMP_ATTEMPTS {
        let candidate = atomic_temp_path(full_path);
        match tokio_fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
            .await
        {
            Ok(file) => return Ok((candidate, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.into()),
        }
    }

    Err(CoreError::storage(format!(
        "Unable to create a unique temporary file after {MAX_TEMP_ATTEMPTS} attempts"
    )))
}

/// 非通常ファイル（FIFO・デバイス・ディレクトリ等）を読み書きしようとしたときの固定文言。
const NON_REGULAR_FILE_MESSAGE: &str = "Only regular files are supported for this operation";

/// パスが通常ファイルであることを `lstat` で事前確認する（FIFO の open ハング防止）。
async fn ensure_regular_file_before_open(path: &Path) -> CoreResult<()> {
    let meta = tokio_fs::symlink_metadata(path).await?;
    if !meta.file_type().is_file() {
        return Err(CoreError::validation(NON_REGULAR_FILE_MESSAGE));
    }
    Ok(())
}

/// 既存ファイルへの非 atomic 上書き前に、FIFO 等への書込みハングを防ぐ。
async fn ensure_absent_or_regular_file(path: &Path) -> CoreResult<()> {
    match tokio_fs::symlink_metadata(path).await {
        Ok(meta) if meta.file_type().is_file() => Ok(()),
        Ok(_) => Err(CoreError::validation(NON_REGULAR_FILE_MESSAGE)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

/// 一時ファイルへ書き込んでから配置する。失敗時は一時ファイルを削除する。
///
/// - `overwrite=true`: `rename` で既存宛先を置き換える（従来どおり）。
/// - `overwrite=false`: `hard_link` による原子的 no-replace 配置を使う。
///   `hard_link` は宛先が存在すれば `AlreadyExists` で失敗するため、
///   事前チェックをすり抜けて宛先が作られても既存データを破壊しない。
///   一時ファイルは `full_path` と同じディレクトリに作るため filesystem をまたがない。
///   非対応 filesystem 等で `hard_link` が失敗した場合は fail-closed でエラーにする。
async fn write_atomic(
    root: &Path,
    full_path: &Path,
    data: &[u8],
    overwrite: bool,
) -> CoreResult<()> {
    let (temp_path, mut file) = create_atomic_temp(full_path).await?;

    let write_result = async {
        use tokio::io::AsyncWriteExt;
        file.write_all(data).await?;
        file.flush().await?;
        file.sync_all().await?;
        Ok::<(), std::io::Error>(())
    }
    .await;

    // Windows ではハンドルを開いたまま rename できないため明示的に閉じる。
    drop(file);

    if write_result.is_err() {
        let _ = tokio_fs::remove_file(&temp_path).await;
    }
    write_result?;

    let claim_result = if overwrite {
        tokio_fs::rename(&temp_path, full_path).await
    } else {
        tokio_fs::hard_link(&temp_path, full_path).await
    };

    match claim_result {
        Ok(()) => {
            if !overwrite {
                // 宛先へリンクしたので一時名は不要。削除に失敗しても一意名のため次回に影響しない。
                let _ = tokio_fs::remove_file(&temp_path).await;
            }
            Ok(())
        }
        Err(error) => {
            let _ = tokio_fs::remove_file(&temp_path).await;
            if !overwrite && error.kind() == std::io::ErrorKind::AlreadyExists {
                return Err(file_exists_error(root, full_path));
            }
            Err(error.into())
        }
    }
}

/// 上書き移動の退避先を既存と衝突しない名前で予約する。
///
/// 元がディレクトリならディレクトリとして、ファイル / symlink ならファイルとして
/// 予約する。種別を揃えないと Unix で `rename` が ENOTDIR / EISDIR になる。
async fn reserve_move_backup(full_path: &Path) -> CoreResult<PathBuf> {
    const MAX_BACKUP_ATTEMPTS: usize = 128;
    // symlink はリンク先ではなくリンク自体が退避対象なので、リンク先が
    // ディレクトリでもファイルとして予約する（dir 予約へ rename すると失敗する）。
    let is_dir = tokio_fs::symlink_metadata(full_path)
        .await?
        .file_type()
        .is_dir();

    for _ in 0..MAX_BACKUP_ATTEMPTS {
        let candidate = atomic_temp_path(full_path);
        let reserved = if is_dir {
            tokio_fs::create_dir(&candidate).await
        } else {
            tokio_fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&candidate)
                .await
                .map(|_| ())
        };
        match reserved {
            Ok(()) => return Ok(candidate),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.into()),
        }
    }

    Err(CoreError::storage(format!(
        "Unable to create a unique backup path after {MAX_BACKUP_ATTEMPTS} attempts"
    )))
}

/// ファイル・ディレクトリ・symlink を種別に応じて削除する。
///
/// 退避先の後始末に使う。`symlink_metadata` でリンク先を辿らず、
/// symlink 自体を確実に削除する。
async fn remove_path(path: &Path) -> CoreResult<()> {
    let metadata = tokio_fs::symlink_metadata(path).await?;
    if metadata.is_dir() {
        tokio_fs::remove_dir_all(path).await?;
    } else {
        tokio_fs::remove_file(path).await?;
    }
    Ok(())
}

/// 既存ファイルを拒否する際の `CoreError::Storage` を組み立てる。
///
/// エラー文言には内容も呼び出し元の生パスも出さず、
/// 正規化済み root からの相対パスのみを載せる（正規化不能なら固定文言）。
fn file_exists_error(root: &Path, full_path: &Path) -> CoreError {
    let message = root
        .canonicalize()
        .ok()
        .and_then(|root| full_path.strip_prefix(&root).ok().map(Path::to_path_buf))
        .map(|relative| format!("File already exists: {}", relative.display()))
        .unwrap_or_else(|| "File already exists".to_string());
    CoreError::storage(message)
}

/// rename 直前に宛先が無いことを確認する（第2チェック）。
///
/// 第1チェックは早期拒否用。この関数は実際に配置する直前の最終ガードとして
/// 使い、チェック後に別タスク／プロセスが宛先を作った場合も既存データを保持する。
fn ensure_destination_absent(path: &Path) -> CoreResult<()> {
    if path.exists() {
        Err(CoreError::validation(MOVE_DESTINATION_EXISTS_MESSAGE))
    } else {
        Ok(())
    }
}

/// 退避先を宛先へ復元する。失敗したら所在が不確実なため固定文言で fail-closed に伝える。
async fn restore_backup(backup_path: &Path, full_to: &Path) -> CoreResult<()> {
    tokio_fs::rename(backup_path, full_to)
        .await
        .map_err(|_| CoreError::storage(MOVE_ROLLBACK_FAILED_MESSAGE))
}

#[derive(Debug)]
pub struct LocalStorage {
    root: PathBuf,
    capabilities: StorageCapabilities,
    /// `storage.local_roots[].read_only` に対応するフラグ。
    /// true のときは write / create_dir / delete / move_item を拒否する。
    read_only: bool,
}

/// 既存の最も深い祖先を正規化し、残りの要素を連結して返す。
/// 書き込み先など存在しない末尾にも対応するため、末尾は Lexical に連結する。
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
                let name = ancestor.file_name().ok_or_else(|| {
                    CoreError::storage(format!("Unable to resolve path: {}", path.display()))
                })?;
                tail.push(name.to_os_string());
                ancestor = ancestor.parent().ok_or_else(|| {
                    CoreError::storage(format!("Unable to resolve path: {}", path.display()))
                })?;
            }
            Err(error) => return Err(error.into()),
        }
    }
}

impl LocalStorage {
    pub fn new(root: PathBuf) -> Self {
        Self::new_with_read_only(root, false)
    }

    /// read_only フラグを明示して生成する（desktop の local_roots 設定から使う）。
    pub fn new_with_read_only(root: PathBuf, read_only: bool) -> Self {
        let mut capabilities = StorageCapabilities {
            is_local: true,
            // `watch()` は未実装のため、利用可能と報告しない（R6 TD-H04）。
            can_watch: false,
            ..Default::default()
        };
        if read_only {
            capabilities.can_write = false;
            capabilities.can_create_dir = false;
            capabilities.can_delete = false;
            capabilities.can_move = false;
        }
        Self {
            root,
            capabilities,
            read_only,
        }
    }

    /// 設定された root パス（desktop 側の root 判定で使う）。
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// この root が read-only か。
    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// 書き込み系操作の前に呼ぶ fail-closed ガード。
    fn ensure_writable(&self) -> CoreResult<()> {
        if self.read_only {
            Err(CoreError::validation(READ_ONLY_ROOT_MESSAGE))
        } else {
            Ok(())
        }
    }

    /// 解決済みの対象が storage root 自身なら破壊的操作を拒否する（R2-ER01）。
    ///
    /// `resolve_path(".")` や root の絶対パスは canonical root を返すため、
    /// 比較は canonicalize 済みの値同士で行う。root を canonicalize できない
    /// 場合は containment を保証できないので storage エラーで拒否する。
    fn ensure_root_not_target(&self, full_path: &Path) -> CoreResult<()> {
        let root = self.root.canonicalize().map_err(|error| {
            CoreError::storage(format!(
                "Unable to canonicalize storage root {}: {}",
                self.root.display(),
                error
            ))
        })?;
        if full_path == root {
            Err(CoreError::validation(STORAGE_ROOT_OPERATION_MESSAGE))
        } else {
            Ok(())
        }
    }

    /// root 外への脱出を拒否する fail-closed なパス解決。
    /// 相対パスは root 配下に解決し、絶対パスも root 配下のみ許可する。
    fn resolve_path(&self, path: &Path) -> CoreResult<PathBuf> {
        // root が正規化できない場合は containment を保証できないため拒否
        let root = self.root.canonicalize().map_err(|error| {
            CoreError::storage(format!(
                "Unable to canonicalize storage root {}: {}",
                self.root.display(),
                error
            ))
        })?;

        // `..` は canonicalize 前に機械的に拒否（脱出だけでなく防御的に弾く）
        if path
            .components()
            .any(|component| matches!(component, Component::ParentDir))
        {
            return Err(CoreError::validation(format!(
                "Parent directory traversal is not allowed: {}",
                path.display()
            )));
        }

        let joined = if path.is_absolute() {
            path.to_path_buf()
        } else {
            root.join(path)
        };

        // 既存部分は canonicalize してシンボリックリンクを解決し、
        // 存在しない末尾のみ Lexical に連結する
        let resolved = canonicalize_existing_prefix(&joined)?;

        if !resolved.starts_with(&root) {
            return Err(CoreError::validation(format!(
                "Path escapes storage root: {}",
                path.display()
            )));
        }

        Ok(resolved)
    }

    /// 解決直後に `path` の解決先が変わっていないことを確認する（fail-closed）。
    ///
    /// `create_parents` や一時ファイル作成などの I/O を挟んだ前後で
    /// symlink 差し替え等により別実体が見えていないことを検出する。
    /// std には `openat2(O_NOFOLLOW)` 相当の safe API が無いため完全な排除はできないが、
    /// 解決先の不一致を拒否することで意図しない対象の open / rename を防ぐ。
    fn ensure_path_unchanged(&self, path: &Path, expected: &Path) -> CoreResult<()> {
        let current = self.resolve_path(path)?;
        if current != expected {
            return Err(CoreError::storage(STORAGE_PATH_CHANGED_MESSAGE));
        }
        Ok(())
    }
}

/// 実際に読み取るバイト数上限を解決する（R6 PR-M04）。
///
/// 1. `effective` = capabilities の `max_file_size`（未指定なら既定の 256 MiB）
/// 2. `requested` = `options.limit`（未指定なら `effective`）
/// 3. `requested > effective` なら黙って clamp せず `CoreError::Validation` を返す
/// 4. それ以外は `requested.min(effective)` を `take()` に渡す
///
/// capabilities 側の上限が既定値より大きい場合もその値を尊重する。
/// エラー文言にはファイル内容も呼び出し元の生パスも含めない。
fn resolve_read_limit(requested_limit: Option<u64>, max_file_size: Option<u64>) -> CoreResult<u64> {
    let effective = max_file_size.unwrap_or(DEFAULT_MAX_READ_BYTES);
    let requested = requested_limit.unwrap_or(effective);
    if requested > effective {
        return Err(CoreError::validation(format!(
            "Requested read limit {requested} exceeds the storage limit of {effective} bytes"
        )));
    }
    Ok(requested.min(effective))
}

#[async_trait]
impl StorageBackend for LocalStorage {
    fn id(&self) -> &str {
        "local"
    }
    fn name(&self) -> &str {
        "Local Filesystem"
    }
    fn capabilities(&self) -> StorageCapabilities {
        self.capabilities.clone()
    }

    async fn initialize(&mut self) -> CoreResult<()> {
        // read-only root は存在しないディレクトリを「作って書き込み可能にする」
        // ことがないよう、初期化でも生成しない（R4 指摘）。
        if self.read_only {
            return Ok(());
        }
        tokio_fs::create_dir_all(&self.root).await?;
        Ok(())
    }

    async fn health_check(&self) -> CoreResult<bool> {
        Ok(self.root.exists())
    }

    async fn list(&self, path: &Path, options: ListOptions) -> CoreResult<Vec<FileEntry>> {
        let full_path = self.resolve_path(path)?;
        // エントリのパスは正規化済みなので、比較する root も正規化しておく。
        let root = self.root.canonicalize().map_err(|error| {
            CoreError::storage(format!(
                "Unable to canonicalize storage root {}: {}",
                self.root.display(),
                error
            ))
        })?;
        let mut entries = Vec::new();

        let mut read_dir = tokio_fs::read_dir(&full_path).await?;
        while let Some(entry) = read_dir.next_entry().await? {
            let name = entry.file_name().to_string_lossy().to_string();
            if !options.include_hidden && name.starts_with('.') {
                continue;
            }

            let path = entry.path();
            let metadata = entry.metadata().await?;
            let is_dir = metadata.is_dir();
            let format = if !is_dir {
                DocumentFormat::from_extension(
                    path.extension().and_then(|s| s.to_str()).unwrap_or(""),
                )
            } else {
                None
            };

            entries.push(FileEntry {
                name,
                path: path.strip_prefix(&root).unwrap_or(&path).to_path_buf(),
                is_dir,
                size: if is_dir { None } else { Some(metadata.len()) },
                modified: metadata.modified().ok().map(|t| t.into()),
                format,
                mime_type: None,
            });
        }

        // 順序を決定的にしてから max_entries を適用する（read_dir 順は不定）。
        entries.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.path.cmp(&b.path)));

        if let Some(max) = options.max_entries {
            entries.truncate(max);
        }

        Ok(entries)
    }

    async fn read(&self, path: &Path, options: ReadOptions) -> CoreResult<Vec<u8>> {
        let full_path = self.resolve_path(path)?;
        // open 直前に解決先が不変であることを確認する（fail-closed）。
        // 削除されていれば open 自体が失敗し、symlink 差し替えならここで拒否する。
        self.ensure_path_unchanged(path, &full_path)?;
        ensure_regular_file_before_open(&full_path).await?;
        let mut file = tokio_fs::File::open(&full_path).await?;
        if !file.metadata().await?.is_file() {
            return Err(CoreError::validation(NON_REGULAR_FILE_MESSAGE));
        }

        if let Some(offset) = options.offset {
            use tokio::io::AsyncSeekExt;
            file.seek(std::io::SeekFrom::Start(offset)).await?;
        }

        // offset と limit は加算せず独立に扱う（R6 PR-M04）。
        // 要求上限がストレージ上限を超える場合は部分読みを黙って返さずエラーにする。
        let real_limit = resolve_read_limit(options.limit, self.capabilities.max_file_size)?;
        let (data, reached_limit) = {
            use tokio::io::AsyncReadExt;
            let mut limited = (&mut file).take(real_limit);
            let mut data = Vec::new();
            limited.read_to_end(&mut data).await?;
            (data, limited.limit() == 0)
        };

        // limit 未指定は「ファイル全体を読む」要求なので、上限で切り詰めた
        // 場合は呼び出し元が検知できない。残りバイトがあれば明示エラーにする。
        if reached_limit && options.limit.is_none() {
            use tokio::io::AsyncReadExt;
            let mut probe = [0u8; 1];
            if file.read(&mut probe).await? != 0 {
                return Err(CoreError::validation(format!(
                    "File exceeds the maximum allowed read size of {real_limit} bytes"
                )));
            }
        }

        Ok(data)
    }

    async fn read_text(&self, path: &Path, options: ReadOptions) -> CoreResult<String> {
        let bytes = self.read(path, options).await?;
        // 有効 UTF-8 はバッファを再利用してゼロコピーで返す。
        // 不正時のみ lossy フォールバックで U+FFFD へ置換する。
        // 元バイト列をエラー文言へ埋め込むと Tauri IPC 経由で漏れるため、
        // いずれの経路でもエラーは生成しない。
        match String::from_utf8(bytes) {
            Ok(text) => Ok(text),
            Err(error) => Ok(String::from_utf8_lossy(error.as_bytes()).into_owned()),
        }
    }

    async fn write(&self, path: &Path, data: &[u8], options: WriteOptions) -> CoreResult<()> {
        self.ensure_writable()?;
        let full_path = self.resolve_path(path)?;

        // overwrite=false のときは既存ファイルへの書き込みを拒否する。
        // atomic 分岐の前で判定するため、atomic=true でも同じガードが効く。
        if !options.overwrite && full_path.exists() {
            return Err(file_exists_error(&self.root, &full_path));
        }

        if options.create_parents
            && let Some(parent) = full_path.parent()
        {
            tokio_fs::create_dir_all(parent).await?;
            // 親作成 I/O の後に解決先が変わっていないことを確認する。
            self.ensure_path_unchanged(path, &full_path)?;
        }

        if options.atomic {
            // 一時ファイルへの書き込みを挟むため、配置直前に再確認する。
            // write_atomic 側でも hard_link / rename の原子的ガードをかける。
            self.ensure_path_unchanged(path, &full_path)?;
            write_atomic(&self.root, &full_path, data, options.overwrite).await?;
        } else if !options.overwrite {
            // create_new は O_CREAT|O_EXCL 相当。事前チェック後に別タスクが
            // 同名ファイルを作っても上書きせず AlreadyExists で失敗する。
            self.ensure_path_unchanged(path, &full_path)?;
            let mut file = tokio_fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&full_path)
                .await
                .map_err(|error| {
                    if error.kind() == std::io::ErrorKind::AlreadyExists {
                        file_exists_error(&self.root, &full_path)
                    } else {
                        CoreError::from(error)
                    }
                })?;
            use tokio::io::AsyncWriteExt;
            file.write_all(data).await?;
            file.flush().await?;
        } else {
            self.ensure_path_unchanged(path, &full_path)?;
            ensure_absent_or_regular_file(&full_path).await?;
            tokio_fs::write(&full_path, data).await?;
        }

        Ok(())
    }

    async fn write_text(&self, path: &Path, text: &str, options: WriteOptions) -> CoreResult<()> {
        self.write(path, text.as_bytes(), options).await
    }

    async fn create_dir(&self, path: &Path, recursive: bool) -> CoreResult<()> {
        self.ensure_writable()?;
        let full_path = self.resolve_path(path)?;
        // root 自身は拒否しない。create_file が親ディレクトリ作成で
        // `create_dir(root, recursive=true)` を呼ぶため、ここで拒否すると
        // root 直下への新規作成が壊れる（R4 指摘）。既存 root に対する
        // create_dir_all は idempotent なのでそのまま通す。
        if recursive {
            tokio_fs::create_dir_all(&full_path).await?;
        } else {
            tokio_fs::create_dir(&full_path).await?;
        }
        Ok(())
    }

    async fn delete(&self, path: &Path, recursive: bool) -> CoreResult<()> {
        self.ensure_writable()?;
        let full_path = self.resolve_path(path)?;
        self.ensure_root_not_target(&full_path)?;
        // symlink 差し替え等で解決先が変わっていないことを削除直前にも確認する。
        self.ensure_path_unchanged(path, &full_path)?;
        if recursive {
            tokio_fs::remove_dir_all(&full_path).await?;
        } else {
            tokio_fs::remove_file(&full_path).await?;
        }
        Ok(())
    }

    async fn move_item(&self, from: &Path, to: &Path, overwrite: bool) -> CoreResult<()> {
        self.ensure_writable()?;
        let full_from = self.resolve_path(from)?;
        let full_to = self.resolve_path(to)?;
        // 元・宛先のどちらが root 自身でも破壊的な移動を許さない。
        self.ensure_root_not_target(&full_from)?;
        self.ensure_root_not_target(&full_to)?;

        // symlink 等で同じ実体を指す場合は移動の必要がない。
        if full_from == full_to {
            return Ok(());
        }

        if let Some(parent) = full_to.parent() {
            tokio_fs::create_dir_all(parent).await?;
        }
        // 親作成後に元・宛先の解決先が変わっていないことを確認する。
        self.ensure_path_unchanged(from, &full_from)?;
        self.ensure_path_unchanged(to, &full_to)?;

        if !overwrite {
            // 第1回チェック：既存宛先は早期に拒否する。
            if full_to.exists() {
                return Err(CoreError::validation(MOVE_DESTINATION_EXISTS_MESSAGE));
            }
            // 第2回チェック：POSIX rename は既存宛先を暗黙上書きするため、
            // rename 直前にもう一度確認して既存データを保持する。
            // std には RENAME_NOREPLACE 相当の原子的 API が無く、unsafe FFI は
            // プロジェクト規約で禁止されているため、この再確認が上限となる。
            self.ensure_path_unchanged(to, &full_to)?;
            ensure_destination_absent(&full_to)?;
            tokio_fs::rename(&full_from, &full_to).await?;
            return Ok(());
        }

        // rename 直前にも解決先と宛先の状態を確認する。
        self.ensure_path_unchanged(from, &full_from)?;
        self.ensure_path_unchanged(to, &full_to)?;

        // 宛先が無い場合は退避不要で、単純な rename で元を失わない。
        if !full_to.exists() {
            tokio_fs::rename(&full_from, &full_to).await?;
            return Ok(());
        }

        // overwrite=true: 旧実装の「宛先削除 → rename」は途中失敗で
        // 元と宛先の両方を失うため、先に宛先を一意な退避先へ退避する。
        // create_new / create_dir で元と同じ種別の名前を予約してから rename で
        // 上書きすることで、退避先の名前衝突を避ける。
        let backup_path = reserve_move_backup(&full_to).await?;

        if let Err(error) = tokio_fs::rename(&full_to, &backup_path).await {
            // 退避先はファイルとは限らない（ディレクトリの場合もある）ため
            // remove_file ではなく種別を判定する remove_path で後始末する。
            let _ = remove_path(&backup_path).await;
            return Err(error.into());
        }

        if let Err(rename_error) = tokio_fs::rename(&full_from, &full_to).await {
            // rename が失敗しても退避先に元があるので復元を試みる。
            // 復元も失敗した場合は所在が不確実なため固定文言で fail-closed に伝える。
            restore_backup(&backup_path, &full_to).await?;
            return Err(rename_error.into());
        }

        // 成功時は退避先を削除する（後始末の失敗で操作自体は取り消さない）。
        let _ = remove_path(&backup_path).await;
        Ok(())
    }

    async fn metadata(&self, path: &Path) -> CoreResult<FileEntry> {
        let full_path = self.resolve_path(path)?;
        let metadata = tokio_fs::metadata(&full_path).await?;
        let is_dir = metadata.is_dir();

        Ok(FileEntry {
            name: full_path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string(),
            path: path.to_path_buf(),
            is_dir,
            size: if is_dir { None } else { Some(metadata.len()) },
            modified: metadata.modified().ok().map(|t| t.into()),
            format: if !is_dir {
                DocumentFormat::from_extension(
                    full_path.extension().and_then(|s| s.to_str()).unwrap_or(""),
                )
            } else {
                None
            },
            mime_type: None,
        })
    }

    async fn exists(&self, path: &Path) -> CoreResult<bool> {
        Ok(self.resolve_path(path)?.exists())
    }

    async fn open_in_system(&self, path: &Path) -> CoreResult<()> {
        let full_path = self.resolve_path(path)?;

        // `cfg!` rather than `#[cfg]` so every platform compiles the same
        // code path; unsupported platforms report an explicit error
        // instead of pretending the file was opened.
        let opener = if cfg!(target_os = "macos") {
            "open"
        } else if cfg!(target_os = "windows") {
            "explorer"
        } else if cfg!(target_os = "linux") {
            "xdg-open"
        } else {
            return Err(CoreError::storage(format!(
                "Opening files in the system handler is not supported on this platform: {}",
                full_path.display()
            )));
        };

        std::process::Command::new(opener).arg(&full_path).spawn()?;
        Ok(())
    }

    async fn watch(&self, _path: &Path) -> CoreResult<Box<dyn StorageWatchStream>> {
        // Would use notify crate for real implementation
        Err(CoreError::storage("Watch not implemented yet"))
    }
}

#[cfg(test)]
mod tests;
