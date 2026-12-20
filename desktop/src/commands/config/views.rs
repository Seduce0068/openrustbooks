use openrustbooks_core::config::{
    AiConfig, AppConfig, EditorConfig, GeneralConfig, GoogleDriveConfig, LintConfig,
    LocalRootConfig, OllamaConfig, OpenAiConfig, ReaderConfig, StorageConfig,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

/// Allow-list view of [`AppConfig`] returned to the JS side.
///
/// Secret fields are never serialized; only `has_*` presence flags are sent.
/// パスを含むフィールド（data_dir / cache_dir / config_file / rule_config /
/// local_roots[].path / recent_paths）も DTO から除外して JS への開示を防ぐ。
/// さらに未配線の死設定（telemetry / max_tokens_per_month / model_overrides /
/// keep_alive_minutes / default_backend / max_recent / auto_save_delay /
/// local_roots[].watch / prefer_local）も DTO から除外する（ADR-0304 方式）。
/// config.toml の値は `merge_secrets()` が現在値から復元するため、保存で失われない。
#[derive(Clone, Serialize, Deserialize)]
pub struct ConfigView {
    /// 現在の revision。コミット衝突後に `get_config` で再取得し、
    /// 次のコミットの `expected` として使う（UI の再試行は ADR 未決定）。
    pub revision: u64,
    pub general: GeneralConfigView,
    pub ai: AiConfigView,
    pub lint: LintConfigView,
    pub storage: StorageConfigView,
    pub editor: EditorConfigView,
    pub reader: ReaderConfig,
}

impl ConfigView {
    /// IPC 返却用: 設定と同じ時点の revision を添えて DTO を作る。
    pub fn from_state(config: &AppConfig, revision: u64) -> Self {
        Self {
            revision,
            general: GeneralConfigView::from(&config.general),
            ai: AiConfigView::from(&config.ai),
            lint: LintConfigView::from(&config.lint),
            storage: StorageConfigView::from(&config.storage),
            editor: EditorConfigView::from(&config.editor),
            reader: config.reader.clone(),
        }
    }
}

impl From<&AppConfig> for ConfigView {
    /// テスト／内部変換用。実 IPC の返却には `from_state` を使うこと。
    fn from(config: &AppConfig) -> Self {
        Self::from_state(config, 0)
    }
}

/// Allow-list view of [`GeneralConfig`].
/// `data_dir` / `cache_dir` と死設定の `telemetry` は除外する（ADR-0304）。
#[derive(Clone, Serialize, Deserialize)]
pub struct GeneralConfigView {
    pub language: String,
    pub theme: String,
    pub check_updates: bool,
    pub log_level: String,
}

impl From<&GeneralConfig> for GeneralConfigView {
    fn from(general: &GeneralConfig) -> Self {
        Self {
            language: general.language.clone(),
            theme: general.theme.clone(),
            check_updates: general.check_updates,
            log_level: general.log_level.clone(),
        }
    }
}

/// Allow-list view of [`AiConfig`].
/// 死設定の `model_overrides` / `max_tokens_per_month` / `prefer_local` と
/// `max_retries` は除外する（ADR-0228 / 0304 方式）。provider 選択は
/// `default_provider` のみを参照するため、`prefer_local` を DTO に出しても
/// 動作へ反映されない。値は `merge_secrets()` が現在値から復元する。
#[derive(Clone, Serialize, Deserialize)]
pub struct AiConfigView {
    pub enabled: bool,
    pub default_provider: String,
    pub openai: OpenAiConfigView,
    pub ollama: OllamaConfigView,
    pub max_tokens_per_request: usize,
    pub timeout_secs: u64,
    pub streaming: bool,
}

impl From<&AiConfig> for AiConfigView {
    fn from(ai: &AiConfig) -> Self {
        Self {
            enabled: ai.enabled,
            default_provider: ai.default_provider.clone(),
            openai: OpenAiConfigView::from(&ai.openai),
            ollama: OllamaConfigView::from(&ai.ollama),
            max_tokens_per_request: ai.max_tokens_per_request,
            timeout_secs: ai.timeout_secs,
            streaming: ai.streaming,
        }
    }
}

/// Allow-list view of [`OllamaConfig`].
/// `options` と死設定の `keep_alive_minutes` は除外する（ADR-0304）。
#[derive(Clone, Serialize, Deserialize)]
pub struct OllamaConfigView {
    pub base_url: String,
    pub model: String,
}

impl From<&OllamaConfig> for OllamaConfigView {
    fn from(ollama: &OllamaConfig) -> Self {
        Self {
            base_url: ollama.base_url.clone(),
            model: ollama.model.clone(),
        }
    }
}

/// Allow-list view of [`openrustbooks_core::config::OpenAiConfig`].
///
/// `extra_headers` は認証情報を含み得るため DTO に含めない（編集は config.toml 直接のみ）。
#[derive(Clone, Serialize, Deserialize)]
pub struct OpenAiConfigView {
    pub base_url: String,
    /// `true` when an API key is configured; the value itself is never sent.
    pub has_api_key: bool,
    pub model: String,
    pub organization: Option<String>,
}

impl From<&openrustbooks_core::config::OpenAiConfig> for OpenAiConfigView {
    fn from(openai: &openrustbooks_core::config::OpenAiConfig) -> Self {
        Self {
            base_url: openai.base_url.clone(),
            has_api_key: openai.api_key.as_deref().is_some_and(|key| !key.is_empty()),
            model: openai.model.clone(),
            organization: openai.organization.clone(),
        }
    }
}

/// Allow-list view of [`LintConfig`]. `config_file` / `rule_config` は除外する。
#[derive(Clone, Serialize, Deserialize)]
pub struct LintConfigView {
    pub enabled: bool,
    pub enable_rules: Vec<String>,
    pub disable_rules: Vec<String>,
    pub auto_fix: bool,
    pub warnings_as_errors: bool,
}

impl From<&LintConfig> for LintConfigView {
    fn from(lint: &LintConfig) -> Self {
        Self {
            enabled: lint.enabled,
            enable_rules: lint.enable_rules.clone(),
            disable_rules: lint.disable_rules.clone(),
            auto_fix: lint.auto_fix,
            warnings_as_errors: lint.warnings_as_errors,
        }
    }
}

/// Allow-list view of [`StorageConfig`].
/// `local_roots[].path` / `recent_paths` と死設定の `default_backend` /
/// `max_recent` は JS に開示しない（ADR-0304）。
#[derive(Clone, Serialize, Deserialize)]
pub struct StorageConfigView {
    pub local_roots: Vec<LocalRootView>,
    pub google_drive: Option<GoogleDriveConfigView>,
}

impl From<&StorageConfig> for StorageConfigView {
    fn from(storage: &StorageConfig) -> Self {
        Self {
            local_roots: storage
                .local_roots
                .iter()
                .map(LocalRootView::from)
                .collect(),
            google_drive: storage
                .google_drive
                .as_ref()
                .map(GoogleDriveConfigView::from),
        }
    }
}

/// Allow-list view of [`LocalRootConfig`].
/// `path` と死設定の `watch` は除外する（ADR-0178 / 0304）。
#[derive(Clone, Serialize, Deserialize)]
pub struct LocalRootView {
    pub id: String,
    pub name: String,
    pub read_only: bool,
}

impl From<&LocalRootConfig> for LocalRootView {
    fn from(root: &LocalRootConfig) -> Self {
        Self {
            id: root.id.clone(),
            name: root.name.clone(),
            read_only: root.read_only,
        }
    }
}

/// Allow-list view of [`EditorConfig`]. 死設定の `auto_save_delay` は除外する
/// （ADR-0179 / 0217 / 0304）。config.toml の値は `merge_secrets()` が復元する。
#[derive(Clone, Serialize, Deserialize)]
pub struct EditorConfigView {
    pub font_family: String,
    pub font_size: f32,
    pub line_height: f32,
    pub tab_size: usize,
    pub insert_spaces: bool,
    pub line_numbers: bool,
    pub word_wrap: bool,
    pub minimap: bool,
    pub vim_mode: bool,
    pub match_brackets: bool,
    pub auto_close_brackets: bool,
    pub indent_with_tabs: bool,
}

impl From<&EditorConfig> for EditorConfigView {
    fn from(editor: &EditorConfig) -> Self {
        Self {
            font_family: editor.font_family.clone(),
            font_size: editor.font_size,
            line_height: editor.line_height,
            tab_size: editor.tab_size,
            insert_spaces: editor.insert_spaces,
            line_numbers: editor.line_numbers,
            word_wrap: editor.word_wrap,
            minimap: editor.minimap,
            vim_mode: editor.vim_mode,
            match_brackets: editor.match_brackets,
            auto_close_brackets: editor.auto_close_brackets,
            indent_with_tabs: editor.indent_with_tabs,
        }
    }
}

impl EditorConfigView {
    fn into_config(self) -> EditorConfig {
        EditorConfig {
            font_family: self.font_family,
            font_size: self.font_size,
            line_height: self.line_height,
            tab_size: self.tab_size,
            insert_spaces: self.insert_spaces,
            line_numbers: self.line_numbers,
            word_wrap: self.word_wrap,
            minimap: self.minimap,
            // DTO 外: プレースホルダを入れ、現在値は merge_secrets() が復元する。
            auto_save_delay: 0,
            vim_mode: self.vim_mode,
            match_brackets: self.match_brackets,
            auto_close_brackets: self.auto_close_brackets,
            indent_with_tabs: self.indent_with_tabs,
        }
    }
}

/// Allow-list view of [`GoogleDriveConfig`].
#[derive(Clone, Serialize, Deserialize)]
pub struct GoogleDriveConfigView {
    pub client_id: String,
    /// `true` when a client secret is configured; the value is never sent.
    pub has_client_secret: bool,
    /// `true` when a refresh token is configured; the value is never sent.
    pub has_refresh_token: bool,
    pub root_folder_id: Option<String>,
    pub use_app_data_folder: bool,
    pub scopes: Vec<String>,
}

impl From<&GoogleDriveConfig> for GoogleDriveConfigView {
    fn from(drive: &GoogleDriveConfig) -> Self {
        Self {
            client_id: drive.client_id.clone(),
            has_client_secret: !drive.client_secret.is_empty(),
            has_refresh_token: drive
                .refresh_token
                .as_deref()
                .is_some_and(|token| !token.is_empty()),
            root_folder_id: drive.root_folder_id.clone(),
            use_app_data_folder: drive.use_app_data_folder,
            scopes: drive.scopes.clone(),
        }
    }
}

/// Web から送られる部分更新 DTO。[`ConfigView`] と同じ公開フィールドだけを持つ。
/// `has_*` フラグはデシリアライズのために受け取るが、更新時は無視して現在値を保持する。
#[derive(Clone, Deserialize)]
pub struct ConfigPatch {
    /// UI が `get_config` で読んだ revision。CAS の `expected` として使う（必須）。
    /// `ConfigView.revision` とは名前が異なるが、同じ値を入れる契約（ADR-0253）。
    pub expected: u64,
    pub general: GeneralConfigView,
    pub ai: AiConfigView,
    pub lint: LintConfigView,
    pub storage: StorageConfigView,
    pub editor: EditorConfigView,
    pub reader: ReaderConfig,
}

impl From<(&AppConfig, u64)> for ConfigPatch {
    fn from((config, expected): (&AppConfig, u64)) -> Self {
        let view = ConfigView::from(config);
        Self {
            expected,
            general: view.general,
            ai: view.ai,
            lint: view.lint,
            storage: view.storage,
            editor: view.editor,
            reader: view.reader,
        }
    }
}

impl ConfigPatch {
    /// 公開フィールドだけを反映する。DTO 外のフィールドはプレースホルダ／既定値にする。
    ///
    /// 不変条件: `apply_to()` の結果は必ず `merge_secrets()` を通すこと。
    /// 現在値の復元は `merge_secrets()` のみが行い、ここでは `current` を使わない。
    pub fn apply_to(self, _current: &AppConfig) -> AppConfig {
        AppConfig {
            general: self.general.into_config(),
            ai: self.ai.into_config(),
            lint: self.lint.into_config(),
            storage: self.storage.into_config(),
            editor: self.editor.into_config(),
            reader: self.reader,
        }
    }
}

// View -> core の逆変換。DTO に無いフィールドは既定値／空値を入れ、
// 現在値の復元は merge_secrets() に任せる。
impl GeneralConfigView {
    fn into_config(self) -> GeneralConfig {
        GeneralConfig {
            language: self.language,
            theme: self.theme,
            // DTO 外: merge_secrets() が現在値を復元する。
            telemetry: false,
            check_updates: self.check_updates,
            log_level: self.log_level,
            // DTO 外: merge_secrets() が現在値を復元する。
            data_dir: None,
            cache_dir: None,
        }
    }
}

impl AiConfigView {
    fn into_config(self) -> AiConfig {
        AiConfig {
            enabled: self.enabled,
            default_provider: self.default_provider,
            openai: self.openai.into_config(),
            ollama: self.ollama.into_config(),
            max_tokens_per_request: self.max_tokens_per_request,
            // DTO 外: merge_secrets() が現在値を復元する。
            max_tokens_per_month: None,
            prefer_local: false,
            timeout_secs: self.timeout_secs,
            streaming: self.streaming,
            // DTO 外: プレースホルダを入れ、現在値は merge_secrets() が復元する。
            max_retries: 0,
            model_overrides: HashMap::new(),
        }
    }
}

impl OpenAiConfigView {
    fn into_config(self) -> OpenAiConfig {
        OpenAiConfig {
            base_url: self.base_url,
            // has_api_key は無視。空値を入れ、実値は merge_secrets() が復元する。
            api_key: None,
            model: self.model,
            organization: self.organization,
            // DTO 外: 空のまま merge_secrets() に任せる。
            extra_headers: HashMap::new(),
        }
    }
}

impl OllamaConfigView {
    fn into_config(self) -> OllamaConfig {
        OllamaConfig {
            base_url: self.base_url,
            model: self.model,
            // DTO 外: merge_secrets() が現在値を復元する。
            keep_alive_minutes: 0,
            options: HashMap::new(),
        }
    }
}

impl LintConfigView {
    fn into_config(self) -> LintConfig {
        LintConfig {
            enabled: self.enabled,
            // DTO 外: merge_secrets() が現在値を復元する。
            config_file: None,
            enable_rules: self.enable_rules,
            disable_rules: self.disable_rules,
            auto_fix: self.auto_fix,
            warnings_as_errors: self.warnings_as_errors,
            rule_config: HashMap::new(),
        }
    }
}

impl StorageConfigView {
    fn into_config(self) -> StorageConfig {
        StorageConfig {
            // DTO 外: merge_secrets() が現在値を復元する。
            default_backend: String::new(),
            local_roots: self
                .local_roots
                .into_iter()
                .map(LocalRootView::into_config)
                .collect(),
            google_drive: self.google_drive.map(GoogleDriveConfigView::into_config),
            // DTO 外: merge_secrets() が現在値を復元する。
            recent_paths: Vec::new(),
            max_recent: 0,
        }
    }
}

impl LocalRootView {
    fn into_config(self) -> LocalRootConfig {
        // path は DTO 外なので常に空にする。merge_secrets() が id 一意一致時のみ
        // 現在値を復元し、新規／不一致 id は incoming（空）のまま残す。
        LocalRootConfig {
            id: self.id,
            name: self.name,
            path: PathBuf::new(),
            read_only: self.read_only,
            // DTO 外: merge_secrets() が現在値を復元する。
            watch: false,
        }
    }
}

impl GoogleDriveConfigView {
    fn into_config(self) -> GoogleDriveConfig {
        // has_* は無視。空値／None を入れ、実値は merge_secrets() が復元する。
        GoogleDriveConfig {
            client_id: self.client_id,
            client_secret: String::new(),
            refresh_token: None,
            root_folder_id: self.root_folder_id,
            use_app_data_folder: self.use_app_data_folder,
            scopes: self.scopes,
        }
    }
}
