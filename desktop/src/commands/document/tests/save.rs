use super::*;
use crate::state::DOCUMENT_NOT_FOUND_MESSAGE;
use std::fs;
use tauri::{Listener, test::MockRuntime, test::mock_app};

/// command 本体を実際の AppHandle / MockRuntime で呼び、emit 数を記録する。
struct SaveHarness {
    app: tauri::App<MockRuntime>,
    state: Arc<AppState>,
    saved: Arc<AtomicUsize>,
}

impl SaveHarness {
    fn new(state: AppState) -> Self {
        let app = mock_app();
        let saved = Arc::new(AtomicUsize::new(0));
        app.listen("document-saved", {
            let counter = saved.clone();
            move |_| {
                counter.fetch_add(1, Ordering::SeqCst);
            }
        });
        Self {
            app,
            state: Arc::new(state),
            saved,
        }
    }

    fn state(&self) -> &AppState {
        self.state.as_ref()
    }

    fn handle(&self) -> tauri::AppHandle<MockRuntime> {
        self.app.handle().clone()
    }
}

#[tokio::test]
async fn atomic_write_replaces_existing_file_and_leaves_no_temp() {
    let temp = TempRoot::new();
    let path = temp.path.join("note.md");
    fs::write(&path, b"original").unwrap();

    atomic_write(&path, b"updated").await.unwrap();

    assert_eq!(fs::read(&path).unwrap(), b"updated".to_vec());
    assert_no_temp_files(&temp.path);
}

/// 一時ファイル作成後・rename 前に失敗した場合、元内容が残り temp も消えること。
#[tokio::test]
async fn atomic_write_failure_preserves_original_and_removes_temp() {
    let temp = TempRoot::new();
    let path = temp.path.join("note.md");
    fs::write(&path, b"original").unwrap();

    test_hooks::FAIL_NEXT_ATOMIC_WRITE.set(true);
    assert!(atomic_write(&path, b"updated").await.is_err());

    assert_eq!(fs::read(&path).unwrap(), b"original".to_vec());
    assert_no_temp_files(&temp.path);
}

#[tokio::test]
async fn command_save_document_success_updates_metadata_and_emits() {
    let writable = TempRoot::new();
    let path = writable.path.join("note.md");
    let original = "---\ntitle: Test\n---\n# Old\n";
    fs::write(&path, original.as_bytes()).unwrap();
    let harness = SaveHarness::new(state_with_roots(vec![(writable.path.clone(), false)]));
    let id = register_document(harness.state(), &path, original);
    harness.state().mark_unsaved(&id);

    save_document_impl(
        harness.state(),
        &harness.handle(),
        &id.0,
        Some("# New\n".to_string()),
    )
    .await
    .expect("writable root への保存は成功する");

    let expected = b"---\ntitle: Test\n---\n# New\n".to_vec();
    assert_eq!(fs::read(&path).unwrap(), expected);
    assert_no_temp_files(&writable.path);
    let saved = harness.state().get_document(&id).unwrap();
    assert_eq!(saved.metadata.size_bytes, expected.len() as u64);
    assert!(saved.metadata.modified_at.is_some());
    assert!(!harness.state().is_unsaved(&id));
    assert_eq!(harness.saved.load(Ordering::SeqCst), 1);
}

/// 保存失敗時は元ファイル・metadata・unsaved・emit のすべてが不変であること。
#[tokio::test]
async fn command_save_document_failure_preserves_original_and_skips_state_updates() {
    let writable = TempRoot::new();
    let path = writable.path.join("note.md");
    let original = "---\ntitle: Test\n---\n# Old\n";
    fs::write(&path, original.as_bytes()).unwrap();
    let harness = SaveHarness::new(state_with_roots(vec![(writable.path.clone(), false)]));
    let id = register_document(harness.state(), &path, original);
    harness.state().mark_unsaved(&id);
    let generation_before = harness.state().document_generation(&id);

    test_hooks::FAIL_NEXT_ATOMIC_WRITE.set(true);
    assert!(
        save_document_impl(
            harness.state(),
            &harness.handle(),
            &id.0,
            Some("# New\n".to_string()),
        )
        .await
        .is_err()
    );

    assert_eq!(fs::read(&path).unwrap(), original.as_bytes().to_vec());
    assert_no_temp_files(&writable.path);
    let unchanged = harness.state().get_document(&id).unwrap();
    assert_eq!(unchanged.metadata.size_bytes, original.len() as u64);
    assert!(unchanged.metadata.modified_at.is_none());
    assert!(harness.state().is_unsaved(&id));
    assert_eq!(harness.state().document_generation(&id), generation_before);
    assert_eq!(harness.saved.load(Ordering::SeqCst), 0);
}

/// 退避用の読み取りが失敗した場合は fail-closed で保存を拒否し、
/// ディスク・state・emit のすべてを不変に保つこと（R4 指摘対応）。
#[tokio::test]
async fn command_save_document_fails_closed_when_backup_read_fails() {
    let writable = TempRoot::new();
    let path = writable.path.join("note.md");
    let original = "---\ntitle: Test\n---\n# Old\n";
    fs::write(&path, original.as_bytes()).unwrap();
    let harness = SaveHarness::new(state_with_roots(vec![(writable.path.clone(), false)]));
    let id = register_document(harness.state(), &path, original);
    harness.state().mark_unsaved(&id);
    let generation_before = harness.state().document_generation(&id);

    test_hooks::FAIL_NEXT_BACKUP_METADATA.set(true);
    let error = save_document_impl(
        harness.state(),
        &harness.handle(),
        &id.0,
        Some("# New\n".to_string()),
    )
    .await
    .expect_err("退避読み取り失敗は保存を拒否する");

    assert_eq!(error, ipc_error(CoreError::storage("injected")));
    assert_eq!(fs::read(&path).unwrap(), original.as_bytes().to_vec());
    assert_no_temp_files(&writable.path);
    let unchanged = harness.state().get_document(&id).unwrap();
    assert_eq!(unchanged.metadata.size_bytes, original.len() as u64);
    assert!(unchanged.metadata.modified_at.is_none());
    assert!(harness.state().is_unsaved(&id));
    assert_eq!(harness.state().document_generation(&id), generation_before);
    assert_eq!(harness.saved.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn command_save_document_rejects_read_only_root_without_side_effects() {
    let read_only = TempRoot::new();
    let path = read_only.path.join("note.md");
    let original = "original";
    fs::write(&path, original.as_bytes()).unwrap();
    let harness = SaveHarness::new(state_with_roots(vec![(read_only.path.clone(), true)]));
    let id = register_document(harness.state(), &path, original);
    harness.state().mark_unsaved(&id);
    let generation_before = harness.state().document_generation(&id);

    assert!(
        save_document_impl(
            harness.state(),
            &harness.handle(),
            &id.0,
            Some("updated".to_string()),
        )
        .await
        .is_err()
    );

    assert_eq!(fs::read(&path).unwrap(), original.as_bytes().to_vec());
    assert_no_temp_files(&read_only.path);
    let unchanged = harness.state().get_document(&id).unwrap();
    assert_eq!(unchanged.metadata.size_bytes, original.len() as u64);
    assert!(unchanged.metadata.modified_at.is_none());
    assert!(harness.state().is_unsaved(&id));
    assert_eq!(harness.state().document_generation(&id), generation_before);
    assert_eq!(harness.saved.load(Ordering::SeqCst), 0);
}

/// writable 親 + read-only 子の入れ子で save_document が子 root を書き換えないこと。
#[tokio::test]
async fn command_save_document_rejects_nested_read_only_child_root() {
    let parent = TempRoot::new();
    let child = parent.path.join("child");
    fs::create_dir_all(&child).unwrap();
    let path = child.join("note.md");
    let original = "original";
    fs::write(&path, original.as_bytes()).unwrap();
    let harness = SaveHarness::new(state_with_roots(vec![
        (parent.path.clone(), false),
        (child, true),
    ]));
    let id = register_document(harness.state(), &path, original);
    harness.state().mark_unsaved(&id);
    let generation_before = harness.state().document_generation(&id);

    let error = save_document_impl(
        harness.state(),
        &harness.handle(),
        &id.0,
        Some("updated".to_string()),
    )
    .await
    .unwrap_err();
    assert_eq!(
        error,
        ipc_error(CoreError::validation(READ_ONLY_ROOT_MESSAGE))
    );

    assert_eq!(fs::read(&path).unwrap(), original.as_bytes().to_vec());
    let unchanged = harness.state().get_document(&id).unwrap();
    assert_eq!(unchanged.metadata.size_bytes, original.len() as u64);
    assert!(harness.state().is_unsaved(&id));
    assert_eq!(harness.state().document_generation(&id), generation_before);
    assert_eq!(harness.saved.load(Ordering::SeqCst), 0);
}

/// read-only 親 + writable 子でも save_document が拒否されること。
#[tokio::test]
async fn command_save_document_rejects_read_only_parent_with_writable_child() {
    let parent = TempRoot::new();
    let child = parent.path.join("child");
    fs::create_dir_all(&child).unwrap();
    let path = child.join("note.md");
    let original = "original";
    fs::write(&path, original.as_bytes()).unwrap();
    let harness = SaveHarness::new(state_with_roots(vec![
        (parent.path.clone(), true),
        (child, false),
    ]));
    let id = register_document(harness.state(), &path, original);
    harness.state().mark_unsaved(&id);
    let generation_before = harness.state().document_generation(&id);

    let error = save_document_impl(
        harness.state(),
        &harness.handle(),
        &id.0,
        Some("updated".to_string()),
    )
    .await
    .unwrap_err();
    assert_eq!(
        error,
        ipc_error(CoreError::validation(READ_ONLY_ROOT_MESSAGE))
    );

    assert_eq!(fs::read(&path).unwrap(), original.as_bytes().to_vec());
    assert!(harness.state().is_unsaved(&id));
    assert_eq!(harness.state().document_generation(&id), generation_before);
    assert_eq!(harness.saved.load(Ordering::SeqCst), 0);
}

/// writable 親 root 内の symlink 経由でも read-only 子 root は書き換えられないこと。
#[cfg(target_os = "linux")]
#[tokio::test]
async fn command_save_document_rejects_symlink_into_read_only_child_root() {
    use std::os::unix::fs::symlink;

    let parent = TempRoot::new();
    let child = parent.path.join("child");
    fs::create_dir_all(&child).unwrap();
    let target = child.join("note.md");
    let original = "protected";
    fs::write(&target, original.as_bytes()).unwrap();
    let link = parent.path.join("link.md");
    if symlink(&target, &link).is_err() {
        return;
    }

    let harness = SaveHarness::new(state_with_roots(vec![
        (parent.path.clone(), false),
        (child, true),
    ]));
    let id = register_document(harness.state(), &link, original);
    harness.state().mark_unsaved(&id);
    let generation_before = harness.state().document_generation(&id);

    let error = save_document_impl(
        harness.state(),
        &harness.handle(),
        &id.0,
        Some("updated".to_string()),
    )
    .await
    .unwrap_err();
    assert_eq!(
        error,
        ipc_error(CoreError::validation(READ_ONLY_ROOT_MESSAGE))
    );

    assert_eq!(fs::read(&target).unwrap(), original.as_bytes().to_vec());
    assert!(harness.state().is_unsaved(&id));
    assert_eq!(harness.state().document_generation(&id), generation_before);
    assert_eq!(harness.saved.load(Ordering::SeqCst), 0);
}

/// CRLF・コメント・キー順を含む front matter 原文が保存後も保持されること。
#[tokio::test]
async fn command_save_document_preserves_front_matter_raw() {
    let writable = TempRoot::new();
    let path = writable.path.join("note.md");
    let original = "---\r\n# 元のコメント\r\nzzz: \"double\"\r\naaa: 'single'\r\n---\r\n# Old\r\n";
    fs::write(&path, original.as_bytes()).unwrap();
    let harness = SaveHarness::new(state_with_roots(vec![(writable.path.clone(), false)]));
    let id = register_document(harness.state(), &path, original);

    save_document_impl(
        harness.state(),
        &harness.handle(),
        &id.0,
        Some("# Changed\r\n".to_string()),
    )
    .await
    .unwrap();

    let expected =
        "---\r\n# 元のコメント\r\nzzz: \"double\"\r\naaa: 'single'\r\n---\r\n# Changed\r\n";
    assert_eq!(fs::read(&path).unwrap(), expected.as_bytes().to_vec());
}

/// atomic_write 完了直後に別スレッドから set_document_content を割り込ませ、
/// 保存が Conflict になる状況を決定論的に作る共通ヘルパ。
async fn save_with_interleaved_edit(
    harness: &SaveHarness,
    id: &DocumentId,
    content: Option<String>,
    edited_text: &str,
) -> String {
    let barrier = Arc::new(std::sync::Barrier::new(2));
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let done_rx = Arc::new(std::sync::Mutex::new(done_rx));

    let editor_state = harness.state.clone();
    let editor_app = harness.handle();
    let editor_id = id.clone();
    let editor_text = edited_text.to_string();
    let editor_barrier = barrier.clone();
    let editor = std::thread::spawn(move || {
        editor_barrier.wait();
        set_document_content_impl(&editor_state, &editor_app, &editor_id.0, editor_text)
            .expect("割り込み編集が成功する");
        done_tx.send(()).unwrap();
    });

    let hook_barrier = barrier.clone();
    harness.state().set_after_atomic_write_hook(move || {
        hook_barrier.wait();
        // 割り込み編集の完了を待ってから保存側の再確認を走らせる。
        done_rx
            .lock()
            .unwrap()
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("割り込みスレッドが編集を完了すること");
    });

    let error = save_document_impl(harness.state(), &harness.handle(), &id.0, content)
        .await
        .expect_err("並行編集があれば Conflict になる");
    editor.join().unwrap();
    error
}

/// 競合後の復元が失敗した場合は Conflict とは別の固定文言を返し、
/// 復元できなかったディスクの状態をそのまま残すこと（R4 指摘対応）。
#[tokio::test]
async fn command_save_document_returns_rollback_error_when_restore_fails() {
    let writable = TempRoot::new();
    let path = writable.path.join("note.md");
    let original = "---\ntitle: Test\n---\n# Old\n";
    fs::write(&path, original.as_bytes()).unwrap();
    let harness = SaveHarness::new(state_with_roots(vec![(writable.path.clone(), false)]));
    let id = register_document(harness.state(), &path, original);
    harness.state().mark_unsaved(&id);
    let generation_before = harness.state().document_generation(&id);

    test_hooks::FAIL_NEXT_RESTORE_WRITE.set(true);
    let error = save_with_interleaved_edit(
        &harness,
        &id,
        Some("# New\n".to_string()),
        "# Interleaved\n",
    )
    .await;

    // 復元失敗は Conflict ではなく storage の固定文言（本文/パスなし）。
    assert_eq!(error, ipc_error(CoreError::storage("injected")));
    assert_ne!(
        error,
        ipc_error(CoreError::Conflict(
            DOCUMENT_SAVE_CONFLICT_MESSAGE.to_string()
        ))
    );
    assert!(!error.contains("note.md"));
    assert!(!error.contains("New"));

    // 復元が失敗したので保存要求の本文がディスクに残る。
    assert_eq!(
        fs::read(&path).unwrap(),
        b"---\ntitle: Test\n---\n# New\n".to_vec()
    );
    assert_no_temp_files(&writable.path);
    // state は割り込み編集の内容のまま（競合時と同じ）。
    let current = harness.state().get_document(&id).unwrap();
    assert_eq!(current.as_text(), Some("# Interleaved\n"));
    assert!(harness.state().is_unsaved(&id));
    assert_eq!(
        harness.state().document_generation(&id),
        generation_before.map(|generation| generation + 1)
    );
    assert_eq!(harness.saved.load(Ordering::SeqCst), 0);
}

/// content=Some の保存中に別編集が入ると、古い snapshot を書き戻さず
/// 固定文言の Conflict を返す（第2cycle R6 / R2-RC01 の回帰 test）。
#[tokio::test]
async fn command_save_document_conflicts_when_edit_interleaves_during_write() {
    let writable = TempRoot::new();
    let path = writable.path.join("note.md");
    let original = "---\ntitle: Test\n---\n# Old\n";
    fs::write(&path, original.as_bytes()).unwrap();
    let harness = SaveHarness::new(state_with_roots(vec![(writable.path.clone(), false)]));
    let id = register_document(harness.state(), &path, original);
    harness.state().mark_unsaved(&id);
    let generation_before = harness.state().document_generation(&id);

    let error = save_with_interleaved_edit(
        &harness,
        &id,
        Some("# New\n".to_string()),
        "# Interleaved\n",
    )
    .await;

    // IPC は固定文言のみ（id / path / 本文は出ない）。
    assert_eq!(
        error,
        ipc_error(CoreError::Conflict(
            DOCUMENT_SAVE_CONFLICT_MESSAGE.to_string()
        ))
    );
    assert!(!error.contains("note.md"));
    assert!(!error.contains("Interleaved"));

    // 最新本文が残り、unsaved も維持され、document-saved は発火しない。
    let current = harness.state().get_document(&id).unwrap();
    assert_eq!(current.as_text(), Some("# Interleaved\n"));
    assert!(harness.state().is_unsaved(&id));
    assert_eq!(
        harness.state().document_generation(&id),
        generation_before.map(|generation| generation + 1),
        "割り込み編集のみが世代を進め、競合保存は進めない"
    );
    assert_eq!(harness.saved.load(Ordering::SeqCst), 0);
    // 競合時はディスクも元内容へ戻り、保存要求の本文は残らない。
    assert_eq!(fs::read(&path).unwrap(), original.as_bytes().to_vec());
    assert_no_temp_files(&writable.path);
}

/// content=None でも await 中の別編集は競合として扱うこと。
#[tokio::test]
async fn command_save_document_without_content_conflicts_on_interleaved_edit() {
    let writable = TempRoot::new();
    let path = writable.path.join("note.md");
    let original = "---\ntitle: Test\n---\n# Old\n";
    fs::write(&path, original.as_bytes()).unwrap();
    let harness = SaveHarness::new(state_with_roots(vec![(writable.path.clone(), false)]));
    let id = register_document(harness.state(), &path, original);
    harness.state().mark_unsaved(&id);
    let generation_before = harness.state().document_generation(&id);

    let error = save_with_interleaved_edit(&harness, &id, None, "# Interleaved\n").await;

    assert_eq!(
        error,
        ipc_error(CoreError::Conflict(
            DOCUMENT_SAVE_CONFLICT_MESSAGE.to_string()
        ))
    );
    let current = harness.state().get_document(&id).unwrap();
    assert_eq!(current.as_text(), Some("# Interleaved\n"));
    assert!(harness.state().is_unsaved(&id));
    assert_eq!(
        harness.state().document_generation(&id),
        generation_before.map(|generation| generation + 1)
    );
    assert_eq!(harness.saved.load(Ordering::SeqCst), 0);
    // content=None でも競合時はディスクを元内容へ戻す。
    assert_eq!(fs::read(&path).unwrap(), original.as_bytes().to_vec());
    assert_no_temp_files(&writable.path);
}

/// 保存前に存在しなかったファイルは、競合時に作成したファイルを削除すること。
#[tokio::test]
async fn command_save_document_conflict_removes_newly_created_file() {
    let writable = TempRoot::new();
    let path = writable.path.join("new.md");
    let original = "# Placeholder\n";
    let harness = SaveHarness::new(state_with_roots(vec![(writable.path.clone(), false)]));
    let id = register_document(harness.state(), &path, original);
    harness.state().mark_unsaved(&id);
    assert!(!path.exists(), "保存前はファイルが存在しない");

    let error = save_with_interleaved_edit(
        &harness,
        &id,
        Some("# New\n".to_string()),
        "# Interleaved\n",
    )
    .await;

    assert_eq!(
        error,
        ipc_error(CoreError::Conflict(
            DOCUMENT_SAVE_CONFLICT_MESSAGE.to_string()
        ))
    );
    assert!(!path.exists(), "競合時は作成したファイルを削除する");
    let entries = fs::read_dir(&writable.path).unwrap().collect::<Vec<_>>();
    assert!(entries.is_empty(), "一時ファイルも残らないこと");
    assert_eq!(harness.saved.load(Ordering::SeqCst), 0);
}

/// content=None の通常保存は本文を保ったまま commit され emit されること。
#[tokio::test]
async fn command_save_document_without_content_keeps_body_and_commits() {
    let writable = TempRoot::new();
    let path = writable.path.join("note.md");
    let original = "---\ntitle: Test\n---\n# Old\n";
    fs::write(&path, original.as_bytes()).unwrap();
    let harness = SaveHarness::new(state_with_roots(vec![(writable.path.clone(), false)]));
    let id = register_document(harness.state(), &path, original);
    harness.state().mark_unsaved(&id);

    save_document_impl(harness.state(), &harness.handle(), &id.0, None)
        .await
        .expect("content=None でも保存できる");

    let current = harness.state().get_document(&id).unwrap();
    assert_eq!(current.as_text(), Some("# Old\n"));
    assert_eq!(current.metadata.size_bytes, original.len() as u64);
    assert!(current.metadata.modified_at.is_some());
    assert_eq!(fs::read(&path).unwrap(), original.as_bytes().to_vec());
    assert!(!harness.state().is_unsaved(&id));
    assert_eq!(harness.saved.load(Ordering::SeqCst), 1);
}

/// 再確認後〜コミット直前に force close が割り込んでも、古い保存が
/// 削除済み文書を復活させないこと（R4 high の回帰 test）。
#[tokio::test]
async fn command_save_document_does_not_resurrect_document_closed_before_commit() {
    let writable = TempRoot::new();
    let path = writable.path.join("note.md");
    let original = "---\ntitle: Test\n---\n# Old\n";
    fs::write(&path, original.as_bytes()).unwrap();
    let harness = SaveHarness::new(state_with_roots(vec![(writable.path.clone(), false)]));
    let id = register_document(harness.state(), &path, original);
    harness.state().mark_unsaved(&id);
    let generation_before = harness.state().document_generation(&id).unwrap();

    let barrier = Arc::new(std::sync::Barrier::new(2));
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let done_rx = Arc::new(std::sync::Mutex::new(done_rx));

    let closer_state = harness.state.clone();
    let closer_id = id.clone();
    let closer_barrier = barrier.clone();
    let closer = std::thread::spawn(move || {
        closer_barrier.wait();
        closer_state
            .close_document_atomic(&closer_id, true)
            .expect("force close が成功する");
        done_tx.send(()).unwrap();
    });

    let hook_barrier = barrier.clone();
    harness.state().set_before_commit_saved_hook(move || {
        hook_barrier.wait();
        done_rx
            .lock()
            .unwrap()
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("force close スレッドが完了すること");
    });

    let error = save_document_impl(
        harness.state(),
        &harness.handle(),
        &id.0,
        Some("# New\n".to_string()),
    )
    .await
    .expect_err("閉じられた文書への保存は Conflict になる");

    assert_eq!(
        error,
        ipc_error(CoreError::Conflict(
            DOCUMENT_SAVE_CONFLICT_MESSAGE.to_string()
        ))
    );
    closer.join().unwrap();

    assert!(
        harness.state().get_document(&id).is_none(),
        "文書は復活しない"
    );
    assert_eq!(
        harness.state().document_generation(&id),
        Some(generation_before + 1),
        "close で 1 回だけ世代が進み、競合保存は進めない"
    );
    assert!(
        !harness.state().is_unsaved(&id),
        "close が孤立フラグを掃除する"
    );
    assert_eq!(harness.saved.load(Ordering::SeqCst), 0);
    // CAS 失敗（force close 検知）でもディスクを元内容へ戻す。
    assert_eq!(fs::read(&path).unwrap(), original.as_bytes().to_vec());
    assert_no_temp_files(&writable.path);
}

/// 書き込み直後に force close が割り込み、再確認前に文書が消えても
/// ディスクを元内容へ戻すこと。
#[tokio::test]
async fn command_save_document_restores_disk_when_closed_after_write() {
    let writable = TempRoot::new();
    let path = writable.path.join("note.md");
    let original = "---\ntitle: Test\n---\n# Old\n";
    fs::write(&path, original.as_bytes()).unwrap();
    let harness = SaveHarness::new(state_with_roots(vec![(writable.path.clone(), false)]));
    let id = register_document(harness.state(), &path, original);
    harness.state().mark_unsaved(&id);

    let close_state = harness.state.clone();
    let close_id = id.clone();
    harness.state().set_after_atomic_write_hook(move || {
        close_state
            .close_document_atomic(&close_id, true)
            .expect("force close が成功する");
    });

    let error = save_document_impl(
        harness.state(),
        &harness.handle(),
        &id.0,
        Some("# New\n".to_string()),
    )
    .await
    .expect_err("閉じられた文書への保存は失敗する");

    assert_eq!(
        error,
        ipc_error(CoreError::DocumentNotFound(
            DOCUMENT_NOT_FOUND_MESSAGE.to_string()
        ))
    );
    assert!(harness.state().get_document(&id).is_none());
    assert_eq!(fs::read(&path).unwrap(), original.as_bytes().to_vec());
    assert_no_temp_files(&writable.path);
    assert_eq!(harness.saved.load(Ordering::SeqCst), 0);
}
