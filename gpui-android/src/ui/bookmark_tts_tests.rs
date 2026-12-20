use super::view_model::{AppViewModel, UiAction, UiEffect, UiError};
use crate::bookmarks::{
    Bookmark, MAX_BOOKMARK_LABEL_CHARS, MAX_BOOKMARKS, MAX_READING_HISTORY,
    sanitize_bookmark_label, sanitize_bookmarks, sanitize_reading_history,
};
use crate::persistence::{
    PersistedState, STATE_FILE_NAME, Theme, load_state_from_path, save_state_to_path,
    try_from_json_str,
};
use crate::state::Screen;
use crate::test_support::three_chapter_epub_bytes;
use crate::tts::{
    DEFAULT_TTS_PITCH, DEFAULT_TTS_RATE, MAX_TTS_RATE, MIN_TTS_PITCH, TtsPlaybackStatus,
    TtsSettings,
};
use std::sync::atomic::{AtomicUsize, Ordering};

static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

fn temp_path(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "openrustbooks-gpui-android-phase3-{}-{}-{}",
        name,
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).expect("temporary directory");
    dir.join(STATE_FILE_NAME)
}

fn import_book(model: &mut AppViewModel, id: &str) {
    model
        .dispatch(UiAction::ImportEpub {
            id: id.to_string(),
            bytes: three_chapter_epub_bytes(),
        })
        .expect("import synthesized book");
}

#[test]
fn legacy_persisted_state_json_loads_with_phase3_defaults() {
    let raw = r#"{
        "positions": {
            "synthetic-legacy-book": {
                "chapter_index": 1,
                "progress_percent": 50,
                "last_viewed_at": 1700000000
            }
        },
        "settings": {
            "theme": "sepia",
            "font_size_step": 4,
            "line_height": "relaxed",
            "width_preset": "narrow"
        }
    }"#;
    let parsed = try_from_json_str(raw).expect("legacy JSON remains valid");
    assert_eq!(
        parsed
            .position("synthetic-legacy-book")
            .expect("legacy position")
            .chapter_index,
        1
    );
    assert_eq!(parsed.settings.theme, Theme::Sepia);
    assert!(parsed.bookmarks.is_empty());
    assert_eq!(parsed.tts_settings, TtsSettings::default());
    assert!(parsed.reading_history.is_empty());

    let path = temp_path("legacy");
    std::fs::write(&path, raw).expect("write legacy state");
    let model = AppViewModel::with_persistence_path(&path);
    let snapshot = model.snapshot();
    assert_eq!(snapshot.persisted_state, parsed);
    assert!(snapshot.bookmarks.is_empty());
    assert!(snapshot.reading_history.is_empty());
    assert_eq!(snapshot.tts.playback, TtsPlaybackStatus::Idle);
    assert_eq!(snapshot.tts.rate, DEFAULT_TTS_RATE);
    assert_eq!(snapshot.tts.pitch, DEFAULT_TTS_PITCH);
    assert!(!snapshot.tts.auto_next_chapter);
    std::fs::remove_dir_all(path.parent().unwrap()).ok();
}

#[test]
fn bookmarks_add_dedupe_remove_and_jump_across_books() {
    let path = temp_path("bookmarks");
    let mut model = AppViewModel::with_persistence_path(&path);
    let first = "synthetic-book-a".to_string();
    let second = "synthetic-book-b".to_string();
    import_book(&mut model, &first);
    import_book(&mut model, &second);

    model
        .dispatch(UiAction::AddBookmark {
            book_id: first.clone(),
            chapter_index: 1,
            label: " 第二章 ".to_string(),
        })
        .expect("add bookmark");
    let snapshot = model.snapshot();
    assert_eq!(
        snapshot.bookmarks,
        vec![Bookmark {
            book_id: first.clone(),
            chapter_index: 1,
            label: "第二章".to_string(),
        }]
    );

    model
        .dispatch(UiAction::AddBookmark {
            book_id: first.clone(),
            chapter_index: 1,
            label: "更新ラベル".to_string(),
        })
        .expect("relabel duplicate");
    assert_eq!(model.snapshot().bookmarks.len(), 1);
    assert_eq!(model.snapshot().bookmarks[0].label, "更新ラベル");

    model
        .dispatch(UiAction::AddBookmark {
            book_id: second.clone(),
            chapter_index: 2,
            label: "最後の章".to_string(),
        })
        .expect("second book bookmark");
    assert_eq!(model.snapshot().bookmarks.len(), 2);

    for action in [
        UiAction::AddBookmark {
            book_id: " ".to_string(),
            chapter_index: 0,
            label: "無効".to_string(),
        },
        UiAction::AddBookmark {
            book_id: first.clone(),
            chapter_index: 0,
            label: " ".to_string(),
        },
        UiAction::AddBookmark {
            book_id: first.clone(),
            chapter_index: 9,
            label: "範囲外".to_string(),
        },
        UiAction::AddBookmark {
            book_id: "synthetic-missing-book".to_string(),
            chapter_index: 0,
            label: "未知の本".to_string(),
        },
    ] {
        assert!(model.dispatch(action).is_err());
        assert!(model.snapshot().error_message.is_some());
    }
    assert_eq!(model.snapshot().bookmarks.len(), 2);

    model
        .dispatch(UiAction::JumpToBookmark {
            book_id: first.clone(),
            chapter_index: 1,
        })
        .expect("jump from bookshelf");
    let snapshot = model.snapshot();
    assert_eq!(snapshot.screen, Screen::Reader);
    let reader = snapshot.reader.expect("reader view");
    assert_eq!(reader.book_id, first);
    assert_eq!(reader.chapter_index, 1);

    model
        .dispatch(UiAction::JumpToBookmark {
            book_id: second.clone(),
            chapter_index: 2,
        })
        .expect("jump across books");
    let snapshot = model.snapshot();
    assert_eq!(snapshot.reader.as_ref().unwrap().book_id, second);
    assert_eq!(snapshot.reader.as_ref().unwrap().chapter_index, 2);

    assert!(matches!(
        model.dispatch(UiAction::JumpToBookmark {
            book_id: second.clone(),
            chapter_index: 0,
        }),
        Err(UiError::State(_))
    ));
    assert_eq!(model.snapshot().reader.as_ref().unwrap().chapter_index, 2);

    model
        .dispatch(UiAction::RemoveBookmark {
            book_id: second.clone(),
            chapter_index: 2,
        })
        .expect("remove bookmark");
    assert_eq!(model.snapshot().bookmarks.len(), 1);
    assert!(matches!(
        model.dispatch(UiAction::RemoveBookmark {
            book_id: second.clone(),
            chapter_index: 2,
        }),
        Err(UiError::State(_))
    ));
    let on_disk = load_state_from_path(&path);
    assert_eq!(on_disk.bookmarks, model.snapshot().bookmarks);
    std::fs::remove_dir_all(path.parent().unwrap()).ok();
}

#[test]
fn bookmark_count_label_and_history_are_bounded_and_deduped() {
    let long_label = "あ".repeat(MAX_BOOKMARK_LABEL_CHARS + 20);
    let label = sanitize_bookmark_label(&long_label).expect("bounded label");
    assert_eq!(label.chars().count(), MAX_BOOKMARK_LABEL_CHARS);
    assert_eq!(sanitize_bookmark_label("  \t "), None);

    let duplicate = Bookmark {
        book_id: "synthetic-book".to_string(),
        chapter_index: 1,
        label: "重複".to_string(),
    };
    let sanitized = sanitize_bookmarks(vec![
        Bookmark {
            book_id: " ".to_string(),
            chapter_index: 0,
            label: "空 ID".to_string(),
        },
        duplicate.clone(),
        duplicate,
    ]);
    assert_eq!(sanitized.len(), 1);

    let mut many = Vec::new();
    for index in 0..MAX_BOOKMARKS + 5 {
        many.push(Bookmark {
            book_id: format!("synthetic-book-{index}"),
            chapter_index: index % 3,
            label: format!("しおり {index}"),
        });
    }
    assert_eq!(sanitize_bookmarks(many).len(), MAX_BOOKMARKS);

    let history = sanitize_reading_history(vec![
        "synthetic-h1".to_string(),
        "synthetic-h1".to_string(),
        " ".to_string(),
        "synthetic-h2".to_string(),
    ]);
    assert_eq!(history, vec!["synthetic-h1", "synthetic-h2"]);

    let mut many_history: Vec<String> = Vec::new();
    for index in 0..MAX_READING_HISTORY + 5 {
        many_history.push(format!("synthetic-history-{index}"));
    }
    let bounded = PersistedState {
        reading_history: many_history,
        ..PersistedState::default()
    }
    .sanitized();
    assert_eq!(bounded.reading_history.len(), MAX_READING_HISTORY);
    assert_eq!(bounded.reading_history[0], "synthetic-history-0");

    let path = temp_path("bookmark-limit");
    let mut full = PersistedState::default();
    for index in 0..MAX_BOOKMARKS {
        full.bookmarks.push(Bookmark {
            book_id: format!("synthetic-full-book-{index}"),
            chapter_index: 0,
            label: format!("しおり {index}"),
        });
    }
    save_state_to_path(&path, &full).expect("save full bookmark state");
    let mut model = AppViewModel::with_persistence_path(&path);
    import_book(&mut model, "synthetic-limit-book");
    assert!(matches!(
        model.dispatch(UiAction::AddBookmark {
            book_id: "synthetic-limit-book".to_string(),
            chapter_index: 0,
            label: "上限超過".to_string(),
        }),
        Err(UiError::State(_))
    ));
    assert_eq!(model.snapshot().bookmarks.len(), MAX_BOOKMARKS);
    std::fs::remove_dir_all(path.parent().unwrap()).ok();
}

#[test]
fn reading_history_tracks_recent_books_without_duplicates() {
    let path = temp_path("history");
    let mut model = AppViewModel::with_persistence_path(&path);
    let first = "synthetic-history-a".to_string();
    let second = "synthetic-history-b".to_string();
    import_book(&mut model, &first);
    import_book(&mut model, &second);

    for (book_id, chapter) in [(&first, 0), (&second, 0), (&first, 1)] {
        model
            .dispatch(UiAction::OpenBook {
                id: book_id.clone(),
            })
            .expect("open book");
        if chapter > 0 {
            model
                .dispatch(UiAction::JumpToChapter(chapter))
                .expect("jump chapter");
        }
        model
            .dispatch(UiAction::ReturnToBookshelf)
            .expect("return to shelf");
    }
    let snapshot = model.snapshot();
    assert_eq!(
        snapshot.reading_history,
        vec![first.clone(), second.clone()]
    );
    assert_eq!(
        snapshot.persisted_state.reading_history,
        snapshot.reading_history
    );

    let reopened = AppViewModel::with_persistence_path(&path);
    assert_eq!(reopened.snapshot().reading_history, vec![first, second]);
    std::fs::remove_dir_all(path.parent().unwrap()).ok();
}

#[test]
fn tts_settings_clamp_and_persist_across_reopens() {
    let hostile = try_from_json_str(
        r#"{"tts_settings":{"rate":99.0,"pitch":-3.0,"auto_next_chapter":true}}"#,
    )
    .expect("hostile tts JSON");
    assert_eq!(hostile.tts_settings.rate, MAX_TTS_RATE);
    assert_eq!(hostile.tts_settings.pitch, MIN_TTS_PITCH);
    assert!(hostile.tts_settings.auto_next_chapter);

    let path = temp_path("tts-settings");
    {
        let mut model = AppViewModel::with_persistence_path(&path);
        model
            .dispatch(UiAction::UpdateTtsSettings {
                rate: 9.0,
                pitch: 0.1,
                auto_next_chapter: true,
            })
            .expect("update tts settings");
        let snapshot = model.snapshot();
        assert_eq!(snapshot.tts.rate, MAX_TTS_RATE);
        assert_eq!(snapshot.tts.pitch, MIN_TTS_PITCH);
        assert!(snapshot.tts.auto_next_chapter);
        assert_eq!(snapshot.persisted_state.tts_settings.rate, MAX_TTS_RATE);
        assert_eq!(snapshot.persisted_state.tts_settings.pitch, MIN_TTS_PITCH);
        let on_disk = load_state_from_path(&path);
        assert_eq!(on_disk.tts_settings.rate, MAX_TTS_RATE);
        assert_eq!(on_disk.tts_settings.pitch, MIN_TTS_PITCH);
        assert!(on_disk.tts_settings.auto_next_chapter);
    }

    let mut reopened = AppViewModel::with_persistence_path(&path);
    let snapshot = reopened.snapshot();
    assert_eq!(snapshot.tts.rate, MAX_TTS_RATE);
    assert_eq!(snapshot.tts.pitch, MIN_TTS_PITCH);
    assert!(snapshot.tts.auto_next_chapter);
    assert_eq!(reopened.tts_settings().pitch, MIN_TTS_PITCH);

    reopened
        .dispatch(UiAction::UpdateTtsSettings {
            rate: f32::NAN,
            pitch: f32::INFINITY,
            auto_next_chapter: false,
        })
        .expect("non-finite settings fall back");
    let snapshot = reopened.snapshot();
    assert_eq!(snapshot.tts.rate, DEFAULT_TTS_RATE);
    assert_eq!(snapshot.tts.pitch, DEFAULT_TTS_PITCH);
    assert!(!snapshot.tts.auto_next_chapter);

    reopened
        .dispatch(UiAction::SaveTtsSettings)
        .expect("explicit save");
    let on_disk = load_state_from_path(&path);
    assert_eq!(
        on_disk.tts_settings,
        reopened.snapshot().persisted_state.tts_settings
    );
    std::fs::remove_dir_all(path.parent().unwrap()).ok();
}

#[test]
fn tts_playback_actions_follow_idle_playing_paused_stop_transitions() {
    let path = temp_path("tts-playback");
    let mut model = AppViewModel::with_persistence_path(&path);
    assert_eq!(model.tts_playback(), TtsPlaybackStatus::Idle);
    assert!(matches!(
        model.dispatch(UiAction::TtsSpeak),
        Err(UiError::State(_))
    ));
    assert!(matches!(
        model.dispatch(UiAction::TtsPause),
        Err(UiError::State(_))
    ));
    assert!(model.snapshot().error_message.is_some());

    let book_id = "synthetic-tts-book";
    import_book(&mut model, book_id);
    model
        .dispatch(UiAction::OpenBook {
            id: book_id.to_string(),
        })
        .expect("open book");
    model
        .dispatch(UiAction::UpdateTtsSettings {
            rate: 1.5,
            pitch: 0.75,
            auto_next_chapter: true,
        })
        .expect("tts settings");

    let expected_text = model.snapshot().reader.expect("reader").chapter_body;
    let effects = model.dispatch(UiAction::TtsSpeak).expect("speak");
    assert_eq!(
        effects,
        vec![UiEffect::SpeakTts {
            text: expected_text,
            rate: 1.5,
            pitch: 0.75,
        }]
    );
    assert_eq!(model.tts_playback(), TtsPlaybackStatus::Playing);
    let snapshot = model.snapshot();
    assert_eq!(snapshot.tts.playback, TtsPlaybackStatus::Playing);
    assert_eq!(snapshot.tts.playback_label, "再生中");

    let effects = model.dispatch(UiAction::TtsPause).expect("pause");
    assert_eq!(effects, vec![UiEffect::PauseTts]);
    assert_eq!(model.tts_playback(), TtsPlaybackStatus::Paused);
    assert_eq!(model.snapshot().tts.playback_label, "一時停止");

    let effects = model.dispatch(UiAction::TtsStop).expect("stop");
    assert_eq!(effects, vec![UiEffect::StopTts]);
    assert_eq!(model.tts_playback(), TtsPlaybackStatus::Idle);
    assert!(matches!(
        model.dispatch(UiAction::TtsPause),
        Err(UiError::State(_))
    ));

    for status in [
        TtsPlaybackStatus::Paused,
        TtsPlaybackStatus::Playing,
        TtsPlaybackStatus::Idle,
    ] {
        model
            .dispatch(UiAction::SyncTtsStatus(status))
            .expect("sync platform status");
        assert_eq!(model.tts_playback(), status);
        assert_eq!(model.snapshot().tts.playback, status);
    }
    std::fs::remove_dir_all(path.parent().unwrap()).ok();
}
