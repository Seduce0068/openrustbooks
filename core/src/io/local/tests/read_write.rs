use super::super::{LocalStorage, atomic_temp_path, create_atomic_temp, resolve_read_limit};
use super::{TempRoot, seed_existing_file};
use crate::CoreError;
use crate::io::{
    DEFAULT_MAX_READ_BYTES, ReadOptions, StorageBackend, StorageCapabilities, WriteOptions,
};
use std::fs;
use std::path::{Path, PathBuf};

/// 未実装の `watch()` を「利用可能」と報告しないこと（R6 TD-H04）。
#[test]
fn local_storage_reports_watch_as_unsupported() {
    let temp = TempRoot::new();
    let storage = temp.storage();

    // 公開 API（StorageBackend::capabilities）経由でも false が見える。
    let capabilities = StorageBackend::capabilities(&storage);
    assert!(
        !capabilities.can_watch,
        "watch() は未実装のため can_watch は false であるべき"
    );
    assert!(!storage.capabilities.can_watch);
}

/// capability と実際の挙動が矛盾しないこと（can_watch=false なら Err）。
#[tokio::test]
async fn watch_returns_error_because_it_is_not_implemented() {
    let temp = TempRoot::new();
    let storage = temp.storage();

    let result = storage.watch(Path::new(".")).await;
    assert!(result.is_err(), "未実装の watch() は成功を返してはならない");
    match result.err().expect("watch() は Err を返す") {
        CoreError::Storage(message) => {
            assert_eq!(message, "Watch not implemented yet");
        }
        other => panic!("expected Storage error, got {other:?}"),
    }
}

#[test]
fn relative_path_under_root_resolves() {
    let temp = TempRoot::new();
    let storage = temp.storage();
    let resolved = storage
        .resolve_path(Path::new("sub/nested/file.txt"))
        .unwrap();
    assert_eq!(
        resolved,
        temp.path
            .canonicalize()
            .unwrap()
            .join("sub/nested/file.txt")
    );
}

#[test]
fn parent_dir_escape_is_rejected() {
    let temp = TempRoot::new();
    let storage = temp.storage();
    assert!(storage.resolve_path(Path::new("../escape")).is_err());
    assert!(storage.resolve_path(Path::new("sub/../../escape")).is_err());
}

#[test]
fn absolute_path_outside_root_is_rejected() {
    let temp = TempRoot::new();
    let outside = TempRoot::new();
    let storage = temp.storage();
    let abs = outside.path.canonicalize().unwrap().join("secret.txt");
    assert!(storage.resolve_path(&abs).is_err());
}

#[test]
fn absolute_path_under_root_is_allowed() {
    let temp = TempRoot::new();
    let storage = temp.storage();
    let abs = temp.path.canonicalize().unwrap().join("inside.txt");
    fs::write(&abs, b"ok").unwrap();
    let resolved = storage.resolve_path(&abs).unwrap();
    assert_eq!(resolved, abs);
}

#[cfg(target_os = "linux")]
#[test]
fn symlink_escape_is_rejected() {
    use std::os::unix::fs::symlink;

    let temp = TempRoot::new();
    let outside = TempRoot::new();
    let storage = temp.storage();
    let link = temp.path.join("link");
    if symlink(outside.path.canonicalize().unwrap(), &link).is_err() {
        // シンボリックリンクを作成できない環境ではスキップ
        return;
    }
    let result = storage.resolve_path(Path::new("link/secret.txt"));
    assert!(result.is_err());
}

/// Storage エラーの文言を検証する（root 相対パスのみ／元内容を含まない）。
fn assert_existing_file_error(error: CoreError) {
    match error {
        CoreError::Storage(message) => {
            assert_eq!(message, "File already exists: existing.txt");
            assert!(
                !message.contains("original"),
                "エラー文言にファイル内容を含めない"
            );
        }
        other => panic!("expected Storage error, got {other:?}"),
    }
}

#[tokio::test]
async fn write_without_overwrite_rejects_existing_file() {
    let temp = TempRoot::new();
    let storage = temp.storage();
    let existing = seed_existing_file(&temp);

    let result = storage
        .write(
            Path::new("existing.txt"),
            b"replacement",
            WriteOptions::default(),
        )
        .await;

    assert_existing_file_error(result.expect_err("overwrite=false は既存ファイルを拒否する"));
    assert_eq!(fs::read(&existing).unwrap(), b"original".to_vec());
}

#[tokio::test]
async fn write_without_overwrite_allows_new_file() {
    let temp = TempRoot::new();
    let storage = temp.storage();

    // overwrite=false でも新規ファイルは作成できる（GOAL の合格条件）。
    storage
        .write(Path::new("new.txt"), b"created", WriteOptions::default())
        .await
        .unwrap();
    assert_eq!(
        fs::read(temp.path.join("new.txt")).unwrap(),
        b"created".to_vec()
    );

    // create_parents と組み合わせても新規作成は成功する。
    let options = WriteOptions {
        create_parents: true,
        ..Default::default()
    };
    storage
        .write(Path::new("sub/nested.txt"), b"nested", options)
        .await
        .unwrap();
    assert_eq!(
        fs::read(temp.path.join("sub/nested.txt")).unwrap(),
        b"nested".to_vec()
    );
}

#[tokio::test]
async fn write_error_exposes_only_root_relative_path() {
    let temp = TempRoot::new();
    let storage = temp.storage();
    let existing = seed_existing_file(&temp);

    // 呼び出し元が絶対パスを渡しても、エラー文言は root 相対パスだけに正規化される。
    let result = storage
        .write(&existing, b"replacement", WriteOptions::default())
        .await;

    match result.expect_err("既存ファイルへの書き込みは拒否される") {
        CoreError::Storage(message) => {
            assert_eq!(message, "File already exists: existing.txt");
            assert!(!message.contains("original"));
            assert!(!message.contains(existing.to_string_lossy().as_ref()));
        }
        other => panic!("expected Storage error, got {other:?}"),
    }
}

#[tokio::test]
async fn write_with_overwrite_replaces_existing_file() {
    let temp = TempRoot::new();
    let storage = temp.storage();
    let existing = seed_existing_file(&temp);

    let options = WriteOptions {
        overwrite: true,
        ..Default::default()
    };
    storage
        .write(Path::new("existing.txt"), b"replacement", options)
        .await
        .unwrap();

    assert_eq!(fs::read(&existing).unwrap(), b"replacement".to_vec());
}

#[tokio::test]
async fn atomic_write_without_overwrite_rejects_existing_file() {
    let temp = TempRoot::new();
    let storage = temp.storage();
    let existing = seed_existing_file(&temp);

    let options = WriteOptions {
        atomic: true,
        ..Default::default()
    };
    let result = storage
        .write(Path::new("existing.txt"), b"replacement", options)
        .await;

    assert_existing_file_error(
        result.expect_err("atomic=true でも overwrite=false は既存ファイルを拒否する"),
    );
    assert_eq!(fs::read(&existing).unwrap(), b"original".to_vec());
    assert!(!temp.path.join("existing.tmp").exists());
}

#[tokio::test]
async fn atomic_write_with_overwrite_replaces_existing_file() {
    let temp = TempRoot::new();
    let storage = temp.storage();
    let existing = seed_existing_file(&temp);

    let options = WriteOptions {
        atomic: true,
        overwrite: true,
        ..Default::default()
    };
    storage
        .write(Path::new("existing.txt"), b"replacement", options)
        .await
        .unwrap();

    assert_eq!(fs::read(&existing).unwrap(), b"replacement".to_vec());
    assert!(!temp.path.join("existing.tmp").exists());
}

/// 一時ファイル名が呼び出しごとに異なり、`<file>.<pid>.<counter>.tmp`
/// の形式になること（R6 PR-M06）。
#[test]
fn atomic_temp_paths_are_unique() {
    let target = Path::new("/tmp/openrustbooks-test/book.txt");
    let first = atomic_temp_path(target);
    let second = atomic_temp_path(target);

    assert_ne!(first, second, "並行書き込みで同じ一時名を使わない");
    assert_eq!(first.parent(), target.parent());
    let first_name = first.file_name().unwrap().to_string_lossy();
    let second_name = second.file_name().unwrap().to_string_lossy();
    assert!(first_name.starts_with("book.txt."));
    assert!(first_name.ends_with(".tmp"));
    assert!(second_name.starts_with("book.txt."));
    assert!(second_name.ends_with(".tmp"));
}

/// 同じ対象への並行な一時ファイル作成が衝突しないこと。
#[tokio::test]
async fn concurrent_atomic_temp_creation_uses_distinct_files() {
    let temp = TempRoot::new();
    let target = temp.path.join("book.txt");

    let (first_path, first_file) = create_atomic_temp(&target).await.unwrap();
    let (second_path, second_file) = create_atomic_temp(&target).await.unwrap();

    assert_ne!(first_path, second_path);
    assert!(first_path.exists());
    assert!(second_path.exists());

    drop(first_file);
    drop(second_file);
    fs::remove_file(&first_path).unwrap();
    fs::remove_file(&second_path).unwrap();
}

/// 固定名の旧一時ファイルが残っていても上書きせず、別名を使うこと。
#[tokio::test]
async fn atomic_write_does_not_overwrite_preexisting_tmp() {
    let temp = TempRoot::new();
    let storage = temp.storage();
    // 旧実装は `note.txt` の tmp を `note.tmp` に固定していた。
    let stale_tmp = temp.path.join("note.tmp");
    fs::write(&stale_tmp, b"stale").unwrap();

    let options = WriteOptions {
        atomic: true,
        ..Default::default()
    };
    storage
        .write(Path::new("note.txt"), b"fresh", options)
        .await
        .unwrap();

    assert_eq!(
        fs::read(temp.path.join("note.txt")).unwrap(),
        b"fresh".to_vec()
    );
    assert_eq!(fs::read(&stale_tmp).unwrap(), b"stale".to_vec());
}

/// 2 つの並行 atomic write が両方成功し、内容が混ざらず、
/// 成功後に一時ファイルが残らないこと。
#[tokio::test]
async fn concurrent_atomic_writes_keep_both_contents_and_leave_no_tmp() {
    let temp = TempRoot::new();
    let storage = temp.storage();
    let options_a = WriteOptions {
        atomic: true,
        ..Default::default()
    };
    let options_b = WriteOptions {
        atomic: true,
        ..Default::default()
    };

    let (result_a, result_b) = tokio::join!(
        storage.write(Path::new("a.txt"), b"alpha payload", options_a),
        storage.write(Path::new("b.txt"), b"beta payload", options_b),
    );
    result_a.expect("a.txt の atomic write が成功する");
    result_b.expect("b.txt の atomic write が成功する");

    assert_eq!(
        fs::read(temp.path.join("a.txt")).unwrap(),
        b"alpha payload".to_vec()
    );
    assert_eq!(
        fs::read(temp.path.join("b.txt")).unwrap(),
        b"beta payload".to_vec()
    );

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
        "atomic write 成功後に一時ファイルが残っていないこと: {leftovers:?}"
    );
}

#[tokio::test]
async fn read_text_returns_valid_utf8_unchanged() {
    let temp = TempRoot::new();
    let storage = temp.storage();
    fs::write(temp.path.join("valid.txt"), "こんにちは").unwrap();

    let text = storage
        .read_text(Path::new("valid.txt"), ReadOptions::default())
        .await
        .unwrap();

    assert_eq!(text, "こんにちは");
}

#[tokio::test]
async fn read_text_replaces_invalid_utf8_without_error() {
    let temp = TempRoot::new();
    let storage = temp.storage();
    // 'A' + 不正な UTF-8 バイト 0xFF + 'B'
    fs::write(temp.path.join("invalid.txt"), [b'A', 0xff, b'B']).unwrap();

    let text = storage
        .read_text(Path::new("invalid.txt"), ReadOptions::default())
        .await
        .expect("不正 UTF-8 でもエラーにせず lossy 変換する");

    assert_eq!(text, "A\u{FFFD}B");
    assert!(text.contains('A'), "有効な文字を保持する: {text:?}");
    assert!(
        text.contains('\u{FFFD}'),
        "不正バイトは U+FFFD に置換される: {text:?}"
    );
    assert!(
        !text.contains("Invalid UTF-8"),
        "エラー文言へ元内容を埋め込まない: {text:?}"
    );
}

/// 上限超過エラーが `CoreError::Validation` であること（archive.rs と同種）。
fn assert_limit_validation_error(error: &CoreError) {
    match error {
        CoreError::Validation(message) => {
            assert!(
                message.contains("exceeds"),
                "上限超過を示す文言であること: {message}"
            );
        }
        other => panic!("expected Validation error, got {other:?}"),
    }
}

/// `limit=None` かつ capabilities 未指定なら 256 MiB の既定上限になること（R6 PR-M04）。
/// 巨大ファイルを作らず pure helper で上限解決ロジックを検証する。
#[test]
fn read_limit_defaults_to_256_mib() {
    assert_eq!(DEFAULT_MAX_READ_BYTES, 256 * 1024 * 1024);
    assert_eq!(
        resolve_read_limit(None, None).expect("既定上限を返す"),
        DEFAULT_MAX_READ_BYTES
    );

    // 要求 limit が既定上限より小さければ要求値を保持する。
    assert_eq!(
        resolve_read_limit(Some(1024), None).expect("要求値を返す"),
        1024
    );
    // 既定上限超えは clamp せず明示エラーにする。
    let error = resolve_read_limit(Some(DEFAULT_MAX_READ_BYTES + 1), None)
        .expect_err("既定上限超えはエラーになる");
    assert_limit_validation_error(&error);
}

/// capabilities の `max_file_size` を尊重し、上限超えはエラーにすること（R6 PR-M04）。
#[test]
fn read_limit_respects_capabilities_max_file_size() {
    // cap Some(小): 要求 <= cap は要求値／既定、要求 > cap はエラー。
    assert_eq!(
        resolve_read_limit(Some(50), Some(100)).expect("要求値を返す"),
        50
    );
    assert_eq!(
        resolve_read_limit(None, Some(100)).expect("cap を返す"),
        100
    );
    let error = resolve_read_limit(Some(1_000), Some(100)).expect_err("cap 超えはエラーになる");
    assert_limit_validation_error(&error);

    // cap Some(>DEFAULT): 既定上限へ下げず cap の値を尊重する。
    let large_cap = DEFAULT_MAX_READ_BYTES * 2;
    assert_eq!(
        resolve_read_limit(None, Some(large_cap)).expect("cap を尊重する"),
        large_cap
    );
    assert_eq!(
        resolve_read_limit(Some(DEFAULT_MAX_READ_BYTES), Some(large_cap)).expect("要求値を返す"),
        DEFAULT_MAX_READ_BYTES
    );
    let error = resolve_read_limit(Some(large_cap + 1), Some(large_cap))
        .expect_err("cap 超えはエラーになる");
    assert_limit_validation_error(&error);

    // limit u64::MAX も黙って clamp せず明示エラーにする。
    for cap in [None, Some(100)] {
        let error =
            resolve_read_limit(Some(u64::MAX), cap).expect_err("u64::MAX の要求はエラーになる");
        assert_limit_validation_error(&error);
    }
}

/// `read()` が上限超過を部分読みではなく Validation エラーとして返すこと（R6 PR-M04）。
#[tokio::test]
async fn read_rejects_limit_above_capabilities_max_file_size() {
    let temp = TempRoot::new();
    fs::write(temp.path.join("data.bin"), b"0123456789").unwrap();
    let storage = LocalStorage {
        root: temp.path.clone(),
        capabilities: StorageCapabilities {
            max_file_size: Some(4),
            ..Default::default()
        },
        read_only: false,
    };

    // 要求 limit > cap → 部分読みせず Validation エラー。
    let error = storage
        .read(
            Path::new("data.bin"),
            ReadOptions {
                limit: Some(6),
                ..Default::default()
            },
        )
        .await
        .expect_err("cap 超えの要求はエラー");
    assert_limit_validation_error(&error);

    // 要求 limit <= cap → 要求値どおりに読める。
    let bytes = storage
        .read(
            Path::new("data.bin"),
            ReadOptions {
                limit: Some(2),
                ..Default::default()
            },
        )
        .await
        .expect("cap 以下の要求は成功する");
    assert_eq!(bytes, b"01".to_vec());

    // read_text() も read() を経由するため同じエラーが伝播する。
    let error = storage
        .read_text(
            Path::new("data.bin"),
            ReadOptions {
                limit: Some(u64::MAX),
                ..Default::default()
            },
        )
        .await
        .expect_err("read_text も上限超過をエラーにする");
    assert_limit_validation_error(&error);
}

/// limit 未指定でファイルが上限より大きい場合も黙って切り詰めないこと（R6 PR-M04）。
#[tokio::test]
async fn read_rejects_file_larger_than_effective_limit() {
    let temp = TempRoot::new();
    fs::write(temp.path.join("oversized.bin"), b"0123456789").unwrap();
    let storage = LocalStorage {
        root: temp.path.clone(),
        capabilities: StorageCapabilities {
            max_file_size: Some(4),
            ..Default::default()
        },
        read_only: false,
    };

    // limit=None は「ファイル全体を読む」要求なので、切り詰めるならエラーにする。
    let error = storage
        .read(Path::new("oversized.bin"), ReadOptions::default())
        .await
        .expect_err("上限を超えるファイルは黙って部分読みしない");
    assert_limit_validation_error(&error);

    // 上限ちょうどのファイルは正常に読める。
    fs::write(temp.path.join("exact.bin"), b"0123").unwrap();
    let bytes = storage
        .read(Path::new("exact.bin"), ReadOptions::default())
        .await
        .expect("上限ちょうどは成功する");
    assert_eq!(bytes, b"0123".to_vec());
}

/// offset がファイル末尾を超えてもエラーではなく空 Vec を返すこと（R6 PR-M04）。
#[tokio::test]
async fn read_with_offset_beyond_eof_returns_empty_vec() {
    let temp = TempRoot::new();
    fs::write(temp.path.join("small.txt"), b"abc").unwrap();
    let storage = temp.storage();

    let bytes = storage
        .read(
            Path::new("small.txt"),
            ReadOptions {
                offset: Some(1_000),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    assert!(bytes.is_empty(), "末尾超えの offset では空 Vec: {bytes:?}");
}
