//! Reading navigation history storage (split from web/src/storage.rs).

#[cfg(target_arch = "wasm32")]
use crate::errors::{SaveErrorTarget, report_save_failure};

/// 履歴を保存する localStorage のキーの接頭辞。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) const HISTORY_KEY_PREFIX: &str = "openrustbooks:history:";

/// 履歴の 1 エントリを JSON に変換するための構造体。
#[derive(serde::Deserialize, serde::Serialize, Clone, Debug, PartialEq)]
pub(crate) struct SavedHistoryEntry {
    #[serde(rename = "chapterIndex")]
    pub(crate) chapter_index: usize,
    pub(crate) fragment: Option<String>,
    #[serde(rename = "scrollTop", default)]
    pub(crate) scroll_top: i32,
    #[serde(
        rename = "scrollLeft",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) scroll_left: Option<i32>,
    /// 旧データは 0 として読む（後方互換）。
    #[serde(rename = "savedAt", default)]
    pub(crate) saved_at: f64,
}

/// 履歴全体を JSON に変換するための構造体。
#[derive(serde::Deserialize, serde::Serialize, Clone, Debug, PartialEq)]
pub(crate) struct SavedHistory {
    pub(crate) entries: Vec<SavedHistoryEntry>,
    pub(crate) index: usize,
}

/// 履歴のキーを作る。
#[cfg(target_arch = "wasm32")]
pub(crate) fn history_key(file: &web_sys::File) -> String {
    format!(
        "{HISTORY_KEY_PREFIX}{}:{}:{}",
        file.name(),
        file.size(),
        file.last_modified()
    )
}

/// 保存履歴の最大エントリ数（`reader_history::HISTORY_LIMIT` と一致）。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) const MAX_SAVED_HISTORY_ENTRIES: usize = 50;

/// 保存履歴 JSON の最大バイト数。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) const MAX_SAVED_HISTORY_BYTES: usize = 64 * 1024;

/// localStorage の生文字列から履歴を検証付きで復元する。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn parse_saved_history(raw: &str, chapter_count: usize) -> Option<SavedHistory> {
    if raw.len() > MAX_SAVED_HISTORY_BYTES {
        return None;
    }
    let saved: SavedHistory = serde_json::from_str(raw).ok()?;
    if saved.entries.is_empty()
        || saved.entries.len() > MAX_SAVED_HISTORY_ENTRIES
        || saved.index >= saved.entries.len()
    {
        return None;
    }
    if saved
        .entries
        .iter()
        .any(|entry| entry.chapter_index >= chapter_count || !entry.saved_at.is_finite())
    {
        return None;
    }
    Some(saved)
}

/// 保存された履歴を読む。localStorage が使えない・壊れている場合は `None`。
#[cfg(target_arch = "wasm32")]
pub(crate) fn load_history(key: &str, chapter_count: usize) -> Option<SavedHistory> {
    let storage = web_sys::window()?.local_storage().ok()??;
    let raw = storage.get_item(key).ok()??;
    parse_saved_history(&raw, chapter_count)
}

/// 履歴を保存する。localStorage が使えない場合は通知して諦める。
#[cfg(target_arch = "wasm32")]
pub(crate) fn save_history(key: &str, history: &[HistoryEntry], index: usize) {
    let Some(window) = web_sys::window() else {
        report_save_failure("履歴", SaveErrorTarget::Reader);
        return;
    };
    let Ok(Some(storage)) = window.local_storage() else {
        report_save_failure("履歴", SaveErrorTarget::Reader);
        return;
    };
    let saved = SavedHistory {
        entries: history
            .iter()
            .map(|entry| SavedHistoryEntry {
                chapter_index: entry.chapter_index,
                fragment: entry.fragment.clone(),
                scroll_top: entry.scroll_top,
                scroll_left: entry.scroll_left,
                saved_at: entry.saved_at,
            })
            .collect(),
        index,
    };
    if let Ok(raw) = serde_json::to_string(&saved) {
        if storage.set_item(key, &raw).is_err() {
            report_save_failure("履歴", SaveErrorTarget::Reader);
        }
    }
}

/// 移動履歴の 1 エントリ。
#[cfg(target_arch = "wasm32")]
#[derive(Clone)]
pub(crate) struct HistoryEntry {
    pub(crate) chapter_index: usize,
    pub(crate) fragment: Option<String>,
    pub(crate) scroll_top: i32,
    pub(crate) scroll_left: Option<i32>,
    /// その位置を訪れた時刻（エポックミリ秒）。
    pub(crate) saved_at: f64,
}

#[cfg(test)]
mod storage_history_tests {
    use super::{
        MAX_SAVED_HISTORY_BYTES, MAX_SAVED_HISTORY_ENTRIES, SavedHistory, SavedHistoryEntry,
        parse_saved_history,
    };

    fn entry(chapter_index: usize) -> SavedHistoryEntry {
        SavedHistoryEntry {
            chapter_index,
            fragment: None,
            scroll_top: 0,
            scroll_left: None,
            saved_at: 1_700_000_000_000.0,
        }
    }

    #[test]
    fn parse_saved_history_accepts_valid_bounded_history() {
        let saved = SavedHistory {
            entries: vec![entry(0), entry(1)],
            index: 1,
        };
        let raw = serde_json::to_string(&saved).unwrap();
        assert_eq!(parse_saved_history(&raw, 3), Some(saved));
    }

    #[test]
    fn parse_saved_history_rejects_oversized_entry_count_and_payload() {
        let too_many = SavedHistory {
            entries: (0..=MAX_SAVED_HISTORY_ENTRIES).map(|_| entry(0)).collect(),
            index: 0,
        };
        let raw = serde_json::to_string(&too_many).unwrap();
        assert!(parse_saved_history(&raw, 3).is_none());

        let huge_raw = " ".repeat(MAX_SAVED_HISTORY_BYTES + 1);
        assert!(parse_saved_history(&huge_raw, 3).is_none());
    }

    #[test]
    fn parse_saved_history_rejects_out_of_range_chapter_or_index() {
        let bad_chapter = SavedHistory {
            entries: vec![entry(3)],
            index: 0,
        };
        let raw = serde_json::to_string(&bad_chapter).unwrap();
        assert!(parse_saved_history(&raw, 3).is_none());

        let bad_index = SavedHistory {
            entries: vec![entry(0)],
            index: 1,
        };
        let raw = serde_json::to_string(&bad_index).unwrap();
        assert!(parse_saved_history(&raw, 3).is_none());
    }
}
