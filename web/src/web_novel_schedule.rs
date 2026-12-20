//! スケジュール新着確認の設定・判定・状態文言（純粋関数）。

#![cfg_attr(not(any(target_arch = "wasm32", test)), allow(dead_code))]

use crate::storage_bookshelf::BookshelfItem;

/// スケジュール設定を保存する localStorage キー。
pub(crate) const SCHEDULED_FETCH_KEY: &str = "openrustbooks:bookshelf:scheduledFetch";

/// 定期自動新着確認の実行間隔。
#[derive(serde::Deserialize, serde::Serialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ScheduledFetchInterval {
    #[default]
    Off,
    OnStartup,
    Hourly,
    Every6Hours,
    Daily,
}

impl ScheduledFetchInterval {
    /// セレクトの `value` 属性値と保存値。
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::OnStartup => "onStartup",
            Self::Hourly => "hourly",
            Self::Every6Hours => "every6Hours",
            Self::Daily => "daily",
        }
    }

    /// セレクトの値から実行間隔を復元する（未知値は `Off`）。
    pub(crate) fn from_value(value: &str) -> Self {
        match value.trim() {
            "onStartup" | "startup" => Self::OnStartup,
            "hourly" | "1h" => Self::Hourly,
            "every6Hours" | "6h" => Self::Every6Hours,
            "daily" | "24h" => Self::Daily,
            _ => Self::Off,
        }
    }

    /// 画面表示用のラベル。
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Off => "オフ",
            Self::OnStartup => "起動時",
            Self::Hourly => "1時間ごと",
            Self::Every6Hours => "6時間ごと",
            Self::Daily => "24時間ごと",
        }
    }

    /// 定期実行の間隔（ミリ秒）。`Off` と起動時のみは周期を持たない。
    pub(crate) fn interval_millis(self) -> Option<u64> {
        match self {
            Self::Off | Self::OnStartup => None,
            Self::Hourly => Some(60 * 60 * 1000),
            Self::Every6Hours => Some(6 * 60 * 60 * 1000),
            Self::Daily => Some(24 * 60 * 60 * 1000),
        }
    }
}

/// localStorage に永続化するスケジュール設定。
///
/// 旧データとの後方互換のため、すべてのフィールドへ `#[serde(default)]` を付与する。
#[derive(serde::Deserialize, serde::Serialize, Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct ScheduledFetchSettings {
    #[serde(default)]
    pub(crate) interval: ScheduledFetchInterval,
    #[serde(rename = "lastCheckedAt", default)]
    pub(crate) last_checked_at: Option<f64>,
}

/// 保存値から復元する。壊れた JSON は既定（オフ）へフォールバックする。
pub(crate) fn parse_scheduled_fetch_settings(raw: &str) -> ScheduledFetchSettings {
    serde_json::from_str(raw).unwrap_or_default()
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn load_scheduled_fetch_settings() -> ScheduledFetchSettings {
    web_sys::window()
        .and_then(|window| window.local_storage().ok().flatten())
        .and_then(|storage| storage.get_item(SCHEDULED_FETCH_KEY).ok().flatten())
        .map(|raw| parse_scheduled_fetch_settings(&raw))
        .unwrap_or_default()
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn load_scheduled_fetch_settings() -> ScheduledFetchSettings {
    ScheduledFetchSettings::default()
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn save_scheduled_fetch_settings(settings: &ScheduledFetchSettings) -> bool {
    let Some(window) = web_sys::window() else {
        return false;
    };
    let Ok(Some(storage)) = window.local_storage() else {
        return false;
    };
    let Ok(raw) = serde_json::to_string(settings) else {
        return false;
    };
    storage.set_item(SCHEDULED_FETCH_KEY, &raw).is_ok()
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn save_scheduled_fetch_settings(_settings: &ScheduledFetchSettings) -> bool {
    false
}

/// 現在時刻で自動一括新着確認を実行すべきか判定する。
///
/// - `Off` は常に `false`。
/// - `OnStartup` は起動直後の最初の判定（`startup_pending`）でのみ `true`。
/// - 周期設定は `last_checked_at` から設定間隔以上経過していれば `true`
///   （未記録なら初回として `true`）。
pub(crate) fn scheduled_fetch_due(
    settings: &ScheduledFetchSettings,
    now_ms: f64,
    startup_pending: bool,
) -> bool {
    match settings.interval {
        ScheduledFetchInterval::Off => false,
        ScheduledFetchInterval::OnStartup => startup_pending,
        interval => {
            let Some(interval_ms) = interval.interval_millis() else {
                return false;
            };
            match settings.last_checked_at {
                None => true,
                Some(last_checked_at) if last_checked_at.is_finite() => {
                    let elapsed = now_ms - last_checked_at;
                    elapsed >= interval_ms as f64
                }
                Some(_) => true,
            }
        }
    }
}

/// 一括新着確認の対象（空でない `source_url` を持つ作品）を抽出する。
pub(crate) fn select_batch_fetch_targets(items: &[BookshelfItem]) -> Vec<BookshelfItem> {
    items
        .iter()
        .filter(|item| {
            item.source_url
                .as_deref()
                .map(str::trim)
                .is_some_and(|url| !url.is_empty())
        })
        .cloned()
        .collect()
}

/// 一括新着確認の進捗文言を組み立てる。
pub(crate) fn format_batch_fetch_progress(
    processed: usize,
    total: usize,
    updated: usize,
    failed: usize,
) -> String {
    if failed == 0 {
        format!("一括確認中: {processed} / {total} 冊（新着 {updated} 冊）…")
    } else {
        format!("一括確認中: {processed} / {total} 冊（新着 {updated} 冊・失敗 {failed} 件）…")
    }
}

/// 一括新着確認の最終要約文言を組み立てる。
pub(crate) fn format_batch_fetch_summary(checked: usize, updated: usize, failed: usize) -> String {
    format!("一括新着確認が完了しました: {checked} 冊確認・新着 {updated} 冊・失敗 {failed} 件。")
}

/// 一括新着確認を中止したときの要約文言を組み立てる。
pub(crate) fn format_batch_fetch_cancelled(
    checked: usize,
    total: usize,
    updated: usize,
    failed: usize,
) -> String {
    format!(
        "一括新着確認を中止しました: {checked} / {total} 冊確認・新着 {updated} 冊・失敗 {failed} 件。"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_item(id: &str, source_url: Option<&str>) -> BookshelfItem {
        BookshelfItem {
            id: id.to_string(),
            title: format!("サンプル作品 {id}"),
            author: String::new(),
            filename: String::new(),
            position_key: String::new(),
            favorite: false,
            tags: Vec::new(),
            progress_percent: 0,
            last_opened_at: 0.0,
            added_at: 0.0,
            chapter_count: 0,
            source_url: source_url.map(str::to_string),
            stable_source_key: None,
        }
    }

    #[test]
    fn interval_labels_and_millis_match_settings() {
        assert_eq!(ScheduledFetchInterval::Off.label(), "オフ");
        assert_eq!(ScheduledFetchInterval::OnStartup.label(), "起動時");
        assert_eq!(ScheduledFetchInterval::Hourly.label(), "1時間ごと");
        assert_eq!(ScheduledFetchInterval::Every6Hours.label(), "6時間ごと");
        assert_eq!(ScheduledFetchInterval::Daily.label(), "24時間ごと");
        assert_eq!(ScheduledFetchInterval::Off.interval_millis(), None);
        assert_eq!(ScheduledFetchInterval::OnStartup.interval_millis(), None);
        assert_eq!(
            ScheduledFetchInterval::Hourly.interval_millis(),
            Some(3_600_000)
        );
        assert_eq!(
            ScheduledFetchInterval::Every6Hours.interval_millis(),
            Some(21_600_000)
        );
        assert_eq!(
            ScheduledFetchInterval::Daily.interval_millis(),
            Some(86_400_000)
        );
        assert_eq!(
            ScheduledFetchInterval::from_value("every6Hours"),
            ScheduledFetchInterval::Every6Hours
        );
        assert_eq!(
            ScheduledFetchInterval::from_value("unknown"),
            ScheduledFetchInterval::Off
        );
    }

    #[test]
    fn scheduled_fetch_due_respects_interval_and_startup_flag() {
        let mut settings = ScheduledFetchSettings::default();
        assert!(!scheduled_fetch_due(&settings, 1_000.0, true));

        settings.interval = ScheduledFetchInterval::OnStartup;
        settings.last_checked_at = Some(999.0);
        assert!(scheduled_fetch_due(&settings, 1_000.0, true));
        assert!(!scheduled_fetch_due(&settings, 1_000.0, false));

        settings.interval = ScheduledFetchInterval::Hourly;
        settings.last_checked_at = None;
        assert!(scheduled_fetch_due(&settings, 1_000.0, false));
        settings.last_checked_at = Some(1_000.0);
        assert!(!scheduled_fetch_due(
            &settings,
            1_000.0 + 3_599_999.0,
            false
        ));
        assert!(scheduled_fetch_due(&settings, 1_000.0 + 3_600_000.0, false));

        settings.interval = ScheduledFetchInterval::Every6Hours;
        assert!(!scheduled_fetch_due(
            &settings,
            1_000.0 + 21_599_999.0,
            false
        ));
        assert!(scheduled_fetch_due(
            &settings,
            1_000.0 + 21_600_000.0,
            false
        ));

        settings.interval = ScheduledFetchInterval::Daily;
        assert!(!scheduled_fetch_due(
            &settings,
            1_000.0 + 86_399_999.0,
            false
        ));
        assert!(scheduled_fetch_due(
            &settings,
            1_000.0 + 86_400_000.0,
            false
        ));
    }

    #[test]
    fn scheduled_settings_are_backward_compatible() {
        assert_eq!(
            SCHEDULED_FETCH_KEY,
            "openrustbooks:bookshelf:scheduledFetch"
        );
        let empty = parse_scheduled_fetch_settings("{}");
        assert_eq!(empty, ScheduledFetchSettings::default());
        assert_eq!(empty.interval, ScheduledFetchInterval::Off);
        assert_eq!(empty.last_checked_at, None);

        let legacy = parse_scheduled_fetch_settings(r#"{"interval":"hourly"}"#);
        assert_eq!(legacy.interval, ScheduledFetchInterval::Hourly);
        assert_eq!(legacy.last_checked_at, None);

        let full =
            parse_scheduled_fetch_settings(r#"{"interval":"daily","lastCheckedAt":12345.5}"#);
        assert_eq!(full.interval, ScheduledFetchInterval::Daily);
        assert_eq!(full.last_checked_at, Some(12345.5));

        let roundtrip = serde_json::to_string(&full).unwrap();
        assert_eq!(parse_scheduled_fetch_settings(&roundtrip), full);
    }

    #[test]
    fn select_batch_fetch_targets_keeps_only_source_url_items() {
        let items = vec![
            sample_item("a", Some("https://example.com/novel/one")),
            sample_item("b", None),
            sample_item("c", Some("   ")),
            sample_item("d", Some("https://example.com/novel/two")),
        ];
        let ids: Vec<String> = select_batch_fetch_targets(&items)
            .into_iter()
            .map(|item| item.id)
            .collect();
        assert_eq!(ids, vec!["a".to_string(), "d".to_string()]);
    }

    #[test]
    fn batch_status_messages_show_progress_and_summary() {
        assert_eq!(
            format_batch_fetch_progress(3, 12, 1, 0),
            "一括確認中: 3 / 12 冊（新着 1 冊）…"
        );
        assert_eq!(
            format_batch_fetch_progress(3, 12, 1, 2),
            "一括確認中: 3 / 12 冊（新着 1 冊・失敗 2 件）…"
        );
        assert_eq!(
            format_batch_fetch_summary(12, 1, 0),
            "一括新着確認が完了しました: 12 冊確認・新着 1 冊・失敗 0 件。"
        );
        assert_eq!(
            format_batch_fetch_cancelled(4, 12, 1, 1),
            "一括新着確認を中止しました: 4 / 12 冊確認・新着 1 冊・失敗 1 件。"
        );
    }
}
