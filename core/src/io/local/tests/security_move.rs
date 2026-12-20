use super::super::{LocalStorage, ensure_destination_absent, restore_backup, write_atomic};
use super::{NEXT_ID, TempRoot, seed_existing_file};
use crate::CoreError;
#[cfg(target_os = "linux")]
use crate::io::STORAGE_PATH_CHANGED_MESSAGE;
use crate::io::{
    ListOptions, MOVE_DESTINATION_EXISTS_MESSAGE, MOVE_ROLLBACK_FAILED_MESSAGE,
    READ_ONLY_ROOT_MESSAGE, ReadOptions, STORAGE_ROOT_OPERATION_MESSAGE, StorageBackend,
    WriteOptions,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

/// read-only root の initialize() はディレクトリを作成しないこと（R4 指摘）。
#[tokio::test]
async fn read_only_initialize_does_not_create_root_directory() {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let missing = std::env::temp_dir().join(format!(
        "openrustbooks-io-readonly-missing-{}-{}",
        std::process::id(),
        id
    ));
    let _ = fs::remove_dir_all(&missing);
    let mut storage = LocalStorage::new_with_read_only(missing.clone(), true);

    storage.initialize().await.unwrap();

    assert!(!missing.exists(), "read-only root は初期化で作らない");
}

/// read-only root では全ての書き込み系操作が固定文言で拒否されること（R3-AU01）。
#[tokio::test]
async fn read_only_storage_rejects_mutating_operations() {
    let temp = TempRoot::new();
    let storage = LocalStorage::new_with_read_only(temp.path.clone(), true);
    let existing = seed_existing_file(&temp);

    assert!(storage.is_read_only());
    assert_eq!(storage.root(), temp.path.as_path());
    let capabilities = StorageBackend::capabilities(&storage);
    assert!(!capabilities.can_write);
    assert!(!capabilities.can_create_dir);
    assert!(!capabilities.can_delete);
    assert!(!capabilities.can_move);

    let write_error = storage
        .write(Path::new("new.txt"), b"data", WriteOptions::default())
        .await
        .expect_err("read-only root への write は拒否される");
    assert_eq!(
        write_error.to_string(),
        format!("Validation error: {READ_ONLY_ROOT_MESSAGE}")
    );

    let create_dir_error = storage
        .create_dir(Path::new("nested"), true)
        .await
        .expect_err("read-only root への create_dir は拒否される");
    assert_eq!(
        create_dir_error.to_string(),
        format!("Validation error: {READ_ONLY_ROOT_MESSAGE}")
    );

    let delete_error = storage
        .delete(Path::new("existing.txt"), false)
        .await
        .expect_err("read-only root の delete は拒否される");
    assert_eq!(
        delete_error.to_string(),
        format!("Validation error: {READ_ONLY_ROOT_MESSAGE}")
    );

    let move_error = storage
        .move_item(Path::new("existing.txt"), Path::new("moved.txt"), false)
        .await
        .expect_err("read-only root の move_item は拒否される");
    assert_eq!(
        move_error.to_string(),
        format!("Validation error: {READ_ONLY_ROOT_MESSAGE}")
    );

    // 拒否されただけでなく、ディスク上の内容も変化していないこと。
    assert_eq!(fs::read(&existing).unwrap(), b"original".to_vec());
    assert!(!temp.path.join("new.txt").exists());
    assert!(!temp.path.join("nested").exists());
    assert!(!temp.path.join("moved.txt").exists());
}

/// read_only=false では既存どおり書き込めること（既存動作の回帰確認）。
#[tokio::test]
async fn writable_storage_allows_mutating_operations() {
    let temp = TempRoot::new();
    let storage = LocalStorage::new_with_read_only(temp.path.clone(), false);

    assert!(!storage.is_read_only());
    storage
        .write(Path::new("new.txt"), b"data", WriteOptions::default())
        .await
        .unwrap();
    storage.create_dir(Path::new("nested"), true).await.unwrap();
    storage
        .move_item(Path::new("new.txt"), Path::new("moved.txt"), false)
        .await
        .unwrap();
    storage.delete(Path::new("moved.txt"), false).await.unwrap();

    assert!(!temp.path.join("new.txt").exists());
    assert!(temp.path.join("nested").is_dir());
}

/// 一時ファイル・退避ファイルが残っていないことを検証する。
fn assert_no_temp_leftovers(temp: &TempRoot) {
    let leftovers: Vec<PathBuf> = fs::read_dir(&temp.path)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.ends_with(".tmp"))
        })
        .collect();
    assert!(
        leftovers.is_empty(),
        "一時ファイルが残っていないこと: {leftovers:?}"
    );
}

/// エラーが root 拒否の固定文言（Validation）であることを検証する。
fn assert_root_operation_error(error: CoreError) {
    match error {
        CoreError::Validation(message) => {
            assert_eq!(message, STORAGE_ROOT_OPERATION_MESSAGE);
            assert!(!message.contains('/'), "エラー文言にパスを含めない");
        }
        other => panic!("expected Validation error, got {other:?}"),
    }
}

/// root 自身に対する delete / move_item を固定文言で拒否すること（R2-ER01）。
/// 相対 "." と root の絶対パスの両方で、canonical 比較により拒否される。
/// create_dir は root 直下への新規作成を壊さないため対象外（R4 指摘）。
#[tokio::test]
async fn mutating_operations_reject_storage_root_itself() {
    let temp = TempRoot::new();
    let storage = temp.storage();
    fs::write(temp.path.join("keep.txt"), b"keep").unwrap();
    let root_abs = temp.path.canonicalize().unwrap();

    for target in [Path::new("."), root_abs.as_path()] {
        assert_root_operation_error(
            storage
                .delete(target, true)
                .await
                .expect_err("root 自身の delete は拒否される"),
        );
        assert_root_operation_error(
            storage
                .move_item(target, Path::new("moved"), false)
                .await
                .expect_err("root 自身を移動元にする move_item は拒否される"),
        );
        assert_root_operation_error(
            storage
                .move_item(Path::new("keep.txt"), target, true)
                .await
                .expect_err("root 自身を移動先にする move_item は拒否される"),
        );
    }

    assert_eq!(
        fs::read(temp.path.join("keep.txt")).unwrap(),
        b"keep".to_vec()
    );
    assert!(!temp.path.join("moved").exists());
}

/// root 自身への create_dir は idempotent に成功し、root 直下の新規作成が壊れないこと（R4 指摘）。
#[tokio::test]
async fn create_dir_on_root_keeps_direct_child_creation_working() {
    let temp = TempRoot::new();
    let storage = temp.storage();

    storage
        .create_dir(Path::new("."), true)
        .await
        .expect("root 自身の create_dir_all は既存 root に対して成功する");
    storage
        .write(Path::new("new.txt"), b"data", WriteOptions::default())
        .await
        .expect("root 直下への新規作成は成功する");

    assert_eq!(
        fs::read(temp.path.join("new.txt")).unwrap(),
        b"data".to_vec()
    );
}

/// overwrite=false が rename 直前に既存宛先を再確認し、両方を保持すること。
#[tokio::test]
async fn move_without_overwrite_preserves_existing_destination() {
    let temp = TempRoot::new();
    let storage = temp.storage();
    let from = temp.path.join("source.txt");
    let to = temp.path.join("existing.txt");
    fs::write(&from, b"source").unwrap();
    fs::write(&to, b"original").unwrap();

    let error = storage
        .move_item(Path::new("source.txt"), Path::new("existing.txt"), false)
        .await
        .expect_err("overwrite=false は既存宛先を拒否する");
    match error {
        CoreError::Validation(message) => {
            assert_eq!(message, MOVE_DESTINATION_EXISTS_MESSAGE);
            assert!(!message.contains("existing.txt"), "パスを含めない");
        }
        other => panic!("expected Validation error, got {other:?}"),
    }

    assert_eq!(fs::read(&from).unwrap(), b"source".to_vec());
    assert_eq!(fs::read(&to).unwrap(), b"original".to_vec());
    assert_no_temp_leftovers(&temp);
}

/// overwrite=true が退避経由で既存宛先を置き換えること。
#[tokio::test]
async fn move_with_overwrite_replaces_existing_destination() {
    let temp = TempRoot::new();
    let storage = temp.storage();
    let from = temp.path.join("source.txt");
    let to = temp.path.join("existing.txt");
    fs::write(&from, b"source").unwrap();
    fs::write(&to, b"original").unwrap();

    storage
        .move_item(Path::new("source.txt"), Path::new("existing.txt"), true)
        .await
        .expect("overwrite=true の上書き移動は成功する");

    assert_eq!(fs::read(&to).unwrap(), b"source".to_vec());
    assert!(!from.exists(), "移動元は消える");
    assert_no_temp_leftovers(&temp);
}

/// ディレクトリの上書き移動でも退避先が残らないこと。
#[tokio::test]
async fn move_with_overwrite_replaces_existing_directory() {
    let temp = TempRoot::new();
    let storage = temp.storage();
    fs::create_dir(temp.path.join("source_dir")).unwrap();
    fs::write(temp.path.join("source_dir/new.txt"), b"new").unwrap();
    fs::create_dir(temp.path.join("target_dir")).unwrap();
    fs::write(temp.path.join("target_dir/old.txt"), b"old").unwrap();

    storage
        .move_item(Path::new("source_dir"), Path::new("target_dir"), true)
        .await
        .expect("ディレクトリの上書き移動も成功する");

    assert_eq!(
        fs::read(temp.path.join("target_dir/new.txt")).unwrap(),
        b"new".to_vec()
    );
    assert!(!temp.path.join("target_dir/old.txt").exists());
    assert!(!temp.path.join("source_dir").exists());
    assert_no_temp_leftovers(&temp);
}

/// 退避後に rename が失敗しても宛先を復元すること（元データを失わない）。
#[tokio::test]
async fn move_with_overwrite_restores_destination_when_rename_fails() {
    let temp = TempRoot::new();
    let storage = temp.storage();
    let to = temp.path.join("existing.txt");
    fs::write(&to, b"original").unwrap();

    // 移動元が存在しないため、宛先の退避後 rename が失敗する。
    let error = storage
        .move_item(Path::new("missing.txt"), Path::new("existing.txt"), true)
        .await
        .expect_err("存在しない元からの移動は失敗する");
    assert!(
        matches!(error, CoreError::Io(_)),
        "rename 失敗は Io エラーとして伝播する: {error:?}"
    );

    assert_eq!(
        fs::read(&to).unwrap(),
        b"original".to_vec(),
        "失敗時に宛先が復元される"
    );
    assert_no_temp_leftovers(&temp);
}

/// rename 直後の復元に失敗したとき、固定文言（パスなし）で fail-closed になること。
#[tokio::test]
async fn restore_backup_failure_reports_fixed_rollback_message() {
    let temp = TempRoot::new();
    let destination = temp.path.join("restored.txt");

    // 存在しない退避先を指定すると rename が失敗し、固定文言になる。
    let error = restore_backup(&temp.path.join("missing-backup.tmp"), &destination)
        .await
        .expect_err("退先が無い場合は復元に失敗する");
    match error {
        CoreError::Storage(message) => {
            assert_eq!(message, MOVE_ROLLBACK_FAILED_MESSAGE);
            assert!(!message.contains('/'), "エラー文言にパスを含めない");
            assert!(!message.contains("missing-backup"), "退避先名を含めない");
        }
        other => panic!("expected Storage error, got {other:?}"),
    }
}

/// 第1チェック後に宛先が作られたケースを、rename 直前の第2チェックが拒否すること。
#[test]
fn pre_rename_recheck_rejects_destination_created_after_initial_check() {
    let temp = TempRoot::new();
    let destination = temp.path.join("appeared.txt");
    fs::write(&destination, b"created by another actor").unwrap();

    let error = ensure_destination_absent(&destination)
        .expect_err("第2チェックは事後作成された宛先を拒否する");
    match error {
        CoreError::Validation(message) => {
            assert_eq!(message, MOVE_DESTINATION_EXISTS_MESSAGE);
            assert!(!message.contains("appeared.txt"), "パスを含めない");
        }
        other => panic!("expected Validation error, got {other:?}"),
    }
    assert_eq!(
        fs::read(&destination).unwrap(),
        b"created by another actor".to_vec(),
        "拒否しても既存データは保持される"
    );
}

/// atomic + overwrite=false が hard_link の原子的 no-replace で既存を守ること。
/// 事前チェックを直接通す write_atomic 呼び出しでも上書きされない。
#[tokio::test]
async fn atomic_write_without_overwrite_never_replaces_existing_file() {
    let temp = TempRoot::new();
    let existing = temp.path.join("existing.txt");
    fs::write(&existing, b"original").unwrap();

    let error = write_atomic(&temp.path, &existing, b"replacement", false)
        .await
        .expect_err("hard_link は既存宛先を上書きしない");
    assert_eq!(
        error.to_string(),
        "Storage error: File already exists: existing.txt"
    );
    assert_eq!(fs::read(&existing).unwrap(), b"original".to_vec());
    assert_no_temp_leftovers(&temp);
}

/// 削除されたファイルを read すると fail-closed でエラーになること。
#[tokio::test]
async fn read_of_removed_file_fails_closed() {
    let temp = TempRoot::new();
    let storage = temp.storage();

    // resolve_path 自体は存在しない末尾を許すが、open は失敗する。
    let error = storage
        .read(Path::new("gone.txt"), ReadOptions::default())
        .await
        .expect_err("消えたファイルは読めない");
    assert!(
        matches!(error, CoreError::Io(_)),
        "Io エラーになる: {error:?}"
    );
}

/// symlink 差し替えを open 前の再解決が検出すること（Linux のみ）。
#[cfg(target_os = "linux")]
#[tokio::test]
async fn recheck_detects_symlink_swap_before_open() {
    use std::os::unix::fs::symlink;

    let temp = TempRoot::new();
    let storage = temp.storage();
    let a = temp.path.join("a.txt");
    let b = temp.path.join("b.txt");
    fs::write(&a, b"a").unwrap();
    fs::write(&b, b"b").unwrap();
    let expected = storage.resolve_path(Path::new("a.txt")).unwrap();

    fs::remove_file(&a).unwrap();
    if symlink(&b, &a).is_err() {
        return;
    }

    let error = storage
        .ensure_path_unchanged(Path::new("a.txt"), &expected)
        .expect_err("symlink 差し替えを検出する");
    match error {
        CoreError::Storage(message) => {
            assert_eq!(message, STORAGE_PATH_CHANGED_MESSAGE);
        }
        other => panic!("expected Storage error, got {other:?}"),
    }
}

#[tokio::test]
async fn list_sorts_deterministically_before_max_entries_truncation() {
    let temp = TempRoot::new();
    let storage = temp.storage();
    for name in ["delta.txt", "alpha.txt", "charlie.txt", "bravo.txt"] {
        fs::write(temp.path.join(name), name.as_bytes()).unwrap();
    }

    let all = storage
        .list(Path::new("."), ListOptions::default())
        .await
        .unwrap();
    let all_names: Vec<&str> = all.iter().map(|entry| entry.name.as_str()).collect();
    assert_eq!(
        all_names,
        vec!["alpha.txt", "bravo.txt", "charlie.txt", "delta.txt"]
    );

    let truncated = storage
        .list(
            Path::new("."),
            ListOptions {
                max_entries: Some(2),
                ..ListOptions::default()
            },
        )
        .await
        .unwrap();
    let truncated_names: Vec<&str> = truncated.iter().map(|entry| entry.name.as_str()).collect();
    assert_eq!(truncated_names, vec!["alpha.txt", "bravo.txt"]);
}

#[tokio::test]
async fn read_and_write_reject_directory_as_non_regular_file() {
    let temp = TempRoot::new();
    let storage = temp.storage();
    fs::create_dir(temp.path.join("subdir")).unwrap();

    let read_err = storage
        .read(Path::new("subdir"), ReadOptions::default())
        .await
        .expect_err("ディレクトリは read できない");
    assert!(matches!(read_err, CoreError::Validation(_)));

    let write_err = storage
        .write(
            Path::new("subdir"),
            b"data",
            WriteOptions {
                overwrite: true,
                atomic: false,
                create_parents: false,
            },
        )
        .await
        .expect_err("ディレクトリは非 atomic 上書きできない");
    assert!(matches!(write_err, CoreError::Validation(_)));
}

#[cfg(unix)]
#[tokio::test]
async fn read_and_write_reject_fifo_without_hanging() {
    let temp = TempRoot::new();
    let storage = temp.storage();
    let fifo = temp.path.join("pipe.txt");
    let status = std::process::Command::new("mkfifo").arg(&fifo).status();
    let Ok(status) = status else {
        return;
    };
    if !status.success() {
        return;
    }

    let read_res = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        storage.read(Path::new("pipe.txt"), ReadOptions::default()),
    )
    .await
    .expect("FIFO の read はハングせず即座に返ること");
    assert!(matches!(read_res, Err(CoreError::Validation(_))));

    let write_res = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        storage.write(
            Path::new("pipe.txt"),
            b"data",
            WriteOptions {
                overwrite: true,
                atomic: false,
                create_parents: false,
            },
        ),
    )
    .await
    .expect("FIFO の write はハングせず即座に返ること");
    assert!(matches!(write_res, Err(CoreError::Validation(_))));
}
