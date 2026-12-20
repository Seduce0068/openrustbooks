use super::*;
use openrustbooks_core::AppConfig;
use std::fs;

mod close_and_edit;
mod path_and_open;
mod save;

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

fn root_config(path: PathBuf, read_only: bool) -> LocalRootConfig {
    LocalRootConfig {
        id: "test".to_string(),
        name: "Test root".to_string(),
        path,
        read_only,
        watch: false,
    }
}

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
