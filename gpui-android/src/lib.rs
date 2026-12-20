//! GPUI Android M3 host library for openrustbooks.
//!
//! This crate is a standalone workspace so it can evolve in parallel with the
//! Tauri 2 Android app (`com.openrustbooks.app`) under the distinct package ID
//! `com.openrustbooks.gpui`. It links `openrustbooks-core` via a path dependency
//! and keeps all host-buildable parsing and shelf logic free of GPUI types.
//! See ADR-0372 for the M1-M4 plan.

pub mod book;
pub mod bookmarks;
pub mod persistence;
pub mod reader;
pub mod shelf;
pub mod state;
pub mod tts;
pub mod ui;
pub mod web_novel;

// The boundary modules stay host-buildable (including the JNI queue contract)
// so host CI exercises every module without Android SDK/NDK. Android builds
// still require the `mobile` feature for `gpui_mobile`/`android-activity`.
#[cfg(any(not(target_os = "android"), feature = "mobile"))]
pub mod mobile;

pub use book::{BookSummary, TocSummary, summarize_epub};
pub use bookmarks::{
    Bookmark, MAX_BOOKMARK_LABEL_CHARS, MAX_BOOKMARKS, MAX_READING_HISTORY,
    sanitize_bookmark_label, sanitize_bookmarks, sanitize_reading_history,
};
pub use persistence::{
    LineHeight, PersistedState, PersistenceError, ReaderSettings, ReadingPosition, Theme,
    WidthPreset, load_state_from_path, save_state_to_path,
};
pub use reader::{AndroidReaderSession, ReaderChapter, SearchHit, progress_percent_for};
pub use shelf::{Shelf, ShelfBook};
pub use state::{AppState, Screen};
pub use tts::{
    DEFAULT_TTS_PITCH, DEFAULT_TTS_RATE, MAX_TTS_PITCH, MAX_TTS_RATE, MAX_TTS_TEXT_CHARS,
    MIN_TTS_PITCH, MIN_TTS_RATE, TtsCommand, TtsError, TtsPlaybackStatus, TtsSettings, TtsState,
    clamp_tts_pitch, clamp_tts_rate,
};
pub use ui::{
    AppViewModel, BookshelfBookView, BookshelfView, ReaderView, SafeAreaView, ThemePalette,
    TocItemView, UiAction, UiEffect, UiError, UiSnapshot,
};

/// Android application package ID configured in `android/app/build.gradle.kts`.
pub const ANDROID_PACKAGE_ID: &str = "com.openrustbooks.gpui";

/// Native library name referenced by `android.app.lib_name` in the manifest.
pub const ANDROID_NATIVE_LIBRARY: &str = "openrustbooks_gpui_android";

/// Same upper bound as the core reader input gate.
pub const MAX_INPUT_BYTES: u64 = 256 * 1024 * 1024;

#[cfg(test)]
mod test_support;
