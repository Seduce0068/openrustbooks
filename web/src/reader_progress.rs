//! reader_progress module (split from web/src/lib.rs).

// Shared crate-level imports used by this module.

/// 本文の現在のスクロール位置を返す。
#[cfg(target_arch = "wasm32")]
pub(crate) fn content_scroll_top() -> i32 {
    let Some(window) = web_sys::window() else {
        return 0;
    };
    let Some(document) = window.document() else {
        return 0;
    };
    let Ok(Some(element)) = document.query_selector(".reader-content") else {
        return 0;
    };
    element.scroll_top()
}

/// 本文のスクロール位置を設定する。
#[cfg(target_arch = "wasm32")]
pub(crate) fn set_content_scroll_top(offset: i32) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let Some(document) = window.document() else {
        return;
    };
    let Ok(Some(element)) = document.query_selector(".reader-content") else {
        return;
    };
    element.set_scroll_top(offset);
}

/// 本文の現在の横スクロール位置を返す（縦書き用）。
#[cfg(target_arch = "wasm32")]
pub(crate) fn content_scroll_left() -> i32 {
    let Some(window) = web_sys::window() else {
        return 0;
    };
    let Some(document) = window.document() else {
        return 0;
    };
    let Ok(Some(element)) = document.query_selector(".reader-content") else {
        return 0;
    };
    element.scroll_left()
}

/// 縦書き時の横スクロール位置をスクロール可能範囲へ収める。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn clamp_vertical_scroll_left(
    scroll_left: i32,
    scroll_width: i32,
    client_width: i32,
) -> i32 {
    let scrollable = scroll_width.saturating_sub(client_width).max(0);
    if scrollable == 0 {
        return 0;
    }
    scroll_left.clamp(-scrollable, scrollable)
}

/// 保存用の `scrollLeft` を決める。横書きでは `None` にして旧スキーマとの互換を保つ。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn saved_scroll_left(vertical: bool, scroll_left: i32) -> Option<i32> {
    if vertical { Some(scroll_left) } else { None }
}

/// 適用後のスクロール位置が要求値に一致しているか判定する。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn scroll_position_matches(
    vertical: bool,
    actual_top: i32,
    wanted_top: i32,
    actual_left: i32,
    wanted_left: i32,
) -> bool {
    if vertical {
        actual_left == wanted_left
    } else {
        actual_top == wanted_top
    }
}

/// 本文の横スクロール位置を設定する（縦書き用）。
#[cfg(target_arch = "wasm32")]
pub(crate) fn set_content_scroll_left(offset: i32) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let Some(document) = window.document() else {
        return;
    };
    let Ok(Some(element)) = document.query_selector(".reader-content") else {
        return;
    };
    let clamped =
        clamp_vertical_scroll_left(offset, element.scroll_width(), element.client_width());
    element.set_scroll_left(clamped);
}

/// 章位置と章内スクロール率から読書進捗（0〜100%）を計算する。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn reading_progress_percent(
    chapter_index: usize,
    chapter_count: usize,
    scroll_top: i32,
    scroll_height: i32,
    client_height: i32,
) -> u8 {
    if chapter_count == 0 || chapter_index >= chapter_count {
        return 0;
    }
    let scrollable = scroll_height.saturating_sub(client_height).max(0);
    let chapter_fraction = if scrollable > 0 {
        f64::from(scroll_top.clamp(0, scrollable)) / f64::from(scrollable)
    } else {
        0.0
    };
    let progress = ((chapter_index as f64 + chapter_fraction) / chapter_count as f64) * 100.0;
    if !progress.is_finite() {
        return 0;
    }
    progress.clamp(0.0, 100.0).floor() as u8
}

/// 縦書き本文の横スクロール量を 0.0〜1.0 の章内到達率へ正規化する。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn vertical_scroll_fraction(
    scroll_left: f64,
    scroll_width: f64,
    client_width: f64,
) -> f64 {
    if !scroll_left.is_finite() || !scroll_width.is_finite() || !client_width.is_finite() {
        return 0.0;
    }
    let scrollable = scroll_width - client_width;
    if scrollable <= 0.0 {
        return 0.0;
    }
    (scroll_left.abs() / scrollable).clamp(0.0, 1.0)
}

/// 縦書き本文の横スクロール量から章内の到達率（0〜100%）を計算する。
///
/// `writing-mode: vertical-rl` では右から左への読み進みが `scrollLeft` に
/// 現れ、環境によって負方向へ進むため絶対値で正規化する。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn vertical_reading_progress_percent(
    scroll_left: f64,
    scroll_width: f64,
    client_width: f64,
) -> u8 {
    let fraction = vertical_scroll_fraction(scroll_left, scroll_width, client_width);
    if !fraction.is_finite() {
        return 0;
    }
    (fraction * 100.0).floor() as u8
}

/// 章位置と横スクロール率から縦書きモードの読書進捗（0〜100%）を計算する。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn vertical_chapter_progress_percent(
    chapter_index: usize,
    chapter_count: usize,
    scroll_left: f64,
    scroll_width: f64,
    client_width: f64,
) -> u8 {
    if chapter_count == 0 || chapter_index >= chapter_count {
        return 0;
    }
    let chapter_fraction = f64::from(vertical_reading_progress_percent(
        scroll_left,
        scroll_width,
        client_width,
    )) / 100.0;
    let progress = ((chapter_index as f64 + chapter_fraction) / chapter_count as f64) * 100.0;
    if !progress.is_finite() {
        return 0;
    }
    progress.clamp(0.0, 100.0).floor() as u8
}

/// 本文領域のスクロール位置・内容高・表示高を取得する。
#[cfg(target_arch = "wasm32")]
pub(crate) fn content_scroll_metrics() -> (i32, i32, i32) {
    let Some(window) = web_sys::window() else {
        return (0, 0, 0);
    };
    let Some(document) = window.document() else {
        return (0, 0, 0);
    };
    let Ok(Some(element)) = document.query_selector(".reader-content") else {
        return (0, 0, 0);
    };
    (
        element.scroll_top(),
        element.scroll_height(),
        element.client_height(),
    )
}

/// 本文領域の横スクロール位置・内容幅・表示幅を取得する（縦書き用）。
#[cfg(target_arch = "wasm32")]
pub(crate) fn content_horizontal_scroll_metrics() -> (f64, f64, f64) {
    let Some(window) = web_sys::window() else {
        return (0.0, 0.0, 0.0);
    };
    let Some(document) = window.document() else {
        return (0.0, 0.0, 0.0);
    };
    let Ok(Some(element)) = document.query_selector(".reader-content") else {
        return (0.0, 0.0, 0.0);
    };
    (
        f64::from(element.scroll_left()),
        f64::from(element.scroll_width()),
        f64::from(element.client_width()),
    )
}

/// 現在の章位置とスクロール状態から進捗率を求める。
#[cfg(target_arch = "wasm32")]
pub(crate) fn current_reading_progress(
    chapter_index: usize,
    chapter_count: usize,
    vertical: bool,
) -> u8 {
    if vertical {
        let (scroll_left, scroll_width, client_width) = content_horizontal_scroll_metrics();
        return vertical_chapter_progress_percent(
            chapter_index,
            chapter_count,
            scroll_left,
            scroll_width,
            client_width,
        );
    }
    let (scroll_top, scroll_height, client_height) = content_scroll_metrics();
    reading_progress_percent(
        chapter_index,
        chapter_count,
        scroll_top,
        scroll_height,
        client_height,
    )
}

#[cfg(test)]
mod reading_progress_tests {
    use super::{
        clamp_vertical_scroll_left, reading_progress_percent, saved_scroll_left,
        scroll_position_matches, vertical_chapter_progress_percent,
        vertical_reading_progress_percent,
    };

    #[test]
    fn progress_spans_zero_to_one_hundred_across_chapters() {
        assert_eq!(reading_progress_percent(0, 4, 0, 1000, 500), 0);
        assert_eq!(reading_progress_percent(1, 4, 0, 1000, 500), 25);
        assert_eq!(reading_progress_percent(3, 4, 500, 1000, 500), 100);
    }

    #[test]
    fn progress_includes_scroll_fraction_within_chapter() {
        assert_eq!(reading_progress_percent(0, 2, 250, 1000, 500), 25);
        assert_eq!(reading_progress_percent(1, 2, 250, 1000, 500), 75);
        assert_eq!(reading_progress_percent(2, 4, 250, 1000, 500), 62);
    }

    #[test]
    fn progress_handles_empty_unscrollable_and_out_of_range_inputs() {
        assert_eq!(reading_progress_percent(0, 0, 0, 1000, 500), 0);
        assert_eq!(reading_progress_percent(5, 4, 0, 1000, 500), 0);
        assert_eq!(reading_progress_percent(1, 4, 0, 400, 500), 25);
        assert_eq!(reading_progress_percent(1, 4, -100, 1000, 500), 25);
        assert_eq!(reading_progress_percent(3, 4, 9999, 1000, 500), 100);
    }

    #[test]
    fn vertical_progress_uses_horizontal_scroll_from_start_to_end() {
        assert_eq!(vertical_reading_progress_percent(0.0, 1000.0, 500.0), 0);
        assert_eq!(vertical_reading_progress_percent(250.0, 1000.0, 500.0), 50);
        assert_eq!(vertical_reading_progress_percent(500.0, 1000.0, 500.0), 100);
        assert_eq!(
            vertical_reading_progress_percent(9999.0, 1000.0, 500.0),
            100
        );
    }

    #[test]
    fn vertical_progress_treats_negative_scroll_left_as_reading_forward() {
        assert_eq!(vertical_reading_progress_percent(-250.0, 1000.0, 500.0), 50);
        assert_eq!(
            vertical_reading_progress_percent(-500.0, 1000.0, 500.0),
            100
        );
    }

    #[test]
    fn vertical_progress_handles_unscrollable_and_invalid_inputs() {
        assert_eq!(vertical_reading_progress_percent(0.0, 400.0, 500.0), 0);
        assert_eq!(vertical_reading_progress_percent(100.0, 400.0, 500.0), 0);
        assert_eq!(
            vertical_reading_progress_percent(f64::NAN, 1000.0, 500.0),
            0
        );
    }

    #[test]
    fn vertical_chapter_progress_combines_chapter_and_horizontal_fraction() {
        assert_eq!(
            vertical_chapter_progress_percent(0, 4, 0.0, 1000.0, 500.0),
            0
        );
        assert_eq!(
            vertical_chapter_progress_percent(1, 4, 0.0, 1000.0, 500.0),
            25
        );
        assert_eq!(
            vertical_chapter_progress_percent(1, 2, 250.0, 1000.0, 500.0),
            75
        );
        assert_eq!(
            vertical_chapter_progress_percent(1, 4, -250.0, 1000.0, 500.0),
            37
        );
        assert_eq!(
            vertical_chapter_progress_percent(3, 4, -500.0, 1000.0, 500.0),
            100
        );
        assert_eq!(
            vertical_chapter_progress_percent(0, 0, 0.0, 1000.0, 500.0),
            0
        );
        assert_eq!(
            vertical_chapter_progress_percent(5, 4, 0.0, 1000.0, 500.0),
            0
        );
    }

    #[test]
    fn vertical_scroll_left_helpers_handle_negative_positive_and_horizontal_modes() {
        assert_eq!(saved_scroll_left(false, -300), None);
        assert_eq!(saved_scroll_left(false, 200), None);
        assert_eq!(saved_scroll_left(true, 0), Some(0));
        assert_eq!(saved_scroll_left(true, -300), Some(-300));
        assert_eq!(saved_scroll_left(true, 200), Some(200));

        assert_eq!(clamp_vertical_scroll_left(-250, 1000, 500), -250);
        assert_eq!(clamp_vertical_scroll_left(-9999, 1000, 500), -500);
        assert_eq!(clamp_vertical_scroll_left(250, 1000, 500), 250);
        assert_eq!(clamp_vertical_scroll_left(9999, 1000, 500), 500);
        assert_eq!(clamp_vertical_scroll_left(-250, 400, 500), 0);

        assert!(scroll_position_matches(false, 120, 120, -999, 0));
        assert!(!scroll_position_matches(false, 0, 120, 0, 0));
        assert!(scroll_position_matches(true, 0, 120, -250, -250));
        assert!(!scroll_position_matches(true, 0, 0, 0, -250));
    }

    #[test]
    fn extreme_scroll_dimensions_do_not_overflow() {
        assert_eq!(clamp_vertical_scroll_left(100, i32::MAX, -1), 100);
        assert_eq!(clamp_vertical_scroll_left(100, i32::MIN, 1), 0);
        assert_eq!(reading_progress_percent(0, 2, 0, i32::MAX, -1), 0);
        assert_eq!(reading_progress_percent(1, 2, 0, i32::MIN, 1), 50);
    }
}
