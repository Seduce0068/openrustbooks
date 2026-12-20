//! Bookshelf (library) metadata persistence, filtering, sorting, and in-memory EPUB cache.

#[cfg(target_arch = "wasm32")]
use crate::epub_store::EpubPersistenceError;
#[cfg(target_arch = "wasm32")]
use crate::errors::{SaveErrorTarget, report_save_failure};
#[cfg(target_arch = "wasm32")]
use crate::storage::{POSITION_KEY_PREFIX, SavedPosition, now_millis};

/// 本棚メタデータを保存する localStorage キー。
#[cfg(target_arch = "wasm32")]
pub(crate) const BOOKSHELF_KEY: &str = "openrustbooks:bookshelf";

/// 本棚の表示モード（カード／リスト）を保存する localStorage キー。
#[cfg(target_arch = "wasm32")]
const BOOKSHELF_VIEW_MODE_KEY: &str = "openrustbooks:bookshelf:viewMode";

/// バックアップ取り込みサイズ上限設定を保存する localStorage キー。
#[cfg(target_arch = "wasm32")]
const BACKUP_IMPORT_LIMIT_KEY: &str = "openrustbooks:bookshelf:backupImportLimit";

/// 1 MiB のバイト数。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) const MIB_BYTES: usize = 1024 * 1024;

/// カスタム取り込み上限の最小 MiB 値。
pub(crate) const MIN_CUSTOM_BACKUP_IMPORT_LIMIT_MIB: u32 = 1;

/// カスタム取り込み上限の最大 MiB 値（wasm32 の 4 GiB アドレス空間に収める）。
pub(crate) const MAX_CUSTOM_BACKUP_IMPORT_LIMIT_MIB: u32 = 4096;

/// メモリ注意書きを表示するしきい値（MiB）。
const MEMORY_WARNING_THRESHOLD_MIB: u32 = 256;

/// 本棚に保持する最大アイテム数（localStorage 容量保護）。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) const MAX_BOOKSHELF_ITEMS: usize = 500;

/// 本棚 1 ページあたりの表示冊数（大規模本棚でもモバイルが縦長にならない値）。
pub(crate) const BOOKSHELF_PAGE_SIZE: usize = 48;

/// 本棚 JSON の最大バイト数（1 MiB）。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) const MAX_BOOKSHELF_BYTES: usize = 1024 * 1024;

/// 1 冊あたりに付与できる最大タグ数。
pub(crate) const MAX_TAGS_PER_BOOK: usize = 20;

/// 1 タグの最大文字数。
pub(crate) const MAX_TAG_CHARS: usize = 40;

/// 安定ソースキーの最大文字数。
#[cfg(any(target_arch = "wasm32", test))]
const MAX_STABLE_SOURCE_KEY_CHARS: usize = 2048;

/// 本棚項目 ID から導出する読書位置キーの接頭辞。
pub(crate) const BOOKSHELF_POSITION_PREFIX: &str = "openrustbooks:position:bookshelf:";

/// セッション内 EPUB キャッシュの合計サイズ下限（64 MiB）。
#[cfg(any(target_arch = "wasm32", test))]
const MAX_CACHED_EPUB_TOTAL_BYTES: usize = 64 * 1024 * 1024;

/// WebNovelReader バックアップ取り込みのサイズ上限設定。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum BackupImportLimit {
    #[default]
    Mib64,
    Mib256,
    Mib512,
    Gib1,
    Unlimited,
    Custom(u32),
}

impl BackupImportLimit {
    /// セレクタの `value` 属性値を返す。
    pub(crate) fn select_value(self) -> &'static str {
        match self {
            Self::Mib64 => "64",
            Self::Mib256 => "256",
            Self::Mib512 => "512",
            Self::Gib1 => "1024",
            Self::Unlimited => "unlimited",
            Self::Custom(_) => "custom",
        }
    }

    /// セレクタの `value` とカスタム MiB 値から設定を組み立てる。
    pub(crate) fn from_select_value(value: &str, custom_mib: u32) -> Self {
        match value.trim() {
            "256" => Self::Mib256,
            "512" => Self::Mib512,
            "1024" => Self::Gib1,
            "unlimited" => Self::Unlimited,
            "custom" => Self::Custom(Self::clamp_custom_mib(custom_mib)),
            _ => Self::Mib64,
        }
    }

    /// localStorage 永続化用の文字列へ変換する。
    #[cfg(any(target_arch = "wasm32", test))]
    pub(crate) fn to_storage_string(self) -> String {
        match self {
            Self::Mib64 => "64".to_string(),
            Self::Mib256 => "256".to_string(),
            Self::Mib512 => "512".to_string(),
            Self::Gib1 => "1024".to_string(),
            Self::Unlimited => "unlimited".to_string(),
            Self::Custom(mib) => format!("custom:{}", Self::clamp_custom_mib(mib)),
        }
    }

    /// localStorage の保存値から復元する（不正値・未知値は標準 64 MiB へフォールバック）。
    #[cfg(any(target_arch = "wasm32", test))]
    pub(crate) fn from_storage_str(raw: &str) -> Self {
        let trimmed = raw.trim();
        match trimmed {
            "64" => Self::Mib64,
            "256" => Self::Mib256,
            "512" => Self::Mib512,
            "1024" => Self::Gib1,
            "unlimited" => Self::Unlimited,
            _ => trimmed
                .strip_prefix("custom:")
                .and_then(Self::parse_custom_mib)
                .map(Self::Custom)
                .unwrap_or(Self::Mib64),
        }
    }

    /// カスタム MiB 入力文字列を検証・パースする。
    pub(crate) fn parse_custom_mib(raw: &str) -> Option<u32> {
        let mib = raw.trim().parse::<u32>().ok()?;
        if (MIN_CUSTOM_BACKUP_IMPORT_LIMIT_MIB..=MAX_CUSTOM_BACKUP_IMPORT_LIMIT_MIB).contains(&mib)
        {
            Some(mib)
        } else {
            None
        }
    }

    fn clamp_custom_mib(mib: u32) -> u32 {
        mib.clamp(
            MIN_CUSTOM_BACKUP_IMPORT_LIMIT_MIB,
            MAX_CUSTOM_BACKUP_IMPORT_LIMIT_MIB,
        )
    }

    /// 取り込み上限を MiB 単位で返す（無制限なら `None`）。
    #[cfg(any(target_arch = "wasm32", test))]
    pub(crate) fn max_mib(self) -> Option<u32> {
        match self {
            Self::Mib64 => Some(64),
            Self::Mib256 => Some(256),
            Self::Mib512 => Some(512),
            Self::Gib1 => Some(1024),
            Self::Unlimited => None,
            Self::Custom(mib) => Some(Self::clamp_custom_mib(mib)),
        }
    }

    /// 取り込み上限をバイト単位で返す（無制限なら `None`）。
    #[cfg(any(target_arch = "wasm32", test))]
    pub(crate) fn max_bytes(self) -> Option<usize> {
        self.max_mib()
            .map(|mib| (mib as usize).saturating_mul(MIB_BYTES))
    }

    /// メモリ・WASM 上限に関する注意書きを表示すべきか返す。
    pub(crate) fn needs_memory_warning(self) -> bool {
        match self {
            Self::Mib64 => false,
            Self::Mib256 | Self::Mib512 | Self::Gib1 | Self::Unlimited => true,
            Self::Custom(mib) => Self::clamp_custom_mib(mib) >= MEMORY_WARNING_THRESHOLD_MIB,
        }
    }

    /// セッション内 EPUB キャッシュの実効上限バイト数を返す（下限 64 MiB）。
    #[cfg(any(target_arch = "wasm32", test))]
    pub(crate) fn effective_cache_limit_bytes(self) -> usize {
        match self.max_bytes() {
            Some(limit) => limit.max(MAX_CACHED_EPUB_TOTAL_BYTES),
            None => usize::MAX,
        }
    }
}

/// 本棚 1 冊分の永続メタデータ。
///
/// 既存データ読込時の後方互換を保つため、拡張フィールドにはすべて `#[serde(default)]` を付与する。
#[derive(serde::Deserialize, serde::Serialize, Clone, Debug, PartialEq)]
pub(crate) struct BookshelfItem {
    pub(crate) id: String,
    #[serde(default)]
    pub(crate) title: String,
    #[serde(default)]
    pub(crate) author: String,
    #[serde(default)]
    pub(crate) filename: String,
    #[serde(rename = "positionKey", default)]
    pub(crate) position_key: String,
    #[serde(default)]
    pub(crate) favorite: bool,
    #[serde(default)]
    pub(crate) tags: Vec<String>,
    #[serde(rename = "progressPercent", default)]
    pub(crate) progress_percent: u8,
    #[serde(rename = "lastOpenedAt", default)]
    pub(crate) last_opened_at: f64,
    #[serde(rename = "addedAt", default)]
    pub(crate) added_at: f64,
    #[serde(rename = "chapterCount", default)]
    pub(crate) chapter_count: usize,
    #[serde(rename = "sourceUrl", default, skip_serializing_if = "Option::is_none")]
    pub(crate) source_url: Option<String>,
    #[serde(
        rename = "stableSourceKey",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub(crate) stable_source_key: Option<String>,
}

/// 本棚の並び順。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BookshelfSortOrder {
    Recent,
    FavoriteFirst,
    TitleAsc,
    AddedDesc,
}

impl BookshelfSortOrder {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Recent => "recent",
            Self::FavoriteFirst => "favorite",
            Self::TitleAsc => "title",
            Self::AddedDesc => "added",
        }
    }

    pub(crate) fn from_str(value: &str) -> Self {
        match value {
            "favorite" => Self::FavoriteFirst,
            "title" => Self::TitleAsc,
            "added" => Self::AddedDesc,
            _ => Self::Recent,
        }
    }
}

/// 本棚の表示モード。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BookshelfViewMode {
    Card,
    List,
}

impl BookshelfViewMode {
    #[cfg(target_arch = "wasm32")]
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Card => "card",
            Self::List => "list",
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn from_str(value: &str) -> Self {
        match value {
            "list" => Self::List,
            _ => Self::Card,
        }
    }
}

/// タグ文字列を正規化する（前後空白除去・空文字拒否・最大文字数制限）。
pub(crate) fn normalize_tag(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_control()) {
        return None;
    }
    let limited: String = trimmed.chars().take(MAX_TAG_CHARS).collect();
    if limited.is_empty() {
        None
    } else {
        Some(limited)
    }
}

/// アイテムを正規化する（進捗率 0..=100、非有限タイムスタンプ補正、タグ重複除去）。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn normalize_bookshelf_item(mut item: BookshelfItem) -> BookshelfItem {
    item.title = item.title.trim().to_string();
    item.author = item.author.trim().to_string();
    item.filename = item.filename.trim().to_string();
    if item.title.is_empty() {
        item.title = if !item.filename.is_empty() {
            strip_extension(&item.filename)
        } else {
            "無題の書籍".to_string()
        };
    }
    item.progress_percent = item.progress_percent.min(100);
    if !item.last_opened_at.is_finite() || item.last_opened_at < 0.0 {
        item.last_opened_at = 0.0;
    }
    if !item.added_at.is_finite() || item.added_at < 0.0 {
        item.added_at = 0.0;
    }
    let mut unique_tags = Vec::new();
    for raw_tag in item.tags {
        if unique_tags.len() >= MAX_TAGS_PER_BOOK {
            break;
        }
        if let Some(tag) = normalize_tag(&raw_tag)
            && !unique_tags.iter().any(|existing| existing == &tag)
        {
            unique_tags.push(tag);
        }
    }
    item.tags = unique_tags;
    item.source_url = item
        .source_url
        .map(|u| u.trim().to_string())
        .filter(|u| u.starts_with("https://"));
    item.stable_source_key = item
        .stable_source_key
        .map(|key| key.trim().to_string())
        .filter(|key| {
            !key.is_empty()
                && !key.chars().any(|c| c.is_control())
                && key.chars().count() <= MAX_STABLE_SOURCE_KEY_CHARS
        });
    item
}

#[cfg(any(target_arch = "wasm32", test))]
fn strip_extension(filename: &str) -> String {
    let base = filename.rsplit(['/', '\\']).next().unwrap_or(filename);
    let stem = base.rsplit_once('.').map_or(base, |(s, _)| s).trim();
    if stem.is_empty() {
        base.to_string()
    } else {
        stem.to_string()
    }
}

/// 本棚項目 ID から安定した読書位置キーを作る。
pub(crate) fn bookshelf_position_key(book_id: &str) -> String {
    format!("{BOOKSHELF_POSITION_PREFIX}{book_id}")
}

/// `position_key` が空なら本棚項目 ID ベースの安定キーを割り当てる。
/// 変更した場合は `true` を返す。
pub(crate) fn assign_stable_position_key_if_missing(item: &mut BookshelfItem) -> bool {
    if item.position_key.trim().is_empty() {
        item.position_key = bookshelf_position_key(&item.id);
        true
    } else {
        false
    }
}

/// URL から安定ソースキーを作る。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn stable_url_source_key(url: &str) -> Option<String> {
    let trimmed = url.trim();
    (!trimmed.is_empty()).then(|| format!("url:{trimmed}"))
}

/// `openrustbooks:position:<name>:<size>:<mtime>` からファイル名を取り出す。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn filename_from_position_key(key: &str) -> Option<String> {
    let rest = key.strip_prefix("openrustbooks:position:")?;
    // 末尾の `:<size>:<mtime>` を 2 回後ろから分割してファイル名を復元する。
    let (without_mtime, _mtime) = rest.rsplit_once(':')?;
    let (filename, _size) = without_mtime.rsplit_once(':')?;
    let trimmed = filename.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// JSON 文字列から本棚一覧を安全に復元する（後方互換・上限付き）。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn parse_bookshelf_json(raw: &str) -> Vec<BookshelfItem> {
    if raw.len() > MAX_BOOKSHELF_BYTES {
        return Vec::new();
    }
    let Ok(items) = serde_json::from_str::<Vec<BookshelfItem>>(raw) else {
        return Vec::new();
    };
    items
        .into_iter()
        .filter(|item| !item.id.trim().is_empty())
        .take(MAX_BOOKSHELF_ITEMS)
        .map(normalize_bookshelf_item)
        .collect()
}

/// アイテムにタグを追加する。追加できたら `true`。
pub(crate) fn add_tag_to_item(item: &mut BookshelfItem, raw_tag: &str) -> bool {
    if item.tags.len() >= MAX_TAGS_PER_BOOK {
        return false;
    }
    let Some(tag) = normalize_tag(raw_tag) else {
        return false;
    };
    if item.tags.iter().any(|existing| existing == &tag) {
        return false;
    }
    item.tags.push(tag);
    true
}

/// アイテムからタグを削除する。削除できたら `true`。
pub(crate) fn remove_tag_from_item(item: &mut BookshelfItem, tag: &str) -> bool {
    let before = item.tags.len();
    item.tags.retain(|existing| existing != tag);
    item.tags.len() != before
}

/// 全アイテムのタグ一覧を重複なし・昇順で収集する。
pub(crate) fn collect_all_tags(items: &[BookshelfItem]) -> Vec<String> {
    let mut tags: Vec<String> = Vec::new();
    for item in items {
        for tag in &item.tags {
            if !tags.iter().any(|existing| existing == tag) {
                tags.push(tag.clone());
            }
        }
    }
    tags.sort();
    tags
}

/// Web 小説 URL 入力を fail-closed で検証する（HTTPS のみ・SSRF/禁止ホスト拒否）。
pub(crate) fn validate_web_novel_url_input(raw: &str) -> Result<String, &'static str> {
    use openrustbooks_core::web_novel::{WebNovelError, validate_public_https_url};

    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Web 小説の URL を入力してください。");
    }
    match validate_public_https_url(trimmed) {
        Ok(url) => Ok(url.to_string()),
        Err(WebNovelError::DeniedHost) => Err("このサイトは自動取得の対象外（禁止ホスト）です。"),
        Err(WebNovelError::DisallowedAddress) => {
            Err("ローカルまたは非公開ネットワークのアドレスは登録できません。")
        }
        Err(_) => Err("https:// で始まる正しい公開 URL を入力してください。"),
    }
}

/// ブラウザ単独環境で URL ブックマークを登録する際の初期タイトルを生成する。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn bookmark_title_from_url(url: &str) -> String {
    let trimmed = url.trim();
    let without_scheme = trimmed
        .strip_prefix("https://")
        .unwrap_or(trimmed)
        .trim_end_matches('/');
    if without_scheme.is_empty() {
        "Web 小説ブックマーク".to_string()
    } else {
        without_scheme.chars().take(80).collect()
    }
}

/// 本棚へ upsert した結果。
#[cfg(any(target_arch = "wasm32", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BookshelfUpsertOutcome {
    Inserted,
    Updated,
    DuplicateOrSkipped,
}

#[cfg(any(target_arch = "wasm32", test))]
fn bookshelf_identity_matches(existing: &BookshelfItem, incoming: &BookshelfItem) -> bool {
    if existing.id == incoming.id {
        return true;
    }
    if !incoming.position_key.is_empty() && existing.position_key == incoming.position_key {
        return true;
    }
    match (
        existing.stable_source_key.as_deref(),
        incoming.stable_source_key.as_deref(),
    ) {
        (Some(left), Some(right)) => left == right,
        _ => {
            if incoming.source_url.is_some() && existing.source_url == incoming.source_url {
                return true;
            }
            incoming.source_url.is_none()
                && existing.source_url.is_none()
                && existing.position_key.is_empty()
                && incoming.position_key.is_empty()
                && !incoming.filename.is_empty()
                && existing.filename == incoming.filename
                && !incoming.title.is_empty()
                && existing.title == incoming.title
        }
    }
}

/// 既存リストで incoming と同一性が一致する最初のインデックスを返す。
///
/// 安定ソースキーを持つ同士ではキー一致のみを採用し、異なるキーが同じ
/// `source_url` を共有していても別作品として保持する。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn find_bookshelf_match_index(
    items: &[BookshelfItem],
    incoming: &BookshelfItem,
) -> Option<usize> {
    let incoming = normalize_bookshelf_item(incoming.clone());
    items
        .iter()
        .position(|item| bookshelf_identity_matches(item, &incoming))
}

/// 既存リストへ本棚アイテムを追加またはマージ更新し、結果種別を返す。
///
/// 同一 `id`、同一 `position_key`（非空）、同一安定ソースキー、または
/// 安定キーを持たないレガシー項目の同一 `source_url` のアイテムがあれば、
/// 既存の `favorite` / `tags` / `added_at` を保持しつつタイトル・著者・章数・進捗・最終閲覧日時を更新する。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn upsert_bookshelf_item_with_outcome(
    items: &mut Vec<BookshelfItem>,
    incoming: BookshelfItem,
) -> BookshelfUpsertOutcome {
    let incoming = normalize_bookshelf_item(incoming);
    let existing_idx = items
        .iter()
        .position(|item| bookshelf_identity_matches(item, &incoming));

    if let Some(idx) = existing_idx {
        let before = items[idx].clone();
        let existing = &mut items[idx];
        if !incoming.title.is_empty() && incoming.title != "無題の書籍" {
            existing.title = incoming.title;
        }
        if !incoming.author.is_empty() {
            existing.author = incoming.author;
        }
        if !incoming.filename.is_empty() {
            existing.filename = incoming.filename;
        }
        if !incoming.position_key.is_empty() {
            existing.position_key = incoming.position_key;
        }
        if incoming.favorite {
            existing.favorite = true;
        }
        for tag in &incoming.tags {
            add_tag_to_item(existing, tag);
        }
        if incoming.progress_percent > 0 || existing.progress_percent == 0 {
            existing.progress_percent = incoming.progress_percent;
        }
        if incoming.last_opened_at > existing.last_opened_at {
            existing.last_opened_at = incoming.last_opened_at;
        }
        if existing.added_at <= 0.0 && incoming.added_at > 0.0 {
            existing.added_at = incoming.added_at;
        }
        if incoming.chapter_count > 0 {
            existing.chapter_count = incoming.chapter_count;
        }
        if incoming.source_url.is_some() {
            existing.source_url = incoming.source_url;
        }
        if existing.stable_source_key.is_none() {
            existing.stable_source_key = incoming.stable_source_key;
        }
        if *existing == before {
            BookshelfUpsertOutcome::DuplicateOrSkipped
        } else {
            BookshelfUpsertOutcome::Updated
        }
    } else {
        if items.len() >= MAX_BOOKSHELF_ITEMS {
            // 上限超過時はお気に入り以外の最も古いアイテムを 1 件削除する。
            if let Some(evict_idx) = items
                .iter()
                .enumerate()
                .filter(|(_, item)| !item.favorite)
                .min_by(|(_, a), (_, b)| {
                    a.last_opened_at
                        .total_cmp(&b.last_opened_at)
                        .then_with(|| a.added_at.total_cmp(&b.added_at))
                })
                .map(|(i, _)| i)
            {
                items.remove(evict_idx);
            } else {
                return BookshelfUpsertOutcome::DuplicateOrSkipped;
            }
        }
        items.push(incoming);
        BookshelfUpsertOutcome::Inserted
    }
}

/// 既存リストへ本棚アイテムを追加またはマージ更新する。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn upsert_bookshelf_item(items: &mut Vec<BookshelfItem>, incoming: BookshelfItem) {
    let _ = upsert_bookshelf_item_with_outcome(items, incoming);
}

/// 検索クエリ・お気に入り・タグ・ソート順で本棚一覧を絞り込み＆並べ替える。
pub(crate) fn filter_and_sort_bookshelf(
    items: &[BookshelfItem],
    query: &str,
    favorites_only: bool,
    tag_filter: Option<&str>,
    sort: BookshelfSortOrder,
) -> Vec<BookshelfItem> {
    let normalized_query = query.trim().to_lowercase();
    let tag_filter = tag_filter.map(str::trim).filter(|s| !s.is_empty());

    let mut filtered: Vec<BookshelfItem> = items
        .iter()
        .filter(|item| {
            if favorites_only && !item.favorite {
                return false;
            }
            if let Some(tag) = tag_filter
                && !item.tags.iter().any(|t| t == tag)
            {
                return false;
            }
            if !normalized_query.is_empty() {
                let title_match = item.title.to_lowercase().contains(&normalized_query);
                let author_match = item.author.to_lowercase().contains(&normalized_query);
                let tag_match = item
                    .tags
                    .iter()
                    .any(|t| t.to_lowercase().contains(&normalized_query));
                if !title_match && !author_match && !tag_match {
                    return false;
                }
            }
            true
        })
        .cloned()
        .collect();

    filtered.sort_by(|a, b| match sort {
        BookshelfSortOrder::Recent => b
            .last_opened_at
            .total_cmp(&a.last_opened_at)
            .then_with(|| b.added_at.total_cmp(&a.added_at))
            .then_with(|| a.title.cmp(&b.title)),
        BookshelfSortOrder::FavoriteFirst => b
            .favorite
            .cmp(&a.favorite)
            .then_with(|| b.last_opened_at.total_cmp(&a.last_opened_at))
            .then_with(|| a.title.cmp(&b.title)),
        BookshelfSortOrder::TitleAsc => a
            .title
            .to_lowercase()
            .cmp(&b.title.to_lowercase())
            .then_with(|| a.id.cmp(&b.id)),
        BookshelfSortOrder::AddedDesc => b
            .added_at
            .total_cmp(&a.added_at)
            .then_with(|| a.title.cmp(&b.title)),
    });

    filtered
}

/// 表示対象件数から総ページ数を返す（0 件でも 1 ページとして扱う）。
pub(crate) fn bookshelf_page_count(total_items: usize) -> usize {
    total_items.div_ceil(BOOKSHELF_PAGE_SIZE).max(1)
}

/// ページ番号を有効範囲（0 始まり）へ丸める。
pub(crate) fn clamp_bookshelf_page(page: usize, total_items: usize) -> usize {
    page.min(bookshelf_page_count(total_items).saturating_sub(1))
}

/// 現在ページに表示する要素の範囲（0 始まりの半開区間）を返す。
pub(crate) fn bookshelf_page_bounds(page: usize, total_items: usize) -> std::ops::Range<usize> {
    let page = clamp_bookshelf_page(page, total_items);
    let start = page.saturating_mul(BOOKSHELF_PAGE_SIZE).min(total_items);
    let end = start.saturating_add(BOOKSHELF_PAGE_SIZE).min(total_items);
    start..end
}

/// 本棚一覧を localStorage から読み込む。既存の読書位置（`openrustbooks:position:*`）も自動反映する。
#[cfg(target_arch = "wasm32")]
pub(crate) fn load_bookshelf() -> Vec<BookshelfItem> {
    let Some(window) = web_sys::window() else {
        return Vec::new();
    };
    let Ok(Some(storage)) = window.local_storage() else {
        return Vec::new();
    };
    let mut items = storage
        .get_item(BOOKSHELF_KEY)
        .ok()
        .flatten()
        .map(|raw| parse_bookshelf_json(&raw))
        .unwrap_or_default();

    // 既存の読書位置キーから未登録の書籍を自動反映する。
    let Ok(length) = storage.length() else {
        return items;
    };
    let mut changed = false;
    for index in 0..length {
        let Ok(Some(key)) = storage.key(index) else {
            continue;
        };
        if !key.starts_with(POSITION_KEY_PREFIX) {
            continue;
        }
        if items.iter().any(|item| item.position_key == key) {
            continue;
        }
        let Some(filename) = filename_from_position_key(&key) else {
            continue;
        };
        let saved_at = storage
            .get_item(&key)
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str::<SavedPosition>(&raw).ok())
            .map(|pos| pos.saved_at)
            .unwrap_or(0.0);
        let title = strip_extension(&filename);
        let id = format!("pos-{}", uuid::Uuid::new_v4());
        upsert_bookshelf_item(
            &mut items,
            BookshelfItem {
                id,
                title,
                author: String::new(),
                filename,
                position_key: key,
                favorite: false,
                tags: Vec::new(),
                progress_percent: 0,
                last_opened_at: saved_at,
                added_at: if saved_at > 0.0 {
                    saved_at
                } else {
                    now_millis()
                },
                chapter_count: 0,
                source_url: None,
                stable_source_key: None,
            },
        );
        changed = true;
    }

    if changed {
        let _ = save_bookshelf(&items);
    }
    items
}

/// 本棚一覧を localStorage へ保存する。
#[cfg(target_arch = "wasm32")]
pub(crate) fn save_bookshelf(items: &[BookshelfItem]) -> bool {
    let Some(window) = web_sys::window() else {
        report_save_failure("本棚", SaveErrorTarget::Reader);
        return false;
    };
    let Ok(Some(storage)) = window.local_storage() else {
        report_save_failure("本棚", SaveErrorTarget::Reader);
        return false;
    };
    let Ok(raw) = serde_json::to_string(items) else {
        return false;
    };
    if raw.len() > MAX_BOOKSHELF_BYTES {
        report_save_failure("本棚", SaveErrorTarget::Reader);
        return false;
    }
    if storage.set_item(BOOKSHELF_KEY, &raw).is_err() {
        report_save_failure("本棚", SaveErrorTarget::Reader);
        return false;
    }
    true
}

/// 本棚アイテムを localStorage へ追加・更新する。
/// 既存項目と一致した場合は既存の ID を保つため、解決後の ID を返す。
#[cfg(target_arch = "wasm32")]
pub(crate) fn upsert_bookshelf_in_storage(item: BookshelfItem) -> String {
    let mut items = load_bookshelf();
    let resolved_id = find_bookshelf_match_index(&items, &item)
        .map(|idx| items[idx].id.clone())
        .unwrap_or_else(|| item.id.clone());
    let mut incoming = item;
    incoming.id = resolved_id.clone();
    let _ = upsert_bookshelf_item_with_outcome(&mut items, incoming);
    let _ = save_bookshelf(&items);
    resolved_id
}

/// 読書位置キーに一致する本棚アイテムの進捗率・最終閲覧日時を更新する。
#[cfg(target_arch = "wasm32")]
pub(crate) fn update_bookshelf_progress_by_position_key(pos_key: &str, progress_percent: u8) {
    if pos_key.is_empty() {
        return;
    }
    let mut items = load_bookshelf();
    let mut updated = false;
    let now = now_millis();
    for item in &mut items {
        if item.position_key == pos_key {
            item.progress_percent = progress_percent.min(100);
            item.last_opened_at = now;
            updated = true;
        }
    }
    if updated {
        let _ = save_bookshelf(&items);
    }
}

/// 表示モードを読み込む。
#[cfg(target_arch = "wasm32")]
pub(crate) fn load_bookshelf_view_mode() -> BookshelfViewMode {
    web_sys::window()
        .and_then(|w| w.local_storage().ok().flatten())
        .and_then(|s| s.get_item(BOOKSHELF_VIEW_MODE_KEY).ok().flatten())
        .map(|raw| BookshelfViewMode::from_str(&raw))
        .unwrap_or(BookshelfViewMode::Card)
}

/// 表示モードを保存する。
#[cfg(target_arch = "wasm32")]
pub(crate) fn save_bookshelf_view_mode(mode: BookshelfViewMode) {
    if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
        let _ = storage.set_item(BOOKSHELF_VIEW_MODE_KEY, mode.as_str());
    }
}

/// バックアップ取り込みサイズ上限を読み込む（既定: 64 MiB）。
#[cfg(target_arch = "wasm32")]
pub(crate) fn load_backup_import_limit() -> BackupImportLimit {
    web_sys::window()
        .and_then(|w| w.local_storage().ok().flatten())
        .and_then(|s| s.get_item(BACKUP_IMPORT_LIMIT_KEY).ok().flatten())
        .map(|raw| BackupImportLimit::from_storage_str(&raw))
        .unwrap_or_default()
}

/// バックアップ取り込みサイズ上限を保存する。
#[cfg(target_arch = "wasm32")]
pub(crate) fn save_backup_import_limit(limit: BackupImportLimit) {
    if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
        let _ = storage.set_item(BACKUP_IMPORT_LIMIT_KEY, &limit.to_storage_string());
    }
}

#[cfg(target_arch = "wasm32")]
struct CachedEpubEntry {
    filename: String,
    bytes: Vec<u8>,
}

#[cfg(target_arch = "wasm32")]
thread_local! {
    static BOOKSHELF_EPUB_CACHE: std::cell::RefCell<std::collections::HashMap<String, CachedEpubEntry>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

#[cfg(target_arch = "wasm32")]
thread_local! {
    static PERSISTED_EPUB_IDS: std::cell::RefCell<std::collections::HashSet<String>> =
        std::cell::RefCell::new(std::collections::HashSet::new());
}

/// インポート済み・閲覧済みの EPUB バイト列をセッション内メモリへ保持する（下限 64 MiB・取り込み上限連動）。
#[cfg(target_arch = "wasm32")]
pub(crate) fn cache_bookshelf_epub(id: &str, filename: String, bytes: Vec<u8>) {
    let cache_limit = load_backup_import_limit().effective_cache_limit_bytes();
    if bytes.is_empty() || bytes.len() > cache_limit {
        return;
    }
    BOOKSHELF_EPUB_CACHE.with(|cache| {
        let mut map = cache.borrow_mut();
        let current_total: usize = map.values().map(|e| e.bytes.len()).sum();
        if current_total.saturating_add(bytes.len()) > cache_limit {
            map.clear();
        }
        map.insert(id.to_string(), CachedEpubEntry { filename, bytes });
    });
}

/// セッション内メモリに保持された EPUB バイト列を取得する。
#[cfg(target_arch = "wasm32")]
pub(crate) fn get_cached_bookshelf_epub(id: &str) -> Option<(String, Vec<u8>)> {
    BOOKSHELF_EPUB_CACHE.with(|cache| {
        cache
            .borrow()
            .get(id)
            .map(|entry| (entry.filename.clone(), entry.bytes.clone()))
    })
}

/// セッション内キャッシュに EPUB が存在するか確認する。
#[cfg(target_arch = "wasm32")]
pub(crate) fn has_cached_bookshelf_epub(id: &str) -> bool {
    BOOKSHELF_EPUB_CACHE.with(|cache| cache.borrow().contains_key(id))
}

/// セッション内キャッシュから指定書籍を削除する。
#[cfg(target_arch = "wasm32")]
pub(crate) fn remove_cached_bookshelf_epub(id: &str) {
    BOOKSHELF_EPUB_CACHE.with(|cache| {
        cache.borrow_mut().remove(id);
    });
}

/// メモリキャッシュまたは IndexedDB 永続化のいずれかで EPUB を開けるか返す。
#[cfg(target_arch = "wasm32")]
pub(crate) fn has_bookshelf_epub_available(id: &str) -> bool {
    has_cached_bookshelf_epub(id) || PERSISTED_EPUB_IDS.with(|ids| ids.borrow().contains(id))
}

#[cfg(target_arch = "wasm32")]
fn mark_persisted_bookshelf_epub_id(id: &str) {
    PERSISTED_EPUB_IDS.with(|ids| {
        ids.borrow_mut().insert(id.to_string());
    });
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn unmark_persisted_bookshelf_epub_id(id: &str) {
    PERSISTED_EPUB_IDS.with(|ids| {
        ids.borrow_mut().remove(id);
    });
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn replace_persisted_bookshelf_epub_ids(ids: Vec<String>) {
    PERSISTED_EPUB_IDS.with(|current| {
        *current.borrow_mut() = ids.into_iter().collect();
    });
}

/// EPUB バイト列を IndexedDB へ永続化する（成功時は永続化済み ID としても記録する）。
#[cfg(target_arch = "wasm32")]
pub(crate) async fn persist_bookshelf_epub(
    id: &str,
    bytes: &[u8],
) -> Result<(), EpubPersistenceError> {
    crate::epub_store::put_epub(id, bytes).await?;
    mark_persisted_bookshelf_epub_id(id);
    Ok(())
}

/// メモリキャッシュを優先し、無ければ IndexedDB から EPUB バイト列を復元する。
#[cfg(target_arch = "wasm32")]
pub(crate) async fn load_bookshelf_epub(id: &str) -> Result<Option<Vec<u8>>, EpubPersistenceError> {
    if let Some((_, bytes)) = get_cached_bookshelf_epub(id) {
        return Ok(Some(bytes));
    }
    let bytes = crate::epub_store::get_epub(id).await?;
    if bytes.is_some() {
        mark_persisted_bookshelf_epub_id(id);
    } else {
        unmark_persisted_bookshelf_epub_id(id);
    }
    Ok(bytes)
}

/// IndexedDB から EPUB バイト列を削除する。
#[cfg(target_arch = "wasm32")]
pub(crate) async fn delete_bookshelf_epub(id: &str) -> Result<(), EpubPersistenceError> {
    unmark_persisted_bookshelf_epub_id(id);
    crate::epub_store::delete_epub(id).await
}

/// IndexedDB に永続化済みの EPUB キー一覧を取得する。
#[cfg(target_arch = "wasm32")]
pub(crate) async fn load_persisted_bookshelf_epub_ids() -> Result<Vec<String>, EpubPersistenceError>
{
    crate::epub_store::get_all_keys().await
}

#[cfg(not(target_arch = "wasm32"))]
#[allow(dead_code)]
pub(crate) fn load_bookshelf() -> Vec<BookshelfItem> {
    Vec::new()
}

#[cfg(not(target_arch = "wasm32"))]
#[allow(dead_code)]
pub(crate) fn save_bookshelf(_items: &[BookshelfItem]) -> bool {
    false
}

#[cfg(not(target_arch = "wasm32"))]
#[allow(dead_code)]
pub(crate) fn load_bookshelf_view_mode() -> BookshelfViewMode {
    BookshelfViewMode::Card
}

#[cfg(not(target_arch = "wasm32"))]
#[allow(dead_code)]
pub(crate) fn save_bookshelf_view_mode(_mode: BookshelfViewMode) {}

#[cfg(not(target_arch = "wasm32"))]
#[allow(dead_code)]
pub(crate) fn load_backup_import_limit() -> BackupImportLimit {
    BackupImportLimit::default()
}

#[cfg(not(target_arch = "wasm32"))]
#[allow(dead_code)]
pub(crate) fn save_backup_import_limit(_limit: BackupImportLimit) {}

#[cfg(not(target_arch = "wasm32"))]
#[allow(dead_code)]
pub(crate) fn cache_bookshelf_epub(_id: &str, _filename: String, _bytes: Vec<u8>) {}

#[cfg(not(target_arch = "wasm32"))]
#[allow(dead_code)]
pub(crate) fn get_cached_bookshelf_epub(_id: &str) -> Option<(String, Vec<u8>)> {
    None
}

#[cfg(not(target_arch = "wasm32"))]
#[allow(dead_code)]
pub(crate) fn has_cached_bookshelf_epub(_id: &str) -> bool {
    false
}

#[cfg(not(target_arch = "wasm32"))]
#[allow(dead_code)]
pub(crate) fn remove_cached_bookshelf_epub(_id: &str) {}

#[cfg(not(target_arch = "wasm32"))]
#[allow(dead_code)]
pub(crate) fn has_bookshelf_epub_available(_id: &str) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_bookshelf_json_is_backward_compatible_with_minimal_legacy_items() {
        let raw = r#"[{"id":"book-1","title":"旧データ本"}]"#;
        let items = parse_bookshelf_json(raw);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, "book-1");
        assert_eq!(items[0].title, "旧データ本");
        assert!(!items[0].favorite);
        assert!(items[0].tags.is_empty());
        assert_eq!(items[0].progress_percent, 0);
        assert_eq!(items[0].last_opened_at, 0.0);
        assert_eq!(items[0].added_at, 0.0);
        assert!(items[0].stable_source_key.is_none());
    }

    #[test]
    fn filter_and_sort_bookshelf_supports_query_favorite_tag_and_sort_orders() {
        let items = vec![
            BookshelfItem {
                id: "1".into(),
                title: "銀河鉄道".into(),
                author: "宮沢賢治".into(),
                filename: "ginga.epub".into(),
                position_key: String::new(),
                favorite: false,
                tags: vec!["文学".into()],
                progress_percent: 30,
                last_opened_at: 2000.0,
                added_at: 1000.0,
                chapter_count: 10,
                source_url: None,
                stable_source_key: None,
            },
            BookshelfItem {
                id: "2".into(),
                title: "吾輩は猫である".into(),
                author: "夏目漱石".into(),
                filename: "neko.epub".into(),
                position_key: String::new(),
                favorite: true,
                tags: vec!["文学".into(), "お気に入り棚".into()],
                progress_percent: 75,
                last_opened_at: 1000.0,
                added_at: 3000.0,
                chapter_count: 11,
                source_url: None,
                stable_source_key: None,
            },
        ];

        let recent = filter_and_sort_bookshelf(&items, "", false, None, BookshelfSortOrder::Recent);
        assert_eq!(recent[0].id, "1");

        let fav_first =
            filter_and_sort_bookshelf(&items, "", false, None, BookshelfSortOrder::FavoriteFirst);
        assert_eq!(fav_first[0].id, "2");

        let fav_only =
            filter_and_sort_bookshelf(&items, "", true, None, BookshelfSortOrder::Recent);
        assert_eq!(fav_only.len(), 1);
        assert_eq!(fav_only[0].id, "2");

        let by_author =
            filter_and_sort_bookshelf(&items, "夏目", false, None, BookshelfSortOrder::Recent);
        assert_eq!(by_author.len(), 1);
        assert_eq!(by_author[0].id, "2");

        let by_tag = filter_and_sort_bookshelf(
            &items,
            "",
            false,
            Some("お気に入り棚"),
            BookshelfSortOrder::Recent,
        );
        assert_eq!(by_tag.len(), 1);
        assert_eq!(by_tag[0].id, "2");

        let added =
            filter_and_sort_bookshelf(&items, "", false, None, BookshelfSortOrder::AddedDesc);
        assert_eq!(added[0].id, "2");
    }

    #[test]
    fn bookshelf_pagination_splits_large_shelves_and_clamps_pages() {
        assert_eq!(BOOKSHELF_PAGE_SIZE, 48);
        assert_eq!(bookshelf_page_count(0), 1);
        assert_eq!(bookshelf_page_count(48), 1);
        assert_eq!(bookshelf_page_count(49), 2);
        assert_eq!(bookshelf_page_count(250), 6);
        assert_eq!(clamp_bookshelf_page(99, 250), 5);
        assert_eq!(clamp_bookshelf_page(2, 0), 0);
        assert_eq!(bookshelf_page_bounds(0, 250), 0..48);
        assert_eq!(bookshelf_page_bounds(5, 250), 240..250);
        assert_eq!(bookshelf_page_bounds(99, 250), 240..250);
        assert_eq!(bookshelf_page_bounds(0, 0), 0..0);
    }

    #[test]
    fn upsert_bookshelf_item_preserves_favorite_and_tags_on_update() {
        let mut items = vec![BookshelfItem {
            id: "b1".into(),
            title: "テスト本".into(),
            author: "著者".into(),
            filename: "test.epub".into(),
            position_key: "openrustbooks:position:test.epub:100:1".into(),
            favorite: true,
            tags: vec!["SF".into()],
            progress_percent: 20,
            last_opened_at: 1000.0,
            added_at: 500.0,
            chapter_count: 5,
            source_url: None,
            stable_source_key: None,
        }];

        upsert_bookshelf_item(
            &mut items,
            BookshelfItem {
                id: "b2".into(),
                title: "テスト本（改題）".into(),
                author: String::new(),
                filename: "test.epub".into(),
                position_key: "openrustbooks:position:test.epub:100:1".into(),
                favorite: false,
                tags: vec!["長編".into()],
                progress_percent: 60,
                last_opened_at: 2000.0,
                added_at: 2000.0,
                chapter_count: 5,
                source_url: None,
                stable_source_key: None,
            },
        );

        assert_eq!(items.len(), 1);
        assert!(items[0].favorite);
        assert_eq!(items[0].tags, vec!["SF".to_string(), "長編".to_string()]);
        assert_eq!(items[0].progress_percent, 60);
        assert_eq!(items[0].added_at, 500.0);
        assert_eq!(items[0].last_opened_at, 2000.0);
    }

    #[test]
    fn filename_from_position_key_extracts_name() {
        assert_eq!(
            filename_from_position_key("openrustbooks:position:my:book.epub:1234:1700000000"),
            Some("my:book.epub".to_string())
        );
        assert_eq!(filename_from_position_key("other:key"), None);
    }

    #[test]
    fn tag_add_and_remove_work_and_deduplicate() {
        let mut item = normalize_bookshelf_item(BookshelfItem {
            id: "x".into(),
            title: "本".into(),
            author: String::new(),
            filename: String::new(),
            position_key: String::new(),
            favorite: false,
            tags: Vec::new(),
            progress_percent: 150,
            last_opened_at: f64::NAN,
            added_at: -1.0,
            chapter_count: 0,
            source_url: Some("javascript:alert(1)".into()),
            stable_source_key: None,
        });
        assert_eq!(item.progress_percent, 100);
        assert_eq!(item.last_opened_at, 0.0);
        assert_eq!(item.added_at, 0.0);
        assert!(item.source_url.is_none());

        assert!(add_tag_to_item(&mut item, "  異世界 "));
        assert!(!add_tag_to_item(&mut item, "異世界"));
        assert!(!add_tag_to_item(&mut item, "   "));
        assert!(remove_tag_from_item(&mut item, "異世界"));
        assert!(!remove_tag_from_item(&mut item, "異世界"));
    }

    #[test]
    fn validate_web_novel_url_input_enforces_https_and_public_hosts() {
        assert!(validate_web_novel_url_input("https://ncode.syosetu.com/n1234ab/").is_ok());
        assert!(validate_web_novel_url_input("http://ncode.syosetu.com/n1234ab/").is_err());
        assert!(validate_web_novel_url_input("https://localhost/novel").is_err());
        assert!(validate_web_novel_url_input("https://127.0.0.1/novel").is_err());
        assert!(validate_web_novel_url_input("https://novel.pixiv.net/123").is_err());
        assert_eq!(
            bookmark_title_from_url("https://ncode.syosetu.com/n1234ab/"),
            "ncode.syosetu.com/n1234ab"
        );
    }

    #[test]
    fn upsert_bookshelf_item_merges_by_source_url() {
        let mut items = vec![BookshelfItem {
            id: "web-1".into(),
            title: "ncode.syosetu.com/n1234ab".into(),
            author: String::new(),
            filename: String::new(),
            position_key: String::new(),
            favorite: true,
            tags: vec!["連載中".into()],
            progress_percent: 0,
            last_opened_at: 0.0,
            added_at: 100.0,
            chapter_count: 2,
            source_url: Some("https://ncode.syosetu.com/n1234ab/".into()),
            stable_source_key: None,
        }];

        upsert_bookshelf_item(
            &mut items,
            BookshelfItem {
                id: "web-2".into(),
                title: "正式タイトル".into(),
                author: "著者名".into(),
                filename: "正式タイトル.epub".into(),
                position_key: String::new(),
                favorite: false,
                tags: vec!["Web小説".into()],
                progress_percent: 0,
                last_opened_at: 0.0,
                added_at: 200.0,
                chapter_count: 5,
                source_url: Some("https://ncode.syosetu.com/n1234ab/".into()),
                stable_source_key: None,
            },
        );

        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, "web-1");
        assert_eq!(items[0].title, "正式タイトル");
        assert_eq!(items[0].chapter_count, 5);
        assert!(items[0].favorite);
        assert_eq!(
            items[0].tags,
            vec!["連載中".to_string(), "Web小説".to_string()]
        );
    }

    fn fictional_item(id: &str, title: &str) -> BookshelfItem {
        BookshelfItem {
            id: id.into(),
            title: title.into(),
            author: String::new(),
            filename: format!("{title}.epub"),
            position_key: String::new(),
            favorite: false,
            tags: Vec::new(),
            progress_percent: 0,
            last_opened_at: 0.0,
            added_at: 100.0,
            chapter_count: 1,
            source_url: None,
            stable_source_key: None,
        }
    }

    #[test]
    fn upsert_bookshelf_item_keeps_same_url_items_with_different_stable_keys() {
        let mut first = fictional_item("book-1", "架空作品A");
        first.source_url = Some("https://example.invalid/shared".into());
        first.stable_source_key = Some("db:10".into());
        first.favorite = true;
        first.tags = vec!["SF".into()];
        let mut items = vec![first];

        let mut second = fictional_item("book-2", "架空作品B");
        second.source_url = Some("https://example.invalid/shared".into());
        second.stable_source_key = Some("db:20".into());
        assert_eq!(find_bookshelf_match_index(&items, &second), None);
        assert_eq!(
            upsert_bookshelf_item_with_outcome(&mut items, second),
            BookshelfUpsertOutcome::Inserted
        );
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].title, "架空作品A");
        assert_eq!(items[0].stable_source_key.as_deref(), Some("db:10"));
        assert_eq!(items[1].title, "架空作品B");
        assert_eq!(items[1].stable_source_key.as_deref(), Some("db:20"));

        let mut update = fictional_item("book-new-id", "架空作品A（改）");
        update.source_url = Some("https://example.invalid/shared".into());
        update.stable_source_key = Some("db:10".into());
        update.tags = vec!["長編".into()];
        assert_eq!(find_bookshelf_match_index(&items, &update), Some(0));
        assert_eq!(
            upsert_bookshelf_item_with_outcome(&mut items, update.clone()),
            BookshelfUpsertOutcome::Updated
        );
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].id, "book-1");
        assert_eq!(items[0].title, "架空作品A（改）");
        assert!(items[0].favorite);
        assert_eq!(items[0].tags, vec!["SF".to_string(), "長編".to_string()]);
        assert_eq!(
            upsert_bookshelf_item_with_outcome(&mut items, update),
            BookshelfUpsertOutcome::DuplicateOrSkipped
        );
        assert_eq!(items.len(), 2);
    }

    #[test]
    fn upsert_bookshelf_item_adopts_stable_key_for_legacy_url_and_url_less_items() {
        let mut legacy_url = fictional_item("legacy-url", "架空作品C");
        legacy_url.source_url = Some("https://example.invalid/legacy".into());
        legacy_url.favorite = true;
        let mut items = vec![legacy_url];

        let mut incoming = fictional_item("new-id", "架空作品C（更新）");
        incoming.source_url = Some("https://example.invalid/legacy".into());
        incoming.stable_source_key = Some("url:https://example.invalid/legacy".into());
        assert_eq!(
            upsert_bookshelf_item_with_outcome(&mut items, incoming),
            BookshelfUpsertOutcome::Updated
        );
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, "legacy-url");
        assert_eq!(
            items[0].stable_source_key.as_deref(),
            Some("url:https://example.invalid/legacy")
        );
        assert!(items[0].favorite);

        let legacy_url_less = fictional_item("legacy-local", "架空作品D");
        let mut items = vec![legacy_url_less];
        let mut incoming_url_less = fictional_item("new-local", "架空作品D");
        incoming_url_less.stable_source_key = Some("csv:title:架空作品D|".into());
        assert_eq!(
            upsert_bookshelf_item_with_outcome(&mut items, incoming_url_less),
            BookshelfUpsertOutcome::Updated
        );
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, "legacy-local");
        assert_eq!(
            items[0].stable_source_key.as_deref(),
            Some("csv:title:架空作品D|")
        );
    }

    #[test]
    fn bookshelf_position_key_is_stable_and_assigned_only_when_missing() {
        let mut item = fictional_item("book-1", "架空作品E");
        assert_eq!(
            bookshelf_position_key("book-1"),
            "openrustbooks:position:bookshelf:book-1"
        );
        assert!(assign_stable_position_key_if_missing(&mut item));
        assert_eq!(item.position_key, "openrustbooks:position:bookshelf:book-1");
        assert!(!assign_stable_position_key_if_missing(&mut item));
        assert_eq!(item.position_key, "openrustbooks:position:bookshelf:book-1");

        let mut legacy = fictional_item("book-2", "架空作品F");
        legacy.position_key = "openrustbooks:position:legacy.epub:10:20".into();
        assert!(!assign_stable_position_key_if_missing(&mut legacy));
        assert_eq!(
            legacy.position_key,
            "openrustbooks:position:legacy.epub:10:20"
        );
    }

    #[test]
    fn stable_url_source_key_matches_normalized_url() {
        assert_eq!(
            stable_url_source_key(" https://example.invalid/novel/ "),
            Some("url:https://example.invalid/novel/".to_string())
        );
        assert_eq!(stable_url_source_key("   "), None);
    }

    #[test]
    fn backup_import_limit_roundtrips_presets_and_custom_mib() {
        let cases = [
            (BackupImportLimit::Mib64, "64", Some(64 * MIB_BYTES), false),
            (
                BackupImportLimit::Mib256,
                "256",
                Some(256 * MIB_BYTES),
                true,
            ),
            (
                BackupImportLimit::Mib512,
                "512",
                Some(512 * MIB_BYTES),
                true,
            ),
            (
                BackupImportLimit::Gib1,
                "1024",
                Some(1024 * MIB_BYTES),
                true,
            ),
            (BackupImportLimit::Unlimited, "unlimited", None, true),
            (
                BackupImportLimit::Custom(128),
                "custom:128",
                Some(128 * MIB_BYTES),
                false,
            ),
            (
                BackupImportLimit::Custom(300),
                "custom:300",
                Some(300 * MIB_BYTES),
                true,
            ),
        ];

        for (limit, serialized, expected_bytes, expected_warning) in cases {
            assert_eq!(limit.to_storage_string(), serialized);
            assert_eq!(BackupImportLimit::from_storage_str(serialized), limit);
            assert_eq!(limit.max_bytes(), expected_bytes);
            assert_eq!(limit.needs_memory_warning(), expected_warning);
        }
    }

    #[test]
    fn backup_import_limit_validates_custom_mib_and_falls_back_safely() {
        assert_eq!(BackupImportLimit::parse_custom_mib("1"), Some(1));
        assert_eq!(BackupImportLimit::parse_custom_mib(" 256 "), Some(256));
        assert_eq!(BackupImportLimit::parse_custom_mib("4096"), Some(4096));
        assert_eq!(BackupImportLimit::parse_custom_mib("0"), None);
        assert_eq!(BackupImportLimit::parse_custom_mib("4097"), None);
        assert_eq!(BackupImportLimit::parse_custom_mib("-10"), None);
        assert_eq!(BackupImportLimit::parse_custom_mib("abc"), None);

        assert_eq!(
            BackupImportLimit::from_storage_str("invalid"),
            BackupImportLimit::Mib64
        );
        assert_eq!(
            BackupImportLimit::from_storage_str("custom:0"),
            BackupImportLimit::Mib64
        );
        assert_eq!(
            BackupImportLimit::from_storage_str("custom:99999"),
            BackupImportLimit::Mib64
        );
    }

    #[test]
    fn backup_import_limit_scales_effective_cache_limit_with_64_mib_floor() {
        assert_eq!(
            BackupImportLimit::Custom(16).effective_cache_limit_bytes(),
            MAX_CACHED_EPUB_TOTAL_BYTES
        );
        assert_eq!(
            BackupImportLimit::Mib64.effective_cache_limit_bytes(),
            64 * MIB_BYTES
        );
        assert_eq!(
            BackupImportLimit::Mib512.effective_cache_limit_bytes(),
            512 * MIB_BYTES
        );
        assert_eq!(
            BackupImportLimit::Unlimited.effective_cache_limit_bytes(),
            usize::MAX
        );
    }
}
