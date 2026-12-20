//! Configuration types for openrustbooks.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::{AtomicUsize, Ordering};

/// Sentinel used whenever a secret is redacted in `Debug` output or IPC views.
///
/// The value is intentionally not a valid credential so that echoing a masked
/// view back into an update command can be detected and replaced with the
/// secret currently held by the application.
pub const REDACTED_SECRET: &str = "***";

/// Application configuration
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AppConfig {
    /// General application settings
    pub general: GeneralConfig,
    /// AI/LLM settings
    pub ai: AiConfig,
    /// Markdown lint settings
    pub lint: LintConfig,
    /// Storage settings
    pub storage: StorageConfig,
    /// Editor settings
    pub editor: EditorConfig,
    /// Reader settings
    pub reader: ReaderConfig,
}

/// General application settings
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GeneralConfig {
    /// Application language (ISO 639-1)
    ///
    /// 未配線の死設定（ADR-0304）。表示言語へは反映されず、DTO 往復のため残す。
    /// config.toml の値は読み書きとも維持し、JS の変更は ADR-0277 の fail-closed
    /// 復元（desktop の `merge_secrets()`）で現在値へ戻す。
    pub language: String,
    /// Theme (light, dark, system)
    ///
    /// 未配線の死設定（ADR-0304）。UI テーマへは反映されず、DTO 往復のため残す。
    /// config.toml の値は読み書きとも維持し、JS の変更は ADR-0277 の fail-closed
    /// 復元（desktop の `merge_secrets()`）で現在値へ戻す。
    pub theme: String,
    /// Enable telemetry.
    ///
    /// 未配線の死設定（ADR-0304）。config.toml の値は読み書きとも維持するが、
    /// ConfigView / ConfigPatch には露出しない。
    pub telemetry: bool,
    /// Check for updates on startup
    pub check_updates: bool,
    /// Log level
    ///
    /// 未配線の死設定（ADR-0304）。ログ出力レベルへは反映されず、DTO 往復のため残す。
    /// config.toml の値は読み書きとも維持し、JS の変更は ADR-0277 の fail-closed
    /// 復元（desktop の `merge_secrets()`）で現在値へ戻す。
    pub log_level: String,
    /// Data directory
    pub data_dir: Option<PathBuf>,
    /// Cache directory
    pub cache_dir: Option<PathBuf>,
}

impl Default for GeneralConfig {
    fn default() -> Self {
        Self {
            language: "ja".to_string(),
            theme: "system".to_string(),
            telemetry: false,
            check_updates: true,
            log_level: "info".to_string(),
            data_dir: None,
            cache_dir: None,
        }
    }
}

/// AI/LLM configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiConfig {
    /// Enable AI features.
    ///
    /// Disabled by default: no content is sent to any provider until the user
    /// explicitly opts in.
    pub enabled: bool,
    /// Default provider (openai, ollama, etc.)
    pub default_provider: String,
    /// OpenAI-compatible API settings
    pub openai: OpenAiConfig,
    /// Ollama local LLM settings
    pub ollama: OllamaConfig,
    /// Token limits
    pub max_tokens_per_request: usize,
    /// 未配線の死設定（ADR-0228 / ADR-0304）。config.toml の値は読み書きとも
    /// 維持するが、ConfigView / ConfigPatch には露出しない。
    pub max_tokens_per_month: Option<u64>,
    /// 再生成の最大リトライ回数（キー欠落時は既定 3）
    #[serde(default = "default_max_retries")]
    pub max_retries: usize,
    /// Prefer local models
    ///
    /// 未配線の死設定（provider 選択は `default_provider` のみを参照）。
    /// config.toml の値は読み書きとも維持するが、ConfigView / ConfigPatch には
    /// 露出しない（ADR-0304 方式）。
    pub prefer_local: bool,
    /// Timeout for API requests (seconds)
    pub timeout_secs: u64,
    /// Enable streaming responses
    pub streaming: bool,
    /// Custom model overrides.
    ///
    /// 未配線の死設定（ADR-0304）。config.toml の値は読み書きとも維持するが、
    /// ConfigView / ConfigPatch には露出しない。
    pub model_overrides: std::collections::HashMap<String, String>,
}

/// TOML / IPC に `max_retries` が無い古い設定でも既定値を使う（後方互換）。
fn default_max_retries() -> usize {
    3
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            // Off by default; requires explicit user opt-in (see `AiConfig::enabled`).
            enabled: false,
            default_provider: "openai".to_string(),
            openai: OpenAiConfig::default(),
            ollama: OllamaConfig::default(),
            max_tokens_per_request: 8192,
            max_tokens_per_month: None,
            max_retries: 3,
            prefer_local: false,
            timeout_secs: 60,
            streaming: true,
            model_overrides: Default::default(),
        }
    }
}

/// OpenAI-compatible API configuration
#[derive(Clone, Serialize, Deserialize)]
pub struct OpenAiConfig {
    /// API base URL (e.g., https://api.openai.com/v1)
    pub base_url: String,
    /// API key (from environment if not set)
    pub api_key: Option<String>,
    /// Default model
    pub model: String,
    /// Organization ID
    pub organization: Option<String>,
    /// Additional headers
    pub extra_headers: std::collections::HashMap<String, String>,
}

impl Default for OpenAiConfig {
    fn default() -> Self {
        Self {
            base_url: "https://api.openai.com/v1".to_string(),
            api_key: None,
            model: "gpt-4o-mini".to_string(),
            organization: None,
            extra_headers: Default::default(),
        }
    }
}

impl std::fmt::Debug for OpenAiConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenAiConfig")
            .field("base_url", &self.base_url)
            .field("api_key", &self.api_key.as_ref().map(|_| REDACTED_SECRET))
            .field("model", &self.model)
            .field("organization", &self.organization)
            // キー名は残し、認証情報を含み得る値だけをマスクする。
            .field(
                "extra_headers",
                &self
                    .extra_headers
                    .keys()
                    .map(|name| (name.as_str(), REDACTED_SECRET))
                    .collect::<std::collections::HashMap<_, _>>(),
            )
            .finish()
    }
}

/// Ollama local LLM configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OllamaConfig {
    /// Base URL (e.g., http://localhost:11434)
    pub base_url: String,
    /// Default model
    pub model: String,
    /// Keep model loaded (minutes).
    ///
    /// 未配線の死設定（ADR-0304）。config.toml の値は読み書きとも維持するが、
    /// ConfigView / ConfigPatch には露出しない。
    pub keep_alive_minutes: u32,
    /// Additional options
    pub options: std::collections::HashMap<String, serde_json::Value>,
}

impl Default for OllamaConfig {
    fn default() -> Self {
        Self {
            base_url: "http://localhost:11434".to_string(),
            model: "llama3.1:8b".to_string(),
            keep_alive_minutes: 5,
            options: Default::default(),
        }
    }
}

/// Markdown lint configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LintConfig {
    /// Enable linting
    pub enabled: bool,
    /// Configuration file path.
    ///
    /// `extends` による任意パス読込のリスクから配線しない（ADR-0124 / 0304）。
    /// config.toml の値は読み書きとも維持するが、DTO にも露出しない。
    pub config_file: Option<PathBuf>,
    /// Rules to enable (empty = all)
    pub enable_rules: Vec<String>,
    /// Rules to disable
    pub disable_rules: Vec<String>,
    /// Auto-fix on save
    pub auto_fix: bool,
    /// Show warnings as errors
    pub warnings_as_errors: bool,
    /// Custom rule configurations
    pub rule_config: std::collections::HashMap<String, serde_json::Value>,
}

impl Default for LintConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            config_file: None,
            enable_rules: vec![],
            disable_rules: vec!["MD013".to_string()], // Line length - often too strict
            auto_fix: true,
            warnings_as_errors: false,
            rule_config: Default::default(),
        }
    }
}

/// Storage configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageConfig {
    /// Default storage backend.
    ///
    /// 未配線の死設定（ADR-0304）。実 backend 選択は `StorageManager` 側で行い、
    /// この config 値は参照されない。config.toml の値は読み書きとも維持するが、
    /// ConfigView / ConfigPatch には露出しない。
    pub default_backend: String,
    /// Local filesystem roots
    pub local_roots: Vec<LocalRootConfig>,
    /// Google Drive settings
    pub google_drive: Option<GoogleDriveConfig>,
    /// Recently opened paths
    pub recent_paths: Vec<PathBuf>,
    /// Max recent paths to remember.
    ///
    /// 未配線の死設定（ADR-0304）。`recent_paths` の件数制限に使われていない。
    /// config.toml の値は読み書きとも維持するが、ConfigView / ConfigPatch には
    /// 露出しない。
    pub max_recent: usize,
}

impl Default for StorageConfig {
    fn default() -> Self {
        Self {
            default_backend: "local".to_string(),
            local_roots: vec![],
            google_drive: None,
            recent_paths: vec![],
            max_recent: 10,
        }
    }
}

/// Local filesystem root configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalRootConfig {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    pub read_only: bool,
    /// 未配線の死設定（ADR-0178 / ADR-0304）。watch 本体は未実装で、
    /// `can_watch=false` が宣言済み。config.toml の値は読み書きとも維持するが、
    /// ConfigView / ConfigPatch には露出しない。
    pub watch: bool,
}

/// Google Drive configuration
#[derive(Clone, Serialize, Deserialize)]
pub struct GoogleDriveConfig {
    /// OAuth client ID
    pub client_id: String,
    /// OAuth client secret (encrypted)
    pub client_secret: String,
    /// Refresh token (encrypted)
    pub refresh_token: Option<String>,
    /// Root folder ID
    pub root_folder_id: Option<String>,
    /// Use appDataFolder (hidden from user)
    pub use_app_data_folder: bool,
    /// Scopes
    pub scopes: Vec<String>,
}

impl std::fmt::Debug for GoogleDriveConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GoogleDriveConfig")
            .field("client_id", &self.client_id)
            .field("client_secret", &REDACTED_SECRET)
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| REDACTED_SECRET),
            )
            .field("root_folder_id", &self.root_folder_id)
            .field("use_app_data_folder", &self.use_app_data_folder)
            .field("scopes", &self.scopes)
            .finish()
    }
}

/// Editor configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditorConfig {
    /// Font family
    pub font_family: String,
    /// Font size (px)
    pub font_size: f32,
    /// Line height
    pub line_height: f32,
    /// Tab size
    pub tab_size: usize,
    /// Insert spaces instead of tabs
    pub insert_spaces: bool,
    /// Show line numbers
    pub line_numbers: bool,
    /// Word wrap
    pub word_wrap: bool,
    /// Minimap
    pub minimap: bool,
    /// Auto-save delay (ms).
    ///
    /// 未配線の死設定（ADR-0179 / 0217 / 0304）。Web 側は固定 800ms を使い、
    /// この値は参照されない。config.toml の値は読み書きとも維持するが、
    /// ConfigView / ConfigPatch には露出しない。
    pub auto_save_delay: u32,
    /// Enable vim keybindings
    pub vim_mode: bool,
    /// Bracket matching
    pub match_brackets: bool,
    /// Auto-close brackets
    pub auto_close_brackets: bool,
    /// Indent with tabs
    pub indent_with_tabs: bool,
}

impl Default for EditorConfig {
    fn default() -> Self {
        Self {
            font_family: "'JetBrains Mono', 'Fira Code', monospace".to_string(),
            font_size: 14.0,
            line_height: 1.6,
            tab_size: 2,
            insert_spaces: true,
            line_numbers: true,
            word_wrap: true,
            minimap: false,
            auto_save_delay: 2000,
            vim_mode: false,
            match_brackets: true,
            auto_close_brackets: true,
            indent_with_tabs: false,
        }
    }
}

/// Reader configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReaderConfig {
    /// Font family
    pub font_family: String,
    /// Font size (px)
    pub font_size: f32,
    /// Line height
    pub line_height: f32,
    /// Theme (light, dark, sepia, auto)
    pub theme: String,
    /// Column width (characters)
    pub column_width: Option<u32>,
    /// Scroll mode (vertical, horizontal, paginated)
    pub scroll_mode: String,
    /// Enable hyphenation
    pub hyphenation: bool,
    /// Vertical writing mode (for Japanese)
    pub vertical_writing: bool,
    /// Show page numbers
    pub show_page_numbers: bool,
    /// Keep position on reload
    pub remember_position: bool,
}

impl Default for ReaderConfig {
    fn default() -> Self {
        Self {
            font_family: "'Noto Serif JP', serif".to_string(),
            font_size: 16.0,
            line_height: 1.8,
            theme: "auto".to_string(),
            column_width: None,
            scroll_mode: "vertical".to_string(),
            hyphenation: false,
            vertical_writing: false,
            show_page_numbers: true,
            remember_position: true,
        }
    }
}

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
#[cfg(not(target_arch = "wasm32"))]
fn map_env_key(key: &str) -> String {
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
#[cfg(not(target_arch = "wasm32"))]
fn include_env_key(mapped_key: &str, raw_retries: Option<&str>) -> bool {
    mapped_key != "ai.max_retries"
        || raw_retries.is_some_and(|value| value.parse::<usize>().is_ok())
}

/// 明示マップ付きの環境変数プロバイダを組み立てる。
///
/// `raw_retries` は `OPENRUSTBOOKS_AI_MAX_RETRIES` の生値。不正値を
/// `include_env_key` でふるいにかけ、figment に渡さない。
#[cfg(not(target_arch = "wasm32"))]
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
#[cfg(not(target_arch = "wasm32"))]
fn apply_env_max_retries(config: &mut AppConfig, raw: Option<String>) {
    if let Some(retries) = raw.and_then(|value| value.parse::<usize>().ok()) {
        config.ai.max_retries = retries;
    }
}

/// モバイルの setup から注入される設定ディレクトリの上書き値。
#[cfg(not(target_arch = "wasm32"))]
static CONFIG_DIR_OVERRIDE: std::sync::RwLock<Option<PathBuf>> = std::sync::RwLock::new(None);

/// Tauri の `app.path().app_config_dir()` で解決した設定ディレクトリを注入する。
///
/// Android では `directories::ProjectDirs::from` が `None` を返すため、
/// デスクトップ既存挙動を維持しつつモバイルの setup から明示的に差し替える。
#[cfg(not(target_arch = "wasm32"))]
pub fn set_config_dir_override(path: impl Into<PathBuf>) {
    let path = path.into();
    let mut slot = CONFIG_DIR_OVERRIDE
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *slot = Some(path);
}

#[cfg(not(target_arch = "wasm32"))]
fn resolve_config_dir_path(override_dir: Option<PathBuf>) -> Option<PathBuf> {
    override_dir.or_else(|| {
        directories::ProjectDirs::from("com", "openrustbooks", "openrustbooks")
            .map(|dirs| dirs.config_dir().to_path_buf())
    })
}

/// 設定ディレクトリのパス（native のみ）。
///
/// `load()` / `save()` / バックアップ退避で同じ場所を参照するための単一情報源。
#[cfg(not(target_arch = "wasm32"))]
pub fn config_dir_path() -> Option<PathBuf> {
    let override_dir = CONFIG_DIR_OVERRIDE
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    resolve_config_dir_path(override_dir)
}

/// 設定ファイルのパス（native のみ）。
#[cfg(not(target_arch = "wasm32"))]
pub fn config_file_path() -> Option<PathBuf> {
    config_dir_path().map(|dir| dir.join("config.toml"))
}

/// バックアップファイル名の衝突を避けるプロセス内カウンタ。
#[cfg(not(target_arch = "wasm32"))]
static BACKUP_COUNTER: AtomicUsize = AtomicUsize::new(0);

/// 退避処理の本体。権限制限とロールバックを差し替え可能にすることで、
/// Unix の `set_permissions` 失敗を環境に依存せず再現できる（単体テスト用）。
/// 公開 API の [`backup_failed_config`] からは常に実処理が渡される。
#[cfg(not(target_arch = "wasm32"))]
fn backup_failed_config_with<F, R>(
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
#[cfg(not(target_arch = "wasm32"))]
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
#[cfg(not(target_arch = "wasm32"))]
const MAX_CONFIG_FILE_BYTES: u64 = 1024 * 1024;

/// 読み込み前に設定ファイルが通常ファイルかつサイズ上限内であることを検証する。
///
/// 存在しない場合は `Ok(false)` を返す。FIFO・ディレクトリ・symlink・上限超えは
/// fail-closed で拒否し、FIFO での `read_to_string` ハングを防ぐ。
#[cfg(not(target_arch = "wasm32"))]
fn validate_config_file(path: &std::path::Path) -> crate::CoreResult<bool> {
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
    #[cfg(not(target_arch = "wasm32"))]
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
    #[cfg(not(target_arch = "wasm32"))]
    pub fn save(&self) -> crate::CoreResult<()> {
        if let Some(config_dir) = config_dir_path() {
            self.save_to_dir(&config_dir)?;
        }
        Ok(())
    }

    /// 指定ディレクトリの `config.toml` を atomic に保存する。
    ///
    /// ProjectDirs を使わずに一時ディレクトリへ保存できるよう分離している（単体テスト用）。
    #[cfg(not(target_arch = "wasm32"))]
    fn save_to_dir(&self, config_dir: &std::path::Path) -> crate::CoreResult<()> {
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
#[cfg(not(target_arch = "wasm32"))]
static CONFIG_TMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

/// 一時ファイル作成の最大再試行回数。
#[cfg(not(target_arch = "wasm32"))]
const MAX_TMP_ATTEMPTS: usize = 128;

/// `<filename>.<pid>.<counter>.tmp` 形式の一時パスを生成する。
#[cfg(not(target_arch = "wasm32"))]
fn config_tmp_path(config_file: &std::path::Path) -> PathBuf {
    let counter = CONFIG_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut file_name = config_file.file_name().unwrap_or_default().to_os_string();
    file_name.push(format!(".{}.{counter}.tmp", std::process::id()));
    config_file.with_file_name(file_name)
}

/// 一時ファイルを排他的に作成して owner-only 権限で書き込む（Unix）。
#[cfg(all(not(target_arch = "wasm32"), unix))]
fn write_private_new(path: &std::path::Path, contents: &[u8]) -> std::io::Result<()> {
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
#[cfg(all(not(target_arch = "wasm32"), not(unix)))]
fn write_private_new(path: &std::path::Path, contents: &[u8]) -> std::io::Result<()> {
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
#[cfg(not(target_arch = "wasm32"))]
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

#[cfg(test)]
mod tests {
    use super::*;

    fn config_with_secrets() -> AppConfig {
        let mut config = AppConfig::default();
        config.ai.openai.api_key = Some("sk-dummy-do-not-leak".to_string());
        config.storage.google_drive = Some(GoogleDriveConfig {
            client_id: "dummy-client-id".to_string(),
            client_secret: "dummy-client-secret".to_string(),
            refresh_token: Some("dummy-refresh-token".to_string()),
            root_folder_id: None,
            use_app_data_folder: true,
            scopes: vec!["scope".to_string()],
        });
        config
    }

    #[test]
    fn ai_disabled_by_default() {
        assert!(!AiConfig::default().enabled);
    }

    #[test]
    fn toml_can_explicitly_enable_ai() {
        let config = AppConfig::default();
        assert!(!config.ai.enabled, "sanity: default must be disabled");

        let serialized = toml::to_string_pretty(&config).unwrap();
        let mut value: toml::Value = toml::from_str(&serialized).unwrap();
        value
            .get_mut("ai")
            .and_then(|v| v.as_table_mut())
            .expect("ai table")
            .insert("enabled".to_string(), toml::Value::Boolean(true));

        let restored: AppConfig = toml::from_str(&toml::to_string(&value).unwrap()).unwrap();
        assert!(restored.ai.enabled);
    }

    #[test]
    fn ai_config_default_max_retries_is_three() {
        assert_eq!(AiConfig::default().max_retries, 3);
    }

    #[test]
    fn toml_without_max_retries_uses_default() {
        let serialized = toml::to_string_pretty(&AppConfig::default()).unwrap();
        let mut value: toml::Value = toml::from_str(&serialized).unwrap();
        value
            .get_mut("ai")
            .and_then(|v| v.as_table_mut())
            .expect("ai table")
            .remove("max_retries");

        let stripped = toml::to_string(&value).unwrap();
        let restored: AppConfig = toml::from_str(&stripped).unwrap();
        assert_eq!(restored.ai.max_retries, 3);
    }

    #[test]
    fn toml_restores_explicit_max_retries() {
        let serialized = toml::to_string_pretty(&AppConfig::default()).unwrap();
        let mut value: toml::Value = toml::from_str(&serialized).unwrap();
        value
            .get_mut("ai")
            .and_then(|v| v.as_table_mut())
            .expect("ai table")
            .insert("max_retries".to_string(), toml::Value::Integer(5));

        let restored: AppConfig = toml::from_str(&toml::to_string(&value).unwrap()).unwrap();
        assert_eq!(restored.ai.max_retries, 5);
    }

    /// 既存ユーザーの config.toml に残り得る全 dead キーを非既定値で含む TOML を作る。
    #[test]
    fn dead_keys_toml_fixture_is_representative() {
        let toml_text = config_toml_with_dead_keys();
        let config: AppConfig = toml::from_str(&toml_text).unwrap();

        assert!(config.general.telemetry);
        assert_eq!(config.ai.max_tokens_per_month, Some(1234));
        assert!(config.ai.prefer_local);
        assert_eq!(config.ai.ollama.keep_alive_minutes, 17);
        assert_eq!(
            config.ai.model_overrides.get("custom"),
            Some(&"alias".to_string())
        );
        assert_eq!(
            config.lint.config_file.as_deref(),
            Some(std::path::Path::new("/opt/lint.toml"))
        );
        assert_eq!(config.storage.default_backend, "custom");
        assert_eq!(config.storage.max_recent, 42);
        assert_eq!(config.editor.auto_save_delay, 999);
        assert!(config.storage.local_roots[0].watch);
    }

    /// 既存 config.toml の dead キーは読み込めて、保存後も値が残ること
    /// （ADR-0228 / ADR-0217 の config.toml 値保持契約を維持）。
    #[test]
    fn dead_keys_in_toml_survive_load_and_save() {
        let config: AppConfig = toml::from_str(&config_toml_with_dead_keys()).unwrap();
        let saved = toml::to_string_pretty(&config).unwrap();
        let value: toml::Value = toml::from_str(&saved).unwrap();

        assert!(value["general"]["telemetry"].as_bool().unwrap());
        assert_eq!(value["ai"]["max_tokens_per_month"].as_integer(), Some(1234));
        assert!(value["ai"]["prefer_local"].as_bool().unwrap());
        assert_eq!(
            value["ai"]["ollama"]["keep_alive_minutes"].as_integer(),
            Some(17)
        );
        assert_eq!(
            value["ai"]["model_overrides"]["custom"].as_str(),
            Some("alias")
        );
        assert_eq!(
            value["lint"]["config_file"].as_str(),
            Some("/opt/lint.toml")
        );
        assert_eq!(value["storage"]["default_backend"].as_str(), Some("custom"));
        assert_eq!(value["storage"]["max_recent"].as_integer(), Some(42));
        assert_eq!(value["editor"]["auto_save_delay"].as_integer(), Some(999));
        assert!(
            value["storage"]["local_roots"][0]["watch"]
                .as_bool()
                .unwrap()
        );
    }

    /// 未知キーは serde の既定動作（未知フィールド無視）で読み込めること。
    /// figment の Toml provider も同じ serde 経路なので死設定キーで失敗しない。
    #[test]
    fn unknown_toml_keys_are_tolerated() {
        let serialized = toml::to_string_pretty(&AppConfig::default()).unwrap();
        let mut value: toml::Value = toml::from_str(&serialized).unwrap();
        value
            .get_mut("general")
            .and_then(|v| v.as_table_mut())
            .expect("general table")
            .insert("future_flag".to_string(), toml::Value::Boolean(true));

        let restored: AppConfig = toml::from_str(&toml::to_string(&value).unwrap()).unwrap();
        assert_eq!(restored.general.language, "ja");
    }

    /// `AppConfig::load()` と同じ Figment 経路で dead キーが無視されること。
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn figment_extract_tolerates_dead_keys() {
        let config: AppConfig = figment_from_env_entries([], Some(&config_toml_with_dead_keys()))
            .extract()
            .unwrap();
        assert!(config.general.telemetry);
        assert!(config.ai.prefer_local);
        assert_eq!(config.storage.max_recent, 42);
    }

    fn config_toml_with_dead_keys() -> String {
        let serialized = toml::to_string_pretty(&AppConfig::default()).unwrap();
        let mut value: toml::Value = toml::from_str(&serialized).unwrap();

        value
            .get_mut("general")
            .and_then(|v| v.as_table_mut())
            .expect("general table")
            .insert("telemetry".to_string(), toml::Value::Boolean(true));

        let ai = value
            .get_mut("ai")
            .and_then(|v| v.as_table_mut())
            .expect("ai table");
        ai.insert(
            "max_tokens_per_month".to_string(),
            toml::Value::Integer(1234),
        );
        let mut overrides = toml::map::Map::new();
        overrides.insert(
            "custom".to_string(),
            toml::Value::String("alias".to_string()),
        );
        ai.insert("model_overrides".to_string(), toml::Value::Table(overrides));
        ai.insert("prefer_local".to_string(), toml::Value::Boolean(true));

        value
            .get_mut("ai")
            .and_then(|v| v.get_mut("ollama"))
            .and_then(|v| v.as_table_mut())
            .expect("ollama table")
            .insert("keep_alive_minutes".to_string(), toml::Value::Integer(17));

        value
            .get_mut("lint")
            .and_then(|v| v.as_table_mut())
            .expect("lint table")
            .insert(
                "config_file".to_string(),
                toml::Value::String("/opt/lint.toml".to_string()),
            );

        let storage = value
            .get_mut("storage")
            .and_then(|v| v.as_table_mut())
            .expect("storage table");
        storage.insert(
            "default_backend".to_string(),
            toml::Value::String("custom".to_string()),
        );
        storage.insert("max_recent".to_string(), toml::Value::Integer(42));
        let mut root = toml::map::Map::new();
        root.insert("id".to_string(), toml::Value::String("root-1".to_string()));
        root.insert("name".to_string(), toml::Value::String("Local".to_string()));
        root.insert(
            "path".to_string(),
            toml::Value::String("/data/local".to_string()),
        );
        root.insert("read_only".to_string(), toml::Value::Boolean(false));
        root.insert("watch".to_string(), toml::Value::Boolean(true));
        storage.insert(
            "local_roots".to_string(),
            toml::Value::Array(vec![toml::Value::Table(root)]),
        );

        value
            .get_mut("editor")
            .and_then(|v| v.as_table_mut())
            .expect("editor table")
            .insert("auto_save_delay".to_string(), toml::Value::Integer(999));

        toml::to_string(&value).unwrap()
    }

    /// 環境変数の (キー, 値) を `map_env_key` / `include_env_key` に通して
    /// Figment を組み立てる。`AppConfig::load()` と同じ変換経路を
    /// プロセス環境を汚さずに再現する（Rust 2024 では set_var が unsafe）。
    #[cfg(not(target_arch = "wasm32"))]
    fn figment_from_env_entries<I>(entries: I, toml_override: Option<&str>) -> figment::Figment
    where
        I: IntoIterator<Item = (String, String)>,
    {
        use figment::{
            Figment,
            providers::{Format, Serialized, Toml},
        };

        let mut figment = Figment::new().merge(Serialized::defaults(AppConfig::default()));
        if let Some(toml) = toml_override {
            figment = figment.merge(Toml::string(toml));
        }

        let mut overrides = serde_json::Map::new();
        for (key, value) in entries {
            let mapped = map_env_key(&key);
            let raw = if mapped == "ai.max_retries" {
                Some(value.as_str())
            } else {
                None
            };
            if !include_env_key(&mapped, raw) {
                continue;
            }
            insert_env_value(&mut overrides, &mapped, parse_env_value(&value));
        }
        figment.merge(Serialized::defaults(serde_json::Value::Object(overrides)))
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn insert_env_value(
        root: &mut serde_json::Map<String, serde_json::Value>,
        path: &str,
        value: serde_json::Value,
    ) {
        let parts: Vec<_> = path.split('.').collect();
        let (leaf, parents) = parts.split_last().expect("non-empty key path");
        let mut cursor = root;
        for part in parents {
            let entry = cursor
                .entry((*part).to_string())
                .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
            cursor = entry.as_object_mut().expect("dotted path must be object");
        }
        cursor.insert((*leaf).to_string(), value);
    }

    /// figment が env 値に行うパース（数値 / bool / 文字列）の最小再現。
    #[cfg(not(target_arch = "wasm32"))]
    fn parse_env_value(raw: &str) -> serde_json::Value {
        if let Ok(value) = raw.parse::<u64>() {
            serde_json::Value::Number(value.into())
        } else if raw == "true" || raw == "false" {
            serde_json::Value::Bool(raw == "true")
        } else {
            serde_json::Value::String(raw.to_string())
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn env_key_mapping_is_explicit() {
        assert_eq!(map_env_key("AI_MAX_RETRIES"), "ai.max_retries");
        // 既存の single-word env を壊さない（ADR-0122 の互換要件）。
        assert_eq!(map_env_key("GENERAL_LANGUAGE"), "general.language");
        // 死設定の telemetry は明示マップを外され、serde に無視される（ADR-0304）。
        assert_eq!(map_env_key("GENERAL_TELEMETRY"), "general_telemetry");
        // prefer_local も未配線のため明示マップせず、serde 側で無視させる。
        assert_eq!(map_env_key("AI_PREFER_LOCAL"), "ai_prefer_local");
        assert_eq!(map_env_key("AI_ENABLED"), "ai.enabled");
        assert_eq!(map_env_key("AI_OPENAI_MODEL"), "ai.openai.model");
        assert_eq!(map_env_key("READER_THEME"), "reader.theme");
        // 未知 env は小文字化のみ（serde 側で無視）。
        assert_eq!(map_env_key("AI_FOO_BAR"), "ai_foo_bar");
        // 秘密フィールドはマップしない（ADR-0098 の前提維持）。
        assert_eq!(map_env_key("AI_OPENAI_API_KEY"), "ai_openai_api_key");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn env_invalid_max_retries_is_filtered_out() {
        assert!(include_env_key("ai.max_retries", Some("7")));
        assert!(!include_env_key("ai.max_retries", Some("abc")));
        // 他キーは生値に関係なく通過（例: boolean の "abc" は serde が扱う）。
        assert!(include_env_key("ai.enabled", Some("abc")));
    }

    /// フィルタを外して不正値を figment に渡すと extract が失敗することを固定。
    /// これが `include_env_key` による事前検証の根拠。
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn invalid_max_retries_would_fail_extract_without_filter() {
        use figment::{Figment, providers::Serialized};

        let invalid = Figment::new()
            .merge(Serialized::defaults(AppConfig::default()))
            .merge(Serialized::defaults(
                serde_json::json!({"ai": {"max_retries": "abc"}}),
            ))
            .extract::<AppConfig>();
        assert!(invalid.is_err(), "不正文字列は usize に変換できない");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn figment_extract_applies_mapped_max_retries() {
        let entries = [("AI_MAX_RETRIES".to_string(), "7".to_string())];
        let config: AppConfig = figment_from_env_entries(entries, None).extract().unwrap();
        assert_eq!(config.ai.max_retries, 7);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn figment_extract_keeps_toml_value_on_invalid_env() {
        let entries = [("AI_MAX_RETRIES".to_string(), "abc".to_string())];
        let config: AppConfig = figment_from_env_entries(entries, Some("[ai]\nmax_retries = 5\n"))
            .extract()
            .unwrap();
        assert_eq!(config.ai.max_retries, 5);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn figment_extract_keeps_default_on_invalid_env() {
        let entries = [("AI_MAX_RETRIES".to_string(), "abc".to_string())];
        let config: AppConfig = figment_from_env_entries(entries, None).extract().unwrap();
        assert_eq!(config.ai.max_retries, 3);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn figment_extract_preserves_single_word_env() {
        let entries = [
            ("AI_ENABLED".to_string(), "true".to_string()),
            ("GENERAL_LANGUAGE".to_string(), "en".to_string()),
        ];
        let config: AppConfig = figment_from_env_entries(entries, None).extract().unwrap();
        assert!(config.ai.enabled);
        assert_eq!(config.general.language, "en");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn apply_env_max_retries_overwrites_with_valid_value() {
        let mut config = AppConfig::default();
        apply_env_max_retries(&mut config, Some("7".to_string()));
        assert_eq!(config.ai.max_retries, 7);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn apply_env_max_retries_keeps_value_on_parse_failure() {
        let mut config = AppConfig::default();
        config.ai.max_retries = 5;
        apply_env_max_retries(&mut config, Some("abc".to_string()));
        assert_eq!(config.ai.max_retries, 5);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn apply_env_max_retries_keeps_value_when_absent() {
        let mut config = AppConfig::default();
        config.ai.max_retries = 5;
        apply_env_max_retries(&mut config, None);
        assert_eq!(config.ai.max_retries, 5);
    }

    #[test]
    fn debug_output_masks_secret_values() {
        let debug = format!("{:?}", config_with_secrets());

        assert!(!debug.contains("sk-dummy-do-not-leak"));
        assert!(!debug.contains("dummy-client-secret"));
        assert!(!debug.contains("dummy-refresh-token"));
        assert!(debug.contains(REDACTED_SECRET));
    }

    #[test]
    fn debug_output_masks_extra_header_values() {
        let mut config = config_with_secrets();
        config.ai.openai.extra_headers.insert(
            "X-Dummy-Header".to_string(),
            "dummy-header-value-do-not-leak".to_string(),
        );
        let debug = format!("{:?}", config.ai.openai);

        assert!(
            !debug.contains("dummy-header-value-do-not-leak"),
            "leaked header value"
        );
        // キー名は残り、値だけが sentinel になる。
        assert!(debug.contains(&format!("\"X-Dummy-Header\": \"{REDACTED_SECRET}\"")));
    }

    #[test]
    fn toml_round_trip_keeps_extra_headers() {
        let mut config = AppConfig::default();
        config.ai.openai.extra_headers.insert(
            "X-Dummy-Header".to_string(),
            "dummy-header-value".to_string(),
        );

        // Debug マスクは表現だけに影響し、シリアライズ値は変えない。
        let serialized = toml::to_string_pretty(&config).unwrap();
        let restored: AppConfig = toml::from_str(&serialized).unwrap();
        assert_eq!(
            restored.ai.openai.extra_headers,
            config.ai.openai.extra_headers
        );
    }

    #[test]
    fn config_without_optional_secret_fields_still_deserializes() {
        let config = config_with_secrets();
        let serialized = toml::to_string_pretty(&config).unwrap();
        let mut value: toml::Value = toml::from_str(&serialized).unwrap();

        value
            .get_mut("ai")
            .and_then(|v| v.get_mut("openai"))
            .and_then(|v| v.as_table_mut())
            .expect("openai table")
            .remove("api_key");
        value
            .get_mut("storage")
            .and_then(|v| v.get_mut("google_drive"))
            .and_then(|v| v.as_table_mut())
            .expect("google_drive table")
            .remove("refresh_token");

        let stripped = toml::to_string(&value).unwrap();
        let restored: AppConfig = toml::from_str(&stripped).unwrap();

        assert!(restored.ai.openai.api_key.is_none());
        assert_eq!(restored.ai.openai.base_url, config.ai.openai.base_url);
        let drive = restored.storage.google_drive.unwrap();
        assert!(drive.refresh_token.is_none());
        assert_eq!(drive.client_secret, "dummy-client-secret");
    }

    /// atomic save のテスト。ProjectDirs を使わず一時ディレクトリに保存する。
    #[cfg(not(target_arch = "wasm32"))]
    mod atomic_save_tests {
        use super::*;
        use std::fs;
        use std::path::Path;
        use std::sync::atomic::{AtomicUsize, Ordering};

        static NEXT_DIR_ID: AtomicUsize = AtomicUsize::new(0);

        struct TempDir {
            path: PathBuf,
        }

        impl TempDir {
            fn new() -> Self {
                let id = NEXT_DIR_ID.fetch_add(1, Ordering::Relaxed);
                let path = std::env::temp_dir().join(format!(
                    "openrustbooks-config-test-{}-{}",
                    std::process::id(),
                    id
                ));
                fs::create_dir_all(&path).unwrap();
                Self { path }
            }

            fn config_file(&self) -> PathBuf {
                self.path.join("config.toml")
            }

            fn tmp_files(&self) -> Vec<PathBuf> {
                fs::read_dir(&self.path)
                    .unwrap()
                    .filter_map(Result::ok)
                    .map(|entry| entry.path())
                    .filter(|path| {
                        path.file_name()
                            .and_then(|name| name.to_str())
                            .is_some_and(|name| name.ends_with(".tmp"))
                    })
                    .collect()
            }
        }

        impl Drop for TempDir {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.path);
            }
        }

        /// 一時ファイル名が呼び出しごとに異なり、`<filename>.<pid>.<counter>.tmp`
        /// の形式になること（ADR-0188 の config 版）。
        #[test]
        fn config_tmp_paths_are_unique() {
            let config_file = Path::new("/tmp/openrustbooks-config-test/config.toml");
            let first = config_tmp_path(config_file);
            let second = config_tmp_path(config_file);

            assert_ne!(first, second, "並行保存で同じ一時名を使わない");
            assert_eq!(first.parent(), config_file.parent());
            let first_name = first.file_name().unwrap().to_string_lossy();
            let second_name = second.file_name().unwrap().to_string_lossy();
            assert!(first_name.starts_with("config.toml."), "{first_name}");
            assert!(
                first_name.contains(&format!(".{}.", std::process::id())),
                "{first_name}"
            );
            assert!(first_name.ends_with(".tmp"), "{first_name}");
            assert!(second_name.starts_with("config.toml."), "{second_name}");
            assert!(second_name.ends_with(".tmp"), "{second_name}");
        }

        #[cfg(unix)]
        #[test]
        fn write_private_new_creates_0600_file() {
            use std::os::unix::fs::PermissionsExt;

            let dir = TempDir::new();
            let path = dir.path.join("fresh.tmp");
            write_private_new(&path, b"payload").unwrap();

            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
            assert_eq!(fs::read(&path).unwrap(), b"payload");
        }

        /// 既存の一時ファイルは create_new で上書きしないこと。
        #[test]
        fn write_private_new_does_not_overwrite_existing_file() {
            let dir = TempDir::new();
            let path = dir.path.join("occupied.tmp");
            fs::write(&path, b"original").unwrap();

            let error = write_private_new(&path, b"replacement").unwrap_err();
            assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
            assert_eq!(fs::read(&path).unwrap(), b"original");
        }

        #[test]
        fn save_to_dir_writes_config_and_leaves_no_tmp() {
            let dir = TempDir::new();
            let config = AppConfig::default();

            config.save_to_dir(&dir.path).unwrap();

            let expected = toml::to_string_pretty(&config).unwrap();
            assert_eq!(fs::read_to_string(dir.config_file()).unwrap(), expected);
            assert!(
                dir.tmp_files().is_empty(),
                "保存後に一時ファイルが残っている: {:?}",
                dir.tmp_files()
            );
        }

        /// 既存 config.toml が新しい内容で置換されること。Unix では
        /// 一時ファイルの 0600 が rename 後も引き継がれることも確認する。
        #[test]
        fn save_to_dir_replaces_existing_config() {
            let dir = TempDir::new();
            fs::write(dir.config_file(), b"stale contents").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(dir.config_file(), fs::Permissions::from_mode(0o644)).unwrap();
            }

            let mut config = AppConfig::default();
            config.general.language = "en".to_string();
            config.save_to_dir(&dir.path).unwrap();

            let expected = toml::to_string_pretty(&config).unwrap();
            assert_eq!(fs::read_to_string(dir.config_file()).unwrap(), expected);
            assert!(dir.tmp_files().is_empty());
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = fs::metadata(dir.config_file())
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777;
                assert_eq!(mode, 0o600, "rename 後も owner-only 権限が維持される");
            }
        }

        /// rename 失敗時に一時ファイルが best-effort で削除されること。
        #[test]
        fn failed_rename_removes_tmp_file() {
            let dir = TempDir::new();
            // rename 先をディレクトリにして確実に失敗させる。
            fs::create_dir(dir.config_file()).unwrap();

            assert!(AppConfig::default().save_to_dir(&dir.path).is_err());
            assert!(
                dir.tmp_files().is_empty(),
                "失敗時に一時ファイルが残っている: {:?}",
                dir.tmp_files()
            );
        }

        /// 同じディレクトリへの並行保存でも内容が混ざらず、一時ファイルが残らないこと。
        #[test]
        fn concurrent_saves_leave_no_tmp_and_keep_one_full_content() {
            let dir = TempDir::new();
            let mut config_a = AppConfig::default();
            config_a.general.language = "ja".to_string();
            let mut config_b = AppConfig::default();
            config_b.general.language = "en".to_string();

            std::thread::scope(|scope| {
                let a = scope.spawn(|| config_a.save_to_dir(&dir.path).unwrap());
                let b = scope.spawn(|| config_b.save_to_dir(&dir.path).unwrap());
                a.join().unwrap();
                b.join().unwrap();
            });

            let saved = fs::read_to_string(dir.config_file()).unwrap();
            let expected_a = toml::to_string_pretty(&config_a).unwrap();
            let expected_b = toml::to_string_pretty(&config_b).unwrap();
            assert!(
                saved == expected_a || saved == expected_b,
                "途中状態が混ざらないこと"
            );
            assert!(dir.tmp_files().is_empty());
        }
    }

    /// 不良 config.toml の退避ヘルパ（R2-ER01）。
    #[cfg(not(target_arch = "wasm32"))]
    mod backup_tests {
        use super::*;
        use std::fs;

        struct TempDir {
            path: PathBuf,
        }

        impl TempDir {
            fn new(label: &str) -> Self {
                let path = std::env::temp_dir().join(format!(
                    "openrustbooks-backup-test-{}-{label}",
                    std::process::id()
                ));
                // 前回の失敗実行が残していても衝突しないよう、まず消してから作る。
                let _ = fs::remove_dir_all(&path);
                fs::create_dir_all(&path).unwrap();
                Self { path }
            }
        }

        impl Drop for TempDir {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.path);
            }
        }

        #[test]
        fn backup_moves_original_and_uses_failed_suffix() {
            let dir = TempDir::new("moves-original");
            let config_file = dir.path.join("config.toml");
            // シークレットを含む想定の不良ファイル。退避後も内容が保たれること。
            let original = b"[ai.openai]\napi_key = \"sk-do-not-log\"\n";
            fs::write(&config_file, original).unwrap();

            let backup = backup_failed_config(&config_file)
                .unwrap()
                .expect("元ファイルがあるので退避先が返ること");

            assert!(!config_file.exists(), "元ファイルは残らないこと");
            assert!(backup.exists(), "退避先が存在すること");
            assert_eq!(fs::read(&backup).unwrap(), original, "内容が保持されること");
            let name = backup.file_name().unwrap().to_string_lossy();
            assert!(name.starts_with("config.toml.failed-"), "{name}");
            assert_eq!(backup.parent(), Some(dir.path.as_path()));
        }

        #[test]
        fn backup_is_noop_when_original_is_absent() {
            let dir = TempDir::new("absent");
            let config_file = dir.path.join("config.toml");

            assert!(backup_failed_config(&config_file).unwrap().is_none());
            assert_eq!(
                fs::read_dir(&dir.path).unwrap().count(),
                0,
                "退避先も作られないこと"
            );
        }

        #[test]
        fn backup_names_do_not_collide() {
            let dir = TempDir::new("collision");
            let first = dir.path.join("config.toml");
            let second = dir.path.join("config.toml");
            fs::write(&first, b"one").unwrap();

            let first_backup = backup_failed_config(&first).unwrap().unwrap();
            fs::write(&second, b"two").unwrap();
            let second_backup = backup_failed_config(&second).unwrap().unwrap();

            assert_ne!(
                first_backup, second_backup,
                "連続呼び出しでも別名になること"
            );
            assert_eq!(fs::read(&first_backup).unwrap(), b"one");
            assert_eq!(fs::read(&second_backup).unwrap(), b"two");
        }

        #[test]
        fn config_path_helpers_point_to_same_file() {
            let dir = config_dir_path().expect("native では config ディレクトリが解決できる");
            let file = config_file_path().expect("native では config ファイルが解決できる");
            assert_eq!(file, dir.join("config.toml"));
        }

        #[test]
        fn config_dir_override_takes_precedence() {
            let synthetic = PathBuf::from("/tmp/openrustbooks-config-override-test");
            assert_eq!(
                resolve_config_dir_path(Some(synthetic.clone())),
                Some(synthetic)
            );
            assert!(resolve_config_dir_path(None).is_some());
        }

        /// 退避先は元ファイルが 0644 でも 0600 に締められること（R4 high）。
        #[cfg(unix)]
        #[test]
        fn backup_restricts_permissions_to_owner_only() {
            use std::os::unix::fs::PermissionsExt;

            let dir = TempDir::new("permissions");
            let config_file = dir.path.join("config.toml");
            fs::write(&config_file, b"[general]\nlanguage = \"ja\"\n").unwrap();
            fs::set_permissions(&config_file, fs::Permissions::from_mode(0o644)).unwrap();

            let backup = backup_failed_config(&config_file).unwrap().unwrap();
            let mode = fs::metadata(&backup).unwrap().permissions().mode() & 0o777;

            assert_eq!(mode, 0o600, "退避先は owner-only であること");
            assert!(!config_file.exists());
        }

        /// `set_permissions` が失敗した場合に、元ファイルが元の場所へ戻り、
        /// 元ファイルへ 0600 が適用され、退避先が残らないこと（第2cycle R2-RC01 / R6）。
        ///
        /// 実環境で chmod を失敗させるには他人所有ファイルや特権が必要で CI では
        /// 再現しにくいため、注入口から失敗を模す（unsafe / 新規依存なし）。
        #[cfg(unix)]
        #[test]
        fn backup_rolls_back_when_permission_setup_fails() {
            use std::cell::Cell;
            use std::os::unix::fs::PermissionsExt;

            let dir = TempDir::new("rollback");
            let config_file = dir.path.join("config.toml");
            let original = b"[ai.openai]\napi_key = \"sk-do-not-log\"\n";
            fs::write(&config_file, original).unwrap();
            let calls = Cell::new(0);

            let result = backup_failed_config_with(
                &config_file,
                |path| {
                    calls.set(calls.get() + 1);
                    if path == config_file {
                        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
                    } else {
                        Err(std::io::Error::new(
                            std::io::ErrorKind::PermissionDenied,
                            "simulated set_permissions failure",
                        ))
                    }
                },
                |backup, original| fs::rename(backup, original),
            );

            let error = result.expect_err("権限設定失敗は fail-closed で Err になること");
            let message = error.to_string();
            assert_eq!(
                error.code(),
                "CONFIG_STORAGE",
                "固定の storage エラーであること"
            );
            assert!(
                !message.contains("config.toml"),
                "パスを出さないこと: {message}"
            );
            assert!(
                !message.contains("sk-do-not-log"),
                "設定値を出さないこと: {message}"
            );
            assert_eq!(calls.get(), 2, "退避先と元ファイルの両方へ適用を試みること");
            assert_eq!(
                fs::read(&config_file).unwrap(),
                original,
                "元ファイルが元の場所へ戻ること"
            );
            let mode = fs::metadata(&config_file).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "元ファイルにも owner-only が適用されること");
            assert_eq!(
                fs::read_dir(&dir.path).unwrap().count(),
                1,
                "退避先が残らないこと"
            );
        }

        /// ロールバックも失敗した場合、退避先を残したまま固定文言の storage
        /// エラーを返すこと（core::io の既存パターンに合わせ退避データを削除しない）。
        #[cfg(unix)]
        #[test]
        fn backup_returns_fixed_error_when_rollback_fails() {
            let dir = TempDir::new("rollback-fails");
            let config_file = dir.path.join("config.toml");
            let original = b"secret contents";
            fs::write(&config_file, original).unwrap();

            let result = backup_failed_config_with(
                &config_file,
                |_| {
                    Err(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        "simulated set_permissions failure",
                    ))
                },
                |_, _| {
                    Err(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        "simulated rollback failure",
                    ))
                },
            );

            let error = result.expect_err("ロールバック失敗も fail-closed で Err になること");
            let message = error.to_string();
            assert_eq!(error.code(), "CONFIG_STORAGE");
            assert!(!message.contains("config.toml"));
            assert!(!message.contains("secret contents"));
            assert_eq!(
                fs::read_dir(&dir.path).unwrap().count(),
                1,
                "退避先は残ること"
            );
            let backup = fs::read_dir(&dir.path)
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .path();
            assert_eq!(
                fs::read(&backup).unwrap(),
                original,
                "退避内容が保持されること"
            );
        }

        /// 元ファイルへの 0600 適用も失敗した場合、元ファイルは保持され、
        /// 固定文言で報告されること。
        #[cfg(unix)]
        #[test]
        fn backup_keeps_original_when_restoring_permissions_fails() {
            let dir = TempDir::new("reperm-fails");
            let config_file = dir.path.join("config.toml");
            let original = b"[ai.openai]\napi_key = \"sk-do-not-log\"\n";
            fs::write(&config_file, original).unwrap();

            let result = backup_failed_config_with(
                &config_file,
                |_| {
                    Err(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        "simulated set_permissions failure",
                    ))
                },
                |backup, original| fs::rename(backup, original),
            );

            let error = result.expect_err("権限設定失敗は fail-closed で Err になること");
            let message = error.to_string();
            assert_eq!(error.code(), "CONFIG_STORAGE");
            assert!(!message.contains("config.toml"));
            assert!(!message.contains("sk-do-not-log"));
            assert_eq!(
                fs::read(&config_file).unwrap(),
                original,
                "元ファイルが保持されること"
            );
            assert_eq!(
                fs::read_dir(&dir.path).unwrap().count(),
                1,
                "退避先が残らないこと"
            );
        }

        /// `AppConfig::load()` と同じ Figment 経路で、不正 TOML がエラーになることを固定。
        /// これが退避・保存拒否のトリガー（受け入れ条件）の根拠。
        #[test]
        fn invalid_toml_file_fails_the_load_path() {
            use figment::{
                Figment,
                providers::{Format, Serialized, Toml},
            };

            let dir = TempDir::new("invalid-toml");
            let config_file = dir.path.join("config.toml");
            fs::write(&config_file, b"[ai\nthis is not valid toml =").unwrap();

            let result = Figment::new()
                .merge(Serialized::defaults(AppConfig::default()))
                .merge(Toml::file(&config_file))
                .extract::<AppConfig>();

            assert!(result.is_err(), "不正 TOML は load 経路でエラーになること");
        }

        #[test]
        fn validate_config_file_handles_missing_regular_oversized_and_special_files() {
            let dir = TempDir::new("validate-config-file");
            let missing = dir.path.join("missing.toml");
            assert!(!validate_config_file(&missing).unwrap());

            let regular = dir.path.join("config.toml");
            fs::write(&regular, b"[general]\n").unwrap();
            assert!(validate_config_file(&regular).unwrap());

            let subdir = dir.path.join("subdir");
            fs::create_dir(&subdir).unwrap();
            assert!(matches!(
                validate_config_file(&subdir),
                Err(crate::CoreError::Validation(_))
            ));

            let oversized = dir.path.join("huge.toml");
            let file = fs::File::create(&oversized).unwrap();
            file.set_len(MAX_CONFIG_FILE_BYTES + 1).unwrap();
            assert!(matches!(
                validate_config_file(&oversized),
                Err(crate::CoreError::Validation(_))
            ));

            #[cfg(unix)]
            {
                let fifo = dir.path.join("config.fifo");
                if let Ok(status) = std::process::Command::new("mkfifo").arg(&fifo).status()
                    && status.success()
                {
                    assert!(matches!(
                        validate_config_file(&fifo),
                        Err(crate::CoreError::Validation(_))
                    ));
                }
            }
        }
    }
}
