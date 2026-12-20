use super::{
    BookshelfStatus, BookshelfStatusKind, backup_import_status_kind, format_backup_import_status,
    format_backup_too_large_message, format_import_progress_message, format_update_check_status,
    format_url_fetch_status, url_input_error_status,
};

#[test]
fn format_backup_import_status_reports_counts_and_first_error() {
    assert_eq!(
        format_backup_import_status(3, 0, 0, 0, None),
        "取り込み結果: 新規 3 冊・更新 0 冊・重複/スキップ 0 冊・失敗 0 件。"
    );
    assert_eq!(
        format_backup_import_status(2, 0, 0, 1, Some("タイトルが空です")),
        "取り込み結果: 新規 2 冊・更新 0 冊・重複/スキップ 0 冊・失敗 1 件。（最初の失敗: タイトルが空です）"
    );
    assert_eq!(
        format_backup_import_status(0, 0, 0, 2, Some("サイズ超過")),
        "インポートに失敗しました（新規 0 冊・更新 0 冊・重複/スキップ 0 冊・失敗 2 件 — サイズ超過）。"
    );
    assert_eq!(
        format_backup_import_status(0, 0, 0, 0, None),
        "取り込める作品が見つかりませんでした。"
    );
    assert_eq!(
        format_backup_import_status(1, 2, 3, 1, Some("空の作品")),
        "取り込み結果: 新規 1 冊・更新 2 冊・重複/スキップ 3 冊・失敗 1 件。（最初の失敗: 空の作品）"
    );
}

#[test]
fn backup_import_status_kind_reflects_outcomes() {
    assert_eq!(
        backup_import_status_kind(1, 0, 0, 0),
        BookshelfStatusKind::Ok
    );
    assert_eq!(
        backup_import_status_kind(0, 1, 0, 0),
        BookshelfStatusKind::Ok
    );
    assert_eq!(
        backup_import_status_kind(0, 0, 1, 0),
        BookshelfStatusKind::Ok
    );
    assert_eq!(
        backup_import_status_kind(1, 0, 0, 1),
        BookshelfStatusKind::Warning
    );
    assert_eq!(
        backup_import_status_kind(0, 0, 0, 1),
        BookshelfStatusKind::Error
    );
    assert_eq!(
        backup_import_status_kind(0, 0, 0, 0),
        BookshelfStatusKind::Warning
    );
}

#[test]
fn backup_too_large_message_guides_limit_change() {
    let message = format_backup_too_large_message(64);
    assert!(message.contains("上限: 64 MiB"));
    assert!(message.contains("『取り込み上限』を 256 MiB 以上"));
    assert!(message.contains("カスタム／制限なし"));
    assert!(message.contains("再度選択してください"));
}

#[test]
fn import_progress_message_shows_processed_and_total_books() {
    assert_eq!(
        format_import_progress_message(42, 255, None),
        "取込中: 42 / 255 冊…"
    );
    assert_eq!(
        format_import_progress_message(0, 0, None),
        "取込中: 0 / 0 冊…"
    );
    let with_warning = format_import_progress_message(42, 255, Some("IndexedDB 保存に失敗"));
    assert!(with_warning.starts_with("取込中: 42 / 255 冊…"));
    assert!(with_warning.contains("IndexedDB 保存に失敗"));
    assert_eq!(
        format_import_progress_message(1, 2, Some("   ")),
        "取込中: 1 / 2 冊…"
    );
}

#[test]
fn bookshelf_status_uses_explicit_kinds() {
    assert_eq!(BookshelfStatusKind::Empty.as_data_state(), "empty");
    assert_eq!(BookshelfStatusKind::Busy.as_data_state(), "busy");
    assert_eq!(BookshelfStatusKind::Ok.as_data_state(), "ok");
    assert_eq!(BookshelfStatusKind::Warning.as_data_state(), "warning");
    assert_eq!(BookshelfStatusKind::Error.as_data_state(), "error");
    assert_eq!(BookshelfStatus::default().kind, BookshelfStatusKind::Empty);
    assert_eq!(
        BookshelfStatus::busy("処理中").kind,
        BookshelfStatusKind::Busy
    );
    assert_eq!(BookshelfStatus::ok("完了").kind, BookshelfStatusKind::Ok);
    assert_eq!(
        BookshelfStatus::warning("注意").kind,
        BookshelfStatusKind::Warning
    );
    assert_eq!(
        BookshelfStatus::error("失敗").kind,
        BookshelfStatusKind::Error
    );
}

#[test]
fn url_input_validation_errors_use_warning_state() {
    let empty_message = crate::storage_bookshelf::validate_web_novel_url_input("")
        .expect_err("empty URL must be rejected");
    let empty_status = url_input_error_status(empty_message);
    assert_eq!(empty_status.kind, BookshelfStatusKind::Warning);
    assert_ne!(empty_status.kind.as_data_state(), "ok");

    let invalid_message = crate::storage_bookshelf::validate_web_novel_url_input("not a url")
        .expect_err("invalid URL must be rejected");
    let invalid_status = url_input_error_status(invalid_message);
    assert_eq!(invalid_status.kind, BookshelfStatusKind::Warning);
    assert_ne!(invalid_status.kind.as_data_state(), "ok");
}

#[test]
fn format_url_and_update_status_messages_are_clear() {
    assert_eq!(
        format_url_fetch_status("銀河鉄道", 12, 12, false),
        "「銀河鉄道」を全 12 話取得し、EPUB3 として本棚へ保存しました。"
    );
    assert_eq!(
        format_url_fetch_status("長編作品", 50, 120, true),
        "「長編作品」を 50 / 120 話まで取得し、EPUB3 として本棚へ保存しました（上限により一部のみ取得）。"
    );
    assert_eq!(
        format_update_check_status("テスト小説", false, 0, 10, 10, false),
        "「テスト小説」に新着話はありませんでした（全 10 話）。"
    );
    assert_eq!(
        format_update_check_status("テスト小説", true, 3, 13, 13, false),
        "「テスト小説」の新着 3 話を追記し、EPUB3 を更新しました（全 13 話）。"
    );
}
