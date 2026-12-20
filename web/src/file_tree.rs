//! file_tree module (split from web/src/lib.rs).

// Shared crate-level imports used by this module.
use crate::ai::is_desktop_runtime;
use crate::config::{internal_error, invoke_update};
use crate::errors::CommandError;
use leptos::prelude::*;
use leptos_router::hooks::use_navigate;
use wasm_bindgen::prelude::*;

/// `read_directory` の IPC 境界 DTO。desktop の `FileEntryView` と同じ
/// 6 フィールドだけを持ち、`path` は持たない（ADR-0350）。
///
/// 生 path / path 由来 id を DOM と status へ出さないため、未知フィールドは
/// 受け付けない。DOM へ表示するのは `name` と `is_dir` だけである。
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub(crate) struct FileEntryView {
    pub(crate) name: String,
    pub(crate) is_dir: bool,
    pub(crate) size: Option<u64>,
    /// desktop は `chrono::DateTime<Utc>` を RFC3339 文字列で送る。
    pub(crate) modified: Option<String>,
    pub(crate) format: Option<String>,
    pub(crate) mime_type: Option<String>,
}

/// 一覧取得失敗時に status へ出す固定日本語文言。
/// IPC の code / message や path は一切含めない。
pub(crate) const FILE_TREE_LOAD_ERROR_MESSAGE: &str = "ファイル一覧を取得できませんでした";

/// 失敗文言を一箇所へ固定するための helper（unit test からも参照する）。
pub(crate) fn file_tree_error_status_message() -> &'static str {
    FILE_TREE_LOAD_ERROR_MESSAGE
}

/// ホーム下部の文書ブラウザの読み込み状態。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileTreeLoadState {
    Idle,
    Loading,
    Loaded,
    Failed,
}

/// 文書ブラウザは接続済みデスクトップで一覧取得に成功した場合のみ表示する。
pub(crate) fn document_browser_visible(is_desktop: bool, state: FileTreeLoadState) -> bool {
    is_desktop && state == FileTreeLoadState::Loaded
}

/// read_directory の引数を一箇所で組み立てる（path は既定 root の空文字固定）。
pub(crate) fn file_tree_request() -> serde_json::Value {
    serde_json::json!({
        "path": "",
        "options": {
            "include_hidden": false,
            "recursive": false,
            "max_entries": 200,
            "format_filter": null
        }
    })
}

/// `read_directory` を呼び出して mirror へ変換する。
///
/// 引数の `path` は空文字（既定 root）固定。IPC の生エラーは保持せず、
/// 呼び出し側は成否だけを見て固定文言を表示する。
pub(crate) async fn fetch_file_entries() -> Result<Vec<FileEntryView>, CommandError> {
    let args: JsValue =
        serde_wasm_bindgen::to_value(&file_tree_request()).map_err(|_| internal_error())?;
    let value = invoke_update("read_directory", &args).await?;
    serde_wasm_bindgen::from_value(value).map_err(|_| internal_error())
}

/// `open_document` の返り値 mirror。id は desktop が採番した不透明 UUID だけを取り、
/// format / title / size_bytes 等は受け取らない（本文・サイズは status / DOM へ出さない）。
#[derive(serde::Deserialize, Debug, Clone)]
pub(crate) struct OpenedDocumentView {
    pub(crate) id: String,
}

/// 文書を開けなかったときの固定日本語文言。IPC の code / message / path は出さない。
pub(crate) const FILE_TREE_OPEN_ERROR_MESSAGE: &str = "文書を開けませんでした";

/// id が UUID かを判定する。route へ差し込む前に検証し、path 由来の文字列を
/// `/editor/<id>` へ連結しない。
pub(crate) fn is_uuid_id(id: &str) -> bool {
    uuid::Uuid::parse_str(id).is_ok()
}

/// read_directory が返した名前 1 個が論理キーとして安全かを判定する。
/// 絶対パス・`/`・`\\`・`..`・`~`・制御文字を拒否する。
pub(crate) fn is_safe_logical_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains("..")
        && !name.starts_with('~')
        && !name.chars().any(char::is_control)
}

/// root 相対の論理キーを組み立てる。名前セグメントだけを `/` で連結し、
/// 危険なセグメントが 1 つでもあれば `None`（fail-closed）。
pub(crate) fn join_logical_names(parts: &[&str]) -> Option<String> {
    if parts.is_empty() || parts.iter().any(|part| !is_safe_logical_name(part)) {
        return None;
    }
    Some(parts.join("/"))
}

/// FileTree 1 行の論理キー。現在の一覧は既定 root 直下なので名前 1 セグメント。
pub(crate) fn file_tree_logical_key(name: &str) -> Option<String> {
    join_logical_names(&[name])
}

/// `open_document` を論理キーで呼び、成功した DocumentView.id（UUID）を返す。
pub(crate) async fn open_document_by_key(key: &str) -> Result<String, CommandError> {
    let args: JsValue = serde_wasm_bindgen::to_value(&serde_json::json!({ "path": key }))
        .map_err(|_| internal_error())?;
    let value = invoke_update("open_document", &args).await?;
    serde_wasm_bindgen::from_value::<OpenedDocumentView>(value)
        .map(|view| view.id)
        .map_err(|_| internal_error())
}

/// `get_document_content` を呼び、本文文字列だけを返す。
pub(crate) async fn fetch_document_content(id: &str) -> Result<String, CommandError> {
    let args: JsValue = serde_wasm_bindgen::to_value(&serde_json::json!({ "id": id }))
        .map_err(|_| internal_error())?;
    let value = invoke_update("get_document_content", &args).await?;
    serde_wasm_bindgen::from_value(value).map_err(|_| internal_error())
}

/// 文書ブラウザ（デスクトップ接続時のみ表示）。
#[component]
pub(crate) fn DocumentBrowser() -> impl IntoView {
    let is_desktop = is_desktop_runtime();
    let entries = RwSignal::new(Vec::<FileEntryView>::new());
    let status = RwSignal::new(String::new());
    let load_state = RwSignal::new(if is_desktop {
        FileTreeLoadState::Loading
    } else {
        FileTreeLoadState::Idle
    });

    Effect::new(move |_| {
        if !is_desktop {
            load_state.set(FileTreeLoadState::Idle);
            return;
        }
        wasm_bindgen_futures::spawn_local(async move {
            match fetch_file_entries().await {
                Ok(list) => {
                    entries.set(list);
                    status.set(String::new());
                    load_state.set(FileTreeLoadState::Loaded);
                }
                Err(_) => {
                    entries.set(Vec::new());
                    status.set(file_tree_error_status_message().to_string());
                    load_state.set(FileTreeLoadState::Failed);
                }
            }
        });
    });

    view! {
        <Show when=move || document_browser_visible(is_desktop, load_state.get())>
            <section class="document-browser">
                <h2>"文書"</h2>
                <div class="file-tree">
                    <FileTree entries=entries status=status/>
                </div>
            </section>
        </Show>
    }
}

/// File tree component
///
/// `read_directory` の実 IPC 結果を mirror 経由で受け取り、`name` と
/// `is_dir` だけを DOM へ表示する（生 path / path 由来 id は出さない）。
#[component]
pub(crate) fn FileTree(
    entries: RwSignal<Vec<FileEntryView>>,
    status: RwSignal<String>,
) -> impl IntoView {
    let navigate = use_navigate();
    // open 実行中の連続クリックを抑止し、古い非同期結果が新しい遷移を
    // 上書きしないよう世代で無効化する。
    let opening = RwSignal::new(false);
    let open_generation = RwSignal::new(0_u32);

    view! {
        <div class="file-tree-view">
            <ul class="file-tree-entries">
                {move || {
                    let items: Vec<AnyView> = if entries.get().is_empty() {
                        vec![view! {
                            <li class="file-tree-placeholder">"ファイル一覧は空です"</li>
                        }
                        .into_view()
                        .into_any()]
                    } else {
                        entries
                            .get()
                            .into_iter()
                            .map(|entry| {
                                let is_dir = entry.is_dir;
                                let name_for_click = entry.name.clone();
                                let name_for_label = entry.name.clone();
                                let navigate_for_row = navigate.clone();
                                let status_for_row = status;
                                let opening_for_row = opening;
                                let generation_for_row = open_generation;
                                view! {
                                    <li class="file-tree-entry" data-is-dir=if is_dir { "true" } else { "false" }>
                                        <button
                                            type="button"
                                            class="file-tree-button"
                                            aria-label=format!(
                                                "{} {}",
                                                if is_dir { "フォルダー" } else { "ファイル" },
                                                name_for_label,
                                            )
                                            on:click=move |_: web_sys::MouseEvent| {
                                                if is_dir {
                                                    return;
                                                }
                                                if !is_desktop_runtime() {
                                                    status_for_row.set(FILE_TREE_OPEN_ERROR_MESSAGE.to_string());
                                                    return;
                                                }
                                                if opening_for_row.get_untracked() {
                                                    return;
                                                }
                                                let Some(key) = file_tree_logical_key(&name_for_click) else {
                                                    status_for_row.set(FILE_TREE_OPEN_ERROR_MESSAGE.to_string());
                                                    return;
                                                };
                                                opening_for_row.set(true);
                                                let generation = generation_for_row
                                                    .get_untracked()
                                                    .wrapping_add(1);
                                                generation_for_row.set(generation);
                                                let navigate = navigate_for_row.clone();
                                                let status = status_for_row;
                                                let opening = opening_for_row;
                                                let generation_cell = generation_for_row;
                                                wasm_bindgen_futures::spawn_local(async move {
                                                    let result = open_document_by_key(&key).await;
                                                    // より新しい open が始まっていたら結果を捨てる。
                                                    if generation_cell.get_untracked() != generation {
                                                        return;
                                                    }
                                                    opening.set(false);
                                                    match result {
                                                        Ok(id) if is_uuid_id(&id) => {
                                                            navigate(
                                                                &format!("/editor/{id}"),
                                                                leptos_router::NavigateOptions::default(),
                                                            );
                                                        }
                                                        _ => status.set(FILE_TREE_OPEN_ERROR_MESSAGE.to_string()),
                                                    }
                                                });
                                            }
                                        >
                                            <span class="file-tree-name">{entry.name}</span>
                                            <span class="file-tree-kind">{if is_dir { "dir" } else { "file" }}</span>
                                        </button>
                                    </li>
                                }
                                .into_view()
                                .into_any()
                            })
                            .collect::<Vec<_>>()
                    };
                    items
                }}
            </ul>
            <p class="file-tree-status" role="status" aria-live="polite">{move || status.get()}</p>
        </div>
    }
}

#[cfg(test)]
mod file_tree_view_tests {
    use super::{
        FileEntryView, FileTreeLoadState, OpenedDocumentView, document_browser_visible,
        file_tree_error_status_message, file_tree_logical_key, file_tree_request, is_uuid_id,
        join_logical_names,
    };

    fn sample_json() -> serde_json::Value {
        serde_json::json!({
            "name": "notes.md",
            "is_dir": false,
            "size": 12,
            "modified": "2026-01-01T00:00:00Z",
            "format": "markdown",
            "mime_type": "text/markdown"
        })
    }

    #[test]
    fn mirror_has_desktop_fields_and_no_path() {
        let view: FileEntryView = serde_json::from_value(sample_json()).expect("valid view");
        assert_eq!(view.name, "notes.md");
        assert!(!view.is_dir);
        let value = serde_json::to_value(&view).expect("serialize mirror");
        let object = value.as_object().expect("object");
        for key in ["name", "is_dir", "size", "modified", "format", "mime_type"] {
            assert!(object.contains_key(key), "missing field: {key}");
        }
        assert_eq!(object.len(), 6);
        assert!(!object.contains_key("path"), "mirror must not carry path");
    }

    #[test]
    fn mirror_rejects_path_field() {
        let mut json = sample_json();
        json.as_object_mut()
            .expect("object")
            .insert("path".to_string(), serde_json::json!("should-not-be-kept"));
        assert!(serde_json::from_value::<FileEntryView>(json).is_err());
    }

    #[test]
    fn file_tree_request_uses_empty_root_path() {
        let request = file_tree_request();
        assert_eq!(request["path"].as_str(), Some(""));
        assert_eq!(request["options"]["max_entries"].as_u64(), Some(200));
        assert_eq!(request["options"]["recursive"].as_bool(), Some(false));
        assert!(!request.to_string().contains("/home"));
    }

    #[test]
    fn failure_status_message_is_fixed() {
        assert_eq!(
            file_tree_error_status_message(),
            "ファイル一覧を取得できませんでした"
        );
    }

    #[test]
    fn document_browser_only_visible_for_loaded_desktop() {
        assert!(document_browser_visible(true, FileTreeLoadState::Loaded));
        assert!(!document_browser_visible(true, FileTreeLoadState::Loading));
        assert!(!document_browser_visible(true, FileTreeLoadState::Failed));
        assert!(!document_browser_visible(true, FileTreeLoadState::Idle));
        assert!(!document_browser_visible(false, FileTreeLoadState::Loaded));
    }

    #[test]
    fn logical_key_uses_name_only_without_path_or_username() {
        let key = file_tree_logical_key("notes.md").expect("valid name");
        assert_eq!(key, "notes.md");
        assert!(!key.contains('/'), "{key}");
        assert!(!key.contains(".."), "{key}");
        assert!(!key.contains("alice"), "{key}");
        assert!(!key.starts_with('/'), "{key}");
        // 複数セグメントを渡した場合も区切りは `/` だけ、名前は 1 セグメントずつ。
        assert_eq!(
            join_logical_names(&["docs", "notes.md"]).as_deref(),
            Some("docs/notes.md")
        );
    }

    #[test]
    fn logical_key_rejects_absolute_path_parent_and_username() {
        for name in [
            "/home/alice/notes.md",
            "C:\\Users\\alice\\notes.md",
            "../notes.md",
            "..",
            ".",
            "docs/notes.md",
            "~notes.md",
            "a\u{0000}b",
        ] {
            assert!(
                file_tree_logical_key(name).is_none(),
                "危険な名前は論理キーにしない: {name}"
            );
        }
        assert!(join_logical_names(&[]).is_none());
        assert!(join_logical_names(&["docs", "..", "notes.md"]).is_none());
    }

    #[test]
    fn opened_document_view_uses_validated_uuid_id() {
        let json = serde_json::json!({
            "id": "3f4c9a2e-6b7d-4c81-9f0a-2b5d8e1c7a44",
            "format": "markdown",
            "title": "Node",
            "size_bytes": 12
        });
        let view: OpenedDocumentView = serde_json::from_value(json).expect("valid view");
        assert!(is_uuid_id(&view.id));
        assert!(!is_uuid_id("../../settings"));
        assert!(!is_uuid_id("/home/alice/notes.md"));
    }
}
