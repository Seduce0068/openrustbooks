use super::*;
use openrustbooks_core::document::{DocumentContent, DocumentFormat, DocumentMetadata};
use std::path::PathBuf;

/// config.toml を触るテストは同じパスを共有するため直列化する。
/// async テストは guard を await を跨いで保持するため tokio の Mutex を使う。
static CONFIG_FILE_TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// 同期テスト用（tokio runtime 外で呼ぶこと）。
fn lock_config_file_blocking() -> tokio::sync::MutexGuard<'static, ()> {
    CONFIG_FILE_TEST_LOCK.blocking_lock()
}

fn saved_config_toml() -> Option<Vec<u8>> {
    directories::ProjectDirs::from("com", "openrustbooks", "openrustbooks")
        .and_then(|dirs| std::fs::read(dirs.config_dir().join("config.toml")).ok())
}

#[test]
fn data_dir_is_none_by_default_and_injected_when_configured() {
    let default_state = AppState::new(AppConfig::default());
    assert!(default_state.data_dir().is_none());

    let synthetic = PathBuf::from("/tmp/openrustbooks-data-dir-test");
    let injected = AppState::new(AppConfig::default()).with_data_dir(&synthetic);
    assert_eq!(injected.data_dir(), Some(synthetic.as_path()));
}

/// commit_config が触れる config.toml をテスト前後で保護する。
/// 既存ファイルは内容を復元し、無ければ削除して環境を汚さない。
struct ConfigFileGuard {
    path: Option<PathBuf>,
    original: Option<Vec<u8>>,
}

impl ConfigFileGuard {
    fn new() -> Self {
        let path = directories::ProjectDirs::from("com", "openrustbooks", "openrustbooks")
            .map(|dirs| dirs.config_dir().join("config.toml"));
        let original = path.as_ref().and_then(|p| std::fs::read(p).ok());
        Self { path, original }
    }
}

impl Drop for ConfigFileGuard {
    fn drop(&mut self) {
        let Some(path) = &self.path else {
            return;
        };
        match &self.original {
            Some(bytes) => {
                let _ = std::fs::write(path, bytes);
            }
            None => {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

/// AppConfig は PartialEq 未 derive のため JSON 表現で比較する。
fn assert_config_eq(actual: &AppConfig, expected: &AppConfig) {
    assert_eq!(
        serde_json::to_value(actual).unwrap(),
        serde_json::to_value(expected).unwrap()
    );
}

fn sample_document(id: &str) -> Document {
    Document {
        metadata: DocumentMetadata::new(
            DocumentId::from_string(id.to_string()),
            DocumentFormat::Txt,
        ),
        content: DocumentContent::Text("sample".to_string()),
    }
}

impl AppState {
    /// prepare 完了直後に任意の処理を挟む（テスト専用フック）。
    fn set_after_prepare_hook(&self, hook: impl Fn() + Send + Sync + 'static) {
        *self.test_after_prepare.lock().unwrap() = Some(Box::new(hook));
    }

    /// close が documents guard を取得した直後に任意の処理を挟む（テスト専用フック）。
    fn set_after_documents_lock_hook(&self, hook: impl Fn() + Send + Sync + 'static) {
        *self.test_after_documents_lock.lock().unwrap() = Some(Box::new(hook));
    }
}

/// 有効設定と ollama の service を revision を進めてコミットする。
///
/// ollama は初期化時に HTTP 要求を出さないため、外部 AI API を使わない。
async fn commit_enabled_service(
    state: &AppState,
    theme: &str,
) -> (AppConfig, Arc<AiMarkdownService>) {
    let (mut config, expected) = state.config_with_revision();
    config.ai.enabled = true;
    config.ai.default_provider = "ollama".to_string();
    config.general.theme = theme.to_string();
    let service = state
        .prepare_ai_service(&config)
        .await
        .unwrap()
        .expect("ollama 設定なら service が生成される");
    state
        .commit_config(expected, config.clone(), Some(service.clone()))
        .unwrap();
    (config, service)
}

mod config_ai;
mod documents;
