//! UI-independent JSON persistence for reading positions and reader settings.
//!
//! State is stored as one JSON document containing per-book positions keyed by
//! book ID and global reader settings. Reads and writes fail closed: missing,
//! unreadable, oversized, non-UTF-8, or malformed files yield defaults on the
//! infallible load path and explicit errors on the fallible paths. Writes go
//! through a uniquely named temporary file in the same directory followed by a
//! rename, so an interrupted write cannot leave truncated JSON behind.

use crate::bookmarks::{Bookmark, sanitize_bookmarks, sanitize_reading_history};
use crate::tts::TtsSettings;
use openrustbooks_core::CoreError;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fmt;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

static SAVE_TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);
const MAX_TEMP_ATTEMPTS: usize = 16;

pub const STATE_DIR_NAME: &str = "openrustbooks";
pub const STATE_FILE_NAME: &str = "gpui-android-state.json";
pub const MAX_PERSISTENCE_BYTES: usize = 256 * 1024;
pub const MAX_POSITION_ENTRIES: usize = 4096;

pub const MIN_FONT_SIZE_STEP: u8 = 0;
pub const MAX_FONT_SIZE_STEP: u8 = 6;
pub const DEFAULT_FONT_SIZE_STEP: u8 = 2;
pub const FONT_SIZES: [f32; 7] = [14.0, 16.0, 18.0, 20.0, 22.0, 24.0, 28.0];

/// Reading color theme. The default matches the Linux `gpui/` reader.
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

/// Line-height preset mapped to a relative multiplier by the renderer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LineHeight {
    Compact,
    #[default]
    Normal,
    Relaxed,
}

impl LineHeight {
    pub fn next(self) -> Self {
        match self {
            Self::Compact => Self::Normal,
            Self::Normal => Self::Relaxed,
            Self::Relaxed => Self::Compact,
        }
    }

    pub fn multiplier(self) -> f32 {
        match self {
            Self::Compact => 1.4,
            Self::Normal => 1.7,
            Self::Relaxed => 2.0,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Compact => "狭い",
            Self::Normal => "標準",
            Self::Relaxed => "広い",
        }
    }
}

/// Reading column width preset in logical pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WidthPreset {
    Narrow,
    #[default]
    Medium,
    Wide,
}

impl WidthPreset {
    pub fn next(self) -> Self {
        match self {
            Self::Narrow => Self::Medium,
            Self::Medium => Self::Wide,
            Self::Wide => Self::Narrow,
        }
    }

    pub fn max_content_width(self) -> f32 {
        match self {
            Self::Narrow => 480.0,
            Self::Medium => 680.0,
            Self::Wide => 880.0,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Narrow => "狭い",
            Self::Medium => "標準",
            Self::Wide => "広い",
        }
    }
}

/// Map a font-size step to its logical pixel size.
pub fn font_size_for_step(step: u8) -> f32 {
    FONT_SIZES
        .get(usize::from(step))
        .copied()
        .unwrap_or(FONT_SIZES[DEFAULT_FONT_SIZE_STEP as usize])
}

/// Reader display settings persisted across sessions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReaderSettings {
    pub theme: Theme,
    pub font_size_step: u8,
    pub line_height: LineHeight,
    pub width_preset: WidthPreset,
}

impl Default for ReaderSettings {
    fn default() -> Self {
        Self {
            theme: Theme::default(),
            font_size_step: DEFAULT_FONT_SIZE_STEP,
            line_height: LineHeight::default(),
            width_preset: WidthPreset::default(),
        }
    }
}

impl ReaderSettings {
    /// Return a copy whose out-of-range font step falls back to the default.
    pub fn sanitized(mut self) -> Self {
        if self.font_size_step > MAX_FONT_SIZE_STEP {
            self.font_size_step = DEFAULT_FONT_SIZE_STEP;
        }
        self
    }

    pub fn font_size(&self) -> f32 {
        font_size_for_step(self.font_size_step)
    }

    /// Increment the font step, clamped at [`MAX_FONT_SIZE_STEP`].
    ///
    /// Returns whether the step changed.
    pub fn increase_font_size(&mut self) -> bool {
        self.font_size_step = self.font_size_step.min(MAX_FONT_SIZE_STEP);
        let next = self
            .font_size_step
            .saturating_add(1)
            .min(MAX_FONT_SIZE_STEP);
        let changed = next != self.font_size_step;
        self.font_size_step = next;
        changed
    }

    /// Decrement the font step, clamped at [`MIN_FONT_SIZE_STEP`].
    ///
    /// Returns whether the step changed.
    pub fn decrease_font_size(&mut self) -> bool {
        self.font_size_step = self.font_size_step.min(MAX_FONT_SIZE_STEP);
        let next = self.font_size_step.saturating_sub(1);
        let changed = next != self.font_size_step;
        self.font_size_step = next;
        changed
    }
}

/// Convert a wall-clock time to Unix epoch seconds, saturating on anomalies.
pub fn unix_timestamp(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

/// Saved reading position for one book.
///
/// `last_viewed_at` is Unix epoch seconds and `progress_percent` is clamped to
/// 0-100 when sanitized.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ReadingPosition {
    pub chapter_index: usize,
    pub progress_percent: u8,
    pub last_viewed_at: Option<u64>,
}

impl ReadingPosition {
    pub fn new(
        chapter_index: usize,
        progress_percent: u8,
        last_viewed_at: Option<SystemTime>,
    ) -> Self {
        Self {
            chapter_index,
            progress_percent: progress_percent.min(100),
            last_viewed_at: last_viewed_at.map(unix_timestamp),
        }
    }

    pub fn last_viewed_system_time(&self) -> Option<SystemTime> {
        self.last_viewed_at
            .and_then(|seconds| UNIX_EPOCH.checked_add(Duration::from_secs(seconds)))
    }
}

/// Complete persisted state: positions, settings, bookmarks, TTS, and history.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PersistedState {
    pub positions: BTreeMap<String, ReadingPosition>,
    pub settings: ReaderSettings,
    #[serde(default)]
    pub bookmarks: Vec<Bookmark>,
    #[serde(default)]
    pub tts_settings: TtsSettings,
    #[serde(default)]
    pub reading_history: Vec<String>,
}

impl PersistedState {
    pub fn position(&self, book_id: &str) -> Option<&ReadingPosition> {
        self.positions.get(book_id)
    }

    pub fn set_position(&mut self, book_id: impl Into<String>, position: ReadingPosition) {
        self.positions.insert(book_id.into(), position);
    }

    /// Clamp corrupt or hostile field values without panicking.
    pub fn sanitized(mut self) -> Self {
        self.settings = self.settings.sanitized();
        self.tts_settings = self.tts_settings.sanitized();
        self.bookmarks = sanitize_bookmarks(self.bookmarks);
        self.reading_history = sanitize_reading_history(self.reading_history);
        self.positions
            .retain(|book_id, _| !book_id.trim().is_empty());
        for position in self.positions.values_mut() {
            position.progress_percent = position.progress_percent.min(100);
        }
        if self.positions.len() > MAX_POSITION_ENTRIES {
            let extra_keys: Vec<String> = self
                .positions
                .keys()
                .skip(MAX_POSITION_ENTRIES)
                .cloned()
                .collect();
            for key in extra_keys {
                self.positions.remove(&key);
            }
        }
        self
    }
}

/// Explicit persistence failure surfaced by fallible load/save paths.
#[derive(Debug)]
pub enum PersistenceError {
    Io {
        action: &'static str,
        source: std::io::Error,
    },
    Json(serde_json::Error),
    InvalidUtf8,
    TooLarge {
        limit: usize,
    },
    NotRegularFile,
    InvalidPath,
}

impl fmt::Display for PersistenceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { action, source } => write!(f, "failed to {action}: {source}"),
            Self::Json(error) => write!(f, "invalid persistence JSON: {error}"),
            Self::InvalidUtf8 => write!(f, "persistence file is not valid UTF-8"),
            Self::TooLarge { limit } => {
                write!(f, "persistence file exceeds the {limit} byte limit")
            }
            Self::NotRegularFile => write!(f, "persistence path is not a regular file"),
            Self::InvalidPath => write!(f, "persistence path has no file name"),
        }
    }
}

impl std::error::Error for PersistenceError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Json(error) => Some(error),
            _ => None,
        }
    }
}

impl From<PersistenceError> for CoreError {
    fn from(error: PersistenceError) -> Self {
        CoreError::storage(error.to_string())
    }
}

/// Path of the state file inside an app-private directory.
pub fn state_path_in_dir(dir: &Path) -> PathBuf {
    dir.join(STATE_FILE_NAME)
}

/// Resolve the state file path from XDG config env values.
///
/// Absolute `XDG_CONFIG_HOME` wins; otherwise `HOME/.config` is used.
pub fn resolve_state_path(
    xdg_config_home: Option<&OsStr>,
    home: Option<&OsStr>,
) -> Option<PathBuf> {
    if let Some(xdg) = xdg_config_home {
        let base = Path::new(xdg);
        if base.is_absolute() {
            return Some(state_path_in_dir(&base.join(STATE_DIR_NAME)));
        }
    }
    let home = home.filter(|value| !value.is_empty())?;
    Some(state_path_in_dir(
        &Path::new(home).join(".config").join(STATE_DIR_NAME),
    ))
}

/// Resolve the state path from the current process environment.
pub fn default_state_path() -> Option<PathBuf> {
    let xdg = std::env::var_os("XDG_CONFIG_HOME");
    let home = std::env::var_os("HOME");
    resolve_state_path(xdg.as_deref(), home.as_deref())
}

/// Serialize state to pretty JSON with a trailing newline.
pub fn to_json_string(state: &PersistedState) -> Result<String, PersistenceError> {
    let sanitized = state.clone().sanitized();
    let mut json = serde_json::to_string_pretty(&sanitized).map_err(PersistenceError::Json)?;
    json.push('\n');
    Ok(json)
}

/// Parse JSON state, returning an explicit error on malformed input.
pub fn try_from_json_str(raw: &str) -> Result<PersistedState, PersistenceError> {
    serde_json::from_str::<PersistedState>(raw)
        .map(PersistedState::sanitized)
        .map_err(PersistenceError::Json)
}

/// Parse JSON state, falling back to defaults on malformed input.
pub fn from_json_str(raw: &str) -> PersistedState {
    try_from_json_str(raw).unwrap_or_default()
}

/// Fallible load returning `Ok(None)` only when the file does not exist.
pub fn try_load_state_from_path(path: &Path) -> Result<Option<PersistedState>, PersistenceError> {
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(source) => {
            return Err(PersistenceError::Io {
                action: "stat persistence file",
                source,
            });
        }
    };
    if !metadata.file_type().is_file() {
        return Err(PersistenceError::NotRegularFile);
    }
    if metadata.len() > MAX_PERSISTENCE_BYTES as u64 {
        return Err(PersistenceError::TooLarge {
            limit: MAX_PERSISTENCE_BYTES,
        });
    }
    let file = std::fs::File::open(path).map_err(|source| PersistenceError::Io {
        action: "open persistence file",
        source,
    })?;
    let file_metadata = file.metadata().map_err(|source| PersistenceError::Io {
        action: "stat open persistence file",
        source,
    })?;
    if !file_metadata.is_file() {
        return Err(PersistenceError::NotRegularFile);
    }
    if file_metadata.len() > MAX_PERSISTENCE_BYTES as u64 {
        return Err(PersistenceError::TooLarge {
            limit: MAX_PERSISTENCE_BYTES,
        });
    }
    let mut bytes = Vec::with_capacity((file_metadata.len() as usize).min(MAX_PERSISTENCE_BYTES));
    let limit = (MAX_PERSISTENCE_BYTES as u64).saturating_add(1);
    file.take(limit)
        .read_to_end(&mut bytes)
        .map_err(|source| PersistenceError::Io {
            action: "read persistence file",
            source,
        })?;
    if bytes.len() > MAX_PERSISTENCE_BYTES {
        return Err(PersistenceError::TooLarge {
            limit: MAX_PERSISTENCE_BYTES,
        });
    }
    let raw = String::from_utf8(bytes).map_err(|_| PersistenceError::InvalidUtf8)?;
    try_from_json_str(&raw).map(Some)
}

/// Infallible load that fails closed to [`PersistedState::default`].
pub fn load_state_from_path(path: &Path) -> PersistedState {
    try_load_state_from_path(path)
        .ok()
        .flatten()
        .unwrap_or_default()
}

fn create_temp_file(path: &Path) -> Result<(PathBuf, std::fs::File), PersistenceError> {
    let file_name = path
        .file_name()
        .and_then(OsStr::to_str)
        .ok_or(PersistenceError::InvalidPath)?;
    let pid = std::process::id();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();

    for _ in 0..MAX_TEMP_ATTEMPTS {
        let seq = SAVE_TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp_path = path.with_file_name(format!(".{file_name}.{pid}.{nanos}.{seq}.tmp"));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&tmp_path) {
            Ok(file) => return Ok((tmp_path, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(source) => {
                return Err(PersistenceError::Io {
                    action: "create temporary persistence file",
                    source,
                });
            }
        }
    }
    Err(PersistenceError::Io {
        action: "create unique temporary persistence file",
        source: std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "too many temporary persistence file collisions",
        ),
    })
}

/// Atomically write state to `path` via a same-directory temporary file.
pub fn save_state_to_path(path: &Path, state: &PersistedState) -> Result<(), PersistenceError> {
    if path.file_name().is_none() {
        return Err(PersistenceError::InvalidPath);
    }
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|source| PersistenceError::Io {
            action: "create persistence directory",
            source,
        })?;
    }
    let json = to_json_string(state)?;
    let (tmp_path, mut file) = create_temp_file(path)?;
    if let Err(source) = file
        .write_all(json.as_bytes())
        .and_then(|()| file.flush())
        .and_then(|()| file.sync_all())
    {
        drop(file);
        let _ = std::fs::remove_file(&tmp_path);
        return Err(PersistenceError::Io {
            action: "write temporary persistence file",
            source,
        });
    }
    drop(file);
    if let Err(source) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(PersistenceError::Io {
            action: "rename temporary persistence file",
            source,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "openrustbooks-gpui-android-persistence-{}-{}-{}",
            name,
            std::process::id(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).expect("temporary directory");
        dir
    }

    fn sample_state() -> PersistedState {
        let mut state = PersistedState {
            settings: ReaderSettings {
                theme: Theme::Sepia,
                font_size_step: 4,
                line_height: LineHeight::Relaxed,
                width_preset: WidthPreset::Narrow,
            },
            ..PersistedState::default()
        };
        state.set_position(
            "book-1",
            ReadingPosition {
                chapter_index: 2,
                progress_percent: 50,
                last_viewed_at: Some(1_700_000_000),
            },
        );
        state
    }

    #[test]
    fn state_round_trips_through_atomic_file() {
        let dir = temp_dir("roundtrip");
        let path = dir.join("nested").join(STATE_FILE_NAME);
        let state = sample_state();

        save_state_to_path(&path, &state).expect("save state");
        assert_eq!(
            try_load_state_from_path(&path).unwrap(),
            Some(state.clone())
        );
        assert_eq!(load_state_from_path(&path), state);

        let entries: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(entries, vec![OsStr::new(STATE_FILE_NAME).to_os_string()]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn missing_corrupt_and_oversized_files_fail_closed() {
        let dir = temp_dir("corrupt");
        assert_eq!(
            try_load_state_from_path(&dir.join("missing.json")).unwrap(),
            None
        );
        assert_eq!(
            load_state_from_path(&dir.join("missing.json")),
            PersistedState::default()
        );

        let corrupt = dir.join("corrupt.json");
        std::fs::write(&corrupt, b"{not valid json").unwrap();
        assert_eq!(load_state_from_path(&corrupt), PersistedState::default());
        assert!(matches!(
            try_load_state_from_path(&corrupt),
            Err(PersistenceError::Json(_))
        ));

        let non_utf8 = dir.join("non-utf8.json");
        std::fs::write(&non_utf8, [0xff, 0xfe, 0xfd]).unwrap();
        assert_eq!(load_state_from_path(&non_utf8), PersistedState::default());

        let oversized = dir.join("oversized.json");
        std::fs::write(&oversized, vec![b' '; MAX_PERSISTENCE_BYTES + 1]).unwrap();
        assert_eq!(load_state_from_path(&oversized), PersistedState::default());
        assert!(matches!(
            try_load_state_from_path(&oversized),
            Err(PersistenceError::TooLarge { .. })
        ));

        assert_eq!(load_state_from_path(&dir), PersistedState::default());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn missing_fields_and_invalid_values_fall_back_to_defaults() {
        let empty = from_json_str("{}");
        assert_eq!(empty, PersistedState::default());

        let partial = from_json_str(
            r#"{
                "settings": { "theme": "light", "font_size_step": 4 },
                "positions": {
                    "book-1": { "chapter_index": 3 },
                    "book-2": { "chapter_index": 1, "progress_percent": 250 }
                }
            }"#,
        );
        assert_eq!(partial.settings.theme, Theme::Light);
        assert_eq!(partial.settings.font_size_step, 4);
        assert_eq!(partial.settings.line_height, LineHeight::Normal);
        assert_eq!(partial.settings.width_preset, WidthPreset::Medium);
        assert_eq!(partial.positions["book-1"].progress_percent, 0);
        assert_eq!(partial.positions["book-2"].progress_percent, 100);

        let invalid_theme = from_json_str(r#"{"settings":{"theme":"neon"}}"#);
        assert_eq!(invalid_theme, PersistedState::default());

        let invalid_step = from_json_str(r#"{"settings":{"font_size_step":99}}"#);
        assert_eq!(invalid_step.settings.font_size_step, DEFAULT_FONT_SIZE_STEP);
    }

    #[test]
    fn font_size_steps_clamp_at_both_bounds() {
        let mut settings = ReaderSettings::default();
        for _ in 0..32 {
            settings.increase_font_size();
        }
        assert_eq!(settings.font_size_step, MAX_FONT_SIZE_STEP);
        assert!(!settings.increase_font_size());
        assert_eq!(
            settings.font_size(),
            FONT_SIZES[MAX_FONT_SIZE_STEP as usize]
        );

        for _ in 0..32 {
            settings.decrease_font_size();
        }
        assert_eq!(settings.font_size_step, MIN_FONT_SIZE_STEP);
        assert!(!settings.decrease_font_size());
        assert_eq!(
            settings.font_size(),
            FONT_SIZES[MIN_FONT_SIZE_STEP as usize]
        );
    }

    #[test]
    fn presets_cycle_and_report_labels() {
        assert_eq!(Theme::Dark.next(), Theme::Light);
        assert_eq!(Theme::Light.next(), Theme::Sepia);
        assert_eq!(Theme::Sepia.next(), Theme::Dark);
        assert_eq!(Theme::Sepia.label(), "セピア");

        assert_eq!(LineHeight::Normal.next(), LineHeight::Relaxed);
        assert_eq!(LineHeight::Relaxed.next(), LineHeight::Compact);
        assert!(LineHeight::Relaxed.multiplier() > LineHeight::Normal.multiplier());

        assert_eq!(WidthPreset::Medium.next(), WidthPreset::Wide);
        assert_eq!(WidthPreset::Wide.next(), WidthPreset::Narrow);
        assert!(WidthPreset::Wide.max_content_width() > WidthPreset::Narrow.max_content_width());
    }

    #[test]
    fn cached_position_is_json_serializable() {
        let state = sample_state();
        let json = to_json_string(&state).expect("serialize");
        assert!(json.contains("\"theme\": \"sepia\""));
        assert!(json.ends_with('\n'));
        assert_eq!(try_from_json_str(&json).unwrap(), state);
        assert_eq!(from_json_str("{"), PersistedState::default());
    }

    #[test]
    fn position_time_helpers_survive_hostile_values() {
        let position = ReadingPosition::new(1, 75, Some(UNIX_EPOCH + Duration::from_secs(42)));
        assert_eq!(position.progress_percent, 75);
        assert_eq!(position.last_viewed_at, Some(42));
        assert_eq!(
            position.last_viewed_system_time(),
            Some(UNIX_EPOCH + Duration::from_secs(42))
        );

        let extreme = ReadingPosition {
            chapter_index: usize::MAX,
            progress_percent: 255,
            last_viewed_at: Some(u64::MAX),
        };
        assert_eq!(extreme.last_viewed_system_time(), None);
        let sanitized = PersistedState {
            positions: BTreeMap::from([
                (String::from(" "), extreme),
                (String::from("b"), {
                    ReadingPosition {
                        chapter_index: 0,
                        progress_percent: 255,
                        last_viewed_at: None,
                    }
                }),
            ]),
            settings: ReaderSettings::default(),
            ..PersistedState::default()
        }
        .sanitized();
        assert!(!sanitized.positions.contains_key(" "));
        assert_eq!(sanitized.positions["b"].progress_percent, 100);
    }

    #[test]
    fn state_path_prefers_absolute_xdg_and_falls_back_to_home() {
        let xdg = resolve_state_path(
            Some(OsStr::new("/tmp/xdg-test")),
            Some(OsStr::new("/tmp/home-example")),
        );
        assert_eq!(
            xdg,
            Some(
                PathBuf::from("/tmp/xdg-test")
                    .join(STATE_DIR_NAME)
                    .join(STATE_FILE_NAME)
            )
        );
        let relative = resolve_state_path(
            Some(OsStr::new("relative")),
            Some(OsStr::new("/tmp/home-example")),
        );
        assert_eq!(
            relative,
            Some(
                PathBuf::from("/tmp/home-example")
                    .join(".config")
                    .join(STATE_DIR_NAME)
                    .join(STATE_FILE_NAME)
            )
        );
        assert_eq!(resolve_state_path(None, None), None);
        assert_eq!(
            state_path_in_dir(Path::new("/data/app")),
            PathBuf::from("/data/app").join(STATE_FILE_NAME)
        );
    }

    #[cfg(unix)]
    #[test]
    fn save_sets_owner_only_mode_and_load_rejects_symlinks() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let dir = temp_dir("unix-hardening");
        let path = dir.join(STATE_FILE_NAME);
        save_state_to_path(&path, &sample_state()).expect("save state");
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);

        let link = dir.join("link-state.json");
        symlink(&path, &link).unwrap();
        assert_eq!(load_state_from_path(&link), PersistedState::default());
        assert!(matches!(
            try_load_state_from_path(&link),
            Err(PersistenceError::NotRegularFile)
        ));
        std::fs::remove_dir_all(&dir).ok();
    }
}
