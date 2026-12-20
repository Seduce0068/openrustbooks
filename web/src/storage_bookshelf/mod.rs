//! Bookshelf (library) metadata persistence, filtering, sorting, and in-memory EPUB cache.

mod persistence;
mod query;
#[cfg(test)]
mod tests;

#[allow(unused_imports)]
pub(crate) use persistence::{
    cache_bookshelf_epub, get_cached_bookshelf_epub, has_bookshelf_epub_available,
    has_cached_bookshelf_epub, load_backup_import_limit, load_bookshelf, load_bookshelf_view_mode,
    remove_cached_bookshelf_epub, save_backup_import_limit, save_bookshelf,
    save_bookshelf_view_mode,
};
#[cfg(target_arch = "wasm32")]
#[allow(unused_imports)]
pub(crate) use persistence::{
    delete_bookshelf_epub, load_bookshelf_epub, load_persisted_bookshelf_epub_ids,
    persist_bookshelf_epub, replace_persisted_bookshelf_epub_ids,
    unmark_persisted_bookshelf_epub_id, update_bookshelf_progress_by_position_key,
    upsert_bookshelf_in_storage,
};
#[allow(unused_imports)]
pub(crate) use query::{
    add_tag_to_item, assign_stable_position_key_if_missing, bookshelf_page_bounds,
    bookshelf_page_count, bookshelf_position_key, clamp_bookshelf_page, collect_all_tags,
    filter_and_sort_bookshelf, normalize_tag, remove_tag_from_item, validate_web_novel_url_input,
};
#[cfg(any(target_arch = "wasm32", test))]
#[allow(unused_imports)]
pub(crate) use query::{
    bookmark_title_from_url, filename_from_position_key, find_bookshelf_match_index,
    normalize_bookshelf_item, parse_bookshelf_json, stable_url_source_key, upsert_bookshelf_item,
    upsert_bookshelf_item_with_outcome,
};

/// 本棚メタデータを保存する localStorage キー。
#[cfg(target_arch = "wasm32")]
pub(crate) const BOOKSHELF_KEY: &str = "openrustbooks:bookshelf";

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

/// 本棚へ upsert した結果。
#[cfg(any(target_arch = "wasm32", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BookshelfUpsertOutcome {
    Inserted,
    Updated,
    DuplicateOrSkipped,
}
