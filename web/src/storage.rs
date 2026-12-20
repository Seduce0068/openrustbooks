//! storage module (split from web/src/lib.rs).

#[cfg(target_arch = "wasm32")]
use crate::editor::{EDITOR_DRAFT_KEY_PREFIX, EDITOR_DRAFT_MAX_BYTES};
#[cfg(target_arch = "wasm32")]
use crate::errors::{SaveErrorTarget, report_position_prune, report_save_failure};
#[cfg(target_arch = "wasm32")]
use crate::reader_settings::{ReaderSettings, SETTINGS_KEY, load_settings, save_settings};
#[cfg(target_arch = "wasm32")]
pub(crate) use crate::storage_bookshelf::{
    BOOKSHELF_KEY, BookshelfItem, cache_bookshelf_epub, parse_bookshelf_json, save_bookshelf,
    update_bookshelf_progress_by_position_key, upsert_bookshelf_in_storage,
};
#[cfg(target_arch = "wasm32")]
pub(crate) use crate::storage_history::{
    HISTORY_KEY_PREFIX, HistoryEntry, SavedHistory, history_key, load_history, save_history,
};
#[cfg(target_arch = "wasm32")]
pub(crate) use crate::storage_import_validation::{
    IMPORT_JSON_TOO_LARGE_MESSAGE, ImportJsonStructureError, import_json_exceeds_limit,
    import_json_structure_allowed,
};
#[cfg(target_arch = "wasm32")]
use wasm_bindgen::prelude::*;

/// エクスポートのダウンロード名をローカル時刻のタイムスタンプ付きで作る。
#[cfg(target_arch = "wasm32")]
pub(crate) fn export_filename() -> String {
    let date = js_sys::Date::new_0();
    let pad = |value: u32| -> String { format!("{value:02}") };
    // getTimezoneOffset は「UTC - 現地」の分（JST なら -540）なので符号を反転する。
    let offset_minutes = -(date.get_timezone_offset() as i32);
    let sign = if offset_minutes < 0 { '-' } else { '+' };
    let absolute = offset_minutes.unsigned_abs();
    format!(
        "openrustbooks-{:04}{}{}-{}{}{}{}{:02}{:02}.json",
        date.get_full_year(),
        pad(date.get_month() + 1),
        pad(date.get_date()),
        pad(date.get_hours()),
        pad(date.get_minutes()),
        pad(date.get_seconds()),
        sign,
        absolute / 60,
        absolute % 60,
    )
}

/// 読書位置を保存する localStorage のキーの接頭辞。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) const POSITION_KEY_PREFIX: &str = "openrustbooks:position:";

/// 保持する読書位置の最大件数。
#[cfg(target_arch = "wasm32")]
pub(crate) const POSITION_LIMIT: usize = 40;

/// 読書位置の寿命（日）。
#[cfg(target_arch = "wasm32")]
pub(crate) const POSITION_MAX_AGE_DAYS: f64 = 90.0;

/// 容量超過時に残す件数。
#[cfg(target_arch = "wasm32")]
pub(crate) const POSITION_MIN_KEEP: usize = 10;

/// 読書位置のキーを複数のコールバックで共有するための型。
#[cfg(target_arch = "wasm32")]
pub(crate) type SharedPositionKey = std::rc::Rc<std::cell::RefCell<Option<String>>>;

/// 章を描画するコールバックの型。(章インデックス, フラグメント, 縦スクロール位置, 横スクロール位置)。
#[cfg(target_arch = "wasm32")]
pub(crate) type RenderChapter =
    std::rc::Rc<dyn Fn(usize, Option<String>, Option<i32>, Option<i32>)>;

/// localStorage に保存する読書位置。
#[cfg(any(target_arch = "wasm32", test))]
#[derive(serde::Deserialize, serde::Serialize, Clone, Debug, PartialEq)]
pub(crate) struct SavedPosition {
    #[serde(rename = "chapterIndex")]
    pub(crate) chapter_index: usize,
    pub(crate) fragment: Option<String>,
    /// 章内のスクロール位置（px）。旧形式の保存値には無いので 0 とする。
    #[serde(rename = "scrollTop", default)]
    pub(crate) scroll_top: i32,
    /// 縦書き時の章内横スクロール位置（px）。横書き・旧形式では省略する。
    #[serde(
        rename = "scrollLeft",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) scroll_left: Option<i32>,
    /// 保存した時刻（Unix ミリ秒）。旧形式の保存値には無いので 0 とする。
    #[serde(rename = "savedAt", default)]
    pub(crate) saved_at: f64,
}

/// EPUB ファイルから読書位置のキーを作る。
#[cfg(target_arch = "wasm32")]
pub(crate) fn position_key(file: &web_sys::File) -> String {
    format!(
        "{POSITION_KEY_PREFIX}{}:{}:{}",
        file.name(),
        file.size(),
        file.last_modified()
    )
}

/// 安定した読書位置キーから閲覧履歴キーを導出する。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn history_key_for_stable_position_key(position_key: &str) -> String {
    let suffix = position_key
        .strip_prefix(POSITION_KEY_PREFIX)
        .unwrap_or(position_key);
    format!("{}{suffix}", crate::storage_history::HISTORY_KEY_PREFIX)
}

/// 保存された読書位置を読む。localStorage が使えない場合は `None`。
#[cfg(target_arch = "wasm32")]
pub(crate) fn load_position(key: &str) -> Option<SavedPosition> {
    let storage = web_sys::window()?.local_storage().ok()??;
    let raw = storage.get_item(key).ok()??;
    serde_json::from_str(&raw).ok()
}

/// 現在時刻（Unix ミリ秒）を返す。
#[cfg(target_arch = "wasm32")]
pub(crate) fn now_millis() -> f64 {
    js_sys::Date::now()
}

/// 保存時刻をローカルタイムの `YYYY-MM-DD HH:MM` に整形する。
/// `saved_at` が 0（旧データ）の場合は空文字を返す。
#[cfg(target_arch = "wasm32")]
pub(crate) fn format_saved_at(saved_at: f64) -> String {
    if saved_at <= 0.0 {
        return String::new();
    }
    let date = js_sys::Date::new(&JsValue::from_f64(saved_at));
    let pad = |value: u32| -> String { format!("{value:02}") };
    let year = date.get_full_year();
    let month = pad(date.get_month() + 1);
    let day = pad(date.get_date());
    let hour = pad(date.get_hours());
    let minute = pad(date.get_minutes());
    format!("{year:04}-{month}-{day} {hour}:{minute}")
}

/// `openrustbooks:position:` のキーと保存時刻（Unix ミリ秒）を列挙する。
#[cfg(target_arch = "wasm32")]
pub(crate) fn list_positions(storage: &web_sys::Storage) -> Vec<(String, f64)> {
    let Ok(length) = storage.length() else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    for index in 0..length {
        let Ok(Some(key)) = storage.key(index) else {
            continue;
        };
        if !key.starts_with(POSITION_KEY_PREFIX) {
            continue;
        }
        let saved_at = storage
            .get_item(&key)
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str::<SavedPosition>(&raw).ok())
            .map(|position| position.saved_at)
            .unwrap_or(0.0);
        entries.push((key, saved_at));
    }
    entries
}

/// 保存時刻の新しい順に並べ替える（`savedAt` が 0・非有限の値は最も古い扱い）。
///
/// 同時刻のエントリはキーの辞書順で安定化し、`localStorage` の列挙順に
/// 依存しない決定論的な順序にする。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn sort_newest_first(entries: &mut [(String, f64)]) {
    entries.sort_by(|left, right| {
        let left_time = if left.1.is_finite() && left.1 > 0.0 {
            left.1
        } else {
            f64::NEG_INFINITY
        };
        let right_time = if right.1.is_finite() && right.1 > 0.0 {
            right.1
        } else {
            f64::NEG_INFINITY
        };
        right_time
            .total_cmp(&left_time)
            .then_with(|| left.0.cmp(&right.0))
    });
}

/// 読書位置を掃除する。
///
/// 寿命（90 日）を過ぎたエントリを削除し、件数が上限（40）を超えていれば
/// 古い順に削除する。`keep` に渡したキー（現在開いている本）は必ず残す。
/// 読書位置以外のキーには触らない。
#[cfg(target_arch = "wasm32")]
pub(crate) fn prune_positions(storage: &web_sys::Storage, keep: &str) {
    let cutoff = now_millis() - POSITION_MAX_AGE_DAYS * 24.0 * 60.0 * 60.0 * 1000.0;
    for (key, saved_at) in list_positions(storage) {
        if key == keep {
            continue;
        }
        // `savedAt` が 0 の旧形式は寿命判定の対象にしない（件数上限で扱う）。
        if saved_at > 0.0 && saved_at < cutoff {
            let _ = storage.remove_item(&key);
        }
    }

    let remaining = list_positions(storage);
    if remaining.len() <= POSITION_LIMIT {
        return;
    }
    let has_current = remaining.iter().any(|(key, _)| key == keep);
    let budget = if has_current {
        POSITION_LIMIT.saturating_sub(1)
    } else {
        POSITION_LIMIT
    };
    let mut others: Vec<(String, f64)> = remaining
        .into_iter()
        .filter(|(key, _)| key != keep)
        .collect();
    sort_newest_first(&mut others);
    for (key, _) in others.into_iter().skip(budget) {
        let _ = storage.remove_item(&key);
    }
}

/// 読書位置を保存する。localStorage が使えない場合は通知して諦める。
///
/// 保存のたびに古いエントリを掃除する。容量超過で失敗した場合は件数を
/// 減らして再試行し、削除件数・残件数・再保存結果を通知する。通常の
/// 掃除（90 日 / 40 件）の挙動は変更しない。
#[cfg(target_arch = "wasm32")]
pub(crate) fn save_position(key: &str, position: &SavedPosition) {
    let Some(window) = web_sys::window() else {
        report_save_failure("読書位置", SaveErrorTarget::Reader);
        return;
    };
    let Ok(Some(storage)) = window.local_storage() else {
        report_save_failure("読書位置", SaveErrorTarget::Reader);
        return;
    };
    let position = SavedPosition {
        saved_at: now_millis(),
        ..position.clone()
    };
    let Ok(raw) = serde_json::to_string(&position) else {
        return;
    };
    if storage.set_item(key, &raw).is_ok() {
        prune_positions(&storage, key);
        return;
    }

    // 容量超過。古い順に減らして再試行する。remove_item が成功した件数だけを
    // 数え、再試行の成否と残件数を利用者へ通知する（キー名・生エラーは渡さない）。
    let mut deleted = 0usize;
    let mut saved = false;
    for keep in [POSITION_MIN_KEEP, 1] {
        let mut entries: Vec<(String, f64)> = list_positions(&storage)
            .into_iter()
            .filter(|(entry_key, _)| entry_key != key)
            .collect();
        sort_newest_first(&mut entries);
        for (old_key, _) in entries.into_iter().skip(keep) {
            if storage.remove_item(&old_key).is_ok() {
                deleted += 1;
            }
        }
        if storage.set_item(key, &raw).is_ok() {
            saved = true;
            break;
        }
    }
    let remaining = list_positions(&storage).len();
    report_position_prune(deleted, remaining, saved);
}

/// 保存した読書位置をすべて削除し、(削除件数, 1 件でも失敗したか) を返す。
#[cfg(target_arch = "wasm32")]
pub(crate) fn clear_reading_positions() -> (usize, bool) {
    let Some(window) = web_sys::window() else {
        return (0, false);
    };
    let Ok(Some(storage)) = window.local_storage() else {
        return (0, false);
    };
    let Ok(length) = storage.length() else {
        return (0, false);
    };
    let mut keys = Vec::new();
    for index in 0..length {
        if let Ok(Some(key)) = storage.key(index)
            && key.starts_with(POSITION_KEY_PREFIX)
        {
            keys.push(key);
        }
    }
    let mut removed = 0;
    let mut failed = false;
    for key in keys {
        if storage.remove_item(&key).is_ok() {
            removed += 1;
        } else {
            failed = true;
        }
    }
    if failed {
        // 失敗が複数件でも通知は 1 回だけ。キー名・値・件数・生エラーは載せない。
        report_save_failure("全消去", SaveErrorTarget::Reader);
    }
    (removed, failed)
}

/// 読書位置を JSON としてダウンロードする。
#[cfg(target_arch = "wasm32")]
pub(crate) fn export_positions() -> usize {
    let Some(window) = web_sys::window() else {
        return 0;
    };
    let Ok(Some(storage)) = window.local_storage() else {
        return 0;
    };
    let Ok(length) = storage.length() else {
        return 0;
    };
    let mut positions = serde_json::Map::new();
    for index in 0..length {
        let Ok(Some(key)) = storage.key(index) else {
            continue;
        };
        if !key.starts_with(POSITION_KEY_PREFIX) {
            continue;
        }
        if let Ok(Some(value)) = storage.get_item(&key) {
            positions.insert(key, serde_json::Value::String(value));
        }
    }
    // エディタの下書きも含める。1 MiB 超の値は復元側で受け付けないため、
    // エクスポート側でも除外する（ADR-0167 の上限を維持）。
    let mut drafts = serde_json::Map::new();
    for index in 0..length {
        let Ok(Some(key)) = storage.key(index) else {
            continue;
        };
        if !key.starts_with(EDITOR_DRAFT_KEY_PREFIX) {
            continue;
        }
        if let Ok(Some(value)) = storage.get_item(&key)
            && value.len() <= EDITOR_DRAFT_MAX_BYTES
        {
            drafts.insert(key, serde_json::Value::String(value));
        }
    }
    let count = positions.len() + drafts.len();
    if count == 0 {
        // 保存済み位置・下書きが無い場合は空ファイルを出力しない
        // （呼び出し側が警告を表示する）。
        return 0;
    }

    // 表示設定も含める。
    let settings = storage
        .get_item(SETTINGS_KEY)
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok());

    // 移動履歴も含める。値は localStorage から取得した JSON をそのまま使う。
    let mut history = serde_json::Map::new();
    for index in 0..length {
        let Ok(Some(key)) = storage.key(index) else {
            continue;
        };
        if !key.starts_with(HISTORY_KEY_PREFIX) {
            continue;
        }
        if let Ok(Some(value)) = storage.get_item(&key) {
            // 値が SavedHistory として読めるものだけ含める。
            match serde_json::from_str::<SavedHistory>(&value) {
                Ok(_) => match serde_json::from_str::<serde_json::Value>(&value) {
                    Ok(json) => {
                        history.insert(key, json);
                    }
                    Err(_) => continue,
                },
                Err(_) => continue,
            }
        }
    }

    // 本棚メタデータも含める。
    let bookshelf = storage
        .get_item(BOOKSHELF_KEY)
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok());

    let mut root = serde_json::Map::new();
    root.insert(
        "version".to_string(),
        serde_json::Value::from(EXPORT_VERSION),
    );
    root.insert(
        "positions".to_string(),
        serde_json::Value::Object(positions),
    );
    root.insert(
        "settings".to_string(),
        settings.unwrap_or(serde_json::Value::Null),
    );
    root.insert("history".to_string(), serde_json::Value::Object(history));
    root.insert("drafts".to_string(), serde_json::Value::Object(drafts));
    if let Some(bookshelf_val) = bookshelf {
        root.insert("bookshelf".to_string(), bookshelf_val);
    }

    let Ok(raw) = serde_json::to_string_pretty(&root) else {
        return 0;
    };
    // Blob を作ってダウンロードリンクをクリックする。
    let parts = js_sys::Array::new();
    parts.push(&JsValue::from_str(&raw));
    let options = web_sys::BlobPropertyBag::new();
    options.set_type("application/json");
    let Ok(blob) = web_sys::Blob::new_with_str_sequence_and_options(parts.as_ref(), &options)
    else {
        return 0;
    };
    let Ok(url) = web_sys::Url::create_object_url_with_blob(&blob) else {
        return 0;
    };
    let Some(document) = window.document() else {
        let _ = web_sys::Url::revoke_object_url(&url);
        return 0;
    };
    let Ok(anchor) = document.create_element("a") else {
        let _ = web_sys::Url::revoke_object_url(&url);
        return 0;
    };
    let _ = anchor.set_attribute("href", &url);
    let _ = anchor.set_attribute("download", &export_filename());
    if let Some(element) = anchor.dyn_ref::<web_sys::HtmlElement>() {
        element.click();
    }
    // 少し待ってから URL を解放する。
    let url_for_cleanup = url.clone();
    let callback = Closure::once_into_js(move || {
        let _ = web_sys::Url::revoke_object_url(&url_for_cleanup);
    });
    let _ = window
        .set_timeout_with_callback_and_timeout_and_arguments_0(callback.unchecked_ref(), 1000);
    count
}

/// JSON 文字列を検証して取り込む。(読書位置の件数, 履歴の件数) を返す。
///
/// 下書きは復元するが、上記の件数には含めない。
/// 位置／履歴／下書きの set_item が失敗した場合は `failed` に失敗件数を書き、
/// 呼び出し側が成功件数と失敗件数だけを固定文言で告知する（キー・値は出さない）。
/// バックアップに表示設定があるのに現在値保護で復元しなかった場合は
/// `settings_preserved` に true を書き、呼び出し側が固定文言で告知する。
/// 通知自体はこの関数が 1 回だけ発行する。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn imported_settings_present(settings: Option<&serde_json::Value>) -> bool {
    // `"settings": null` は「設定なし」として扱う（JSON に null が書かれても
    // 「取り込めるデータがありませんでした」を正しく返す）。
    matches!(settings, Some(value) if !value.is_null())
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn import_positions(
    raw: &str,
    failed: &mut usize,
    settings_preserved: &mut bool,
) -> Result<(usize, usize), String> {
    // `Value` 展開の前に元テキスト長を再検査し、構造も固定上限で拒否する。
    // ハンドラ側の file.size() 検査に加えて、読み取り後の実長と構造を
    // ここでも確認することで TOCTOU とヒープ枯渇を防ぐ（R3-SE01）。
    // 拒否時は固定文言だけを返し、サイズ・キー・値・パスは出さない。
    if import_json_exceeds_limit(raw.len() as f64) {
        return Err(IMPORT_JSON_TOO_LARGE_MESSAGE.to_string());
    }
    // 構文エラーは既存の解析エラー文言へ、上限超過だけ固定文言へ変換する。
    // どちらもキー・値・サイズ・パスは出さない。
    match import_json_structure_allowed(raw) {
        Ok(()) => {}
        Err(ImportJsonStructureError::Syntax) => {
            return Err("JSON の解析に失敗しました".to_string());
        }
        Err(ImportJsonStructureError::Limit) => {
            return Err(IMPORT_JSON_TOO_LARGE_MESSAGE.to_string());
        }
    }
    let Ok(value) = serde_json::from_str::<serde_json::Value>(raw) else {
        return Err("JSON の解析に失敗しました".to_string());
    };
    let serde_json::Value::Object(map) = value else {
        return Err("JSON はオブジェクトである必要があります".to_string());
    };
    // 未知のバージョンは何も取り込まず拒否する（fail-closed）。
    // version が無い旧形式はそのまま受け付ける。
    if let Some(version) = map.get("version")
        && version.as_u64() != Some(EXPORT_VERSION as u64)
    {
        return Err("未対応のエクスポート形式です。".to_string());
    }
    let Some(window) = web_sys::window() else {
        return Err("window が取得できません".to_string());
    };
    let Ok(Some(storage)) = window.local_storage() else {
        return Err("localStorage が使えません".to_string());
    };
    // 新形式: { positions: {...}, settings: {...} }
    // 旧形式: { position_key: value, ... }
    let (positions, settings) = if map.contains_key("positions") || map.contains_key("settings") {
        let positions = match map.get("positions") {
            Some(serde_json::Value::Object(map)) => map.clone(),
            _ => serde_json::Map::new(),
        };
        let settings = map.get("settings").cloned();
        (positions, settings)
    } else {
        (map.clone(), None)
    };

    let mut imported = 0_usize;
    for (key, value) in &positions {
        if !key.starts_with(POSITION_KEY_PREFIX) {
            continue;
        }
        // 値は文字列でもオブジェクトでも受け付ける。
        let text = match value {
            serde_json::Value::String(text) => text.clone(),
            serde_json::Value::Object(_) => match serde_json::to_string(value) {
                Ok(text) => text,
                Err(_) => continue,
            },
            _ => continue,
        };
        // 値が SavedPosition として読めるか確認する。
        let Ok(incoming) = serde_json::from_str::<SavedPosition>(&text) else {
            continue;
        };
        // 既存の値が新しい場合は上書きしない（マージ）。
        if let Ok(Some(existing_raw)) = storage.get_item(key)
            && let Ok(existing) = serde_json::from_str::<SavedPosition>(&existing_raw)
            && existing.saved_at.is_finite()
            && (!incoming.saved_at.is_finite() || existing.saved_at >= incoming.saved_at)
        {
            continue;
        }
        if storage.set_item(key, &text).is_ok() {
            imported += 1;
        } else {
            *failed += 1;
        }
    }

    // 表示設定の取り込み。
    // 現在の設定が localStorage に存在する場合は維持する。ADR-0032 では
    // 設定を無条件上書きとしていたが、ADR-0151 の監査で古いバックアップに
    // よる現在設定の破壊リスクが指摘されたため、存在する値は守る。
    // 現在の設定が無い初回起動・クリア後のみインポート値で復元する。
    // 設定の明示的な復元オプションは今回は UI を用意しないため未配線。
    let settings_obj = settings.clone();
    let current_settings_exist = storage.get_item(SETTINGS_KEY).ok().flatten().is_some();
    if let Some(serde_json::Value::Object(settings)) = settings_obj {
        if current_settings_exist {
            // 現在値を守るため復元しない。設定値は status に出さず、
            // 呼び出し側が固定文言で理由を告知する。
            *settings_preserved = true;
        } else {
            let merged = ReaderSettings {
                font_scale: settings
                    .get("fontScale")
                    .and_then(|v| v.as_u64())
                    .map(|v| usize::try_from(v).unwrap_or_else(|_| load_settings().font_scale))
                    .unwrap_or_else(|| load_settings().font_scale),
                line_height: settings
                    .get("lineHeight")
                    .and_then(|v| v.as_u64())
                    .map(|v| usize::try_from(v).unwrap_or_else(|_| load_settings().line_height))
                    .unwrap_or_else(|| load_settings().line_height),
                dark: settings
                    .get("dark")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                follow_system: settings
                    .get("followSystem")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                swipe_threshold: settings
                    .get("swipeThreshold")
                    .and_then(|v| v.as_u64())
                    .map(|v| usize::try_from(v).unwrap_or_else(|_| load_settings().swipe_threshold))
                    .unwrap_or_else(|| load_settings().swipe_threshold),
                vertical_scroll_threshold: settings
                    .get("verticalScrollThreshold")
                    .and_then(|v| v.as_u64())
                    .map(|v| {
                        usize::try_from(v)
                            .unwrap_or_else(|_| load_settings().vertical_scroll_threshold)
                    })
                    .unwrap_or_else(|| load_settings().vertical_scroll_threshold),
                downscale_images: settings
                    .get("downscaleImages")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                jpeg_quality: settings
                    .get("jpegQuality")
                    .and_then(|v| v.as_u64())
                    .map(|v| usize::try_from(v).unwrap_or_else(|_| load_settings().jpeg_quality))
                    .unwrap_or_else(|| load_settings().jpeg_quality),
                font_family: settings
                    .get("fontFamily")
                    .and_then(|v| v.as_u64())
                    .map(|v| usize::try_from(v).unwrap_or_else(|_| load_settings().font_family))
                    .unwrap_or_else(|| load_settings().font_family),
                reader_width: settings
                    .get("readerWidth")
                    .and_then(|v| v.as_u64())
                    .map(|v| usize::try_from(v).unwrap_or_else(|_| load_settings().reader_width))
                    .unwrap_or_else(|| load_settings().reader_width),
                sepia: settings
                    .get("sepia")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                vertical: settings
                    .get("vertical")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                continuous_scroll: settings
                    .get("continuousScroll")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                tap_zones_enabled: settings
                    .get("tapZonesEnabled")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
            }
            .normalized();
            save_settings(&merged);
        }
    }

    // 移動履歴の取り込み。値が SavedHistory として読めるものだけ書き込む。
    // 現在同じキーの履歴が存在する場合は維持する（設定と同様に ADR-0151 の
    // 古いバックアップによる破壊リスクへの防御）。履歴の savedAt による
    // マージは今回行わず、現在値の維持で防御する。
    let mut imported_history = 0_usize;
    if let Some(serde_json::Value::Object(history)) = map.get("history") {
        for (key, value) in history {
            if !key.starts_with(HISTORY_KEY_PREFIX) {
                continue;
            }
            // 現在の履歴が存在する場合は上書きしない。
            if storage.get_item(key).ok().flatten().is_some() {
                continue;
            }
            let text = match serde_json::to_string(value) {
                Ok(text) => text,
                Err(_) => continue,
            };
            if serde_json::from_str::<SavedHistory>(&text).is_err() {
                continue;
            }
            if storage.set_item(key, &text).is_ok() {
                imported_history += 1;
            } else {
                *failed += 1;
            }
        }
    }

    // エディタ下書きの取り込み。現在同じキーが存在する場合は維持し
    // （ADR-0157）、値が文字列で 1 MiB 以下のものだけ復元する（ADR-0167）。
    // 復元件数は位置・履歴の戻り値に含めず、set_item の失敗は failed
    // の件数にだけ反映する。下書きだけのバックアップを「データなし」と誤判定
    // しないよう、空判定用に成功件数だけ数える。
    let mut imported_drafts = 0_usize;
    if let Some(serde_json::Value::Object(drafts)) = map.get("drafts") {
        for (key, value) in drafts {
            if !key.starts_with(EDITOR_DRAFT_KEY_PREFIX) {
                continue;
            }
            let serde_json::Value::String(text) = value else {
                continue;
            };
            if text.len() > EDITOR_DRAFT_MAX_BYTES {
                continue;
            }
            if storage.get_item(key).ok().flatten().is_some() {
                continue;
            }
            if storage.set_item(key, text).is_ok() {
                imported_drafts += 1;
            } else {
                *failed += 1;
            }
        }
    }

    // 本棚メタデータの取り込み（後方互換: 未存在なら無視、既存データとはマージ）。
    let mut imported_bookshelf = 0_usize;
    if let Some(bookshelf_val) = map.get("bookshelf")
        && let Ok(text) = serde_json::to_string(bookshelf_val)
    {
        let incoming_items = parse_bookshelf_json(&text);
        if !incoming_items.is_empty() {
            let mut merged = crate::storage_bookshelf::load_bookshelf();
            for item in incoming_items {
                crate::storage_bookshelf::upsert_bookshelf_item(&mut merged, item);
                imported_bookshelf += 1;
            }
            if !save_bookshelf(&merged) {
                *failed += 1;
            }
        }
    }

    if *failed > 0 {
        // 位置・履歴・下書きの set_item 失敗は複数件でも 1 回だけ通知する。
        // キー名・値・生エラーは載せない（件数は呼び出し側の status 固定文言だけ）。
        report_save_failure("インポート", SaveErrorTarget::Reader);
    }

    if imported == 0
        && imported_history == 0
        && imported_drafts == 0
        && imported_bookshelf == 0
        && positions.is_empty()
        && !imported_settings_present(settings.as_ref())
    {
        return Err("取り込めるデータがありませんでした".to_string());
    }
    Ok((imported, imported_history))
}

/// エクスポート JSON の形式バージョン。未知のバージョンは受け付けない。
#[cfg(target_arch = "wasm32")]
pub(crate) const EXPORT_VERSION: u32 = 1;

#[cfg(test)]
mod storage_sort_tests {
    use super::{history_key_for_stable_position_key, sort_newest_first};

    #[test]
    fn sort_newest_first_is_deterministic_and_demotes_non_finite_timestamps() {
        let mut entries = vec![
            ("k-zero-b".to_string(), 0.0),
            ("k-nan".to_string(), f64::NAN),
            ("k-inf".to_string(), f64::INFINITY),
            ("k-tie-b".to_string(), 1000.0),
            ("k-tie-a".to_string(), 1000.0),
            ("k-newest".to_string(), 2000.0),
            ("k-zero-a".to_string(), 0.0),
        ];
        sort_newest_first(&mut entries);
        let keys: Vec<&str> = entries.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(
            keys,
            vec![
                "k-newest", "k-tie-a", "k-tie-b", "k-inf", "k-nan", "k-zero-a", "k-zero-b",
            ]
        );
    }

    #[test]
    fn stable_position_key_maps_to_stable_history_key() {
        assert_eq!(
            history_key_for_stable_position_key("openrustbooks:position:bookshelf:book-1"),
            "openrustbooks:history:bookshelf:book-1"
        );
        assert_eq!(
            history_key_for_stable_position_key("custom-key"),
            "openrustbooks:history:custom-key"
        );
    }
}
