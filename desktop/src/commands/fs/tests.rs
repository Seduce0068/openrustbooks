use super::*;
use openrustbooks_core::{AppConfig, config::LocalRootConfig, io::MOVE_DESTINATION_EXISTS_MESSAGE};
use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};
use tauri::{Listener, test::MockRuntime, test::mock_app};

static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

struct TempRoot {
    path: PathBuf,
}

impl TempRoot {
    fn new() -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "openrustbooks-fs-test-{}-{}",
            std::process::id(),
            id
        ));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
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

#[tokio::test]
async fn create_storage_keeps_read_only_flag_per_root() {
    let read_only_root = TempRoot::new();
    let writable_root = TempRoot::new();
    let state = state_with_roots(vec![
        (read_only_root.path.clone(), true),
        (writable_root.path.clone(), false),
    ]);

    let storages = create_storage(&state).await.unwrap();

    assert_eq!(storages.len(), 2);
    assert_eq!(storages[0].root(), read_only_root.path.as_path());
    assert!(storages[0].is_read_only());
    assert_eq!(storages[1].root(), writable_root.path.as_path());
    assert!(!storages[1].is_read_only());
}

/// read_only root は固定文言で拒否し、writable root は許可すること（R3-AU01）。
#[tokio::test]
async fn read_only_root_is_rejected_and_writable_root_is_allowed() {
    let read_only_root = TempRoot::new();
    let writable_root = TempRoot::new();
    fs::write(read_only_root.path.join("note.txt"), b"locked").unwrap();
    let state = state_with_roots(vec![
        (read_only_root.path.clone(), true),
        (writable_root.path.clone(), false),
    ]);
    let storages = create_storage(&state).await.unwrap();

    let rejected = resolve_target_storage(&storages, Path::new("note.txt"))
        .expect_err("read-only root への操作は拒否されること");
    assert_eq!(
        rejected.to_string(),
        format!("Validation error: {READ_ONLY_ROOT_MESSAGE}")
    );
    assert!(!rejected.to_string().contains("note.txt"));

    // 未作成の相対パスは既定 root（設定順の先頭）に解決されるため、
    // read-only が先頭にある設定では拒否される。
    let rejected_new = resolve_target_storage(&storages, Path::new("new.txt"))
        .expect_err("既定 root が read-only なら未作成パスも拒否されること");
    assert_eq!(
        rejected_new.to_string(),
        format!("Validation error: {READ_ONLY_ROOT_MESSAGE}")
    );

    // writable root 配下の絶対パス（未作成でも）は許可する（document.rs と同じ意味論）。
    let absolute = writable_root.path.join("absolute.txt");
    let accepted_absolute =
        resolve_target_storage(&storages, &absolute).expect("root 配下の絶対パスも許可されること");
    assert_eq!(
        accepted_absolute.storage.root(),
        writable_root.path.as_path()
    );
    assert!(!accepted_absolute.storage.is_read_only());

    // 内容は変化していないこと。
    assert_eq!(
        fs::read(read_only_root.path.join("note.txt")).unwrap(),
        b"locked".to_vec()
    );
}

/// 親 root と子 root が重なる場合は最長（最深）の root を選ぶこと。
#[tokio::test]
async fn deepest_matching_root_is_selected() {
    let parent = TempRoot::new();
    let child = parent.path.join("child");
    fs::create_dir_all(&child).unwrap();
    // 両方の root から見て配下にあるファイルを用意する。
    let shared = parent.path.join("child/note.txt");
    fs::write(&shared, b"shared").unwrap();
    let state = state_with_roots(vec![(parent.path.clone(), false), (child.clone(), false)]);
    let storages = create_storage(&state).await.unwrap();

    let resolved = resolve_target_storage(&storages, &shared)
        .expect("両方 writable なら最深 root が選ばれること");
    assert_eq!(resolved.storage.root(), child.as_path());
    assert_eq!(resolved.path, shared.canonicalize().unwrap());
}

/// 候補に read-only root が一つでもあれば固定文言で拒否すること（R4 指摘）。
#[tokio::test]
async fn read_only_candidate_is_rejected_fail_closed() {
    let parent = TempRoot::new();
    let child = parent.path.join("child");
    fs::create_dir_all(&child).unwrap();
    let state = state_with_roots(vec![(parent.path.clone(), false), (child.clone(), true)]);
    let storages = create_storage(&state).await.unwrap();

    // 相対パスは親 root にも子 root にも解決され得る。
    let relative = resolve_target_storage(&storages, Path::new("child/new.txt"))
        .expect_err("子 root が read-only なら拒否されること");
    assert_eq!(
        relative.to_string(),
        format!("Validation error: {READ_ONLY_ROOT_MESSAGE}")
    );

    // 絶対パスでも親 root 経由の経路を塞ぐ。
    let absolute = child.join("absolute.txt");
    let absolute_error = resolve_target_storage(&storages, &absolute)
        .expect_err("絶対パスでも子 root が read-only なら拒否されること");
    assert_eq!(
        absolute_error.to_string(),
        format!("Validation error: {READ_ONLY_ROOT_MESSAGE}")
    );
}

#[tokio::test]
async fn path_outside_all_roots_is_rejected() {
    let root = TempRoot::new();
    let outside = TempRoot::new();
    let state = state_with_roots(vec![(root.path.clone(), false)]);
    let storages = create_storage(&state).await.unwrap();

    assert!(
        resolve_target_storage(&storages, Path::new("../escape")).is_err(),
        "親ディレクトリ traversal は拒否されること"
    );
    let absolute_outside = outside.path.join("secret.txt");
    assert!(
        resolve_target_storage(&storages, &absolute_outside).is_err(),
        "root 外の絶対パスは拒否されること"
    );
}

/// root 自身は汎用の "Path escapes storage root" ではなく専用固定文言で拒否されること（R4 指摘）。
#[tokio::test]
async fn resolve_target_storage_rejects_root_with_dedicated_message() {
    let root = TempRoot::new();
    let state = state_with_roots(vec![(root.path.clone(), false)]);
    let storages = create_storage(&state).await.unwrap();
    let canonical = root.path.canonicalize().unwrap();

    for target in [PathBuf::from("."), canonical] {
        let error = resolve_target_storage(&storages, &target).expect_err("root 自身は拒否される");
        let rendered = error.to_string();
        assert_eq!(
            rendered,
            format!("Validation error: {STORAGE_ROOT_OPERATION_MESSAGE}")
        );
        assert!(
            !rendered.contains("escapes"),
            "汎用の脱出文言を使わないこと"
        );
    }
}

/// command 本体（`*_impl`）を実際の AppHandle / MockRuntime で呼ぶ harness。
/// emit されたイベント数とペイロードを記録する。
struct CommandHarness {
    app: tauri::App<MockRuntime>,
    state: Arc<AppState>,
    created: Arc<AtomicUsize>,
    deleted: Arc<AtomicUsize>,
    renamed: Arc<AtomicUsize>,
    payloads: Arc<std::sync::Mutex<Vec<(String, String)>>>,
}

impl CommandHarness {
    fn new(state: AppState) -> Self {
        let app = mock_app();
        let created = Arc::new(AtomicUsize::new(0));
        let deleted = Arc::new(AtomicUsize::new(0));
        let renamed = Arc::new(AtomicUsize::new(0));
        let payloads = Arc::new(std::sync::Mutex::new(Vec::new()));

        app.listen("file-created", {
            let counter = created.clone();
            let payloads = payloads.clone();
            move |event: tauri::Event| {
                counter.fetch_add(1, Ordering::SeqCst);
                payloads
                    .lock()
                    .unwrap()
                    .push(("file-created".to_string(), event.payload().to_string()));
            }
        });
        app.listen("file-deleted", {
            let counter = deleted.clone();
            let payloads = payloads.clone();
            move |event: tauri::Event| {
                counter.fetch_add(1, Ordering::SeqCst);
                payloads
                    .lock()
                    .unwrap()
                    .push(("file-deleted".to_string(), event.payload().to_string()));
            }
        });
        app.listen("file-renamed", {
            let counter = renamed.clone();
            let payloads = payloads.clone();
            move |event: tauri::Event| {
                counter.fetch_add(1, Ordering::SeqCst);
                payloads
                    .lock()
                    .unwrap()
                    .push(("file-renamed".to_string(), event.payload().to_string()));
            }
        });

        Self {
            app,
            state: Arc::new(state),
            created,
            deleted,
            renamed,
            payloads,
        }
    }

    fn payloads(&self) -> Vec<(String, String)> {
        self.payloads.lock().unwrap().clone()
    }

    fn state(&self) -> &AppState {
        self.state.as_ref()
    }

    fn handle(&self) -> tauri::AppHandle<MockRuntime> {
        self.app.handle().clone()
    }
}

/// ディレクトリ構造とファイル内容のスナップショット（副作用検証用）。
fn snapshot(root: &Path) -> Vec<String> {
    fn visit(dir: &Path, prefix: &str, out: &mut Vec<String>) {
        let mut entries: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| {
                (
                    entry.file_name().to_string_lossy().into_owned(),
                    entry.path(),
                )
            })
            .collect();
        entries.sort_by(|left, right| left.0.cmp(&right.0));
        for (name, path) in entries {
            let relative = format!("{prefix}{name}");
            if path.is_dir() {
                out.push(format!("d:{relative}"));
                visit(&path, &format!("{relative}/"), out);
            } else {
                out.push(format!("f:{relative}:{:?}", fs::read(&path).unwrap()));
            }
        }
    }

    let mut entries = Vec::new();
    visit(root, "", &mut entries);
    entries
}

fn assert_read_only_error(result: Result<impl std::fmt::Debug, String>) {
    let error = result.expect_err("read-only root への操作は拒否されること");
    // 内部向け Display ではなく、IPC 固定文言へ変換されていること。
    assert_eq!(
        error,
        ipc_error(CoreError::validation(READ_ONLY_ROOT_MESSAGE))
    );
}

/// writable root では command が成功し、イベントが発火すること（emit 検証の基準）。
#[tokio::test]
async fn command_create_file_on_writable_root_succeeds_and_emits() {
    let writable = TempRoot::new();
    let state = state_with_roots(vec![(writable.path.clone(), false)]);
    let harness = CommandHarness::new(state);

    create_file_impl(
        harness.state(),
        &harness.handle(),
        "new.txt".to_string(),
        Some("hello".to_string()),
    )
    .await
    .expect("writable root への作成は成功する");

    assert!(writable.path.join("new.txt").exists());
    assert_eq!(harness.created.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn command_create_file_rejects_read_only_root_without_side_effects() {
    let read_only = TempRoot::new();
    fs::create_dir_all(read_only.path.join("protected")).unwrap();
    fs::write(read_only.path.join("locked.txt"), b"original").unwrap();
    let writable = TempRoot::new();
    let state = state_with_roots(vec![
        (read_only.path.clone(), true),
        (writable.path.clone(), false),
    ]);
    let harness = CommandHarness::new(state);
    let before = snapshot(&read_only.path);

    assert_read_only_error(
        create_file_impl(
            harness.state(),
            &harness.handle(),
            "protected/injected.txt".to_string(),
            Some("bad".to_string()),
        )
        .await,
    );

    assert_eq!(
        snapshot(&read_only.path),
        before,
        "ファイル・ディレクトリが変化しないこと"
    );
    assert_eq!(
        fs::read(read_only.path.join("locked.txt")).unwrap(),
        b"original".to_vec()
    );
    assert_eq!(
        harness.created.load(Ordering::SeqCst),
        0,
        "emit されないこと"
    );
}

#[tokio::test]
async fn command_delete_file_rejects_read_only_root_without_side_effects() {
    let read_only = TempRoot::new();
    fs::write(read_only.path.join("locked.txt"), b"original").unwrap();
    let state = state_with_roots(vec![(read_only.path.clone(), true)]);
    let harness = CommandHarness::new(state);
    let before = snapshot(&read_only.path);

    assert_read_only_error(
        delete_file_impl(
            harness.state(),
            &harness.handle(),
            "locked.txt".to_string(),
            None,
        )
        .await,
    );

    assert_eq!(snapshot(&read_only.path), before);
    assert_eq!(harness.deleted.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn command_rename_file_rejects_read_only_root_without_side_effects() {
    let read_only = TempRoot::new();
    fs::write(read_only.path.join("locked.txt"), b"original").unwrap();
    let state = state_with_roots(vec![(read_only.path.clone(), true)]);
    let harness = CommandHarness::new(state);
    let before = snapshot(&read_only.path);

    assert_read_only_error(
        rename_file_impl(
            harness.state(),
            &harness.handle(),
            "locked.txt".to_string(),
            "renamed.txt".to_string(),
            None,
        )
        .await,
    );

    assert_eq!(snapshot(&read_only.path), before);
    assert_eq!(harness.renamed.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn command_nested_read_only_child_root_rejects_create_and_rename() {
    let parent = TempRoot::new();
    let child = parent.path.join("child");
    fs::create_dir_all(&child).unwrap();
    fs::write(parent.path.join("movable.txt"), b"keep").unwrap();
    let state = state_with_roots(vec![(parent.path.clone(), false), (child.clone(), true)]);
    let harness = CommandHarness::new(state);
    let before = snapshot(&parent.path);

    // 親 root が writable でも、相対パスから子 read-only root への作成は拒否。
    assert_read_only_error(
        create_file_impl(
            harness.state(),
            &harness.handle(),
            "child/injected.txt".to_string(),
            Some("bad".to_string()),
        )
        .await,
    );
    // 絶対パスでも同じく拒否。
    let absolute = child.join("absolute.txt");
    assert_read_only_error(
        create_file_impl(
            harness.state(),
            &harness.handle(),
            absolute.to_string_lossy().into_owned(),
            Some("bad".to_string()),
        )
        .await,
    );

    // 移動元は親 root の絶対パスにして、移動先の子 root が拒否理由であることを確認する。
    let from = parent.path.join("movable.txt");
    assert_read_only_error(
        rename_file_impl(
            harness.state(),
            &harness.handle(),
            from.to_string_lossy().into_owned(),
            "child/moved.txt".to_string(),
            None,
        )
        .await,
    );

    assert_eq!(snapshot(&parent.path), before);
    assert_eq!(harness.created.load(Ordering::SeqCst), 0);
    assert_eq!(harness.renamed.load(Ordering::SeqCst), 0);
}

/// writable 親 root 内の symlink 経由で read-only 子 root を変更できないこと（R4 再レビュー high）。
#[cfg(target_os = "linux")]
#[tokio::test]
async fn command_symlink_into_read_only_child_root_is_rejected() {
    use std::os::unix::fs::symlink;

    let parent = TempRoot::new();
    let child = parent.path.join("child");
    fs::create_dir_all(&child).unwrap();
    let target = child.join("target.txt");
    fs::write(&target, b"protected").unwrap();

    // 親 root 内に子 root（およびその実ファイル）を指す symlink を置く。
    let dir_link = parent.path.join("link");
    if symlink(&child, &dir_link).is_err() {
        return; // symlink を作成できない環境ではスキップ
    }
    let file_link = parent.path.join("link.txt");
    symlink(&target, &file_link).unwrap();

    let state = state_with_roots(vec![(parent.path.clone(), false), (child.clone(), true)]);
    let harness = CommandHarness::new(state);

    // symlink ディレクトリ経由の新規作成（絶対パス）を拒否。
    let injected = dir_link.join("injected.txt");
    assert_read_only_error(
        create_file_impl(
            harness.state(),
            &harness.handle(),
            injected.to_string_lossy().into_owned(),
            Some("bad".to_string()),
        )
        .await,
    );
    assert!(!target.parent().unwrap().join("injected.txt").exists());

    // symlink ファイル経由の削除で read-only の実ファイルが消えないこと。
    assert_read_only_error(
        delete_file_impl(
            harness.state(),
            &harness.handle(),
            file_link.to_string_lossy().into_owned(),
            None,
        )
        .await,
    );
    assert_eq!(fs::read(&target).unwrap(), b"protected".to_vec());

    // symlink ディレクトリ経由の移動も拒否。
    let from = parent.path.join("movable.txt");
    fs::write(&from, b"keep").unwrap();
    let before_rename = snapshot(&parent.path);
    let to = dir_link.join("renamed.txt");
    assert_read_only_error(
        rename_file_impl(
            harness.state(),
            &harness.handle(),
            from.to_string_lossy().into_owned(),
            to.to_string_lossy().into_owned(),
            None,
        )
        .await,
    );

    assert_eq!(snapshot(&parent.path), before_rename);
    assert_eq!(harness.created.load(Ordering::SeqCst), 0);
    assert_eq!(harness.deleted.load(Ordering::SeqCst), 0);
    assert_eq!(harness.renamed.load(Ordering::SeqCst), 0);
}

/// fs コマンドが返す String に、host 上の絶対パスやファイル名が現れないこと。
#[test]
fn fs_ipc_error_string_never_contains_host_path() {
    let host_path = "/home/user/secret/private.epub";
    let raw = CoreError::from(std::io::Error::other(format!("failed to read {host_path}")));
    let rendered = ipc_error(raw);

    assert_eq!(rendered, "Configuration storage failed");
    assert!(!rendered.contains(host_path));
    assert!(!rendered.contains("private.epub"));
}

/// FileEntryView の JSON に path やホスト情報が出ず、name / format 等は残ること。
#[test]
fn file_entry_view_json_never_exposes_raw_path() {
    use std::collections::BTreeSet;

    let entry = FileEntry {
        name: "note.txt".to_string(),
        path: PathBuf::from("/home/user/secret/note.txt"),
        is_dir: false,
        size: Some(12),
        modified: None,
        format: Some(DocumentFormat::Txt),
        mime_type: Some("text/plain".to_string()),
    };
    let json = serde_json::to_value(FileEntryView::from(entry)).unwrap();
    assert_eq!(json["name"], "note.txt");
    assert_eq!(json["format"], "txt");
    assert_eq!(json["size"], 12);
    assert_eq!(json["mime_type"], "text/plain");
    let keys: BTreeSet<&str> = json
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        BTreeSet::from(["name", "is_dir", "size", "modified", "format", "mime_type"])
    );

    let raw = json.to_string();
    for forbidden in ["/home", "TEST_USER", "secret", "\"path\""] {
        assert!(!raw.contains(forbidden), "leaked: {forbidden}");
    }
}

/// fs コマンドの返り値・emit ペイロードに生 path が出ないこと。
#[tokio::test]
async fn fs_ipc_views_and_events_never_expose_host_path() {
    let root = TempRoot::new();
    let state = state_with_roots(vec![(root.path.clone(), false)]);
    let harness = CommandHarness::new(state);
    let raw_root = root.path.to_string_lossy().into_owned();

    // read_directory の境界変換（内部ロジックは変更しない）。
    fs::write(root.path.join("note.txt"), b"hello").unwrap();
    let entries = read_directory_impl(harness.state(), ".".to_string(), None)
        .await
        .expect("一覧できること");
    let views: Vec<FileEntryView> = entries.into_iter().map(FileEntryView::from).collect();
    let listing = serde_json::to_string(&views).unwrap();
    assert!(!listing.contains(&raw_root), "一覧に生 path");
    assert!(!listing.contains("/home"), "一覧に /home");
    assert!(listing.contains("\"name\":\"note.txt\""));

    create_file_impl(
        harness.state(),
        &harness.handle(),
        "fresh.txt".to_string(),
        Some("x".to_string()),
    )
    .await
    .expect("作成できること");
    delete_file_impl(
        harness.state(),
        &harness.handle(),
        "fresh.txt".to_string(),
        None,
    )
    .await
    .expect("削除できること");
    rename_file_impl(
        harness.state(),
        &harness.handle(),
        "note.txt".to_string(),
        "renamed.txt".to_string(),
        None,
    )
    .await
    .expect("移動できること");

    let payloads = harness.payloads();
    assert_eq!(payloads.len(), 3, "各イベントが 1 回ずつ発火");
    for (event, payload) in &payloads {
        assert!(!payload.contains(&raw_root), "{event} に生 path");
        assert!(!payload.contains("/home"), "{event} に /home");
        assert!(!payload.contains("TEST_USER"), "{event} にユーザー名");
    }
    assert!(payloads[0].1.contains("\"name\":\"fresh.txt\""));
    assert!(payloads[1].1.contains("\"name\":\"fresh.txt\""));
    assert!(payloads[2].1.contains("\"from\":\"note.txt\""));
    assert!(payloads[2].1.contains("\"to\":\"renamed.txt\""));
}

/// root 拒否が IPC 固定文言へ変換されることを検証する。
fn assert_root_operation_error(result: Result<impl std::fmt::Debug, String>) {
    let error = result.expect_err("root 自身への操作は拒否されること");
    assert_eq!(
        error,
        ipc_error(CoreError::validation(STORAGE_ROOT_OPERATION_MESSAGE))
    );
}

/// root 自身の削除が固定文言で拒否され、emit も副作用も起きないこと（R2-ER01）。
#[tokio::test]
async fn command_delete_file_rejects_storage_root_without_emit() {
    let root = TempRoot::new();
    fs::write(root.path.join("keep.txt"), b"keep").unwrap();
    let state = state_with_roots(vec![(root.path.clone(), false)]);
    let harness = CommandHarness::new(state);
    let before = snapshot(&root.path);

    let canonical = root.path.canonicalize().unwrap();
    for target in [PathBuf::from("."), canonical] {
        assert_root_operation_error(
            delete_file_impl(
                harness.state(),
                &harness.handle(),
                target.to_string_lossy().into_owned(),
                Some(true),
            )
            .await,
        );
    }

    assert!(root.path.exists(), "root 自身が消えていないこと");
    assert_eq!(snapshot(&root.path), before);
    assert_eq!(harness.deleted.load(Ordering::SeqCst), 0);
}

/// root 自身を移動元・移動先にした rename が拒否され、emit も副作用も起きないこと。
#[tokio::test]
async fn command_rename_file_rejects_storage_root_without_emit() {
    let root = TempRoot::new();
    fs::write(root.path.join("keep.txt"), b"keep").unwrap();
    let state = state_with_roots(vec![(root.path.clone(), false)]);
    let harness = CommandHarness::new(state);
    let before = snapshot(&root.path);
    let root_string = root
        .path
        .canonicalize()
        .unwrap()
        .to_string_lossy()
        .into_owned();

    assert_root_operation_error(
        rename_file_impl(
            harness.state(),
            &harness.handle(),
            root_string.clone(),
            "moved.txt".to_string(),
            None,
        )
        .await,
    );
    assert_root_operation_error(
        rename_file_impl(
            harness.state(),
            &harness.handle(),
            "keep.txt".to_string(),
            root_string,
            None,
        )
        .await,
    );
    assert_root_operation_error(
        rename_file_impl(
            harness.state(),
            &harness.handle(),
            ".".to_string(),
            "moved.txt".to_string(),
            None,
        )
        .await,
    );

    assert!(root.path.exists(), "root 自身が消えていないこと");
    assert_eq!(snapshot(&root.path), before);
    assert_eq!(harness.renamed.load(Ordering::SeqCst), 0);
}

/// overwrite=false の rename が既存宛先を保持し、emit しないこと。
#[tokio::test]
async fn command_rename_without_overwrite_preserves_destination_without_emit() {
    let root = TempRoot::new();
    fs::write(root.path.join("source.txt"), b"source").unwrap();
    fs::write(root.path.join("existing.txt"), b"original").unwrap();
    let state = state_with_roots(vec![(root.path.clone(), false)]);
    let harness = CommandHarness::new(state);
    let before = snapshot(&root.path);

    let error = rename_file_impl(
        harness.state(),
        &harness.handle(),
        "source.txt".to_string(),
        "existing.txt".to_string(),
        Some(false),
    )
    .await
    .expect_err("overwrite=false は既存宛先を拒否する");
    assert_eq!(
        error,
        ipc_error(CoreError::validation(MOVE_DESTINATION_EXISTS_MESSAGE))
    );

    assert_eq!(snapshot(&root.path), before);
    assert_eq!(harness.renamed.load(Ordering::SeqCst), 0);
}

/// 一覧結果のファイル名をソートして比較用の文字列にする。
fn entry_names(entries: &[FileEntry]) -> Vec<String> {
    let mut names: Vec<String> = entries.iter().map(|entry| entry.name.clone()).collect();
    names.sort();
    names
}

/// 2 番目以降の root を絶対パスで一覧できること。
#[tokio::test]
async fn read_directory_resolves_absolute_path_to_second_root() {
    let first = TempRoot::new();
    let second = TempRoot::new();
    fs::create_dir_all(second.path.join("sub")).unwrap();
    fs::write(second.path.join("sub/note.txt"), b"second").unwrap();
    fs::write(first.path.join("first.txt"), b"first").unwrap();
    let state = state_with_roots(vec![
        (first.path.clone(), false),
        (second.path.clone(), false),
    ]);

    let entries = read_directory_impl(
        &state,
        second.path.join("sub").to_string_lossy().into_owned(),
        None,
    )
    .await
    .expect("2 番目の root 配下を絶対パスで一覧できること");

    assert_eq!(entry_names(&entries), vec!["note.txt".to_string()]);
}

/// writable 親 + read-only 子（両順）を絶対 / 相対パスで一覧できること。
#[tokio::test]
async fn read_directory_lists_read_only_child_root_in_both_orders() {
    let parent = TempRoot::new();
    let child = parent.path.join("child");
    fs::create_dir_all(child.join("sub")).unwrap();
    fs::write(child.join("sub/note.txt"), b"locked").unwrap();
    // 親 root にも同名ディレクトリを作り、最深 root が選ばれることを確認する。
    fs::create_dir_all(parent.path.join("sub")).unwrap();

    for roots in [
        vec![(parent.path.clone(), false), (child.clone(), true)],
        vec![(child.clone(), true), (parent.path.clone(), false)],
    ] {
        let state = state_with_roots(roots);

        let absolute = read_directory_impl(
            &state,
            child.join("sub").to_string_lossy().into_owned(),
            None,
        )
        .await
        .expect("read-only 子 root の絶対パス一覧は許可されること");
        assert_eq!(entry_names(&absolute), vec!["note.txt".to_string()]);

        let relative = read_directory_impl(&state, "sub".to_string(), None)
            .await
            .expect("相対パスは最深 root に解決されること");
        assert_eq!(entry_names(&relative), vec!["note.txt".to_string()]);
    }
}

/// 単一 root の root 自身とサブディレクトリを一覧できること。
#[tokio::test]
async fn read_directory_lists_single_root_and_its_subdirectory() {
    let root = TempRoot::new();
    fs::create_dir_all(root.path.join("sub")).unwrap();
    fs::write(root.path.join("sub/note.txt"), b"data").unwrap();
    let state = state_with_roots(vec![(root.path.clone(), false)]);

    let root_entries = read_directory_impl(&state, ".".to_string(), None)
        .await
        .expect("root 自身の一覧は許可されること");
    assert_eq!(entry_names(&root_entries), vec!["sub".to_string()]);

    let sub_entries = read_directory_impl(&state, "sub".to_string(), None)
        .await
        .expect("サブディレクトリの一覧は許可されること");
    assert_eq!(entry_names(&sub_entries), vec!["note.txt".to_string()]);
}

/// read-only の単一 root からも一覧できること（従来どおりの読み取り許可）。
#[tokio::test]
async fn read_directory_allows_read_only_single_root() {
    let root = TempRoot::new();
    fs::write(root.path.join("locked.txt"), b"locked").unwrap();
    let state = state_with_roots(vec![(root.path.clone(), true)]);

    for path in [".".to_string(), root.path.to_string_lossy().into_owned()] {
        let entries = read_directory_impl(&state, path, None)
            .await
            .expect("read-only root の一覧は許可されること");
        assert_eq!(entry_names(&entries), vec!["locked.txt".to_string()]);
    }
}

/// root 外の絶対パス・親 traversal は拒否されること。
#[tokio::test]
async fn read_directory_rejects_path_outside_all_roots() {
    let root = TempRoot::new();
    let outside = TempRoot::new();
    let state = state_with_roots(vec![(root.path.clone(), false)]);

    for path in [
        outside.path.to_string_lossy().into_owned(),
        "../escape".to_string(),
    ] {
        let error = read_directory_impl(&state, path, None)
            .await
            .expect_err("root 外のパスは拒否されること");
        assert_eq!(
            error,
            ipc_error(CoreError::validation("Path escapes storage root"))
        );
    }
}

/// writable 親 root 内の symlink 経由で read-only 子 root を一覧できること。
#[cfg(target_os = "linux")]
#[tokio::test]
async fn read_directory_lists_read_only_child_root_via_symlink() {
    use std::os::unix::fs::symlink;

    let parent = TempRoot::new();
    let child = parent.path.join("child");
    fs::create_dir_all(child.join("sub")).unwrap();
    fs::write(child.join("sub/note.txt"), b"locked").unwrap();
    let dir_link = parent.path.join("link");
    if symlink(&child, &dir_link).is_err() {
        return; // symlink を作成できない環境ではスキップ
    }

    let state = state_with_roots(vec![(parent.path.clone(), false), (child.clone(), true)]);
    let entries = read_directory_impl(
        &state,
        dir_link.join("sub").to_string_lossy().into_owned(),
        None,
    )
    .await
    .expect("symlink 経由で read-only 子 root を一覧できること");
    assert_eq!(entry_names(&entries), vec!["note.txt".to_string()]);
}

/// dangling symlink（ファイル・ディレクトリ）経由で storage root 外へ作成できないこと（CWE-59）。
#[cfg(target_os = "linux")]
#[tokio::test]
async fn dangling_symlinks_escaping_storage_root_are_rejected() {
    use std::os::unix::fs::symlink;
    use tauri::test::mock_app;

    let root = TempRoot::new();
    let outside = TempRoot::new();
    let outside_file = outside.path.join("escaped.txt");
    let outside_dir = outside.path.join("escaped-dir");

    let file_link = root.path.join("dangling-file");
    let dir_link = root.path.join("dangling-dir");
    if symlink(&outside_file, &file_link).is_err() {
        return;
    }
    symlink(&outside_dir, &dir_link).unwrap();

    let state = state_with_roots(vec![(root.path.clone(), false)]);
    let app = mock_app();
    let handle = app.handle();

    assert!(
        create_file_impl(
            &state,
            handle,
            file_link.to_string_lossy().into_owned(),
            Some("evil".to_string()),
        )
        .await
        .is_err()
    );
    assert!(!outside_file.exists());

    assert!(
        create_file_impl(
            &state,
            handle,
            dir_link.join("child.txt").to_string_lossy().into_owned(),
            Some("evil".to_string()),
        )
        .await
        .is_err()
    );
    assert!(!outside_dir.exists());
}

/// ある writable root 内の symlink 経由で別の writable storage root 自体を削除できないこと。
#[cfg(target_os = "linux")]
#[tokio::test]
async fn symlink_to_another_storage_root_cannot_delete_that_root() {
    use std::os::unix::fs::symlink;
    use tauri::test::mock_app;

    let root_a = TempRoot::new();
    let root_b = TempRoot::new();
    let link = root_a.path.join("link-to-b");
    if symlink(&root_b.path, &link).is_err() {
        return;
    }

    let state = state_with_roots(vec![
        (root_a.path.clone(), false),
        (root_b.path.clone(), false),
    ]);
    let app = mock_app();
    let handle = app.handle();

    let err = delete_file_impl(
        &state,
        handle,
        link.to_string_lossy().into_owned(),
        Some(true),
    )
    .await
    .expect_err("別 storage root への symlink 削除は拒否されること");
    assert_eq!(
        err,
        ipc_error(CoreError::validation(STORAGE_ROOT_OPERATION_MESSAGE))
    );
    assert!(root_b.path.exists());
}
