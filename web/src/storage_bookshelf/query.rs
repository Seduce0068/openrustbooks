//! Bookshelf item normalization, tagging, URL validation, upsert, filtering, sorting, and pagination.

use super::{
    BOOKSHELF_PAGE_SIZE, BOOKSHELF_POSITION_PREFIX, BookshelfItem, BookshelfSortOrder,
    MAX_TAG_CHARS, MAX_TAGS_PER_BOOK,
};
#[cfg(any(target_arch = "wasm32", test))]
use super::{BookshelfUpsertOutcome, MAX_BOOKSHELF_BYTES, MAX_BOOKSHELF_ITEMS};

/// 安定ソースキーの最大文字数。
#[cfg(any(target_arch = "wasm32", test))]
const MAX_STABLE_SOURCE_KEY_CHARS: usize = 2048;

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
pub(super) fn strip_extension(filename: &str) -> String {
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
