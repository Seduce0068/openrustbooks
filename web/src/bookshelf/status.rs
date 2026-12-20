//! Bookshelf status types and user-facing message formatters.

#[cfg(target_arch = "wasm32")]
use crate::storage::format_saved_at;

/// 本棚のステータス種別。通知文言の部分一致ではなく明示的な種別で管理する。
#[cfg_attr(not(any(target_arch = "wasm32", test)), allow(dead_code))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum BookshelfStatusKind {
    #[default]
    Empty,
    Busy,
    Ok,
    Warning,
    Error,
}

impl BookshelfStatusKind {
    pub(crate) fn as_data_state(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Busy => "busy",
            Self::Ok => "ok",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct BookshelfStatus {
    pub(crate) kind: BookshelfStatusKind,
    pub(crate) message: String,
}

#[cfg_attr(not(any(target_arch = "wasm32", test)), allow(dead_code))]
impl BookshelfStatus {
    pub(crate) fn busy(message: impl Into<String>) -> Self {
        Self {
            kind: BookshelfStatusKind::Busy,
            message: message.into(),
        }
    }

    pub(crate) fn ok(message: impl Into<String>) -> Self {
        Self {
            kind: BookshelfStatusKind::Ok,
            message: message.into(),
        }
    }

    pub(crate) fn warning(message: impl Into<String>) -> Self {
        Self {
            kind: BookshelfStatusKind::Warning,
            message: message.into(),
        }
    }

    pub(crate) fn error(message: impl Into<String>) -> Self {
        Self {
            kind: BookshelfStatusKind::Error,
            message: message.into(),
        }
    }
}

/// WebNovelReader バックアップ取り込み結果の通知文言を組み立てる。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn format_backup_import_status(
    added: usize,
    updated: usize,
    duplicate_or_skipped: usize,
    failed: usize,
    first_error: Option<&str>,
) -> String {
    let reached_shelf = added > 0 || updated > 0 || duplicate_or_skipped > 0;
    if !reached_shelf && failed == 0 {
        return "取り込める作品が見つかりませんでした。".to_string();
    }
    if !reached_shelf {
        return match first_error {
            Some(reason) if !reason.trim().is_empty() => format!(
                "インポートに失敗しました（新規 0 冊・更新 0 冊・重複/スキップ 0 冊・失敗 {failed} 件 — {reason}）。"
            ),
            _ => format!(
                "インポートに失敗しました（新規 0 冊・更新 0 冊・重複/スキップ 0 冊・失敗 {failed} 件）。"
            ),
        };
    }
    let summary = format!(
        "取り込み結果: 新規 {added} 冊・更新 {updated} 冊・重複/スキップ {duplicate_or_skipped} 冊・失敗 {failed} 件。"
    );
    if failed > 0
        && let Some(reason) = first_error
        && !reason.trim().is_empty()
    {
        format!("{summary}（最初の失敗: {reason}）")
    } else {
        summary
    }
}

/// バックアップ取り込み結果からステータス種別を決める。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn backup_import_status_kind(
    added: usize,
    updated: usize,
    duplicate_or_skipped: usize,
    failed: usize,
) -> BookshelfStatusKind {
    let saved = added + updated + duplicate_or_skipped;
    if failed > 0 && saved > 0 {
        BookshelfStatusKind::Warning
    } else if failed > 0 {
        BookshelfStatusKind::Error
    } else if saved > 0 {
        BookshelfStatusKind::Ok
    } else {
        BookshelfStatusKind::Warning
    }
}

/// 取り込み上限超過時のアクション案内付きメッセージを組み立てる。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn format_backup_too_large_message(limit_mib: u32) -> String {
    format!(
        "バックアップファイルが大きすぎます（上限: {limit_mib} MiB）。『取り込み上限』を 256 MiB 以上（必要ならカスタム／制限なし）へ変更してから再度選択してください。"
    )
}

/// バックアップ取り込み中の進捗表示を組み立てる。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn format_import_progress_message(
    processed: usize,
    total: usize,
    warning: Option<&str>,
) -> String {
    match warning.map(str::trim).filter(|message| !message.is_empty()) {
        Some(warning) => format!("取込中: {processed} / {total} 冊…（{warning}）"),
        None => format!("取込中: {processed} / {total} 冊…"),
    }
}

/// URL 入力検証エラーを Warning ステータスへ変換する。
pub(crate) fn url_input_error_status(message: impl Into<String>) -> BookshelfStatus {
    BookshelfStatus::warning(message)
}

/// Web 小説 URL 取得結果の通知文言を組み立てる。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn format_url_fetch_status(
    title: &str,
    chapter_count: usize,
    total_available: usize,
    truncated: bool,
) -> String {
    if truncated {
        format!(
            "「{title}」を {chapter_count} / {total_available} 話まで取得し、EPUB3 として本棚へ保存しました（上限により一部のみ取得）。"
        )
    } else {
        format!("「{title}」を全 {chapter_count} 話取得し、EPUB3 として本棚へ保存しました。")
    }
}

/// 新着話確認結果の通知文言を組み立てる。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn format_update_check_status(
    title: &str,
    has_updates: bool,
    new_chapters: usize,
    chapter_count: usize,
    total_available: usize,
    truncated: bool,
) -> String {
    if !has_updates || new_chapters == 0 {
        format!("「{title}」に新着話はありませんでした（全 {total_available} 話）。")
    } else if truncated {
        format!(
            "「{title}」の新着 {new_chapters} 話を追記しました（現在 {chapter_count} / {total_available} 話・上限により一部のみ取得）。"
        )
    } else {
        format!(
            "「{title}」の新着 {new_chapters} 話を追記し、EPUB3 を更新しました（全 {chapter_count} 話）。"
        )
    }
}

#[cfg(target_arch = "wasm32")]
pub(super) fn format_last_opened(ts: f64) -> String {
    let formatted = format_saved_at(ts);
    if formatted.is_empty() {
        "未閲覧".to_string()
    } else {
        formatted
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn format_last_opened(_ts: f64) -> String {
    "未閲覧".to_string()
}
