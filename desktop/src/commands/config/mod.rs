//! Configuration commands.

mod views;

pub use views::*;

use crate::commands::{ipc_error, ipc_message};
use crate::state::{AppState, CONFIG_LOAD_FAILED_MESSAGE};
use openrustbooks_core::ai_markdown::client::{ProviderKind, validate_base_url};
use openrustbooks_core::config::{AiConfig, AppConfig, REDACTED_SECRET};
use openrustbooks_core::{CoreError, CoreResult};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{State, command};

/// 設定保存コマンド専用の構造化エラー。
///
/// `code` は [`CoreError::code()`] 由来の固定値、`message` は code ごとの固定文言のみ。
/// 生エラー文字列・設定値・パス・秘密情報は一切含めない。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CommandError {
    pub code: &'static str,
    pub message: String,
}

impl CommandError {
    fn from_code(code: &'static str) -> Self {
        // 文言は共通マッパーに一本化する。code / message の JSON 契約は維持。
        Self {
            code,
            message: ipc_message(code).to_string(),
        }
    }
}

impl From<CoreError> for CommandError {
    fn from(err: CoreError) -> Self {
        Self::from_code(err.code())
    }
}

/// 起動時の読み込み失敗状態では、保存コマンドを固定文言で拒否する。
///
/// 値・パス・生エラーは返さない。文言は [`CONFIG_LOAD_FAILED_MESSAGE`] に固定する。
fn load_failed_command_error(state: &AppState) -> Result<(), CommandError> {
    if state.config_load_failed() {
        Err(CommandError::from_code("CONFIG_LOAD_FAILED"))
    } else {
        Ok(())
    }
}

/// A secret coming back from JS is a placeholder when it is missing, empty or
/// the same mask sentinel used by [`ConfigView`] / `Debug` output.
fn is_placeholder(secret: Option<&str>) -> bool {
    secret.is_none_or(|value| value.is_empty() || value == REDACTED_SECRET)
}

/// Merge currently held secrets into an incoming config.
///
/// The DTO sent to JS contains presence flags instead of secret values, so an
/// update round-trip would otherwise erase every stored credential. Keeping
/// this a pure function makes the rule testable without an [`AppState`].
/// DTO 外フィールド（パス・シークレット・マップ等）と未配線の死設定（DTO 内を含む）の復元はここが唯一の箇所。
pub(crate) fn merge_secrets(current: &AppConfig, incoming: &AppConfig) -> AppConfig {
    let mut merged = incoming.clone();

    if is_placeholder(merged.ai.openai.api_key.as_deref()) {
        merged.ai.openai.api_key = current.ai.openai.api_key.clone();
    }

    // extra_headers は DTO から除外している。空 map は「未変更」として全件を現在値で
    // 維持する（ConfigPatch 往復 / 既存契約）。非空ならキー単位でマージし、
    // マスク値（***）のキーだけ現在値を復元し、それ以外のキーは incoming を採用する
    // （PR-M05: 一部マスクでヘッダ全体が捨てられる問題の修正）。
    // 現在側に存在しないマスクキーは sentinel を実値として保存しないため破棄する。
    if merged.ai.openai.extra_headers.is_empty() {
        merged.ai.openai.extra_headers = current.ai.openai.extra_headers.clone();
    } else {
        let current_headers = &current.ai.openai.extra_headers;
        let incoming_headers = std::mem::take(&mut merged.ai.openai.extra_headers);
        merged.ai.openai.extra_headers = incoming_headers
            .into_iter()
            .filter_map(|(key, value)| {
                if value == REDACTED_SECRET {
                    current_headers
                        .get(&key)
                        .map(|current| (key, current.clone()))
                } else {
                    Some((key, value))
                }
            })
            .collect();
    }

    if let (Some(current_drive), Some(incoming_drive)) = (
        current.storage.google_drive.as_ref(),
        merged.storage.google_drive.as_mut(),
    ) {
        if is_placeholder(Some(incoming_drive.client_secret.as_str())) {
            incoming_drive.client_secret = current_drive.client_secret.clone();
        }
        if is_placeholder(incoming_drive.refresh_token.as_deref()) {
            incoming_drive.refresh_token = current_drive.refresh_token.clone();
        }
    }

    // 以下は DTO から除外したフィールド。JS 往復で消えないよう現在値を保持する。
    // 値は JS に開示されないため、incoming の値に関わらず current を採用する。
    merged.general.data_dir = current.general.data_dir.clone();
    merged.general.cache_dir = current.general.cache_dir.clone();
    merged.lint.config_file = current.lint.config_file.clone();
    merged.lint.rule_config = current.lint.rule_config.clone();
    merged.storage.recent_paths = current.storage.recent_paths.clone();
    merged.ai.ollama.options = current.ai.ollama.options.clone();
    merged.ai.model_overrides = current.ai.model_overrides.clone();
    // max_retries は DTO から除外したため、JS 往復で現在値を保持する。
    merged.ai.max_retries = current.ai.max_retries;
    // ADR-0222 / ADR-0277: check_updates は updater 未実装の死設定。UI 側は固定表示へ
    // 変更したが、DTO 往復のためフィールド自体は残る。JS が値を書き換えても現在値を
    // 復元し、config.toml へ誤った値が保存されないようにする（fail-closed）。
    merged.general.check_updates = current.general.check_updates;

    // ADR-0277 / ADR-0304: language / theme / log_level は表示・ログへ未配線の死設定。
    // DTO 互換のためフィールドは残すが、JS が書き換えても現在値を復元し、
    // config.toml へ誤った値を保存しない（check_updates と同じ fail-closed）。
    merged.general.language = current.general.language.clone();
    merged.general.theme = current.general.theme.clone();
    merged.general.log_level = current.general.log_level.clone();

    // ADR-0304: 未配線の死設定は DTO から除外したため、JS 往復で消えないよう
    // 現在値（config.toml から読み込んだ値）を復元する。値は JS に開示されない。
    // local_roots[].watch は直下の id 一致ロジックで復元する。
    merged.general.telemetry = current.general.telemetry;
    merged.ai.max_tokens_per_month = current.ai.max_tokens_per_month;
    // prefer_local は provider 選択に未配線の死設定。DTO 外なので JS 往復で
    // 消えても config.toml の現在値を常に復元する（値は JS に開示しない）。
    merged.ai.prefer_local = current.ai.prefer_local;
    merged.ai.ollama.keep_alive_minutes = current.ai.ollama.keep_alive_minutes;
    merged.storage.default_backend = current.storage.default_backend.clone();
    merged.storage.max_recent = current.storage.max_recent;
    merged.editor.auto_save_delay = current.editor.auto_save_delay;

    // local_roots[].path / read_only / watch は id が一意に一致した場合のみ現在値を復元する。
    // id が空／不一致／現在側で重複している場合は空 PathBuf に統一し、flags も現在値を
    // 採用せず incoming の値をそのまま残す（新規 root として扱う）。incoming 側で id が
    // 重複した group も fail-closed で同様に扱う（ADR-0129 / ADR-0281 の fail-closed）。
    // DTO は flags をクライアント writable で公開するため、一意一致以外で現在値を
    // 採用すると read-only root が writable へ昇格し得る（R3-AU01）。
    let mut incoming_id_counts: HashMap<String, usize> = HashMap::new();
    for root in &merged.storage.local_roots {
        if !root.id.is_empty() {
            *incoming_id_counts.entry(root.id.clone()).or_insert(0) += 1;
        }
    }

    for root in &mut merged.storage.local_roots {
        // 空 id は復元対象外（path を空にし、flags は incoming のまま）。
        if root.id.is_empty() {
            root.path = PathBuf::new();
            continue;
        }
        // incoming 側で id が重複した group は誤マージを避け、path を空にして
        // flags も現在値へ復元しない。
        if incoming_id_counts
            .get(&root.id)
            .is_some_and(|&count| count > 1)
        {
            root.path = PathBuf::new();
            continue;
        }
        let mut matches = current
            .storage
            .local_roots
            .iter()
            .filter(|current_root| current_root.id == root.id);
        let Some(current_root) = matches.next() else {
            root.path = PathBuf::new(); // 不一致: 復元せず空にする
            continue;
        };
        if matches.next().is_some() {
            root.path = PathBuf::new(); // 現在側で id 重複: 誤マージを避け空にする
            continue;
        }
        // id 一意一致: path に加えて read_only / watch も現在値を採用する。
        // incoming の read_only=false / watch=true を無視し、昇格を防ぐ。
        root.path = current_root.path.clone();
        root.read_only = current_root.read_only;
        root.watch = current_root.watch;
    }

    merged
}

/// JS 由来の値を [`ConfigView`] / [`ConfigPatch`] と同じ DTO 境界へ正規化する。
///
/// `AppConfig` 全体が渡される経路では、JS が DTO 外の
/// `extra_headers` / ローカルパス / 秘密値を直接注入できる。ここで
/// `ConfigPatch::apply_to()` と同じプレースホルダ化を通し、現在値の復元を
/// [`merge_secrets`] に一本化する（ADR-0132 の不変条件を維持）。
/// 公開フィールドは `ConfigView` の allow-list を通るためそのまま保持される。
///
/// `apply_to()` は現在 `current` を参照しないが、将来復元処理が移っても挙動が
/// 変わらないよう、呼び出し側の現在値をそのまま渡す。
fn normalize_to_dto_boundary(raw: &AppConfig, current: &AppConfig) -> AppConfig {
    // expected は CAS の入力だが、この正規化は apply_to() だけを呼ぶため値は無関係。
    ConfigPatch::from((raw, 0)).apply_to(current)
}

/// API キー更新専用の純粋ヘルパー。
///
/// 現在設定を DTO 境界へ落としてから [`merge_secrets`] で復元し、
/// `api_key` だけを差し替える。空文字は未設定（`None`）として扱う。
/// 値はログ・エラー・DTO へ一切出さない。
fn config_with_api_key(current: &AppConfig, api_key: String) -> AppConfig {
    let normalized = normalize_to_dto_boundary(current, current);
    let mut config = merge_secrets(current, &normalized);
    config.ai.openai.api_key = if api_key.is_empty() {
        None
    } else {
        Some(api_key)
    };
    config
}

/// 保存・再初期化前にプロバイダ種別と base_url を検証する。
/// JS は AppConfig 全体を渡せるため、ホストの許可リストは core 側にハードコードする。
fn validate_ai_base_urls(ai: &AiConfig) -> Result<(), String> {
    let provider = ProviderKind::from_name(&ai.default_provider)
        .ok_or_else(|| ipc_error(CoreError::validation("Unknown AI provider")))?;
    match provider {
        ProviderKind::OpenAi
        | ProviderKind::Gemini
        | ProviderKind::Anthropic
        | ProviderKind::OpenAiCompatible => {
            validate_base_url(&ai.openai.base_url, provider).map_err(ipc_error)?;
            validate_base_url(&ai.ollama.base_url, ProviderKind::Ollama).map_err(ipc_error)?;
        }
        ProviderKind::Ollama => {
            validate_base_url(&ai.ollama.base_url, ProviderKind::Ollama).map_err(ipc_error)?;
        }
    }
    Ok(())
}

/// 設定型の差分を JSON 表現で判定する（PartialEq 未 derive のため）。
fn json_differs<T: Serialize>(before: &T, after: &T) -> bool {
    match (serde_json::to_value(before), serde_json::to_value(after)) {
        (Ok(before), Ok(after)) => before != after,
        // シリアライズ失敗時は安全側に倒して「変更あり」とみなす。
        _ => true,
    }
}

/// AI service の再準備が必要なのは ai 設定が変わった時だけ。
/// lint のみの変更では現在 service を維持し、生成失敗に邪魔されない。
pub(crate) fn ai_changed(current: &AppConfig, merged: &AppConfig) -> bool {
    json_differs(&current.ai, &merged.ai)
}

/// 検証済みの候補設定をコミットする共通経路。
///
/// 差分がある時だけ候補設定から service を準備し、成功した場合のみ
/// 設定と service をまとめて保存する。生成失敗時はコミットしないため
/// config / ディスク / service は不変。`merge_secrets` は呼び出し側の責務で、
/// ここでは行わない（clear_secrets の契約を守るため）。
async fn commit_validated_config(
    state: &AppState,
    expected: u64,
    merged: AppConfig,
    ai_changed: bool,
) -> CoreResult<()> {
    let service = if ai_changed {
        state.prepare_ai_service(&merged).await?
    } else {
        // 差分なし: 現在の service を維持する（無効設定なら None）。
        state.ai_service()
    };
    // expected は各コマンドが await 前に取得した値をそのまま使う（再取得しない）。
    state.commit_config(expected, merged, service)
}

/// Get current configuration (secrets redacted)
#[command]
pub fn get_config(state: State<'_, Arc<AppState>>) -> ConfigView {
    let (config, revision) = state.config_with_revision();
    ConfigView::from_state(&config, revision)
}

/// Update configuration from a DTO patch, returning the resulting view.
#[command]
pub async fn update_config_patch(
    state: State<'_, Arc<AppState>>,
    patch: ConfigPatch,
) -> Result<ConfigView, CommandError> {
    update_config_patch_inner(state.inner(), patch).await
}

/// コマンド本体。テストから `AppState` を直接渡せるよう分離している。
async fn update_config_patch_inner(
    state: &AppState,
    patch: ConfigPatch,
) -> Result<ConfigView, CommandError> {
    // 読み込み失敗状態では既定値の上書きを防ぐため、保存前に拒否する。
    load_failed_command_error(state)?;
    // UI が get_config で読んだ revision をそのまま CAS の expected に使う。
    // 内部で再取得した revision で上書きしてはならない（ADR-0253 実装前提 3）。
    let expected = patch.expected;
    let (current, _internal_revision) = state.config_with_revision();
    // 不変条件: apply_to() の結果は必ず merge_secrets() を通してから保存する。
    let applied = patch.apply_to(&current);
    let merged = merge_secrets(&current, &applied);
    // 検証エラーの生メッセージは返さず、code ごとの固定文言へ変換する。
    validate_ai_base_urls(&merged.ai).map_err(|_| CommandError::from_code("CONFIG_VALIDATION"))?;
    let changed = ai_changed(&current, &merged);
    commit_validated_config(state, expected, merged, changed)
        .await
        .map_err(CommandError::from)?;
    let (config, revision) = state.config_with_revision();
    Ok(ConfigView::from_state(&config, revision))
}

/// Web の API キー保存専用コマンド。
///
/// 秘密値は DTO（`ConfigPatch` / `ConfigView`）を通さず、この引数 `api_key`
/// だけから受け取る。`expected` は UI が `get_config` で読んだ revision を
/// そのまま CAS に使う（ADR-0253）。成功時は更新後の view を返す。
#[command]
pub async fn set_openai_api_key(
    state: State<'_, Arc<AppState>>,
    expected: u64,
    api_key: String,
) -> Result<ConfigView, CommandError> {
    set_openai_api_key_inner(state.inner(), expected, api_key).await
}

/// コマンド本体。テストから `AppState` を直接渡せるよう分離している。
async fn set_openai_api_key_inner(
    state: &AppState,
    expected: u64,
    api_key: String,
) -> Result<ConfigView, CommandError> {
    load_failed_command_error(state)?;
    let (current, _internal_revision) = state.config_with_revision();
    let config = config_with_api_key(&current, api_key);
    // 生メッセージは返さず code ごとの固定文言へ変換する。
    validate_ai_base_urls(&config.ai).map_err(|_| CommandError::from_code("CONFIG_VALIDATION"))?;
    let changed = ai_changed(&current, &config);
    commit_validated_config(state, expected, config, changed)
        .await
        .map_err(CommandError::from)?;
    let (config, revision) = state.config_with_revision();
    Ok(ConfigView::from_state(&config, revision))
}

/// 個別に消すシークレットの指定。既定はすべて false（消さない fail-closed）。
#[derive(Deserialize, Clone, Copy, Default)]
#[serde(default)]
pub struct SecretTargets {
    api_key: bool,
    client_secret: bool,
    refresh_token: bool,
}

/// 実質空（None / `Some("")` / 空 String）は未設定とみなす。
fn has_secret_value(secret: Option<&str>) -> bool {
    secret.is_some_and(|value| !value.is_empty())
}

/// 指定されたシークレットだけを消す純粋ヘルパー。
/// `merge_secrets` を通すと消した値が復元されるため、ここでは使わない。
/// 実際に消した対象名だけを返す（空なら no-op）。値・パスは含めない。
fn clear_targeted_secrets(config: &mut AppConfig, targets: SecretTargets) -> Vec<&'static str> {
    let mut cleared = Vec::new();
    if targets.api_key && has_secret_value(config.ai.openai.api_key.as_deref()) {
        config.ai.openai.api_key = None;
        cleared.push("api_key");
    }
    if let Some(drive) = config.storage.google_drive.as_mut() {
        if targets.client_secret && has_secret_value(Some(drive.client_secret.as_str())) {
            drive.client_secret.clear();
            cleared.push("client_secret");
        }
        if targets.refresh_token && has_secret_value(drive.refresh_token.as_deref()) {
            drive.refresh_token = None;
            cleared.push("refresh_token");
        }
    }
    cleared
}

/// 指定されたシークレットだけを消す（他設定は維持）。
#[command]
pub async fn clear_secrets(
    state: State<'_, Arc<AppState>>,
    targets: SecretTargets,
) -> Result<ConfigView, String> {
    if state.inner().config_load_failed() {
        return Err(CONFIG_LOAD_FAILED_MESSAGE.to_string());
    }
    let (mut config, expected) = state.config_with_revision();
    let cleared = clear_targeted_secrets(&mut config, targets);
    if cleared.is_empty() {
        // 消す値がなければログ・ディスク書込み・再初期化は不要（no-op）。
        let (current, revision) = state.config_with_revision();
        return Ok(ConfigView::from_state(&current, revision));
    }
    // merge_secrets は意図的に通さない。通すと消した値が現在値として復元される。
    // 共有コミット経路にも merge は入れていないため、消した値は復元されない。
    commit_validated_config(state.inner(), expected, config, true)
        .await
        .map_err(ipc_error)?;
    // 保存成功後にのみ記録する。対象名だけを出力し、値やパスは出さない。
    log::info!("cleared secrets: {}", cleared.join(", "));
    let (current, revision) = state.config_with_revision();
    Ok(ConfigView::from_state(&current, revision))
}

#[cfg(test)]
mod tests;
