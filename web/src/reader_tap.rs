//! reader_tap module (split from web/src/lib.rs).

// Shared crate-level imports used by this module.

/// モバイル向けタップゾーンを有効にする画面幅の上限（px）。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) const READER_MOBILE_MAX_WIDTH_PX: f64 = 768.0;
/// 本文領域の左右端からタップゾーンとする割合。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) const READER_TAP_ZONE_EDGE_RATIO: f64 = 0.2;

/// 本文タップの操作種別。
#[cfg(any(target_arch = "wasm32", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReaderTapZone {
    PrevChapter,
    NextChapter,
    ToggleFocus,
    Ignore,
}

/// 画面幅がモバイル域かタッチ入力がある場合にタップゾーンを有効にする。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn reader_tap_zones_active(viewport_width: f64, max_touch_points: i32) -> bool {
    (viewport_width.is_finite()
        && viewport_width > 0.0
        && viewport_width <= READER_MOBILE_MAX_WIDTH_PX)
        || max_touch_points > 0
}

/// 設定で明示的にオプトインされ、かつモバイル幅またはタッチ端末の場合のみ
/// タップゾーン操作を有効にする。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn reader_tap_zones_enabled(
    opt_in: bool,
    viewport_width: f64,
    max_touch_points: i32,
) -> bool {
    opt_in && reader_tap_zones_active(viewport_width, max_touch_points)
}

/// 本文領域内の x 座標からタップゾーンを判定する。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn classify_reader_tap_zone(width: f64, x: f64, active: bool) -> ReaderTapZone {
    if !active || !width.is_finite() || width <= 0.0 || !x.is_finite() || x < 0.0 || x > width {
        return ReaderTapZone::Ignore;
    }
    let ratio = x / width;
    if ratio <= READER_TAP_ZONE_EDGE_RATIO {
        ReaderTapZone::PrevChapter
    } else if ratio >= 1.0 - READER_TAP_ZONE_EDGE_RATIO {
        ReaderTapZone::NextChapter
    } else {
        ReaderTapZone::ToggleFocus
    }
}
