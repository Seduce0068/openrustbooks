//! Reading navigation history storage (split from web/src/storage.rs).

#[cfg(target_arch = "wasm32")]
use crate::errors::{SaveErrorTarget, report_save_failure};

/// 履歴を保存する localStorage のキーの接頭辞。
#[cfg(target_arch = "wasm32")]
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

/// 保存された履歴を読む。localStorage が使えない・壊れている場合は `None`。
#[cfg(target_arch = "wasm32")]
pub(crate) fn load_history(key: &str, chapter_count: usize) -> Option<SavedHistory> {
    let storage = web_sys::window()?.local_storage().ok()??;
    let raw = storage.get_item(key).ok()??;
    let saved: SavedHistory = serde_json::from_str(&raw).ok()?;
    if saved.index >= saved.entries.len() {
        return None;
    }
    if saved
        .entries
        .iter()
        .any(|entry| entry.chapter_index >= chapter_count)
    {
        return None;
    }
    Some(saved)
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
