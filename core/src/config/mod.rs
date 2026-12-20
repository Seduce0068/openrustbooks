//! Configuration types for openrustbooks.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
#[cfg(not(target_arch = "wasm32"))]
mod persistence;

#[cfg(not(target_arch = "wasm32"))]
pub use persistence::{
    backup_failed_config, config_dir_path, config_file_path, set_config_dir_override,
};

#[cfg(test)]
mod tests;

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
