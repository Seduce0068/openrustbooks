//! Native configuration persistence, environment loading, and atomic saving.

use super::AppConfig;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

/// `OPENRUSTBOOKS_` を除いた環境変数名を figment のキーパスへ明示変換する。
///
/// 従来の `split("_")` は全ての `_` を `.` に置換するため、複数語フィールド
/// （`AI_MAX_RETRIES` -> `ai.max.retries`）が `ai.max_retries` に届かなかった。
/// ここでは既存の単一語 env を維持しつつ、対象フィールドだけを正しい
/// キーパスへ接続する（ADR-0122 / R6 TD-M08b）。
///
/// 未知のキーは小文字化するだけにし、serde の既定動作（未知フィールド無視）
/// に任せる。秘密フィールド（`api_key` / `client_secret` / `refresh_token`）は
/// ADR-0098 の前提を守るため意図的にマップしない。
pub(super) fn map_env_key(key: &str) -> String {
    match key {
        "AI_MAX_RETRIES" => "ai.max_retries".to_string(),

        // 従来 split("_") で届いていた単一語フィールド（環境変数名の互換維持）。
        "GENERAL_LANGUAGE" => "general.language".to_string(),
        "GENERAL_THEME" => "general.theme".to_string(),
        // GENERAL_TELEMETRY は死設定のため明示マップから外す（ADR-0304）。
        // 未知キーとして小文字化され、serde 側で無視される。
        "AI_ENABLED" => "ai.enabled".to_string(),
        "AI_OPENAI_MODEL" => "ai.openai.model".to_string(),
        "AI_OPENAI_ORGANIZATION" => "ai.openai.organization".to_string(),
        "AI_OLLAMA_MODEL" => "ai.ollama.model".to_string(),
        "AI_STREAMING" => "ai.streaming".to_string(),
        "LINT_ENABLED" => "lint.enabled".to_string(),
        "EDITOR_MINIMAP" => "editor.minimap".to_string(),
        "READER_THEME" => "reader.theme".to_string(),
        "READER_HYPHENATION" => "reader.hyphenation".to_string(),

        other => other.to_ascii_lowercase(),
    }
}

/// env プロバイダへ載せるキーを選別する。
///
/// `Env::map()` はキーしか変換できず、値が "abc" の場合 serde が `usize` へ
/// 変換できず `extract()` が Err になり起動失敗する（figment 0.10.19 で実測）。
/// 生値を merge 前に検証し、不正値はキーごと除外して toml / 既定値を維持する
/// （ADR-0122 の「パース失敗時は維持」契約）。
pub(super) fn include_env_key(mapped_key: &str, raw_retries: Option<&str>) -> bool {
    mapped_key != "ai.max_retries"
        || raw_retries.is_some_and(|value| value.parse::<usize>().is_ok())
}

/// 明示マップ付きの環境変数プロバイダを組み立てる。
///
/// `raw_retries` は `OPENRUSTBOOKS_AI_MAX_RETRIES` の生値。不正値を
/// `include_env_key` でふるいにかけ、figment に渡さない。
fn env_provider(raw_retries: Option<String>) -> figment::providers::Env {
    use figment::providers::Env;

    Env::prefixed("OPENRUSTBOOKS_")
        .map(|key| map_env_key(key.as_str()).into())
        .filter(move |key| include_env_key(key.as_str(), raw_retries.as_deref()))
}

/// 環境変数の生値をパースして `max_retries` を上書きする（失敗時は維持）。
///
/// 通常は [`env_provider`] が有効値だけを figment に載せるため既に反映済みだが、
/// `extract()` 後の防御的フォールバックとして残す。不正値／未設定は no-op。
pub(super) fn apply_env_max_retries(config: &mut AppConfig, raw: Option<String>) {
    if let Some(retries) = raw.and_then(|value| value.parse::<usize>().ok()) {
        config.ai.max_retries = retries;
    }
}

/// モバイルの setup から注入される設定ディレクトリの上書き値。
static CONFIG_DIR_OVERRIDE: std::sync::RwLock<Option<PathBuf>> = std::sync::RwLock::new(None);

/// Tauri の `app.path().app_config_dir()` で解決した設定ディレクトリを注入する。
///
/// Android では `directories::ProjectDirs::from` が `None` を返すため、
/// デスクトップ既存挙動を維持しつつモバイルの setup から明示的に差し替える。
pub fn set_config_dir_override(path: impl Into<PathBuf>) {
    let path = path.into();
    let mut slot = CONFIG_DIR_OVERRIDE
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *slot = Some(path);
}

pub(super) fn resolve_config_dir_path(override_dir: Option<PathBuf>) -> Option<PathBuf> {
    override_dir.or_else(|| {
        directories::ProjectDirs::from("com", "openrustbooks", "openrustbooks")
            .map(|dirs| dirs.config_dir().to_path_buf())
    })
}

/// 設定ディレクトリのパス（native のみ）。
///
/// `load()` / `save()` / バックアップ退避で同じ場所を参照するための単一情報源。
pub fn config_dir_path() -> Option<PathBuf> {
    let override_dir = CONFIG_DIR_OVERRIDE
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    resolve_config_dir_path(override_dir)
}

/// 設定ファイルのパス（native のみ）。
pub fn config_file_path() -> Option<PathBuf> {
    config_dir_path().map(|dir| dir.join("config.toml"))
}

/// バックアップファイル名の衝突を避けるプロセス内カウンタ。
static BACKUP_COUNTER: AtomicUsize = AtomicUsize::new(0);

/// 退避処理の本体。権限制限とロールバックを差し替え可能にすることで、
/// Unix の `set_permissions` 失敗を環境に依存せず再現できる（単体テスト用）。
/// 公開 API の [`backup_failed_config`] からは常に実処理が渡される。
pub(super) fn backup_failed_config_with<F, R>(
    config_file: &std::path::Path,
    restrict: F,
    rollback: R,
) -> crate::CoreResult<Option<PathBuf>>
where
    F: Fn(&std::path::Path) -> std::io::Result<()>,
    R: FnOnce(&std::path::Path, &std::path::Path) -> std::io::Result<()>,
{
    use std::time::{SystemTime, UNIX_EPOCH};

    if !config_file.exists() {
        return Ok(None);
    }
    let parent = config_file
        .parent()
        .ok_or_else(|| crate::CoreError::storage("configuration file has no parent directory"))?;
    let file_name = config_file
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or_default();
    let counter = BACKUP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let backup = parent.join(format!("{file_name}.failed-{millis}-{counter}"));
    std::fs::rename(config_file, &backup)?;

    // rename は成功済み。退避先にシークレットが含まれ得るため権限を締める。
    // 失敗した場合は元の場所へ戻して fail-closed で Err を返す。
    if restrict(&backup).is_err() {
        if rollback(&backup, config_file).is_ok() {
            // 元へ戻せたので、元ファイルにも owner-only を適用する。
            // ここで失敗しても元ファイルは保持し、固定文言で報告する。
            let _ = restrict(config_file);
        }
        // ロールバック失敗時は退避先を残す（core::io の既存パターンに合わせ、
        // 退避済みデータを削除しない）。パス・設定値を含まない固定文言で
        // fail-closed を維持する。
        return Err(crate::CoreError::storage(
            "failed to secure the configuration backup",
        ));
    }
    Ok(Some(backup))
}

/// 読み込めない `config.toml` を `config.toml.failed-<timestamp>` へ退避する。
///
/// `rename` で元ファイルを移動するため、内容はそのまま保持され、既定値で
/// 上書きされない。元ファイルが無い場合は `Ok(None)`（退避不要）。
/// パス・エラー種別は呼び出し側でログに出せるよう、戻り値と `CoreError` に
/// 設定値（シークレット）を含めない。退避先は元のシークレットを含む可能性が
/// あるため、Unix では owner-only (0600) に制限し、失敗時は元へ戻して元ファイル
/// にも 0600 の適用を試みる。ロールバック失敗時は退避先を残したまま報告する。
pub fn backup_failed_config(config_file: &std::path::Path) -> crate::CoreResult<Option<PathBuf>> {
    #[cfg(unix)]
    {
        backup_failed_config_with(
            config_file,
            |path| {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            },
            |backup, original| std::fs::rename(backup, original),
        )
    }
    #[cfg(not(unix))]
    {
        backup_failed_config_with(
            config_file,
            |_| Ok(()),
            |backup, original| std::fs::rename(backup, original),
        )
    }
}

/// 設定ファイルの最大サイズ（1 MiB）。巨大ファイルや特殊ファイルの無制限読込を防ぐ。
pub(super) const MAX_CONFIG_FILE_BYTES: u64 = 1024 * 1024;

/// 読み込み前に設定ファイルが通常ファイルかつサイズ上限内であることを検証する。
///
/// 存在しない場合は `Ok(false)` を返す。FIFO・ディレクトリ・symlink・上限超えは
/// fail-closed で拒否し、FIFO での `read_to_string` ハングを防ぐ。
pub(super) fn validate_config_file(path: &std::path::Path) -> crate::CoreResult<bool> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error.into()),
    };
    if !meta.file_type().is_file() {
        return Err(crate::CoreError::validation(
            "Configuration path must be a regular file",
        ));
    }
    if meta.len() > MAX_CONFIG_FILE_BYTES {
        return Err(crate::CoreError::validation(
            "Configuration file exceeds maximum allowed size",
        ));
    }
    Ok(true)
}

impl AppConfig {
    /// Load configuration from default locations.
    ///
    /// Native only: the Wasm build has no filesystem or environment access.
    /// Browser persistence is planned to go through `localStorage` instead.
    pub fn load() -> crate::CoreResult<Self> {
        use figment::{
            Figment,
            providers::{Format, Serialized, Toml},
        };

        let mut figment = Figment::new().merge(Serialized::defaults(Self::default()));

        // Load from project directory
        if let Some(config_file) = config_file_path()
            && validate_config_file(&config_file)?
        {
            figment = figment.merge(Toml::file(&config_file));
        }

        // Load from environment variables (OPENRUSTBOOKS_*).
        // 明示マップで AI_MAX_RETRIES -> ai.max_retries を接続し、不正値は
        // provider 側で除外する（ADR-0122 の「パース失敗時は維持」契約）。
        let raw_retries = std::env::var("OPENRUSTBOOKS_AI_MAX_RETRIES").ok();
        figment = figment.merge(env_provider(raw_retries.clone()));

        let mut config: Self = figment.extract()?;

        // 防御的フォールバック: 有効値のみ上書き（不正値／未設定は no-op）。
        apply_env_max_retries(&mut config, raw_retries);

        Ok(config)
    }

    /// Save configuration to default location.
    ///
    /// Native only; see [`AppConfig::load`].
    pub fn save(&self) -> crate::CoreResult<()> {
        if let Some(config_dir) = config_dir_path() {
            self.save_to_dir(&config_dir)?;
        }
        Ok(())
    }

    /// 指定ディレクトリの `config.toml` を atomic に保存する。
    ///
    /// ProjectDirs を使わずに一時ディレクトリへ保存できるよう分離している（単体テスト用）。
    pub(super) fn save_to_dir(&self, config_dir: &std::path::Path) -> crate::CoreResult<()> {
        use std::fs;

        fs::create_dir_all(config_dir)?;
        let config_file = config_dir.join("config.toml");
        let toml = toml::to_string_pretty(self)?;
        atomic_write(&config_file, toml.as_bytes())?;
        Ok(())
    }
}

/// config の atomic save が使う一時ファイル名のプロセス内カウンタ（R6 TD-L09）。
///
/// `core/src/io.rs` の `LocalStorage::write`（ADR-0188）と同じ方式で、
/// PID と組み合わせることでプロセス内・プロセス間の名前衝突を避ける。
static CONFIG_TMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

/// 一時ファイル作成の最大再試行回数。
const MAX_TMP_ATTEMPTS: usize = 128;

/// `<filename>.<pid>.<counter>.tmp` 形式の一時パスを生成する。
pub(super) fn config_tmp_path(config_file: &std::path::Path) -> PathBuf {
    let counter = CONFIG_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut file_name = config_file.file_name().unwrap_or_default().to_os_string();
    file_name.push(format!(".{}.{counter}.tmp", std::process::id()));
    config_file.with_file_name(file_name)
}

/// 一時ファイルを排他的に作成して owner-only 権限で書き込む（Unix）。
#[cfg(unix)]
pub(super) fn write_private_new(path: &std::path::Path, contents: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    file.write_all(contents)?;
    file.flush()?;
    file.sync_all()
}

/// 非 Unix fallback: パーミッション指定なしで排他的に作成して書き込む。
#[cfg(not(unix))]
pub(super) fn write_private_new(path: &std::path::Path, contents: &[u8]) -> std::io::Result<()> {
    use std::io::Write;

    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    file.write_all(contents)?;
    file.flush()?;
    file.sync_all()
}

/// 一時ファイルへ書き込んでから `rename` で差し替える。
///
/// 既存の同名一時ファイルは `create_new` で上書きせず、カウンタを進めて再試行する。
/// 書き込み／rename が失敗した場合は一時ファイルを best-effort で削除する。
fn atomic_write(config_file: &std::path::Path, contents: &[u8]) -> crate::CoreResult<()> {
    use std::fs;

    for _ in 0..MAX_TMP_ATTEMPTS {
        let tmp = config_tmp_path(config_file);
        match write_private_new(&tmp, contents) {
            Ok(()) => {
                if let Err(error) = fs::rename(&tmp, config_file) {
                    let _ = fs::remove_file(&tmp);
                    return Err(error.into());
                }
                return Ok(());
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                let _ = fs::remove_file(&tmp);
                return Err(error.into());
            }
        }
    }

    Err(crate::CoreError::storage(format!(
        "Unable to create a unique temporary config file after {MAX_TMP_ATTEMPTS} attempts"
    )))
}
