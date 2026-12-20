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

/// 集中モード切替前の本文スクロール状態（スクロール量とスクロール可能量）。
#[cfg(target_arch = "wasm32")]
#[derive(Clone, Copy)]
pub(crate) struct ReaderScrollSnapshot {
    scroll_top: i32,
    scroll_left: i32,
    scrollable_top: i32,
    scrollable_left: i32,
}

/// 集中モード切替前に現在の本文スクロール位置を記録する。
#[cfg(target_arch = "wasm32")]
pub(crate) fn capture_reader_scroll_snapshot() -> Option<ReaderScrollSnapshot> {
    let window = web_sys::window()?;
    let document = window.document()?;
    let element = document.query_selector(".reader-content").ok().flatten()?;
    Some(ReaderScrollSnapshot {
        scroll_top: element.scroll_top(),
        scroll_left: element.scroll_left(),
        scrollable_top: element
            .scroll_height()
            .saturating_sub(element.client_height())
            .max(0),
        scrollable_left: element
            .scroll_width()
            .saturating_sub(element.client_width())
            .max(0),
    })
}

/// 集中モード切替後の DOM 更新を待ってスクロール位置を可能な限り復元する。
#[cfg(target_arch = "wasm32")]
pub(crate) fn restore_reader_scroll_snapshot(snapshot: ReaderScrollSnapshot) {
    use wasm_bindgen::JsCast;

    let Some(window) = web_sys::window() else {
        return;
    };
    let callback = wasm_bindgen::closure::Closure::once_into_js(move || {
        let Some(window) = web_sys::window() else {
            return;
        };
        let Some(document) = window.document() else {
            return;
        };
        let Ok(Some(element)) = document.query_selector(".reader-content") else {
            return;
        };
        let next_scrollable_top = element
            .scroll_height()
            .saturating_sub(element.client_height())
            .max(0);
        let next_scrollable_left = element
            .scroll_width()
            .saturating_sub(element.client_width())
            .max(0);
        element.set_scroll_top(preserved_scroll_offset(
            snapshot.scroll_top,
            snapshot.scrollable_top,
            next_scrollable_top,
        ));
        element.set_scroll_left(preserved_signed_scroll_offset(
            snapshot.scroll_left,
            snapshot.scrollable_left,
            next_scrollable_left,
        ));
    });
    let _ =
        window.set_timeout_with_callback_and_timeout_and_arguments_0(callback.unchecked_ref(), 0);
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

/// 縦書きで通常マウスの縦ホイール（`deltaY`）を読み進め方向の
/// `scrollLeft` 移動へ変換する。
///
/// `writing-mode: vertical-rl` のスクロールコンテナは右端（冒頭）が
/// `scrollLeft == 0` で、読み進めると負方向へ進む。`deltaY > 0` は
/// 下方向へのホイールなので `scrollLeft` を減らす（右→左）。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn vertical_wheel_scroll_left(
    current_scroll_left: i32,
    delta_y: f64,
    scroll_width: i32,
    client_width: i32,
) -> i32 {
    if !delta_y.is_finite() {
        return clamp_vertical_scroll_left(current_scroll_left, scroll_width, client_width);
    }
    let next = f64::from(current_scroll_left) - delta_y;
    let next = if next.is_finite() {
        next.round()
    } else if next.is_sign_negative() {
        f64::from(i32::MIN)
    } else {
        f64::from(i32::MAX)
    };
    let next = if next <= f64::from(i32::MIN) {
        i32::MIN
    } else if next >= f64::from(i32::MAX) {
        i32::MAX
    } else {
        next as i32
    };
    clamp_vertical_scroll_left(next, scroll_width, client_width)
}

/// 縦書きで本文が横スクロール可能なとき、横スワイプを章移動ではなく
/// ネイティブの横スクロールへ委ねる。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn vertical_swipe_scrolls_content(
    vertical: bool,
    scroll_width: f64,
    client_width: f64,
) -> bool {
    vertical
        && scroll_width.is_finite()
        && client_width.is_finite()
        && scroll_width > client_width + 2.0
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

/// スクロール可能量の変化に合わせて縦スクロール位置の比率を維持する。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn preserved_scroll_offset(
    previous: i32,
    previous_scrollable: i32,
    next_scrollable: i32,
) -> i32 {
    if next_scrollable <= 0 {
        return 0;
    }
    if previous_scrollable <= 0 {
        return previous.clamp(0, next_scrollable);
    }
    let ratio = f64::from(previous.clamp(0, previous_scrollable)) / f64::from(previous_scrollable);
    (ratio * f64::from(next_scrollable))
        .round()
        .clamp(0.0, f64::from(next_scrollable)) as i32
}

/// 縦書きの横スクロール位置（負方向を含む）の比率を維持する。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn preserved_signed_scroll_offset(
    previous: i32,
    previous_scrollable: i32,
    next_scrollable: i32,
) -> i32 {
    if next_scrollable <= 0 {
        return 0;
    }
    if previous_scrollable <= 0 {
        return previous.clamp(-next_scrollable, next_scrollable);
    }
    let ratio = (f64::from(previous.abs().min(previous_scrollable))
        / f64::from(previous_scrollable))
    .clamp(0.0, 1.0);
    let magnitude = (ratio * f64::from(next_scrollable)).round();
    let signed = if previous < 0 { -magnitude } else { magnitude };
    (signed as i32).clamp(-next_scrollable, next_scrollable)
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
        clamp_vertical_scroll_left, preserved_scroll_offset, preserved_signed_scroll_offset,
        reading_progress_percent, saved_scroll_left, scroll_position_matches,
        vertical_chapter_progress_percent, vertical_reading_progress_percent,
        vertical_swipe_scrolls_content, vertical_wheel_scroll_left,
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

    #[test]
    fn focus_mode_scroll_preservation_keeps_ratio_and_clamps() {
        assert_eq!(preserved_scroll_offset(250, 1000, 500), 125);
        assert_eq!(preserved_scroll_offset(1000, 1000, 500), 500);
        assert_eq!(preserved_scroll_offset(0, 1000, 500), 0);
        assert_eq!(preserved_scroll_offset(120, 0, 500), 120);
        assert_eq!(preserved_scroll_offset(120, 1000, 0), 0);
        assert_eq!(preserved_scroll_offset(-50, 1000, 500), 0);

        assert_eq!(preserved_signed_scroll_offset(-250, 1000, 500), -125);
        assert_eq!(preserved_signed_scroll_offset(250, 1000, 500), 125);
        assert_eq!(preserved_signed_scroll_offset(-500, 1000, 500), -250);
        assert_eq!(preserved_signed_scroll_offset(-250, 1000, 0), 0);
    }

    #[test]
    fn vertical_wheel_delta_y_moves_scroll_left_in_reading_direction() {
        // vertical-rl スクロールコンテナの実測レンジは [-scrollable, 0]。
        // 冒頭 scrollLeft=0 から下方向ホイール（deltaY>0）で負方向へ進む。
        assert_eq!(vertical_wheel_scroll_left(0, 300.0, 1000, 500), -300);
        assert_eq!(vertical_wheel_scroll_left(-300, 100.0, 1000, 500), -400);
        // 上方向ホイールで冒頭側へ戻る。
        assert_eq!(vertical_wheel_scroll_left(-300, -100.0, 1000, 500), -200);
        assert_eq!(vertical_wheel_scroll_left(-400, -100.0, 1000, 500), -300);
        // 端を超える要求はスクロール可能範囲へクランプする。
        assert_eq!(vertical_wheel_scroll_left(0, 9999.0, 1000, 500), -500);
        assert_eq!(vertical_wheel_scroll_left(-450, -9999.0, 1000, 500), 500);
    }

    #[test]
    fn vertical_wheel_rejects_non_finite_delta_and_unscrollable_dimensions() {
        assert_eq!(vertical_wheel_scroll_left(-120, f64::NAN, 1000, 500), -120);
        assert_eq!(
            vertical_wheel_scroll_left(-120, f64::INFINITY, 1000, 500),
            -120
        );
        assert_eq!(vertical_wheel_scroll_left(0, 300.0, 400, 500), 0);
        assert_eq!(
            vertical_wheel_scroll_left(0, f64::NEG_INFINITY, 1000, 500),
            0
        );
    }

    #[test]
    fn vertical_swipe_yields_to_native_scroll_only_when_scrollable() {
        assert!(vertical_swipe_scrolls_content(true, 1000.0, 500.0));
        assert!(vertical_swipe_scrolls_content(true, 503.0, 500.0));
        assert!(!vertical_swipe_scrolls_content(true, 502.0, 500.0));
        assert!(!vertical_swipe_scrolls_content(true, 400.0, 500.0));
        assert!(!vertical_swipe_scrolls_content(false, 1000.0, 500.0));
        assert!(!vertical_swipe_scrolls_content(true, f64::NAN, 500.0));
    }

    #[test]
    fn vertical_rl_restore_and_progress_match_measured_negative_range() {
        // 実測: 冒頭 scrollLeft=0、末尾=-scrollable。
        assert_eq!(vertical_reading_progress_percent(0.0, 1000.0, 500.0), 0);
        assert_eq!(vertical_reading_progress_percent(-250.0, 1000.0, 500.0), 50);
        assert_eq!(
            vertical_reading_progress_percent(-500.0, 1000.0, 500.0),
            100
        );
        assert_eq!(preserved_signed_scroll_offset(-250, 1000, 2000), -500);
        assert_eq!(preserved_signed_scroll_offset(0, 1000, 2000), 0);
        assert_eq!(saved_scroll_left(true, -500), Some(-500));
        assert!(scroll_position_matches(true, 0, 0, -500, -500));
        assert!(!scroll_position_matches(true, 0, 0, 0, -500));
    }
}
