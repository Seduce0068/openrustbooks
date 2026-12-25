//! reader_settings module (split from web/src/lib.rs).

#[cfg(any(target_arch = "wasm32", test))]
use crate::config::SettingsReaderView;
#[cfg(target_arch = "wasm32")]
use crate::errors::{SaveErrorTarget, report_save_failure};
// Shared crate-level imports used by this module.

/// 表示設定の localStorage キー。
#[cfg(target_arch = "wasm32")]
pub(crate) const SETTINGS_KEY: &str = "openrustbooks:settings";

/// 文字サイズの段階（rem）。
/// wasm の描画と、config → localStorage の変換テストの双方から使う。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) const FONT_SCALES: [f64; 5] = [1.0, 1.125, 1.25, 1.5, 1.75];

/// 行間の段階。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) const LINE_HEIGHTS: [f64; 3] = [1.5, 1.8, 2.1];

/// 本文フォントの種類。システムフォントのみを使い、外部フォントは参照しない。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) const READER_FONT_FAMILIES: [&str; 2] = ["sans", "serif"];

/// 本文幅の段階。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) const READER_WIDTHS: [&str; 3] = ["narrow", "standard", "wide"];

/// 既定の文字サイズの段階。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) const DEFAULT_FONT_SCALE: usize = 1;

/// 既定の行間の段階。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) const DEFAULT_LINE_HEIGHT: usize = 1;

/// 既定の本文フォント（ゴシック）。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) const DEFAULT_READER_FONT_FAMILY: usize = 0;

/// 既定の本文幅（標準）。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) const DEFAULT_READER_WIDTH: usize = 1;

/// リーダーの表示設定。
#[cfg(any(target_arch = "wasm32", test))]
#[derive(serde::Deserialize, serde::Serialize, Clone, Copy, PartialEq)]
pub(crate) struct ReaderSettings {
    #[serde(rename = "fontScale", default = "default_font_scale")]
    pub(crate) font_scale: usize,
    #[serde(rename = "lineHeight", default = "default_line_height")]
    pub(crate) line_height: usize,
    #[serde(default)]
    pub(crate) dark: bool,
    /// OS の prefers-color-scheme に追従するか。
    #[serde(rename = "followSystem", default)]
    pub(crate) follow_system: bool,
    /// 章移動のスワイプ閾値（px）。既定 50、範囲 30〜120。
    #[serde(rename = "swipeThreshold", default = "default_swipe_threshold")]
    pub(crate) swipe_threshold: usize,
    /// 縦移動をスクロールとみなす閾値（px）。既定 30、範囲 10〜80。
    #[serde(
        rename = "verticalScrollThreshold",
        default = "default_vertical_scroll_threshold"
    )]
    pub(crate) vertical_scroll_threshold: usize,
    /// 巨大画像を Canvas で縮小するか（既定オフ）。
    #[serde(rename = "downscaleImages", default)]
    pub(crate) downscale_images: bool,
    /// 縮小 JPEG の品質（パーセント）。既定 85、範囲 50〜100。
    #[serde(rename = "jpegQuality", default = "default_jpeg_quality")]
    pub(crate) jpeg_quality: usize,
    /// 本文フォント（0=ゴシック / 1=明朝）。
    #[serde(rename = "fontFamily", default = "default_reader_font_family")]
    pub(crate) font_family: usize,
    /// 本文幅（0=狭め / 1=標準 / 2=広め）。
    #[serde(rename = "readerWidth", default = "default_reader_width")]
    pub(crate) reader_width: usize,
    /// セピアテーマ。
    #[serde(default)]
    pub(crate) sepia: bool,
    /// 縦書き表示（日本語小説向け）。
    #[serde(default)]
    pub(crate) vertical: bool,
    /// 連続スクロール（次の章を自動連結）。既定オフ。
    #[serde(rename = "continuousScroll", default)]
    pub(crate) continuous_scroll: bool,
    /// 本文のタップゾーン操作（左右で章移動・中央で集中モード切替）を有効にするか。
    /// 誤操作防止のため既定オフ。
    #[serde(rename = "tapZonesEnabled", default)]
    pub(crate) tap_zones_enabled: bool,
}

#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn default_jpeg_quality() -> usize {
    85
}

#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn default_swipe_threshold() -> usize {
    50
}

#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn default_vertical_scroll_threshold() -> usize {
    30
}

#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn default_font_scale() -> usize {
    DEFAULT_FONT_SCALE
}

#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn default_line_height() -> usize {
    DEFAULT_LINE_HEIGHT
}

#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn default_reader_font_family() -> usize {
    DEFAULT_READER_FONT_FAMILY
}

#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn default_reader_width() -> usize {
    DEFAULT_READER_WIDTH
}

#[cfg(any(target_arch = "wasm32", test))]
impl Default for ReaderSettings {
    fn default() -> Self {
        Self {
            font_scale: DEFAULT_FONT_SCALE,
            line_height: DEFAULT_LINE_HEIGHT,
            dark: false,
            follow_system: false,
            swipe_threshold: 50,
            vertical_scroll_threshold: 30,
            downscale_images: false,
            jpeg_quality: 85,
            font_family: DEFAULT_READER_FONT_FAMILY,
            reader_width: DEFAULT_READER_WIDTH,
            sepia: false,
            vertical: false,
            continuous_scroll: false,
            tap_zones_enabled: false,
        }
    }
}

// wasm の load_settings() と snapshot harness が同じ正規化挙動を共有する。
#[cfg(any(target_arch = "wasm32", test))]
impl ReaderSettings {
    /// 範囲外の値を既定へ戻す。
    pub(crate) fn normalized(self) -> Self {
        Self {
            font_scale: if self.font_scale < FONT_SCALES.len() {
                self.font_scale
            } else {
                DEFAULT_FONT_SCALE
            },
            line_height: if self.line_height < LINE_HEIGHTS.len() {
                self.line_height
            } else {
                DEFAULT_LINE_HEIGHT
            },
            dark: self.dark,
            follow_system: self.follow_system,
            swipe_threshold: self.swipe_threshold.clamp(30, 120),
            vertical_scroll_threshold: self.vertical_scroll_threshold.clamp(10, 80),
            downscale_images: self.downscale_images,
            jpeg_quality: self.jpeg_quality.clamp(50, 100),
            font_family: if self.font_family < READER_FONT_FAMILIES.len() {
                self.font_family
            } else {
                DEFAULT_READER_FONT_FAMILY
            },
            reader_width: if self.reader_width < READER_WIDTHS.len() {
                self.reader_width
            } else {
                DEFAULT_READER_WIDTH
            },
            sepia: self.sepia,
            vertical: self.vertical,
            continuous_scroll: self.continuous_scroll,
            tap_zones_enabled: self.tap_zones_enabled,
        }
    }
}

/// セレクトの値（`sans` / `serif`）を内部インデックスへ変換する。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn parse_reader_font_family(value: &str) -> Option<usize> {
    READER_FONT_FAMILIES
        .iter()
        .position(|family| *family == value)
}

/// セレクトの値（`narrow` / `standard` / `wide`）を内部インデックスへ変換する。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn parse_reader_width(value: &str) -> Option<usize> {
    READER_WIDTHS.iter().position(|width| *width == value)
}

/// 集中（没入）モードを切り替えた結果を返す。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn toggled_reader_focus_mode(current: bool) -> bool {
    !current
}

/// 集中モードボタンの `aria-pressed` 属性値を返す。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn reader_focus_mode_aria_pressed(enabled: bool) -> &'static str {
    if enabled { "true" } else { "false" }
}

/// 表示設定を読み込む。localStorage が使えない・壊れている場合は既定。
#[cfg(target_arch = "wasm32")]
pub(crate) fn load_settings() -> ReaderSettings {
    let Some(window) = web_sys::window() else {
        return ReaderSettings::default();
    };
    let Ok(Some(storage)) = window.local_storage() else {
        return ReaderSettings::default();
    };
    let Ok(Some(raw)) = storage.get_item(SETTINGS_KEY) else {
        // 設定キーが無い初回起動に限り、OS がダークなら追従を有効にする。
        // 設定キーが存在する場合は後方互換のためデフォルトのまま。
        return ReaderSettings {
            follow_system: system_prefers_dark(),
            ..ReaderSettings::default()
        };
    };
    serde_json::from_str::<ReaderSettings>(&raw)
        .map(ReaderSettings::normalized)
        .unwrap_or_default()
}

/// 表示設定を保存する。成否を返し、全ての失敗経路で通知する（ADR-0165）。
#[cfg(target_arch = "wasm32")]
pub(crate) fn save_settings(settings: &ReaderSettings) -> bool {
    let Some(window) = web_sys::window() else {
        report_save_failure("表示設定", SaveErrorTarget::Reader);
        return false;
    };
    let Ok(Some(storage)) = window.local_storage() else {
        report_save_failure("表示設定", SaveErrorTarget::Reader);
        return false;
    };
    let Ok(raw) = serde_json::to_string(settings) else {
        report_save_failure("表示設定", SaveErrorTarget::Reader);
        return false;
    };
    if storage.set_item(SETTINGS_KEY, &raw).is_err() {
        report_save_failure("表示設定", SaveErrorTarget::Reader);
        return false;
    }
    true
}

/// CSS の 1rem を px に換算する係数（ブラウザ既定の 16px）。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) const REM_PX: f64 = 16.0;

/// Config の reader.font_size（px）を FONT_SCALES の段階へ変換する。
///
/// リーダーは rem 倍率の段階で描画するため、config の px 値に最も近い
/// 段階を選ぶ。不正値・範囲外は既定段階へフォールバックする。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn reader_font_size_to_scale(font_size: f32) -> usize {
    if !font_size.is_finite() || font_size <= 0.0 {
        return DEFAULT_FONT_SCALE;
    }
    let target = f64::from(font_size);
    FONT_SCALES
        .iter()
        .copied()
        .enumerate()
        .min_by(|(_, left), (_, right)| {
            let left_gap = (*left * REM_PX - target).abs();
            let right_gap = (*right * REM_PX - target).abs();
            left_gap.total_cmp(&right_gap)
        })
        .map(|(index, _)| index)
        .unwrap_or(DEFAULT_FONT_SCALE)
}

/// Config の reader.line_height（倍率）を LINE_HEIGHTS の段階へ変換する。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn reader_line_height_to_index(line_height: f32) -> usize {
    if !line_height.is_finite() || line_height <= 0.0 {
        return DEFAULT_LINE_HEIGHT;
    }
    let target = f64::from(line_height);
    LINE_HEIGHTS
        .iter()
        .copied()
        .enumerate()
        .min_by(|(_, left), (_, right)| {
            let left_gap = (*left - target).abs();
            let right_gap = (*right - target).abs();
            left_gap.total_cmp(&right_gap)
        })
        .map(|(index, _)| index)
        .unwrap_or(DEFAULT_LINE_HEIGHT)
}

/// config 由来の表示設定初期値をブラウザへ保存できなかった場合の固定文言。
/// 値・キー名・パスは出さない（設定保存自体は成功している点も伝える）。
#[cfg(target_arch = "wasm32")]
pub(crate) const READER_SETTINGS_INIT_FAILED_MESSAGE: &str =
    "設定は保存しましたが、初回の表示設定をブラウザへ反映できませんでした。";

/// 初回（localStorage に表示設定が無い場合）に限り、config の reader 値を
/// 初期値として適用する純粋ロジック。
///
/// `settings_exist` が true なら既存設定が権威のため None を返し、
/// font_scale / line_height を含むどのフィールドも変更しない。
/// `base` は適用元の設定（wasm では `load_settings()` の戻り値）。
#[cfg(any(target_arch = "wasm32", test))]
pub(crate) fn reader_settings_for_first_run(
    settings_exist: bool,
    reader: &SettingsReaderView,
    base: ReaderSettings,
) -> Option<ReaderSettings> {
    if settings_exist {
        return None;
    }
    let mut settings = base;
    settings.font_scale = reader_font_size_to_scale(reader.font_size);
    settings.line_height = reader_line_height_to_index(reader.line_height);
    Some(settings)
}

/// 設定保存成功時に config の reader 初期値をブラウザの表示設定へ書き込む（wasm のみ）。
///
/// - 既存の表示設定がある場合: 何もせず None を返す（ブラウザ設定が権威を維持）。
/// - 初回の場合: 適用して保存結果を Some(Ok/Err) で返す。
///   実際の反映はリロード / リーダー再オープン後に Reader が localStorage を
///   読む時点で行われる（即時の画面更新は行わない）。
#[cfg(target_arch = "wasm32")]
pub(crate) fn apply_reader_settings_from_config(
    reader: &SettingsReaderView,
) -> Option<Result<(), ()>> {
    let settings_exist = web_sys::window()
        .and_then(|window| window.local_storage().ok().flatten())
        .and_then(|storage| storage.get_item(SETTINGS_KEY).ok().flatten())
        .is_some();
    let settings = reader_settings_for_first_run(settings_exist, reader, load_settings())?;
    Some(if save_settings(&settings) {
        Ok(())
    } else {
        Err(())
    })
}

/// `<html>` に dark クラスを付け外しする。
#[cfg(target_arch = "wasm32")]
pub(crate) fn apply_dark_class(dark: bool) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let Some(document) = window.document() else {
        return;
    };
    let Some(element) = document.document_element() else {
        return;
    };
    if dark {
        let _ = element.class_list().add_1("dark");
    } else {
        let _ = element.class_list().remove_1("dark");
    }
}

/// `<html>` に sepia クラスを付け外しする（ダーク有効時はダークを優先）。
#[cfg(target_arch = "wasm32")]
pub(crate) fn apply_sepia_class(sepia: bool, dark: bool) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let Some(document) = window.document() else {
        return;
    };
    let Some(element) = document.document_element() else {
        return;
    };
    if sepia && !dark {
        let _ = element.class_list().add_1("sepia");
    } else {
        let _ = element.class_list().remove_1("sepia");
    }
}

/// 保存済みの表示設定からアプリ全体のテーマクラス（dark / sepia）を初期適用する。
#[cfg(target_arch = "wasm32")]
pub(crate) fn apply_saved_theme_classes() {
    let settings = load_settings();
    let dark = if settings.follow_system {
        system_prefers_dark()
    } else {
        settings.dark
    };
    apply_dark_class(dark);
    apply_sepia_class(settings.sepia, dark);
}

/// OS の prefers-color-scheme: dark を検知する。
#[cfg(target_arch = "wasm32")]
pub(crate) fn system_prefers_dark() -> bool {
    let Some(window) = web_sys::window() else {
        return false;
    };
    let Ok(mq) = window.match_media("(prefers-color-scheme: dark)") else {
        return false;
    };
    match mq {
        Some(mq) => mq.matches(),
        None => false,
    }
}

#[cfg(test)]
mod reader_settings_mapping_tests {
    use super::{
        DEFAULT_READER_FONT_FAMILY, DEFAULT_READER_WIDTH, ReaderSettings, SettingsReaderView,
        parse_reader_font_family, parse_reader_width, reader_font_size_to_scale,
        reader_line_height_to_index, reader_settings_for_first_run,
    };

    #[test]
    fn reader_font_size_maps_to_nearest_scale() {
        assert_eq!(reader_font_size_to_scale(16.0), 0);
        assert_eq!(reader_font_size_to_scale(18.0), 1);
        assert_eq!(reader_font_size_to_scale(20.0), 2);
        assert_eq!(reader_font_size_to_scale(24.0), 3);
        assert_eq!(reader_font_size_to_scale(28.0), 4);
    }

    #[test]
    fn reader_font_size_falls_back_on_invalid_values() {
        assert_eq!(reader_font_size_to_scale(0.0), 1);
        assert_eq!(reader_font_size_to_scale(-3.0), 1);
        assert_eq!(reader_font_size_to_scale(f32::NAN), 1);
    }

    #[test]
    fn reader_line_height_maps_to_nearest_step() {
        assert_eq!(reader_line_height_to_index(1.5), 0);
        assert_eq!(reader_line_height_to_index(1.8), 1);
        assert_eq!(reader_line_height_to_index(2.1), 2);
        // 1.75 は 1.8（差 0.05）の方が 1.5（差 0.25）より近い。
        assert_eq!(reader_line_height_to_index(1.75), 1);
    }

    #[test]
    fn reader_line_height_falls_back_on_invalid_values() {
        assert_eq!(reader_line_height_to_index(0.0), 1);
        assert_eq!(reader_line_height_to_index(f32::INFINITY), 1);
    }

    /// Config fixture の reader 部（desktop ConfigView と同形）。
    fn reader_view() -> SettingsReaderView {
        SettingsReaderView {
            font_family: "serif".to_string(),
            font_size: 16.0,
            line_height: 1.8,
            theme: "auto".to_string(),
            column_width: None,
            scroll_mode: "vertical".to_string(),
            hyphenation: false,
            vertical_writing: false,
            show_page_numbers: true,
            remember_position: true,
        }
    }

    #[test]
    fn first_run_applies_config_reader_defaults_and_keeps_other_fields() {
        let base = ReaderSettings::default();
        let applied = reader_settings_for_first_run(false, &reader_view(), base)
            .expect("初回は必ず適用される");
        assert_eq!(applied.font_scale, 0); // 16px
        assert_eq!(applied.line_height, 1); // 1.8
        assert_eq!(applied.dark, base.dark);
        assert_eq!(applied.follow_system, base.follow_system);
        assert_eq!(applied.swipe_threshold, base.swipe_threshold);
        assert_eq!(
            applied.vertical_scroll_threshold,
            base.vertical_scroll_threshold
        );
        assert_eq!(applied.downscale_images, base.downscale_images);
        assert_eq!(applied.jpeg_quality, base.jpeg_quality);
    }

    #[test]
    fn existing_local_settings_are_never_overwritten() {
        // 既存のブラウザ設定がある場合は config 値を一切適用しない。
        let base = ReaderSettings {
            font_scale: 3,
            line_height: 2,
            dark: true,
            follow_system: true,
            swipe_threshold: 90,
            vertical_scroll_threshold: 70,
            downscale_images: true,
            jpeg_quality: 60,
            font_family: 1,
            reader_width: 2,
            sepia: true,
            vertical: true,
            continuous_scroll: false,
            tap_zones_enabled: true,
        };
        assert!(reader_settings_for_first_run(true, &reader_view(), base).is_none());
    }

    #[test]
    fn reader_typography_options_parse_known_values_only() {
        assert_eq!(parse_reader_font_family("sans"), Some(0));
        assert_eq!(parse_reader_font_family("serif"), Some(1));
        assert_eq!(parse_reader_font_family(""), None);
        assert_eq!(parse_reader_font_family("external"), None);

        assert_eq!(parse_reader_width("narrow"), Some(0));
        assert_eq!(parse_reader_width("standard"), Some(1));
        assert_eq!(parse_reader_width("wide"), Some(2));
        assert_eq!(parse_reader_width("full"), None);
    }

    #[test]
    fn reader_settings_defaults_keep_existing_typography_and_sepia_off() {
        let settings = ReaderSettings::default();
        assert_eq!(settings.font_family, 0);
        assert_eq!(settings.reader_width, 1);
        assert!(!settings.sepia);
        assert!(!settings.tap_zones_enabled);
    }

    #[test]
    fn reader_settings_deserialize_legacy_payload_without_new_fields() {
        let legacy = r#"{"fontScale":2,"lineHeight":0,"dark":true}"#;
        let settings: ReaderSettings = serde_json::from_str(legacy).unwrap();
        assert_eq!(settings.font_scale, 2);
        assert_eq!(settings.line_height, 0);
        assert_eq!(settings.font_family, DEFAULT_READER_FONT_FAMILY);
        assert_eq!(settings.reader_width, DEFAULT_READER_WIDTH);
        assert!(!settings.sepia);
        assert!(!settings.vertical);
        assert!(!settings.tap_zones_enabled);
    }

    #[test]
    fn reader_settings_vertical_roundtrips_and_keeps_backward_compatibility() {
        let legacy: ReaderSettings =
            serde_json::from_str(r#"{"fontScale":2,"lineHeight":0,"dark":true}"#).unwrap();
        assert!(!legacy.vertical);

        let settings = ReaderSettings {
            vertical: true,
            ..ReaderSettings::default()
        };
        let raw = serde_json::to_string(&settings).unwrap();
        let restored: ReaderSettings = serde_json::from_str(&raw).unwrap();
        assert!(restored.vertical);
        assert_eq!(restored.font_scale, settings.font_scale);
        assert!(!restored.continuous_scroll);
        assert!(!restored.tap_zones_enabled);
    }

    #[test]
    fn reader_settings_continuous_scroll_defaults_off_and_roundtrips() {
        let legacy: ReaderSettings =
            serde_json::from_str(r#"{"fontScale":2,"lineHeight":0,"dark":true}"#).unwrap();
        assert!(!legacy.continuous_scroll);

        let settings = ReaderSettings {
            continuous_scroll: true,
            ..ReaderSettings::default()
        };
        let raw = serde_json::to_string(&settings).unwrap();
        assert!(raw.contains("\"continuousScroll\":true"));
        let restored: ReaderSettings = serde_json::from_str(&raw).unwrap();
        assert!(restored.continuous_scroll);
        assert!(!ReaderSettings::default().continuous_scroll);
    }

    #[test]
    fn reader_settings_tap_zones_default_off_and_roundtrip() {
        let legacy: ReaderSettings =
            serde_json::from_str(r#"{"fontScale":2,"lineHeight":0,"dark":true}"#).unwrap();
        assert!(!legacy.tap_zones_enabled);

        let settings = ReaderSettings {
            tap_zones_enabled: true,
            ..ReaderSettings::default()
        };
        let raw = serde_json::to_string(&settings).unwrap();
        assert!(raw.contains("\"tapZonesEnabled\":true"));
        let restored: ReaderSettings = serde_json::from_str(&raw).unwrap();
        assert!(restored.tap_zones_enabled);
        assert!(!ReaderSettings::default().tap_zones_enabled);
    }
}

#[cfg(test)]
mod reader_focus_mode_tests {
    use super::{reader_focus_mode_aria_pressed, toggled_reader_focus_mode};

    #[test]
    fn focus_mode_toggle_flips_state() {
        assert!(toggled_reader_focus_mode(false));
        assert!(!toggled_reader_focus_mode(true));
    }

    #[test]
    fn focus_mode_aria_pressed_reflects_state() {
        assert_eq!(reader_focus_mode_aria_pressed(false), "false");
        assert_eq!(reader_focus_mode_aria_pressed(true), "true");
    }
}
