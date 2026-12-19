//! GPUI ビューアのリーダー表示設定（テーマ・文字サイズ・目次開閉）を
//! ローカル設定ファイルへ保存・復元する。
//!
//! 保存先は `XDG_CONFIG_HOME/openrustbooks/gpui-reader.json`（未設定なら
//! `~/.config/openrustbooks/gpui-reader.json`）。読み込みに失敗した場合や
//! 破損 JSON・範囲外の値は既定値へフォールバックする（fail-closed）。

use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static SAVE_TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);
const MAX_TEMP_ATTEMPTS: usize = 16;

pub const CONFIG_DIR_NAME: &str = "openrustbooks";
pub const SETTINGS_FILE_NAME: &str = "gpui-reader.json";
pub const DEFAULT_FONT_SIZE: f32 = 16.0;
pub const MIN_FONT_SIZE: f32 = 12.0;
pub const MAX_FONT_SIZE: f32 = 32.0;
pub const DEFAULT_TOC_OPEN: bool = true;

/// 保存ファイルの最大サイズ（64 KiB）。破損・巨大ファイルは既定値へ倒す。
const MAX_SETTINGS_BYTES: usize = 64 * 1024;

/// 読書テーマ。既定はダーク。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Dark,
    Light,
    Sepia,
}

impl Theme {
    pub fn next(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Sepia,
            Self::Sepia => Self::Dark,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Dark => "ダーク",
            Self::Light => "ライト",
            Self::Sepia => "セピア",
        }
    }
}

/// リーダー表示設定。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ReaderSettings {
    pub theme: Theme,
    pub font_size: f32,
    pub toc_open: bool,
}

impl Default for ReaderSettings {
    fn default() -> Self {
        Self {
            theme: Theme::Dark,
            font_size: DEFAULT_FONT_SIZE,
            toc_open: DEFAULT_TOC_OPEN,
        }
    }
}

#[derive(Deserialize)]
struct RawReaderSettings {
    #[serde(default)]
    theme: Option<Theme>,
    #[serde(default)]
    font_size: Option<f32>,
    #[serde(default)]
    toc_open: Option<bool>,
}

fn sanitize_font_size(value: Option<f32>) -> f32 {
    match value {
        Some(size) if size.is_finite() && (MIN_FONT_SIZE..=MAX_FONT_SIZE).contains(&size) => size,
        _ => DEFAULT_FONT_SIZE,
    }
}

/// JSON 文字列から設定を復元する。破損 JSON や範囲外の値は既定値へ倒す。
pub fn from_json_str(raw: &str) -> ReaderSettings {
    match serde_json::from_str::<RawReaderSettings>(raw) {
        Ok(raw) => ReaderSettings {
            theme: raw.theme.unwrap_or_default(),
            font_size: sanitize_font_size(raw.font_size),
            toc_open: raw.toc_open.unwrap_or(DEFAULT_TOC_OPEN),
        },
        Err(_) => ReaderSettings::default(),
    }
}

/// 設定を JSON 文字列へ変換する。
pub fn to_json_string(settings: &ReaderSettings) -> String {
    serde_json::to_string_pretty(settings)
        .map(|mut json| {
            json.push('\n');
            json
        })
        .unwrap_or_default()
}

/// 環境変数から設定ファイルのパスを解決する。
///
/// `XDG_CONFIG_HOME` が絶対パスならそれを使用し、未設定・相対パスなら
/// `HOME/.config/openrustbooks/gpui-reader.json` を返す。
pub fn resolve_settings_path(
    xdg_config_home: Option<&OsStr>,
    home: Option<&OsStr>,
) -> Option<PathBuf> {
    if let Some(xdg) = xdg_config_home {
        let base = Path::new(xdg);
        if base.is_absolute() {
            return Some(base.join(CONFIG_DIR_NAME).join(SETTINGS_FILE_NAME));
        }
    }
    let home = home.filter(|value| !value.is_empty())?;
    Some(
        Path::new(home)
            .join(".config")
            .join(CONFIG_DIR_NAME)
            .join(SETTINGS_FILE_NAME),
    )
}

/// 実行環境から既定の設定ファイルパスを返す。
pub fn default_settings_path() -> Option<PathBuf> {
    let xdg = std::env::var_os("XDG_CONFIG_HOME");
    let home = std::env::var_os("HOME");
    resolve_settings_path(xdg.as_deref(), home.as_deref())
}

/// 指定パスから設定を読み込む。ファイルが無い・通常ファイルでない・読めない・
/// 上限超過・壊れている場合は既定値へ倒す（fail-closed）。
pub fn load_from_path(path: &Path) -> ReaderSettings {
    let Ok(sym_meta) = std::fs::symlink_metadata(path) else {
        return ReaderSettings::default();
    };
    if !sym_meta.file_type().is_file() {
        return ReaderSettings::default();
    }
    let Ok(file) = std::fs::File::open(path) else {
        return ReaderSettings::default();
    };
    let Ok(meta) = file.metadata() else {
        return ReaderSettings::default();
    };
    if !meta.is_file() || meta.len() > MAX_SETTINGS_BYTES as u64 {
        return ReaderSettings::default();
    }
    let mut bytes = Vec::with_capacity((meta.len() as usize).min(MAX_SETTINGS_BYTES));
    let limit = (MAX_SETTINGS_BYTES as u64).saturating_add(1);
    if file.take(limit).read_to_end(&mut bytes).is_err() {
        return ReaderSettings::default();
    }
    if bytes.len() > MAX_SETTINGS_BYTES {
        return ReaderSettings::default();
    }
    let Ok(raw) = String::from_utf8(bytes) else {
        return ReaderSettings::default();
    };
    from_json_str(&raw)
}

fn create_temp_file(path: &Path) -> std::io::Result<(PathBuf, std::fs::File)> {
    let file_name = path
        .file_name()
        .and_then(OsStr::to_str)
        .unwrap_or(SETTINGS_FILE_NAME);
    let pid = std::process::id();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();

    for _ in 0..MAX_TEMP_ATTEMPTS {
        let seq = SAVE_TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp_path = path.with_file_name(format!(".{file_name}.{pid}.{nanos}.{seq}.tmp"));
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&tmp_path) {
            Ok(file) => return Ok((tmp_path, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "failed to create unique temporary settings file",
    ))
}

/// 指定パスへ設定を保存する。親ディレクトリは必要なら作成する。
///
/// 一意な一時ファイル（`create_new` / Unix は `0o600`）へ書いてから rename し、
/// 途中の書き込み失敗で既存設定を壊さないようにする。
pub fn save_to_path(path: &Path, settings: &ReaderSettings) -> std::io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let json = to_json_string(settings);
    let (tmp_path, mut file) = create_temp_file(path)?;
    if let Err(error) = file.write_all(json.as_bytes()).and_then(|()| file.flush()) {
        drop(file);
        let _ = std::fs::remove_file(&tmp_path);
        return Err(error);
    }
    drop(file);
    if let Err(error) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "openrustbooks-gpui-settings-{}-{}-{}",
            name,
            std::process::id(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).expect("一時ディレクトリを作成できませんでした");
        dir
    }

    #[test]
    fn settings_round_trip_to_temp_file() {
        let dir = temp_dir("roundtrip");
        let path = dir.join("nested").join(SETTINGS_FILE_NAME);
        let settings = ReaderSettings {
            theme: Theme::Sepia,
            font_size: 22.0,
            toc_open: false,
        };
        save_to_path(&path, &settings).expect("設定を保存できませんでした");
        assert_eq!(load_from_path(&path), settings);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn missing_and_corrupted_files_fall_back_to_defaults() {
        let dir = temp_dir("corrupt");
        let missing = dir.join("missing.json");
        assert_eq!(load_from_path(&missing), ReaderSettings::default());

        let corrupted = dir.join("corrupted.json");
        std::fs::write(&corrupted, b"{not valid json").unwrap();
        assert_eq!(load_from_path(&corrupted), ReaderSettings::default());

        let non_utf8 = dir.join("non-utf8.json");
        std::fs::write(&non_utf8, [0xff, 0xfe, 0xfd]).unwrap();
        assert_eq!(load_from_path(&non_utf8), ReaderSettings::default());

        let oversized = dir.join("oversized.json");
        std::fs::write(&oversized, vec![b' '; MAX_SETTINGS_BYTES + 1]).unwrap();
        assert_eq!(load_from_path(&oversized), ReaderSettings::default());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn out_of_range_font_size_falls_back_to_default() {
        let parsed = from_json_str(r#"{"theme":"light","font_size":999,"toc_open":false}"#);
        assert_eq!(parsed.theme, Theme::Light);
        assert_eq!(parsed.font_size, DEFAULT_FONT_SIZE);
        assert!(!parsed.toc_open);

        let too_small = from_json_str(r#"{"font_size":1}"#);
        assert_eq!(too_small.font_size, DEFAULT_FONT_SIZE);
        assert_eq!(too_small.theme, Theme::Dark);
        assert!(too_small.toc_open);
    }

    #[test]
    fn invalid_theme_or_missing_fields_fall_back_safely() {
        assert_eq!(
            from_json_str(r#"{"theme":"unknown","font_size":20}"#),
            ReaderSettings::default()
        );
        let partial = from_json_str(r#"{"font_size":20}"#);
        assert_eq!(partial.theme, Theme::Dark);
        assert_eq!(partial.font_size, 20.0);
        assert!(partial.toc_open);
    }

    #[test]
    fn settings_path_prefers_absolute_xdg_and_falls_back_to_home() {
        let xdg = resolve_settings_path(
            Some(OsStr::new("/tmp/xdg-test")),
            Some(OsStr::new("/home/example")),
        );
        assert_eq!(
            xdg,
            Some(
                PathBuf::from("/tmp/xdg-test")
                    .join("openrustbooks")
                    .join("gpui-reader.json")
            )
        );
        let relative_xdg = resolve_settings_path(
            Some(OsStr::new("relative")),
            Some(OsStr::new("/home/example")),
        );
        assert_eq!(
            relative_xdg,
            Some(
                PathBuf::from("/home/example")
                    .join(".config")
                    .join("openrustbooks")
                    .join("gpui-reader.json")
            )
        );
        assert_eq!(resolve_settings_path(None, None), None);
    }

    #[test]
    fn load_rejects_directory_and_leaves_no_temp_files_on_save() {
        let dir = temp_dir("hardening");
        assert_eq!(load_from_path(&dir), ReaderSettings::default());

        let path = dir.join(SETTINGS_FILE_NAME);
        let settings = ReaderSettings {
            theme: Theme::Light,
            font_size: 18.0,
            toc_open: false,
        };
        save_to_path(&path, &settings).expect("設定を保存できませんでした");
        assert_eq!(load_from_path(&path), settings);

        let entries: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(entries, vec![OsStr::new(SETTINGS_FILE_NAME).to_os_string()]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(unix)]
    #[test]
    fn load_rejects_symlink_and_save_sets_owner_only_mode() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let dir = temp_dir("unix-hardening");
        let real_path = dir.join(SETTINGS_FILE_NAME);
        let settings = ReaderSettings {
            theme: Theme::Sepia,
            font_size: 20.0,
            toc_open: false,
        };
        save_to_path(&real_path, &settings).expect("設定を保存できませんでした");

        let mode = std::fs::metadata(&real_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);

        let link_path = dir.join("link-settings.json");
        symlink(&real_path, &link_path).unwrap();
        assert_eq!(load_from_path(&link_path), ReaderSettings::default());

        std::fs::remove_dir_all(&dir).ok();
    }
}
