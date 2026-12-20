use super::*;
use openrustbooks_core::AppConfig;
use std::fs;
use tauri::Listener;
use tauri::test::mock_app;

#[test]
fn relative_path_under_root_is_allowed() {
    let temp = TempRoot::new();
    let resolved = resolve_within_roots(&temp.roots(), Path::new("sub/nested/file.txt")).unwrap();
    assert_eq!(
        resolved.path,
        temp.path
            .canonicalize()
            .unwrap()
            .join("sub/nested/file.txt")
    );
    assert!(!resolved.read_only);
}

#[test]
fn parent_dir_escape_is_rejected() {
    let temp = TempRoot::new();
    assert!(resolve_within_roots(&temp.roots(), Path::new("../escape")).is_err());
    assert!(resolve_within_roots(&temp.roots(), Path::new("sub/../../escape")).is_err());
}

#[test]
fn absolute_path_outside_root_is_rejected() {
    let temp = TempRoot::new();
    let outside = TempRoot::new();
    let abs = outside.path.canonicalize().unwrap().join("secret.txt");
    assert!(resolve_within_roots(&temp.roots(), &abs).is_err());
}

#[test]
fn absolute_path_under_root_is_allowed() {
    let temp = TempRoot::new();
    let abs = temp.path.canonicalize().unwrap().join("inside.txt");
    fs::write(&abs, b"ok").unwrap();
    let resolved = resolve_within_roots(&temp.roots(), &abs).unwrap();
    assert_eq!(resolved.path, abs);
}

#[test]
fn empty_local_roots_is_rejected() {
    let error = resolve_within_roots(&[], Path::new("file.txt")).unwrap_err();
    assert!(error.to_string().contains("No storage root configured"));
}

#[test]
fn nonexistent_new_file_is_allowed() {
    let temp = TempRoot::new();
    // 親ディレクトリも未作成でも、root 配下なら許可する
    let new_file = temp
        .path
        .canonicalize()
        .unwrap()
        .join("new_dir/new_file.txt");
    let resolved = resolve_within_roots(&temp.roots(), &new_file).unwrap();
    assert_eq!(resolved.path, new_file);
}

#[test]
fn relative_root_is_rejected() {
    let temp = TempRoot::new();
    let mut roots = temp.roots();
    roots[0].path = PathBuf::from("relative/root");
    let error = resolve_within_roots(&roots, Path::new("file.txt")).unwrap_err();
    assert!(error.to_string().contains("absolute"));
}

#[test]
fn nonexistent_root_is_rejected() {
    let temp = TempRoot::new();
    let mut roots = temp.roots();
    roots[0].path = temp.path.join("no-such-root");
    let error = resolve_within_roots(&roots, Path::new("file.txt")).unwrap_err();
    assert!(error.to_string().contains("does not exist"));
}

#[test]
fn file_as_root_is_rejected() {
    let temp = TempRoot::new();
    let file = temp.path.join("not-a-dir.txt");
    fs::write(&file, b"x").unwrap();
    let mut roots = temp.roots();
    roots[0].path = file;
    let error = resolve_within_roots(&roots, Path::new("file.txt")).unwrap_err();
    assert!(error.to_string().contains("not a directory"));
}

/// read-only root 単体は固定文言で拒否する（fail-closed）。
#[test]
fn read_only_root_is_rejected_with_fixed_message() {
    let temp = TempRoot::new();
    let abs = temp.path.canonicalize().unwrap().join("inside.txt");
    fs::write(&abs, b"ok").unwrap();
    let mut roots = temp.roots();
    roots[0].read_only = true;
    let error = resolve_within_roots(&roots, &abs).unwrap_err();
    assert_eq!(
        error.to_string(),
        format!("Validation error: {READ_ONLY_ROOT_MESSAGE}")
    );
}

/// writable 親 + read-only 子の入れ子では、設定順がどちらでも子の拒否が無視されないこと。
#[test]
fn nested_read_only_child_is_rejected_in_both_orders() {
    let parent = TempRoot::new();
    let child = parent.path.join("child");
    fs::create_dir_all(&child).unwrap();
    let file = child.join("note.txt");
    fs::write(&file, b"protected").unwrap();

    let writable_parent = root_config(parent.path.clone(), false);
    let read_only_child = root_config(child, true);
    for roots in [
        vec![writable_parent.clone(), read_only_child.clone()],
        vec![read_only_child, writable_parent],
    ] {
        // 相対パス・絶対パスのどちらでも拒否されること。
        for path in [PathBuf::from("child/note.txt"), file.clone()] {
            let error = resolve_within_roots(&roots, &path).unwrap_err();
            assert_eq!(
                error.to_string(),
                format!("Validation error: {READ_ONLY_ROOT_MESSAGE}")
            );
        }
    }
}

/// read-only 親 + writable 子でも、親が候補に残るため拒否されること。
#[test]
fn read_only_parent_with_writable_child_is_rejected() {
    let parent = TempRoot::new();
    let child = parent.path.join("child");
    fs::create_dir_all(&child).unwrap();
    let file = child.join("note.txt");
    fs::write(&file, b"protected").unwrap();
    let roots = vec![
        root_config(parent.path.clone(), true),
        root_config(child, false),
    ];

    let error = resolve_within_roots(&roots, &file).unwrap_err();
    assert_eq!(
        error.to_string(),
        format!("Validation error: {READ_ONLY_ROOT_MESSAGE}")
    );
}

/// 単一の writable root は従来どおり許可され、解決済みパスが返ること。
#[test]
fn single_writable_root_is_allowed() {
    let temp = TempRoot::new();
    let file = temp.path.canonicalize().unwrap().join("note.txt");
    fs::write(&file, b"ok").unwrap();

    let resolved = resolve_within_roots(&temp.roots(), &file).unwrap();
    assert_eq!(resolved.path, file);
    assert!(!resolved.read_only);
}

/// 複数 root が設定されていても、すべての root の外は拒否されること。
#[test]
fn path_outside_all_roots_is_rejected() {
    let parent = TempRoot::new();
    let child = parent.path.join("child");
    fs::create_dir_all(&child).unwrap();
    let outside = TempRoot::new();
    let file = outside.path.join("secret.txt");
    let roots = vec![
        root_config(parent.path.clone(), false),
        root_config(child, false),
    ];

    assert!(resolve_within_roots(&roots, &file).is_err());
    assert!(resolve_within_roots(&roots, Path::new("../escape")).is_err());
}

/// writable 親 root 内の symlink で read-only 子 root を指しても拒否されること。
#[cfg(target_os = "linux")]
#[test]
fn symlink_into_read_only_child_root_is_rejected() {
    use std::os::unix::fs::symlink;

    let parent = TempRoot::new();
    let child = parent.path.join("child");
    fs::create_dir_all(&child).unwrap();
    let target = child.join("target.txt");
    fs::write(&target, b"protected").unwrap();
    let link = parent.path.join("link.txt");
    if symlink(&target, &link).is_err() {
        return; // symlink を作成できない環境ではスキップ
    }

    let roots = vec![
        root_config(parent.path.clone(), false),
        root_config(child, true),
    ];
    let error = resolve_within_roots(&roots, &link).unwrap_err();
    assert_eq!(
        error.to_string(),
        format!("Validation error: {READ_ONLY_ROOT_MESSAGE}")
    );
}

/// DocumentNotFound の id（path 由来）が IPC 文字列へ漏れないこと。
#[test]
fn document_ipc_error_string_never_contains_id_or_path() {
    let secret_id = "/home/user/secret/private.epub";
    let rendered = ipc_error(CoreError::DocumentNotFound(secret_id.to_string()));

    assert_eq!(rendered, "Internal configuration error");
    assert!(!rendered.contains(secret_id));
    assert!(!rendered.contains("private.epub"));
}

/// DocumentView の JSON にパス／URL／extra が出ず、表示用フィールドは残ること。
#[test]
fn document_view_json_never_exposes_path_or_host_details() {
    use std::collections::BTreeSet;

    let mut metadata = DocumentMetadata::new(
        DocumentId::from_string("opaque-id".to_string()),
        DocumentFormat::Markdown,
    );
    metadata.title = Some("Secret Notes".to_string());
    metadata.size_bytes = 42;
    metadata.path = Some(PathBuf::from("/home/user/secret/private.epub"));
    metadata.extra.insert(
        "host_path".to_string(),
        serde_json::json!("/home/user/secret"),
    );
    let document = Document {
        metadata,
        content: DocumentContent::Text("body".to_string()),
    };

    let json = serde_json::to_value(DocumentView::from(&document)).unwrap();
    assert_eq!(json["id"], "opaque-id");
    assert_eq!(json["format"], "markdown");
    assert_eq!(json["title"], "Secret Notes");
    assert_eq!(json["size_bytes"], 42);
    let keys: BTreeSet<&str> = json
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        BTreeSet::from([
            "id",
            "format",
            "title",
            "author",
            "created_at",
            "modified_at",
            "size_bytes",
        ])
    );

    let raw = json.to_string();
    for forbidden in ["/home", "TEST_USER", "private.epub", "host_path"] {
        assert!(!raw.contains(forbidden), "leaked: {forbidden}");
    }
}

/// open_document の返り値と document-opened ペイロードに生 path が出ないこと。
#[tokio::test]
async fn open_document_ipc_boundary_never_exposes_raw_path() {
    let root = TempRoot::new();
    let file_path = root.path.join("private-note.md");
    fs::write(&file_path, "# hello").unwrap();
    let state = state_with_roots(vec![(root.path.clone(), false)]);
    let app = mock_app();
    let payloads = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    app.listen("document-opened", {
        let payloads = payloads.clone();
        move |event: tauri::Event| {
            payloads.lock().unwrap().push(event.payload().to_string());
        }
    });

    let view = open_document_impl(&state, app.handle(), file_path.to_string_lossy().as_ref())
        .await
        .expect("root 配下のファイルは開けること");

    let raw_path = file_path.to_string_lossy();
    let returned = serde_json::to_string(&view).unwrap();
    assert!(!returned.contains(raw_path.as_ref()), "返り値に生 path");
    assert!(returned.contains("\"title\":\"private-note\""));
    assert!(returned.contains("\"format\":\"markdown\""));

    let captured = payloads.lock().unwrap();
    assert_eq!(captured.len(), 1, "document-opened は 1 回だけ発火");
    let payload = &captured[0];
    assert!(!payload.contains(raw_path.as_ref()), "emit に生 path");
    assert!(!payload.contains("private-note.md"), "id が path 由来");
    assert!(payload.contains("\"title\":\"private-note\""));
    assert!(payload.contains("\"format\":\"markdown\""));
}

#[test]
fn error_messages_do_not_include_paths() {
    let temp = TempRoot::new();
    let outside = TempRoot::new();
    let root = temp
        .path
        .canonicalize()
        .unwrap()
        .to_string_lossy()
        .to_string();
    let outside_path = outside
        .path
        .canonicalize()
        .unwrap()
        .to_string_lossy()
        .to_string();
    let outside_abs = PathBuf::from(&outside_path).join("secret.txt");

    let errors = [
        resolve_within_roots(&temp.roots(), Path::new("../escape")).unwrap_err(),
        resolve_within_roots(&temp.roots(), Path::new("sub/../../escape")).unwrap_err(),
        resolve_within_roots(&temp.roots(), &outside_abs).unwrap_err(),
    ];
    for error in errors {
        let message = error.to_string();
        assert!(!message.contains(&root));
        assert!(!message.contains(&outside_path));
    }
}

/// 上限ちょうどは許可し、1 バイト超だけを固定文言の Validation で拒否する。
#[test]
fn read_size_limit_accepts_boundary_and_rejects_one_byte_over() {
    validate_read_size(DEFAULT_MAX_READ_BYTES, DEFAULT_MAX_READ_BYTES)
        .expect("上限ちょうどは許可される");

    let error = validate_read_size(DEFAULT_MAX_READ_BYTES + 1, DEFAULT_MAX_READ_BYTES)
        .expect_err("1 バイト超は拒否される");
    match error {
        CoreError::Validation(message) => assert_eq!(message, READ_SIZE_EXCEEDED_MESSAGE),
        other => panic!("expected Validation error, got {other:?}"),
    }

    let rendered = CoreError::validation(READ_SIZE_EXCEEDED_MESSAGE).to_string();
    assert!(!rendered.contains("268435456"));
    assert!(!rendered.contains("256"));
}

/// 実ファイルが上限を超えた場合、単一ハンドル上の有界読み取りでパス・サイズを漏らさず拒否すること。
#[tokio::test]
async fn read_string_bounded_rejects_oversized_file_without_path_or_size() {
    let temp = TempRoot::new();
    let file_name = "secret-note.md";
    let path = temp.path.join(file_name);
    fs::write(&path, b"0123456789").unwrap();

    let error = read_string_bounded(&path, 4)
        .await
        .expect_err("4 バイト超のファイルは拒否される");
    let rendered = error.to_string();
    assert!(rendered.contains(READ_SIZE_EXCEEDED_MESSAGE));
    assert!(!rendered.contains(file_name));
    assert!(!rendered.contains(temp.path.to_string_lossy().as_ref()));
    assert!(!rendered.contains("10"));
    assert!(!rendered.contains('4'));

    // 上限ちょうどは許可される。
    let loaded = read_string_bounded(&path, 10)
        .await
        .expect("上限ちょうどは許可される");
    assert_eq!(loaded, "0123456789");

    // 1 バイト超過は拒否される。
    let one_over = read_bytes_bounded(&path, 9)
        .await
        .expect_err("1 バイト超過は拒否される");
    assert!(one_over.to_string().contains(READ_SIZE_EXCEEDED_MESSAGE));
}

/// `open_document` と同じ構築経路、`save_document` と同じ `full_text` で
/// 編集なしの open→save が元バイト列を保持することを固定する。
fn assert_open_save_round_trip(original: &str) {
    let temp = TempRoot::new();
    let path = temp.path.join("note.md");
    fs::write(&path, original.as_bytes()).unwrap();

    // open: ファイルを読み、本番と同じヘルパーで Document を構築する。
    let loaded = fs::read_to_string(&path).unwrap();
    let document = document_from_loaded_text(
        DocumentId::from_string("note.md".to_string()),
        DocumentFormat::Markdown,
        loaded,
        Some(path.clone()),
        Some("note".to_string()),
    );

    // save: 編集せず full_text を書き出し、バイト単位で一致を確認する。
    let saved = document.full_text().unwrap();
    fs::write(&path, saved.as_bytes()).unwrap();
    assert_eq!(fs::read(&path).unwrap(), original.as_bytes().to_vec());
}

#[test]
fn open_save_round_trip_preserves_crlf_and_trailing_newline() {
    assert_open_save_round_trip("---\r\ntitle: Test\r\n---\r\n\r\n# Hello\r\n");
}

#[test]
fn open_save_round_trip_preserves_yaml_comments_and_key_order() {
    assert_open_save_round_trip(
        "---\n# 元のコメント\nzzz: \"double\"\naaa: 'single'\nn: 001\n---\nbody\n",
    );
}

#[test]
fn open_save_round_trip_preserves_missing_trailing_newline() {
    assert_open_save_round_trip("---\ntitle: Test\n---\n# Hello");
}

#[tokio::test]
async fn read_bytes_bounded_rejects_directory() {
    let root = TempRoot::new();
    let dir = root.path.join("subdir");
    fs::create_dir(&dir).unwrap();

    let err = read_bytes_bounded(&dir, DEFAULT_MAX_READ_BYTES)
        .await
        .expect_err("ディレクトリは読み取れない");
    assert!(matches!(err, CoreError::Validation(_)));
}

#[cfg(unix)]
#[tokio::test]
async fn read_bytes_bounded_and_open_document_reject_fifo_without_hanging() {
    let root = TempRoot::new();
    let fifo = root.path.join("named.fifo");
    let status = std::process::Command::new("mkfifo").arg(&fifo).status();
    let Ok(status) = status else {
        return;
    };
    if !status.success() {
        return;
    }

    let bounded = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        read_bytes_bounded(&fifo, DEFAULT_MAX_READ_BYTES),
    )
    .await
    .expect("FIFO の read_bytes_bounded はハングせず即座に返ること");
    assert!(matches!(bounded, Err(CoreError::Validation(_))));

    let mut config = AppConfig::default();
    config.storage.local_roots = root.roots();
    let state = AppState::new(config);
    let app = mock_app();
    let opened = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        open_document_impl(&state, app.handle(), "named.fifo"),
    )
    .await
    .expect("FIFO の open_document はハングせず即座に返ること");
    assert!(opened.is_err());
}
