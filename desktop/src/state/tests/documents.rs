use super::*;
use openrustbooks_core::document::{DocumentContent, DocumentFormat, DocumentMetadata};

#[test]
fn unsaved_changes_state_transitions() {
    let state = AppState::new(AppConfig::default());
    let document = sample_document("doc-1");
    let id = document.metadata.id.clone();

    assert!(!state.has_unsaved_changes());

    state.add_document(document);
    assert!(state.get_document(&id).is_some());
    assert!(!state.is_unsaved(&id));

    state.mark_unsaved(&id);
    assert!(state.is_unsaved(&id));
    assert!(state.has_unsaved_changes());

    state.mark_saved(&id);
    assert!(!state.is_unsaved(&id));
    assert!(!state.has_unsaved_changes());

    assert!(state.remove_document(&id).is_some());
    assert!(state.get_document(&id).is_none());
    assert!(!state.has_unsaved_changes());
}

#[test]
fn remove_document_clears_unsaved_flag() {
    let state = AppState::new(AppConfig::default());
    let document = sample_document("doc-remove-unsaved");
    let id = document.metadata.id.clone();

    state.add_document(document);
    state.mark_unsaved(&id);
    assert!(state.is_unsaved(&id));
    assert!(state.has_unsaved_changes());

    // force close 相当: mark_saved を挟まずに削除してもフラグは消える。
    assert!(state.remove_document(&id).is_some());
    assert!(state.get_document(&id).is_none());
    assert!(!state.is_unsaved(&id));
    assert!(!state.has_unsaved_changes());
}

#[test]
fn remove_document_clears_orphaned_unsaved_flag() {
    let state = AppState::new(AppConfig::default());
    let orphan = sample_document("doc-orphan-unsaved");
    let id = orphan.metadata.id.clone();

    // documents に登録せずに unsaved フラグだけ立てる（孤立フラグ）。
    state.mark_unsaved(&id);
    assert!(state.is_unsaved(&id));
    assert!(state.has_unsaved_changes());

    // 文書が無くても remove_document は孤立フラグを掃除する。
    assert!(state.remove_document(&id).is_none());
    assert!(!state.is_unsaved(&id));
    assert!(!state.has_unsaved_changes());
}

/// force=false の unsaved 拒否は固定文言の Validation で、状態は一切変化しない。
#[test]
fn close_document_atomic_rejects_unsaved_without_force() {
    let state = AppState::new(AppConfig::default());
    let document = sample_document("doc-atomic-unsaved");
    let id = document.metadata.id.clone();
    state.add_document(document);
    state.mark_unsaved(&id);

    let error = state
        .close_document_atomic(&id, false)
        .expect_err("unsaved 文書は force なしで拒否される");
    match error {
        CoreError::Validation(message) => assert_eq!(message, DOCUMENT_UNSAVED_MESSAGE),
        other => panic!("expected Validation, got {other:?}"),
    }
    assert!(state.get_document(&id).is_some(), "文書は削除されない");
    assert!(state.is_unsaved(&id), "フラグも残る");
    assert!(state.has_unsaved_changes());
}

/// add_document は文書ごとに世代を前進させ、文書と世代を同時に読めること。
#[test]
fn add_document_advances_generation_and_exposes_consistent_pair() {
    let state = AppState::new(AppConfig::default());
    let id = DocumentId::from_string("doc-generation-basic".to_string());
    assert_eq!(state.document_generation(&id), None);
    assert!(state.document_with_generation(&id).is_none());

    state.add_document(sample_document("doc-generation-basic"));
    let (document, first) = state.document_with_generation(&id).unwrap();
    assert_eq!(document.as_text(), Some("sample"));
    assert_eq!(first, 1);

    let mut edited = document;
    *edited.as_text_mut().unwrap() = "second".to_string();
    state.add_document(edited);
    let (document, second) = state.document_with_generation(&id).unwrap();
    assert_eq!(document.as_text(), Some("second"));
    assert_eq!(second, first + 1);
    assert_eq!(state.document_generation(&id), Some(second));
}

/// 成功時のみ文書・世代・unsaved が更新されること。
#[test]
fn commit_saved_document_success_updates_document_and_generation() {
    let state = AppState::new(AppConfig::default());
    let id = DocumentId::from_string("doc-save-cas-ok".to_string());
    state.add_document(sample_document("doc-save-cas-ok"));
    state.mark_unsaved(&id);
    let (_, expected) = state.document_with_generation(&id).unwrap();

    let mut saved = sample_document("doc-save-cas-ok");
    *saved.as_text_mut().unwrap() = "saved".to_string();
    saved.metadata.size_bytes = 5;
    state
        .commit_saved_document(&id, expected, saved)
        .expect("期待世代が一致すればコミットできる");

    let (current, generation) = state.document_with_generation(&id).unwrap();
    assert_eq!(current.as_text(), Some("saved"));
    assert_eq!(current.metadata.size_bytes, 5);
    assert_eq!(generation, expected + 1);
    assert!(!state.is_unsaved(&id));
}

/// 古い expected でのコミットは固定文言の Conflict になり、変更がないこと。
#[test]
fn commit_saved_document_stale_generation_conflicts_without_changes() {
    let state = AppState::new(AppConfig::default());
    let id = DocumentId::from_string("doc-save-cas-conflict".to_string());
    state.add_document(sample_document("doc-save-cas-conflict"));
    let (snapshot, expected) = state.document_with_generation(&id).unwrap();

    // 保存中の並行編集を再現（add_document が世代を前進させる）。
    let mut edited = snapshot.clone();
    *edited.as_text_mut().unwrap() = "edited".to_string();
    state.add_document(edited);
    state.mark_unsaved(&id);
    let (_, after_edit) = state.document_with_generation(&id).unwrap();

    let mut stale = snapshot;
    *stale.as_text_mut().unwrap() = "stale".to_string();
    let error = state
        .commit_saved_document(&id, expected, stale)
        .expect_err("古い世代は競合する");
    match error {
        CoreError::Conflict(message) => {
            assert_eq!(message, DOCUMENT_SAVE_CONFLICT_MESSAGE);
        }
        other => panic!("expected Conflict, got {other:?}"),
    }

    let (current, generation) = state.document_with_generation(&id).unwrap();
    assert_eq!(current.as_text(), Some("edited"), "最新本文が残る");
    assert_eq!(generation, after_edit, "競合で世代は進まない");
    assert!(state.is_unsaved(&id), "競合で unsaved は残る");
}

/// close 後に古い expected でコミットしても文書が復活しないこと。
#[test]
fn commit_saved_document_after_close_conflicts_without_resurrection() {
    let state = AppState::new(AppConfig::default());
    let id = DocumentId::from_string("doc-save-cas-closed".to_string());
    state.add_document(sample_document("doc-save-cas-closed"));
    let (snapshot, expected) = state.document_with_generation(&id).unwrap();

    state.close_document_atomic(&id, true).unwrap();
    assert!(state.get_document(&id).is_none());
    let closed_generation = state.document_generation(&id).unwrap();
    assert_eq!(closed_generation, expected + 1, "close で世代が前進する");

    let error = state
        .commit_saved_document(&id, expected, snapshot)
        .expect_err("閉じた文書への古いコミットは競合する");
    assert!(matches!(error, CoreError::Conflict(_)));
    assert!(state.get_document(&id).is_none(), "文書は復活しない");
    assert_eq!(state.document_generation(&id), Some(closed_generation));
}

/// 保存済み文書は force=false で削除され、unsaved キーも掃除される（通常系の維持）。
#[test]
fn close_document_atomic_removes_saved_document() {
    let state = AppState::new(AppConfig::default());
    let document = sample_document("doc-atomic-saved");
    let id = document.metadata.id.clone();
    state.add_document(document);
    state.mark_saved(&id);

    let removed = state
        .close_document_atomic(&id, false)
        .expect("保存済みは閉じられる");
    assert!(removed.is_some());
    assert!(state.get_document(&id).is_none());
    assert!(!state.is_unsaved(&id));
    assert!(!state.has_unsaved_changes());
}

/// force=true なら unsaved でも削除され、フラグも消える（既存契約の維持）。
#[test]
fn close_document_atomic_force_removes_unsaved_document() {
    let state = AppState::new(AppConfig::default());
    let document = sample_document("doc-atomic-force");
    let id = document.metadata.id.clone();
    state.add_document(document);
    state.mark_unsaved(&id);

    let removed = state
        .close_document_atomic(&id, true)
        .expect("force なら削除される");
    assert!(removed.is_some());
    assert!(state.get_document(&id).is_none());
    assert!(!state.is_unsaved(&id));
    assert!(!state.has_unsaved_changes());
}

/// 疑似注入 test: documents guard 取得直後に mark_unsaved を直接呼び
/// （別スレッド・barrier を使わず同スレッドで隔挿入を模する）、
/// チェックが最新フラグを読んで拒否し文書が削除されないことを確認する。
/// 実スレッドによる回帰 test は
/// `close_document_atomic_does_not_lose_edit_injected_between_legacy_check_and_remove` を参照。
#[test]
fn close_document_atomic_rejects_when_mark_unsaved_interleaves_after_documents_lock() {
    let state = Arc::new(AppState::new(AppConfig::default()));
    let document = sample_document("doc-atomic-interleave");
    let id = document.metadata.id.clone();
    state.add_document(document);
    assert!(!state.is_unsaved(&id));

    let state_for_hook = state.clone();
    let id_for_hook = id.clone();
    state.set_after_documents_lock_hook(move || {
        state_for_hook.mark_unsaved(&id_for_hook);
    });

    let error = state
        .close_document_atomic(&id, false)
        .expect_err("割り込んだ未保存編集は拒否される");
    match error {
        CoreError::Validation(message) => assert_eq!(message, DOCUMENT_UNSAVED_MESSAGE),
        other => panic!("expected Validation, got {other:?}"),
    }
    assert!(state.get_document(&id).is_some(), "文書は削除されない");
    assert!(state.is_unsaved(&id), "割り込んだフラグは残る");
}

/// 旧 2 段階手順（is_unsaved() → remove_document()）の
/// 「unsaved 検査後・削除前」と同じ隔挿入点に別スレッドの mark_unsaved を
/// 入れても、force=false で未保存編集が失われないことの回帰 test。
///
/// barrier で両者を同じ時点に揃え、隔挿入スレッドの完了を待ってから
/// atomic なチェックが走るようにする（決定論的）。旧実装では検査を
/// 通過した直後にフラグが立ち、その後の削除で編集が黙って失われた。
#[test]
fn close_document_atomic_does_not_lose_edit_injected_between_legacy_check_and_remove() {
    let state = Arc::new(AppState::new(AppConfig::default()));
    let document = sample_document("doc-legacy-race");
    let id = document.metadata.id.clone();
    state.add_document(document);

    // 旧手順の is_unsaved() に相当: 検査時点では未保存ではない。
    assert!(!state.is_unsaved(&id));

    let barrier = Arc::new(std::sync::Barrier::new(2));
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    // Receiver は Sync ではないため、フックの Sync 要件を満たす Mutex で包む。
    let done_rx = Arc::new(std::sync::Mutex::new(done_rx));

    // set_document_content 相当の別スレッド: close が documents guard を
    // 取得した直後（旧手順の検査後・削除前と同じ隔挿入点）で unsaved を立てる。
    let writer_state = state.clone();
    let writer_id = id.clone();
    let writer_barrier = barrier.clone();
    let writer = std::thread::spawn(move || {
        writer_barrier.wait();
        writer_state.mark_unsaved(&writer_id);
        done_tx.send(()).unwrap();
    });

    let hook_barrier = barrier.clone();
    state.set_after_documents_lock_hook(move || {
        hook_barrier.wait();
        // 隔挿入が完了してからチェックが走るように待つ。
        done_rx
            .lock()
            .unwrap()
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("隔挿入スレッドが mark_unsaved を完了すること");
    });

    let error = state
        .close_document_atomic(&id, false)
        .expect_err("割り込んだ未保存編集は拒否される");
    assert!(matches!(error, CoreError::Validation(_)));
    writer.join().unwrap();

    // 未保存編集は失われず、文書もフラグも残る（旧実装ではここで削除された）。
    assert!(state.get_document(&id).is_some());
    assert!(state.is_unsaved(&id));
}

/// 文書が存在しなくても force=true なら孤立フラグを掃除する（既存契約）。
#[test]
fn close_document_atomic_cleans_orphaned_unsaved_flag() {
    let state = AppState::new(AppConfig::default());
    let orphan = sample_document("doc-atomic-orphan");
    let id = orphan.metadata.id.clone();
    state.mark_unsaved(&id);
    assert!(state.is_unsaved(&id));

    assert!(
        state
            .close_document_atomic(&id, true)
            .expect("force なら孤立フラグを掃除できる")
            .is_none()
    );
    assert!(!state.is_unsaved(&id));
    assert!(!state.has_unsaved_changes());
}

/// 通常更新で本文・世代・unsaved が不可分に更新され、更新後文書が返ること。
#[test]
fn update_document_content_atomic_updates_content_generation_and_unsaved() {
    let state = AppState::new(AppConfig::default());
    let id = DocumentId::from_string("doc-atomic-content-ok".to_string());
    state.add_document(sample_document("doc-atomic-content-ok"));
    state.mark_saved(&id);
    let (snapshot, before) = state.document_with_generation(&id).unwrap();

    let updated = state
        .update_document_content_atomic(&id, "edited".to_string())
        .expect("更新は成功する");
    assert_eq!(updated.as_text(), Some("edited"));
    assert_eq!(state.get_document(&id).unwrap().as_text(), Some("edited"));
    assert_eq!(state.document_generation(&id), Some(before + 1));
    assert!(state.is_unsaved(&id));

    // さらに 1 回更新しても世代は単調に前進し、snapshot は変わらない。
    let updated_again = state
        .update_document_content_atomic(&id, "edited twice".to_string())
        .unwrap();
    assert_eq!(updated_again.as_text(), Some("edited twice"));
    assert_eq!(state.document_generation(&id), Some(before + 2));
    assert_eq!(snapshot.as_text(), Some("sample"));
}

/// 存在しない文書は固定文言の DocumentNotFound で、状態を一切変えないこと。
#[test]
fn update_document_content_atomic_missing_document_returns_fixed_error() {
    let state = AppState::new(AppConfig::default());
    let id = DocumentId::from_string("doc-atomic-content-missing".to_string());

    let error = state
        .update_document_content_atomic(&id, "edited".to_string())
        .expect_err("未登録文書は更新できない");
    match error {
        CoreError::DocumentNotFound(message) => {
            assert_eq!(message, DOCUMENT_NOT_FOUND_MESSAGE);
        }
        other => panic!("expected DocumentNotFound, got {other:?}"),
    }
    assert!(state.get_document(&id).is_none(), "文書を復活させない");
    assert_eq!(state.document_generation(&id), None, "世代も作らない");
    assert!(!state.is_unsaved(&id), "孤立フラグも作らない");
}

/// 本文編集不能な文書は固定文言の Validation で、状態を一切変えないこと。
#[test]
fn update_document_content_atomic_rejects_non_text_without_changes() {
    let state = AppState::new(AppConfig::default());
    let id = DocumentId::from_string("doc-atomic-content-binary".to_string());
    let document = Document {
        metadata: DocumentMetadata::new(id.clone(), DocumentFormat::Txt),
        content: DocumentContent::Binary(vec![1, 2, 3]),
    };
    state.add_document(document);
    let generation_before = state.document_generation(&id);

    let error = state
        .update_document_content_atomic(&id, "edited".to_string())
        .expect_err("バイナリ文書は本文編集できない");
    match error {
        CoreError::Validation(message) => {
            assert_eq!(message, "Document is not text-editable");
        }
        other => panic!("expected Validation, got {other:?}"),
    }
    assert_eq!(state.document_generation(&id), generation_before);
    assert!(!state.is_unsaved(&id));
}

/// 本文更新中（全 guard 保持中）に close が割り込めないこと。
///
/// フックで別スレッドの close を開始させ、guard が解放されるまで完了
/// しないことを確認してから更新を終える。解放後に再開した close は
/// unsaved を見て拒否され、編集もフラグも残る。
#[test]
fn update_document_content_atomic_does_not_allow_close_to_interleave() {
    let state = Arc::new(AppState::new(AppConfig::default()));
    let id = DocumentId::from_string("doc-atomic-content-close".to_string());
    state.add_document(sample_document("doc-atomic-content-close"));
    state.mark_saved(&id);
    let generation_before = state.document_generation(&id).unwrap();

    let barrier = Arc::new(std::sync::Barrier::new(2));
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (result_tx, result_rx) = std::sync::mpsc::channel();
    let started_rx = Arc::new(std::sync::Mutex::new(started_rx));
    let result_rx = Arc::new(std::sync::Mutex::new(result_rx));

    let closer_state = state.clone();
    let closer_id = id.clone();
    let closer_barrier = barrier.clone();
    let closer = std::thread::spawn(move || {
        closer_barrier.wait();
        started_tx.send(()).unwrap();
        let result = closer_state.close_document_atomic(&closer_id, false);
        result_tx.send(result).unwrap();
    });

    let hook_barrier = barrier.clone();
    let hook_result_rx = result_rx.clone();
    state.set_after_content_update_hook(move || {
        hook_barrier.wait();
        started_rx
            .lock()
            .unwrap()
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("close スレッドが開始すること");
        // guard を保持している間は close が完了しないこと。
        assert!(
            hook_result_rx
                .lock()
                .unwrap()
                .recv_timeout(std::time::Duration::from_millis(100))
                .is_err(),
            "close は更新が終わるまでブロックされる"
        );
    });

    let document = state
        .update_document_content_atomic(&id, "edited".to_string())
        .expect("更新は成功する");
    assert_eq!(document.as_text(), Some("edited"));

    let close_result = result_rx
        .lock()
        .unwrap()
        .recv_timeout(std::time::Duration::from_secs(2))
        .expect("更新後に close が完了する");
    match close_result {
        Err(CoreError::Validation(message)) => assert_eq!(message, DOCUMENT_UNSAVED_MESSAGE),
        other => panic!("expected Validation, got {other:?}"),
    }
    closer.join().unwrap();

    let current = state.get_document(&id).expect("文書は残る");
    assert_eq!(current.as_text(), Some("edited"));
    assert!(state.is_unsaved(&id));
    assert_eq!(
        state.document_generation(&id),
        Some(generation_before + 1),
        "編集のみが世代を進め、拒否された close は進めない"
    );
}

#[test]
fn list_documents_returns_deterministic_id_order() {
    let state = AppState::new(AppConfig::default());
    for id in ["doc-z", "doc-a", "doc-m", "doc-b"] {
        state.add_document(sample_document(id));
    }

    let ids: Vec<String> = state
        .list_documents()
        .into_iter()
        .map(|doc| doc.metadata.id.0)
        .collect();
    assert_eq!(ids, vec!["doc-a", "doc-b", "doc-m", "doc-z"]);
}

#[test]
fn app_state_recovers_from_poisoned_rwlock_without_panicking() {
    let state = Arc::new(AppState::new(AppConfig::default()));
    state.add_document(sample_document("doc-survive"));

    let poisoned = state.clone();
    let handle = std::thread::spawn(move || {
        let _guard = poisoned.documents.write().unwrap();
        panic!("intentional poison for test");
    });
    assert!(handle.join().is_err());

    let docs = state.list_documents();
    assert_eq!(docs.len(), 1);
    assert_eq!(docs[0].metadata.id.0, "doc-survive");
}
