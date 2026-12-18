//! storage module (split from web/src/lib.rs).

#[cfg(target_arch = "wasm32")]
use crate::editor::{EDITOR_DRAFT_KEY_PREFIX, EDITOR_DRAFT_MAX_BYTES};
#[cfg(target_arch = "wasm32")]
use crate::errors::{SaveErrorTarget, report_position_prune, report_save_failure};
#[cfg(target_arch = "wasm32")]
use crate::reader_settings::{ReaderSettings, SETTINGS_KEY, load_settings, save_settings};
// Shared crate-level imports used by this module.
#[cfg(any(target_arch = "wasm32", test))]
use serde::de::DeserializeSeed;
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
#[cfg(target_arch = "wasm32")]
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

/// 保存時刻の新しい順に並べ替える（`savedAt` が 0 の旧形式は最も古い扱い）。
#[cfg(target_arch = "wasm32")]
pub(crate) fn sort_newest_first(entries: &mut [(String, f64)]) {
    entries.sort_by(|left, right| {
        let left_time = if left.1 > 0.0 {
            left.1
        } else {
            f64::NEG_INFINITY
        };
        let right_time = if right.1 > 0.0 {
            right.1
        } else {
            f64::NEG_INFINITY
        };
        right_time
            .partial_cmp(&left_time)
            .unwrap_or(std::cmp::Ordering::Equal)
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

/// インポート JSON のサイズ上限（8 MiB）。
///
/// core::io::DEFAULT_MAX_READ_BYTES（256 MiB）は EPUB などのバイナリを
/// ストリーミングで読むための上限であり、そのまま JSON に流用すると
/// `serde_json::Value` の展開で元テキストに加えて数百 MB のツリーを確保し、
/// ブラウザタブのヒープを枯渇させ得る。したがって core の上限からは導出せず、
/// バックアップ JSON 専用の実用値として固定する（R3-SE01 / ADR-0317）。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) const IMPORT_JSON_MAX_BYTES: f64 = 8.0 * 1024.0 * 1024.0;

/// 上限超過のインポートを拒否する際の固定文言。
/// パス・サイズ値・ファイル名・キー・値は一切出さない（R3-IV01）。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) const IMPORT_JSON_TOO_LARGE_MESSAGE: &str = "ファイルが大きすぎます。";

/// 構造制限の固定上限。正規のエクスポートはトップレベル 5 キー、
/// positions / settings は高々数千件、深さは 4 程度なので、これらは
/// 十分に余裕のある拒否閾値である。上限値は利用者向け文言へ出さない。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) const IMPORT_JSON_MAX_TOP_LEVEL_KEYS: usize = 64;
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) const IMPORT_JSON_MAX_SECTION_KEYS: usize = 10_000;
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) const IMPORT_JSON_MAX_SETTINGS_KEYS: usize = 64;
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) const IMPORT_JSON_MAX_STRING_BYTES: usize = 2 * 1024 * 1024;
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) const IMPORT_JSON_MAX_DEPTH: usize = 16;
/// ノード総数の上限。バイト上限内でも `[null,...]` のような入力で
/// Value のノード数が膨らむため、全体の確保量もここで抑える。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) const IMPORT_JSON_MAX_NODES: usize = 20_000;

/// `file.text()` の前に呼ぶ fail-closed なサイズ検査。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn import_json_exceeds_limit(size: f64) -> bool {
    size > IMPORT_JSON_MAX_BYTES
}

/// 構造走査中のコンテナ種別。トップレベルの positions / settings だけを
/// 個別のキー上限で検査し、それ以外は一律のセクション上限を適用する。
#[cfg(any(target_arch = "wasm32", test))]
#[derive(Clone, Copy)]
pub(crate) enum ImportJsonSection {
    Root,
    Positions,
    Settings,
    Other,
}

/// `serde_json::Value` を組み立てる前に構造を走査するビジター。
///
/// 各ノードの確保をカウントし、キー数・文字列長・深さ・ノード総数が
/// 固定上限を超えた時点で打ち切る。エラー文言は内部で捨てられ、
/// 利用者には `IMPORT_JSON_TOO_LARGE_MESSAGE` だけが返る。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) struct ImportJsonStructureVisitor<'a> {
    pub(crate) depth: usize,
    pub(crate) section: ImportJsonSection,
    pub(crate) budget: &'a std::cell::Cell<usize>,
}

#[cfg(any(target_arch = "wasm32", test))]
impl<'a> ImportJsonStructureVisitor<'a> {
    /// 1 ノード分の予算を消費する。
    pub(crate) fn charge(&self) -> Result<(), String> {
        let used = self.budget.get();
        if used >= IMPORT_JSON_MAX_NODES {
            return Err("node budget exceeded".to_string());
        }
        self.budget.set(used + 1);
        Ok(())
    }

    /// キー・値の文字列長を検査する。
    pub(crate) fn check_string(value: &str) -> Result<(), String> {
        if value.len() > IMPORT_JSON_MAX_STRING_BYTES {
            return Err("string length exceeded".to_string());
        }
        Ok(())
    }
}

#[cfg(any(target_arch = "wasm32", test))]
impl<'de, 'a> serde::de::Visitor<'de> for ImportJsonStructureVisitor<'a> {
    type Value = ();

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a JSON value within import limits")
    }

    fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
    where
        A: serde::de::MapAccess<'de>,
    {
        if self.depth > IMPORT_JSON_MAX_DEPTH {
            return Err(serde::de::Error::custom("depth exceeded"));
        }
        self.charge().map_err(serde::de::Error::custom)?;
        let key_limit = match self.section {
            ImportJsonSection::Root => IMPORT_JSON_MAX_TOP_LEVEL_KEYS,
            ImportJsonSection::Settings => IMPORT_JSON_MAX_SETTINGS_KEYS,
            ImportJsonSection::Positions | ImportJsonSection::Other => IMPORT_JSON_MAX_SECTION_KEYS,
        };
        let mut count = 0_usize;
        while let Some(key) = map.next_key::<String>()? {
            count += 1;
            if count > key_limit {
                return Err(serde::de::Error::custom("key count exceeded"));
            }
            Self::check_string(&key).map_err(serde::de::Error::custom)?;
            let child_section = match self.section {
                ImportJsonSection::Root if key == "positions" => ImportJsonSection::Positions,
                ImportJsonSection::Root if key == "settings" => ImportJsonSection::Settings,
                _ => ImportJsonSection::Other,
            };
            map.next_value_seed(ImportJsonStructureSeed {
                depth: self.depth + 1,
                section: child_section,
                budget: self.budget,
            })?;
        }
        Ok(())
    }

    fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
    where
        A: serde::de::SeqAccess<'de>,
    {
        if self.depth > IMPORT_JSON_MAX_DEPTH {
            return Err(serde::de::Error::custom("depth exceeded"));
        }
        self.charge().map_err(serde::de::Error::custom)?;
        let mut count = 0_usize;
        while seq
            .next_element_seed(ImportJsonStructureSeed {
                depth: self.depth + 1,
                section: ImportJsonSection::Other,
                budget: self.budget,
            })?
            .is_some()
        {
            count += 1;
            if count > IMPORT_JSON_MAX_SECTION_KEYS {
                return Err(serde::de::Error::custom("element count exceeded"));
            }
        }
        Ok(())
    }

    fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        self.charge().map_err(E::custom)?;
        Self::check_string(value).map_err(E::custom)
    }

    fn visit_string<E>(self, value: String) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        self.visit_str(&value)
    }

    fn visit_u64<E>(self, _value: u64) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        self.charge().map_err(E::custom)
    }

    fn visit_i64<E>(self, _value: i64) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        self.charge().map_err(E::custom)
    }

    fn visit_f64<E>(self, _value: f64) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        self.charge().map_err(E::custom)
    }

    fn visit_bool<E>(self, _value: bool) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        self.charge().map_err(E::custom)
    }

    fn visit_none<E>(self) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        self.charge().map_err(E::custom)
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E>
    where
        E: serde::de::Error,
    {
        self.charge().map_err(E::custom)
    }
}

/// 再帰的な構造走査のためのシード。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) struct ImportJsonStructureSeed<'a> {
    pub(crate) depth: usize,
    pub(crate) section: ImportJsonSection,
    pub(crate) budget: &'a std::cell::Cell<usize>,
}

#[cfg(any(target_arch = "wasm32", test))]
impl<'de, 'a> DeserializeSeed<'de> for ImportJsonStructureSeed<'a> {
    type Value = ();

    fn deserialize<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
    where
        D: serde::de::Deserializer<'de>,
    {
        deserializer.deserialize_any(ImportJsonStructureVisitor {
            depth: self.depth,
            section: self.section,
            budget: self.budget,
        })
    }
}

/// 構造走査の失敗種別。構文エラーは既存の「JSON の解析に失敗しました」へ、
/// 上限超過は `IMPORT_JSON_TOO_LARGE_MESSAGE` へ変換するため区別する。
#[cfg(any(target_arch = "wasm32", test))]
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ImportJsonStructureError {
    Syntax,
    Limit,
}

/// `serde_json::Value` 化の前に、構造が固定上限内かどうかを判定する。
/// Value を一切組み立てないため、拒否時のヒープ確保を抑えられる。
/// 上限超過は `Limit`、JSON として不正な構文は `Syntax` を返す。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn import_json_structure_allowed(raw: &str) -> Result<(), ImportJsonStructureError> {
    let budget = std::cell::Cell::new(0_usize);
    let mut deserializer = serde_json::Deserializer::from_str(raw);
    let result = ImportJsonStructureSeed {
        depth: 1,
        section: ImportJsonSection::Root,
        budget: &budget,
    }
    .deserialize(&mut deserializer);
    match result {
        Ok(()) => Ok(()),
        // 上限超過は `serde::de::Error::custom` 由来なので serde_json では
        // Category::Data になる。それ以外は構文エラーとして扱い、既存の
        // 解析エラー文言を維持する（E2E の文言・check 名は変更しない）。
        Err(error) => match error.classify() {
            serde_json::error::Category::Data => Err(ImportJsonStructureError::Limit),
            serde_json::error::Category::Syntax
            | serde_json::error::Category::Eof
            | serde_json::error::Category::Io => Err(ImportJsonStructureError::Syntax),
        },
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
            && existing.saved_at >= incoming.saved_at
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

    if *failed > 0 {
        // 位置・履歴・下書きの set_item 失敗は複数件でも 1 回だけ通知する。
        // キー名・値・生エラーは載せない（件数は呼び出し側の status 固定文言だけ）。
        report_save_failure("インポート", SaveErrorTarget::Reader);
    }

    if imported == 0
        && imported_history == 0
        && imported_drafts == 0
        && positions.is_empty()
        && !imported_settings_present(settings.as_ref())
    {
        return Err("取り込めるデータがありませんでした".to_string());
    }
    Ok((imported, imported_history))
}

/// 履歴を保存する localStorage のキーの接頭辞。
#[cfg(target_arch = "wasm32")]
pub(crate) const HISTORY_KEY_PREFIX: &str = "openrustbooks:history:";

/// エクスポート JSON の形式バージョン。未知のバージョンは受け付けない。
#[cfg(target_arch = "wasm32")]
pub(crate) const EXPORT_VERSION: u32 = 1;

/// 履歴の 1 エントリを JSON に変換するための構造体。
#[cfg(any(target_arch = "wasm32", test))]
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
#[cfg(any(target_arch = "wasm32", test))]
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

#[cfg(test)]
mod import_size_tests {
    use super::{
        IMPORT_JSON_MAX_BYTES, IMPORT_JSON_MAX_DEPTH, IMPORT_JSON_MAX_NODES,
        IMPORT_JSON_MAX_SECTION_KEYS, IMPORT_JSON_MAX_SETTINGS_KEYS, IMPORT_JSON_MAX_STRING_BYTES,
        IMPORT_JSON_MAX_TOP_LEVEL_KEYS, IMPORT_JSON_TOO_LARGE_MESSAGE, ImportJsonStructureError,
        import_json_exceeds_limit, import_json_structure_allowed, imported_settings_present,
    };

    #[test]
    fn null_settings_are_treated_as_absent() {
        assert!(!imported_settings_present(None));
        assert!(!imported_settings_present(Some(&serde_json::Value::Null)));
        assert!(imported_settings_present(Some(&serde_json::json!({
            "fontScale": 2
        }))));
    }

    /// 指定した数の null 値キーを持つ JSON オブジェクトを作る。
    fn object_with_keys(count: usize) -> String {
        let entries = (0..count)
            .map(|index| format!("\"k{index}\":null"))
            .collect::<Vec<_>>()
            .join(",");
        format!("{{{entries}}}")
    }

    #[test]
    fn import_size_limit_is_practical_and_not_derived_from_core() {
        assert_eq!(IMPORT_JSON_MAX_BYTES, 8.0 * 1024.0 * 1024.0);
        const { assert!(IMPORT_JSON_MAX_BYTES < 256.0 * 1024.0 * 1024.0) };
    }

    #[test]
    fn import_size_limit_accepts_boundary_and_rejects_one_byte_over() {
        assert!(!import_json_exceeds_limit(IMPORT_JSON_MAX_BYTES));
        assert!(import_json_exceeds_limit(IMPORT_JSON_MAX_BYTES + 1.0));
        assert!(!import_json_exceeds_limit(0.0));

        // raw.len() ベースの再チェックも境界で一致することを確認する。
        let at_limit = "x".repeat(IMPORT_JSON_MAX_BYTES as usize);
        assert!(!import_json_exceeds_limit(at_limit.len() as f64));
        let mut over_limit = at_limit;
        over_limit.push('x');
        assert!(import_json_exceeds_limit(over_limit.len() as f64));
    }

    #[test]
    fn import_size_error_is_fixed_without_path_size_or_file_name() {
        let message = IMPORT_JSON_TOO_LARGE_MESSAGE;
        assert_eq!(message, "ファイルが大きすぎます。");
        assert!(!message.contains("256"));
        assert!(!message.contains("MiB"));
        assert!(!message.contains('/'));
        assert!(!message.contains("backup.json"));
        // 構造制限の上限値も固定文言へ露出させない。
        for limit in [
            IMPORT_JSON_MAX_BYTES.to_string(),
            IMPORT_JSON_MAX_TOP_LEVEL_KEYS.to_string(),
            IMPORT_JSON_MAX_SECTION_KEYS.to_string(),
            IMPORT_JSON_MAX_SETTINGS_KEYS.to_string(),
            IMPORT_JSON_MAX_STRING_BYTES.to_string(),
            IMPORT_JSON_MAX_DEPTH.to_string(),
            IMPORT_JSON_MAX_NODES.to_string(),
        ] {
            assert!(!message.contains(&limit), "上限値 {limit} が露出しています");
        }
    }

    #[test]
    fn normal_export_payload_is_accepted_by_structure_check() {
        // 通常のエクスポート JSON（version / positions / settings / history / drafts）は
        // 構造制限を通過し、その後の既存 import フローへ渡される。
        let raw = r#"{
            "version": 1,
            "positions": {
                "openrustbooks:position:ch1": "{\"chapterIndex\":1,\"fragment\":\"p2\",\"scrollTop\":42,\"savedAt\":1700000000000.0}"
            },
            "settings": {"fontScale": 125, "lineHeight": 180, "dark": true, "followSystem": false, "swipeThreshold": 50, "verticalScrollThreshold": 60, "downscaleImages": false, "jpegQuality": 80},
            "history": {
                "openrustbooks:history:doc": "{\"entries\":[{\"chapterIndex\":1,\"fragment\":null,\"scrollTop\":0,\"savedAt\":1700000000000.0}],\"index\":0}"
            },
            "drafts": {"openrustbooks:editor:doc": "下書き本文"}
        }"#;
        assert!(import_json_structure_allowed(raw).is_ok());
    }

    #[test]
    fn structure_check_rejects_excessive_top_level_keys() {
        assert!(
            import_json_structure_allowed(&object_with_keys(IMPORT_JSON_MAX_TOP_LEVEL_KEYS))
                .is_ok()
        );
        assert_eq!(
            import_json_structure_allowed(&object_with_keys(IMPORT_JSON_MAX_TOP_LEVEL_KEYS + 1)),
            Err(ImportJsonStructureError::Limit)
        );
    }

    #[test]
    fn structure_check_rejects_excessive_positions_and_settings_keys() {
        for (section, limit) in [
            ("positions", IMPORT_JSON_MAX_SECTION_KEYS),
            ("settings", IMPORT_JSON_MAX_SETTINGS_KEYS),
        ] {
            let within = format!("{{\"{section}\":{}}}", object_with_keys(limit));
            assert!(
                import_json_structure_allowed(&within).is_ok(),
                "section={section}"
            );
            let over = format!("{{\"{section}\":{}}}", object_with_keys(limit + 1));
            assert_eq!(
                import_json_structure_allowed(&over),
                Err(ImportJsonStructureError::Limit),
                "section={section}"
            );
        }
    }

    #[test]
    fn structure_check_rejects_excessive_nesting_depth() {
        let within = format!(
            "{}null{}",
            "[".repeat(IMPORT_JSON_MAX_DEPTH),
            "]".repeat(IMPORT_JSON_MAX_DEPTH)
        );
        assert!(import_json_structure_allowed(&within).is_ok());
        let over = format!(
            "{}null{}",
            "[".repeat(IMPORT_JSON_MAX_DEPTH + 1),
            "]".repeat(IMPORT_JSON_MAX_DEPTH + 1)
        );
        assert_eq!(
            import_json_structure_allowed(&over),
            Err(ImportJsonStructureError::Limit)
        );
    }

    #[test]
    fn structure_check_rejects_excessive_string_length() {
        // 値の文字列が上限超え。JSON 全体は 8 MiB 以下なので構造制限で拒否される。
        let long_value = "x".repeat(IMPORT_JSON_MAX_STRING_BYTES + 1);
        let with_long_value =
            format!("{{\"positions\":{{\"openrustbooks:position:ch1\":\"{long_value}\"}}}}");
        assert_eq!(
            import_json_structure_allowed(&with_long_value),
            Err(ImportJsonStructureError::Limit)
        );

        // キーの文字列も同じ上限で拒否する。
        let long_key = "x".repeat(IMPORT_JSON_MAX_STRING_BYTES + 1);
        let with_long_key = format!("{{\"{long_key}\":null}}");
        assert_eq!(
            import_json_structure_allowed(&with_long_key),
            Err(ImportJsonStructureError::Limit)
        );
    }

    #[test]
    fn structure_check_rejects_excessive_total_nodes() {
        // 各セクションはキー上限内でも、合計のノード数が上限を超えれば拒否する。
        let section = object_with_keys(IMPORT_JSON_MAX_SECTION_KEYS);
        let raw = format!("{{\"positions\":{section},\"history\":{section},\"drafts\":{section}}}");
        assert_eq!(
            import_json_structure_allowed(&raw),
            Err(ImportJsonStructureError::Limit)
        );
    }

    #[test]
    fn structure_check_distinguishes_syntax_errors_from_limit_violations() {
        // 構文エラーは上限超過ではなく Syntax として扱い、既存の
        // 「JSON の解析に失敗しました」文言へ変換される契約を守る。
        for malformed in ["{", "{\"version\":", "{\"version\":1,}", "not json"] {
            assert_eq!(
                import_json_structure_allowed(malformed),
                Err(ImportJsonStructureError::Syntax),
                "malformed={malformed}"
            );
        }
        let over = object_with_keys(IMPORT_JSON_MAX_TOP_LEVEL_KEYS + 1);
        assert_eq!(
            import_json_structure_allowed(&over),
            Err(ImportJsonStructureError::Limit)
        );
    }

    #[test]
    fn saved_position_scroll_left_is_optional_and_backward_compatible() {
        use super::SavedPosition;

        let legacy: SavedPosition = serde_json::from_str(
            r#"{"chapterIndex":2,"fragment":null,"scrollTop":120,"savedAt":1000.0}"#,
        )
        .unwrap();
        assert_eq!(legacy.chapter_index, 2);
        assert_eq!(legacy.scroll_top, 120);
        assert_eq!(legacy.scroll_left, None);

        let serialized_horizontal = serde_json::to_string(&legacy).unwrap();
        assert!(!serialized_horizontal.contains("scrollLeft"));

        let vertical = SavedPosition {
            chapter_index: 3,
            fragment: None,
            scroll_top: 0,
            scroll_left: Some(-420),
            saved_at: 2000.0,
        };
        let serialized_vertical = serde_json::to_string(&vertical).unwrap();
        assert!(serialized_vertical.contains(r#""scrollLeft":-420"#));
        let restored: SavedPosition = serde_json::from_str(&serialized_vertical).unwrap();
        assert_eq!(restored, vertical);
    }

    #[test]
    fn saved_history_scroll_left_roundtrips_and_accepts_legacy_payload() {
        use super::{SavedHistory, SavedHistoryEntry};

        let legacy: SavedHistory = serde_json::from_str(
            r#"{"entries":[{"chapterIndex":1,"fragment":null,"scrollTop":50,"savedAt":100.0}],"index":0}"#,
        )
        .unwrap();
        assert_eq!(legacy.entries[0].scroll_left, None);
        assert!(
            !serde_json::to_string(&legacy)
                .unwrap()
                .contains("scrollLeft")
        );

        let vertical = SavedHistory {
            entries: vec![SavedHistoryEntry {
                chapter_index: 1,
                fragment: None,
                scroll_top: 0,
                scroll_left: Some(-300),
                saved_at: 200.0,
            }],
            index: 0,
        };
        let raw = serde_json::to_string(&vertical).unwrap();
        assert!(raw.contains(r#""scrollLeft":-300"#));
        assert_eq!(
            serde_json::from_str::<SavedHistory>(&raw).unwrap(),
            vertical
        );
    }

    #[test]
    fn export_payload_with_scroll_left_passes_structure_check() {
        let raw = r#"{
            "version": 1,
            "positions": {
                "openrustbooks:position:ch1": "{\"chapterIndex\":1,\"fragment\":null,\"scrollTop\":0,\"scrollLeft\":-420,\"savedAt\":1700000000000.0}"
            },
            "settings": {"vertical": true, "continuousScroll": true},
            "history": {
                "openrustbooks:history:doc": {"entries":[{"chapterIndex":1,"fragment":null,"scrollTop":0,"scrollLeft":-420,"savedAt":1700000000000.0}],"index":0}
            },
            "drafts": {}
        }"#;
        assert!(import_json_structure_allowed(raw).is_ok());
    }
}
