use super::LocalStorage;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

mod read_write;
mod security_move;

static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

struct TempRoot {
    path: PathBuf,
}

impl TempRoot {
    fn new() -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "openrustbooks-io-test-{}-{}",
            std::process::id(),
            id
        ));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn storage(&self) -> LocalStorage {
        LocalStorage::new(self.path.clone())
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// 既存ファイルを用意して、そのフルパスを返すテストヘルパー。
fn seed_existing_file(temp: &TempRoot) -> PathBuf {
    let file = temp.path.join("existing.txt");
    fs::write(&file, b"original").unwrap();
    file
}
