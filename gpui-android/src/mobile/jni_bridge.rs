//! Thread-safe, UI-independent Android JNI bridge and event queue.
//!
//! Kotlin `MainActivity` forwards `WindowInsets`, IME height, and SAF picker
//! results through the `#[cfg(target_os = "android")]` JNI entry points in this
//! module. Every event is validated fail-closed through [`insets`] and [`saf`]
//! before it enters the bounded FIFO queue, so host tests cover the full
//! contract without an Android device.

use crate::mobile::insets::{InsetsError, RawWindowInsets, WindowInsets};
use crate::mobile::saf::{
    SafDocumentSelection, SafError, ValidatedSafDocument, validate_saf_byte_len,
    validate_saf_selection,
};
use crate::tts::TtsPlaybackStatus;
use crate::web_novel::{NovelUrlError, resolve_public_novel_url};
use std::collections::VecDeque;
use std::fmt;
use std::sync::{Mutex, MutexGuard, OnceLock};

/// Maximum queued bridge events before further pushes fail closed.
pub const MAX_PENDING_BRIDGE_EVENTS: usize = 256;
/// Maximum accepted shared-text payload size in bytes before fail-closed rejection.
pub const MAX_SHARED_TEXT_BYTES: usize = 16 * 1024;

/// Sentinel used by the Kotlin activity for `OpenableColumns.SIZE == null`.
pub const UNKNOWN_SAF_SIZE: i64 = -1;

/// One validated event drained by the Android host view model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BridgeEvent {
    WindowInsets {
        insets: WindowInsets,
        ime_bottom: u32,
    },
    ImeHeight(u32),
    SafPicked(ValidatedSafDocument),
    SharedText(String),
    TtsStatus(TtsPlaybackStatus),
}

/// Fail-closed validation errors for shared intent text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SharedTextError {
    Empty,
    TooLong { size: usize, limit: usize },
    InvalidUrl(NovelUrlError),
}

impl fmt::Display for SharedTextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(f, "shared text is empty"),
            Self::TooLong { size, limit } => {
                write!(f, "shared text is too long ({size} bytes, limit: {limit})")
            }
            Self::InvalidUrl(error) => write!(f, "shared text URL is invalid: {error}"),
        }
    }
}

impl std::error::Error for SharedTextError {}

/// Latest validated bridge state for diagnostics and host wiring.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BridgeSnapshot {
    pub insets: WindowInsets,
    pub ime_bottom: u32,
    pub tts_status: TtsPlaybackStatus,
    pub pending_events: usize,
    pub accepted_events: u64,
    pub rejected_events: u64,
}

/// Bridge validation and queue errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BridgeError {
    Insets(InsetsError),
    Saf(SafError),
    SharedText(SharedTextError),
    NegativeImeBottom(i32),
    NegativeSize(i64),
    InvalidTtsStatus(i32),
    QueueFull { limit: usize },
}

impl fmt::Display for BridgeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Insets(error) => write!(f, "{error}"),
            Self::Saf(error) => write!(f, "{error}"),
            Self::SharedText(error) => write!(f, "{error}"),
            Self::NegativeImeBottom(value) => write!(f, "negative IME bottom: {value}"),
            Self::NegativeSize(value) => write!(f, "negative SAF document size: {value}"),
            Self::InvalidTtsStatus(value) => write!(f, "invalid TTS playback status: {value}"),
            Self::QueueFull { limit } => {
                write!(f, "JNI bridge event queue is full (limit: {limit})")
            }
        }
    }
}

impl std::error::Error for BridgeError {}

impl From<InsetsError> for BridgeError {
    fn from(error: InsetsError) -> Self {
        Self::Insets(error)
    }
}

impl From<SafError> for BridgeError {
    fn from(error: SafError) -> Self {
        Self::Saf(error)
    }
}

impl From<SharedTextError> for BridgeError {
    fn from(error: SharedTextError) -> Self {
        Self::SharedText(error)
    }
}

#[derive(Debug)]
struct BridgeState {
    events: VecDeque<BridgeEvent>,
    latest_insets: WindowInsets,
    latest_ime_bottom: u32,
    latest_tts_status: TtsPlaybackStatus,
    accepted_events: u64,
    rejected_events: u64,
}

impl Default for BridgeState {
    fn default() -> Self {
        Self {
            events: VecDeque::new(),
            latest_insets: WindowInsets::ZERO,
            latest_ime_bottom: 0,
            latest_tts_status: TtsPlaybackStatus::Idle,
            accepted_events: 0,
            rejected_events: 0,
        }
    }
}

/// Bounded, thread-safe FIFO bridge between Android JNI callbacks and the UI.
#[derive(Debug, Default)]
pub struct JniBridge {
    state: Mutex<BridgeState>,
}

impl JniBridge {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock_state(&self) -> MutexGuard<'_, BridgeState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn push_event(
        state: &mut BridgeState,
        event: BridgeEvent,
        update_latest: impl FnOnce(&mut BridgeState),
    ) -> Result<(), BridgeError> {
        if state.events.len() >= MAX_PENDING_BRIDGE_EVENTS {
            state.rejected_events = state.rejected_events.saturating_add(1);
            return Err(BridgeError::QueueFull {
                limit: MAX_PENDING_BRIDGE_EVENTS,
            });
        }
        update_latest(state);
        state.events.push_back(event);
        state.accepted_events = state.accepted_events.saturating_add(1);
        Ok(())
    }

    /// Validate raw system-bar/cutout insets plus IME bottom and enqueue them.
    pub fn push_window_insets(
        &self,
        raw: RawWindowInsets,
        ime_bottom: i32,
    ) -> Result<WindowInsets, BridgeError> {
        let insets = match WindowInsets::from_raw(raw) {
            Ok(insets) => insets,
            Err(error) => {
                let mut state = self.lock_state();
                state.rejected_events = state.rejected_events.saturating_add(1);
                return Err(error.into());
            }
        };
        let ime_bottom = match u32::try_from(ime_bottom) {
            Ok(value) => value,
            Err(_) => {
                let mut state = self.lock_state();
                state.rejected_events = state.rejected_events.saturating_add(1);
                return Err(BridgeError::NegativeImeBottom(ime_bottom));
            }
        };
        let mut state = self.lock_state();
        Self::push_event(
            &mut state,
            BridgeEvent::WindowInsets { insets, ime_bottom },
            |state| {
                state.latest_insets = insets;
                state.latest_ime_bottom = ime_bottom;
            },
        )?;
        Ok(insets)
    }

    /// Validate a standalone IME height update and enqueue it.
    pub fn push_ime_height(&self, ime_bottom: i32) -> Result<u32, BridgeError> {
        let ime_bottom = match u32::try_from(ime_bottom) {
            Ok(value) => value,
            Err(_) => {
                let mut state = self.lock_state();
                state.rejected_events = state.rejected_events.saturating_add(1);
                return Err(BridgeError::NegativeImeBottom(ime_bottom));
            }
        };
        let mut state = self.lock_state();
        Self::push_event(&mut state, BridgeEvent::ImeHeight(ime_bottom), |state| {
            state.latest_ime_bottom = ime_bottom;
        })?;
        Ok(ime_bottom)
    }

    /// Validate a SAF selection (URI, display name, extension, declared size).
    pub fn push_saf_selection(
        &self,
        uri: &str,
        display_name: &str,
        size_bytes: Option<i64>,
    ) -> Result<ValidatedSafDocument, BridgeError> {
        self.push_saf_selection_with_byte_len(uri, display_name, size_bytes, None)
    }

    /// Validate a SAF selection and optionally the actual payload byte length.
    pub fn push_saf_selection_with_byte_len(
        &self,
        uri: &str,
        display_name: &str,
        size_bytes: Option<i64>,
        actual_byte_len: Option<u64>,
    ) -> Result<ValidatedSafDocument, BridgeError> {
        let declared_size = match size_bytes {
            None => None,
            Some(UNKNOWN_SAF_SIZE) => None,
            Some(value) if value < 0 => {
                let mut state = self.lock_state();
                state.rejected_events = state.rejected_events.saturating_add(1);
                return Err(BridgeError::NegativeSize(value));
            }
            Some(value) => match u64::try_from(value) {
                Ok(value) => Some(value),
                Err(_) => {
                    let mut state = self.lock_state();
                    state.rejected_events = state.rejected_events.saturating_add(1);
                    return Err(BridgeError::NegativeSize(value));
                }
            },
        };
        let selection = SafDocumentSelection {
            uri: uri.to_string(),
            display_name: display_name.to_string(),
            size_bytes: declared_size,
        };
        let validated = match validate_saf_selection(&selection) {
            Ok(validated) => validated,
            Err(error) => {
                let mut state = self.lock_state();
                state.rejected_events = state.rejected_events.saturating_add(1);
                return Err(error.into());
            }
        };
        if let Some(actual_byte_len) = actual_byte_len
            && let Err(error) = validate_saf_byte_len(actual_byte_len)
        {
            let mut state = self.lock_state();
            state.rejected_events = state.rejected_events.saturating_add(1);
            return Err(error.into());
        }
        let mut state = self.lock_state();
        Self::push_event(
            &mut state,
            BridgeEvent::SafPicked(validated.clone()),
            |_| {},
        )?;
        Ok(validated)
    }

    /// Validate shared intent text fail-closed and enqueue it for the UI.
    ///
    /// Empty/blank input, oversized payloads, missing `https?://`, non-HTTPS
    /// schemes, SSRF addresses, and denied hosts are rejected before the
    /// bounded FIFO queue is touched.
    pub fn push_shared_text(&self, text: &str) -> Result<String, BridgeError> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            let mut state = self.lock_state();
            state.rejected_events = state.rejected_events.saturating_add(1);
            return Err(BridgeError::SharedText(SharedTextError::Empty));
        }
        let size = text.len();
        if size > MAX_SHARED_TEXT_BYTES {
            let mut state = self.lock_state();
            state.rejected_events = state.rejected_events.saturating_add(1);
            return Err(BridgeError::SharedText(SharedTextError::TooLong {
                size,
                limit: MAX_SHARED_TEXT_BYTES,
            }));
        }
        if let Err(error) = resolve_public_novel_url(trimmed) {
            let mut state = self.lock_state();
            state.rejected_events = state.rejected_events.saturating_add(1);
            return Err(BridgeError::SharedText(SharedTextError::InvalidUrl(error)));
        }
        let mut state = self.lock_state();
        Self::push_event(
            &mut state,
            BridgeEvent::SharedText(trimmed.to_string()),
            |_| {},
        )?;
        Ok(trimmed.to_string())
    }

    /// Validate a numeric Android playback status and enqueue it fail-closed.
    pub fn push_tts_status(&self, status_code: i32) -> Result<TtsPlaybackStatus, BridgeError> {
        let Some(status) = TtsPlaybackStatus::from_code(status_code) else {
            let mut state = self.lock_state();
            state.rejected_events = state.rejected_events.saturating_add(1);
            return Err(BridgeError::InvalidTtsStatus(status_code));
        };
        let mut state = self.lock_state();
        Self::push_event(&mut state, BridgeEvent::TtsStatus(status), |state| {
            state.latest_tts_status = status
        })?;
        Ok(status)
    }

    pub fn pop_event(&self) -> Option<BridgeEvent> {
        self.lock_state().events.pop_front()
    }

    pub fn drain_events(&self) -> Vec<BridgeEvent> {
        let mut state = self.lock_state();
        state.events.drain(..).collect()
    }

    pub fn len(&self) -> usize {
        self.lock_state().events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn snapshot(&self) -> BridgeSnapshot {
        let state = self.lock_state();
        BridgeSnapshot {
            insets: state.latest_insets,
            ime_bottom: state.latest_ime_bottom,
            tts_status: state.latest_tts_status,
            pending_events: state.events.len(),
            accepted_events: state.accepted_events,
            rejected_events: state.rejected_events,
        }
    }
}

static GLOBAL_BRIDGE: OnceLock<JniBridge> = OnceLock::new();

/// Process-global bridge shared by the JNI callbacks and the GPUI root view.
pub fn global_bridge() -> &'static JniBridge {
    GLOBAL_BRIDGE.get_or_init(JniBridge::new)
}

#[cfg(target_os = "android")]
mod android {
    use super::{BridgeError, UNKNOWN_SAF_SIZE, global_bridge};
    use crate::mobile::insets::RawWindowInsets;
    use jni::EnvUnowned;
    use jni::objects::{JObject, JString};

    /// Kotlin `MainActivity.nativeOnWindowInsetsChanged(top, bottom, left, right, imeBottom)`.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_com_openrustbooks_gpui_MainActivity_nativeOnWindowInsetsChanged<
        'caller,
    >(
        _env: EnvUnowned<'caller>,
        _this: JObject<'caller>,
        top: i32,
        bottom: i32,
        left: i32,
        right: i32,
        ime_bottom: i32,
    ) {
        let raw = RawWindowInsets {
            left,
            top,
            right,
            bottom,
        };
        let _ = global_bridge().push_window_insets(raw, ime_bottom);
    }

    /// Kotlin `MainActivity.nativeOnImeHeightChanged(imeBottom)`.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_com_openrustbooks_gpui_MainActivity_nativeOnImeHeightChanged<
        'caller,
    >(
        _env: EnvUnowned<'caller>,
        _this: JObject<'caller>,
        ime_bottom: i32,
    ) {
        let _ = global_bridge().push_ime_height(ime_bottom);
    }

    /// Kotlin `MainActivity.nativeOnEpubPicked(uri, displayName, sizeBytes)`.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_com_openrustbooks_gpui_MainActivity_nativeOnEpubPicked<'caller>(
        mut env: EnvUnowned<'caller>,
        _this: JObject<'caller>,
        uri: JString<'caller>,
        display_name: JString<'caller>,
        size_bytes: i64,
    ) {
        let outcome = env.with_env(|env| -> Result<(), jni::errors::Error> {
            let uri = uri.try_to_string(&*env)?;
            let display_name = display_name.try_to_string(&*env)?;
            let size = if size_bytes == UNKNOWN_SAF_SIZE {
                None
            } else {
                Some(size_bytes)
            };
            let _: Result<_, BridgeError> =
                global_bridge().push_saf_selection(&uri, &display_name, size);
            Ok(())
        });
        let _ = outcome.resolve::<jni::errors::LogErrorAndDefault>();
    }

    /// Kotlin `MainActivity.nativeOnSharedTextReceived(text)`.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_com_openrustbooks_gpui_MainActivity_nativeOnSharedTextReceived<
        'caller,
    >(
        mut env: EnvUnowned<'caller>,
        _this: JObject<'caller>,
        text: JString<'caller>,
    ) {
        let outcome = env.with_env(|env| -> Result<(), jni::errors::Error> {
            let text = text.try_to_string(&*env)?;
            let _ = global_bridge().push_shared_text(&text);
            Ok(())
        });
        let _ = outcome.resolve::<jni::errors::LogErrorAndDefault>();
    }

    /// Kotlin `MainActivity.nativeOnTtsStatusChanged(status)`.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_com_openrustbooks_gpui_MainActivity_nativeOnTtsStatusChanged<
        'caller,
    >(
        _env: EnvUnowned<'caller>,
        _this: JObject<'caller>,
        status: i32,
    ) {
        let _ = global_bridge().push_tts_status(status);
    }

    pub fn open_epub_picker() {
        let _ = gpui_mobile::android::jni::with_env(|env| {
            let activity = gpui_mobile::android::jni::activity(env)?;
            let result = env.call_method(
                &activity,
                jni::jni_str!("openEpubPicker"),
                jni::jni_sig!("()V"),
                &[],
            );
            if result.is_err() {
                env.exception_clear();
            }
            result.map_err(|error| error.to_string())?;
            Ok(())
        });
    }

    pub fn show_soft_input() {
        let _ = gpui_mobile::android::jni::with_env(|env| {
            let activity = gpui_mobile::android::jni::activity(env)?;
            let result = env.call_method(
                &activity,
                jni::jni_str!("showSoftInput"),
                jni::jni_sig!("()V"),
                &[],
            );
            if result.is_err() {
                env.exception_clear();
            }
            result.map_err(|error| error.to_string())?;
            Ok(())
        });
    }

    pub fn hide_soft_input() {
        let _ = gpui_mobile::android::jni::with_env(|env| {
            let activity = gpui_mobile::android::jni::activity(env)?;
            let result = env.call_method(
                &activity,
                jni::jni_str!("hideSoftInput"),
                jni::jni_sig!("()V"),
                &[],
            );
            if result.is_err() {
                env.exception_clear();
            }
            result.map_err(|error| error.to_string())?;
            Ok(())
        });
    }

    pub fn speak_text(text: &str, rate: f32, pitch: f32) {
        let rate = crate::tts::clamp_tts_rate(rate);
        let pitch = crate::tts::clamp_tts_pitch(pitch);
        let _ = gpui_mobile::android::jni::with_env(|env| {
            let activity = gpui_mobile::android::jni::activity(env)?;
            let arg = env.new_string(text).map_err(|error| error.to_string())?;
            let result = env.call_method(
                &activity,
                jni::jni_str!("speakText"),
                jni::jni_sig!("(Ljava/lang/String;FF)V"),
                &[
                    jni::JValue::Object(&arg),
                    jni::JValue::Float(rate),
                    jni::JValue::Float(pitch),
                ],
            );
            if result.is_err() {
                env.exception_clear();
            }
            result.map_err(|error| error.to_string())?;
            Ok(())
        });
    }

    pub fn pause_speaking() {
        let _ = gpui_mobile::android::jni::with_env(|env| {
            let activity = gpui_mobile::android::jni::activity(env)?;
            let result = env.call_method(
                &activity,
                jni::jni_str!("pauseSpeaking"),
                jni::jni_sig!("()V"),
                &[],
            );
            if result.is_err() {
                env.exception_clear();
            }
            result.map_err(|error| error.to_string())?;
            Ok(())
        });
    }

    pub fn stop_speaking() {
        let _ = gpui_mobile::android::jni::with_env(|env| {
            let activity = gpui_mobile::android::jni::activity(env)?;
            let result = env.call_method(
                &activity,
                jni::jni_str!("stopSpeaking"),
                jni::jni_sig!("()V"),
                &[],
            );
            if result.is_err() {
                env.exception_clear();
            }
            result.map_err(|error| error.to_string())?;
            Ok(())
        });
    }
}

#[cfg(target_os = "android")]
pub use android::{
    hide_soft_input, open_epub_picker, pause_speaking, show_soft_input, speak_text, stop_speaking,
};

#[cfg(not(target_os = "android"))]
pub fn open_epub_picker() {}

#[cfg(not(target_os = "android"))]
pub fn show_soft_input() {}

#[cfg(not(target_os = "android"))]
pub fn hide_soft_input() {}

#[cfg(not(target_os = "android"))]
pub fn speak_text(_text: &str, _rate: f32, _pitch: f32) {}

#[cfg(not(target_os = "android"))]
pub fn pause_speaking() {}

#[cfg(not(target_os = "android"))]
pub fn stop_speaking() {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mobile::saf::MAX_SAF_DOCUMENT_BYTES;
    use std::sync::Arc;

    fn valid_raw() -> RawWindowInsets {
        RawWindowInsets {
            left: 12,
            top: 40,
            right: 8,
            bottom: 24,
        }
    }

    #[test]
    fn insets_and_ime_are_validated_and_drained_in_fifo_order() {
        let bridge = JniBridge::new();
        assert!(bridge.is_empty());

        let insets = bridge
            .push_window_insets(valid_raw(), 300)
            .expect("valid insets");
        assert_eq!(insets, WindowInsets::new(40, 24, 12, 8));
        assert_eq!(bridge.push_ime_height(0), Ok(0));
        assert_eq!(bridge.len(), 2);

        let snapshot = bridge.snapshot();
        assert_eq!(snapshot.insets, insets);
        assert_eq!(snapshot.ime_bottom, 0);
        assert_eq!(snapshot.accepted_events, 2);
        assert_eq!(snapshot.rejected_events, 0);

        let first = bridge.pop_event().expect("first event");
        assert_eq!(
            first,
            BridgeEvent::WindowInsets {
                insets,
                ime_bottom: 300
            }
        );
        let second = bridge.pop_event().expect("second event");
        assert_eq!(second, BridgeEvent::ImeHeight(0));
        assert!(bridge.pop_event().is_none());

        let invalid_insets = RawWindowInsets {
            left: 0,
            top: -1,
            right: 0,
            bottom: 0,
        };
        assert!(matches!(
            bridge.push_window_insets(invalid_insets, 0),
            Err(BridgeError::Insets(InsetsError::NegativeEdge {
                edge: "top",
                value: -1
            }))
        ));
        assert!(matches!(
            bridge.push_window_insets(valid_raw(), -4),
            Err(BridgeError::NegativeImeBottom(-4))
        ));
        assert!(matches!(
            bridge.push_ime_height(-1),
            Err(BridgeError::NegativeImeBottom(-1))
        ));
        assert!(bridge.is_empty());
        let snapshot = bridge.snapshot();
        assert_eq!(snapshot.insets, insets);
        assert_eq!(snapshot.ime_bottom, 0);
        assert_eq!(snapshot.rejected_events, 3);
    }

    #[test]
    fn saf_selection_is_validated_fail_closed_before_enqueue() {
        let bridge = JniBridge::new();
        let uri = "content://com.example.provider/documents/sample-book";
        let validated = bridge
            .push_saf_selection(uri, "sample-book.epub", Some(1024))
            .expect("valid selection");
        assert_eq!(validated.uri, uri);
        assert_eq!(validated.extension, "epub");
        assert_eq!(validated.size_bytes, Some(1024));
        assert_eq!(bridge.len(), 1);

        assert!(
            bridge
                .push_saf_selection(uri, "sample-book.epub", Some(UNKNOWN_SAF_SIZE))
                .is_ok()
        );
        assert_eq!(bridge.len(), 2);

        let invalid = [
            (
                "file:///sdcard/book.epub",
                "sample-book.epub",
                None,
                BridgeError::Saf(SafError::UnsupportedUriScheme),
            ),
            (
                "content://com.example.provider/%2e%2e/evil.epub",
                "sample-book.epub",
                None,
                BridgeError::Saf(SafError::PathTraversal),
            ),
            (
                "content://com.example.provider/documents/other",
                "sample-book.pdf",
                None,
                BridgeError::Saf(SafError::UnsupportedExtension),
            ),
            (
                uri,
                "sample-book.epub",
                Some(MAX_SAF_DOCUMENT_BYTES as i64 + 1),
                BridgeError::Saf(SafError::TooLarge {
                    size: MAX_SAF_DOCUMENT_BYTES + 1,
                    limit: MAX_SAF_DOCUMENT_BYTES,
                }),
            ),
            (
                uri,
                "sample-book.epub",
                Some(-2),
                BridgeError::NegativeSize(-2),
            ),
        ];
        for (candidate_uri, name, size, expected) in invalid {
            assert_eq!(
                bridge.push_saf_selection(candidate_uri, name, size),
                Err(expected)
            );
        }
        assert!(matches!(
            bridge.push_saf_selection_with_byte_len(
                uri,
                "sample-book.epub",
                Some(10),
                Some(MAX_SAF_DOCUMENT_BYTES + 1)
            ),
            Err(BridgeError::Saf(SafError::TooLarge { .. }))
        ));
        assert_eq!(bridge.len(), 2);

        let events = bridge.drain_events();
        assert_eq!(events.len(), 2);
        assert!(events.iter().all(|event| matches!(
            event,
            BridgeEvent::SafPicked(document)
                if document.uri == uri && document.extension == "epub"
        )));
        let snapshot = bridge.snapshot();
        assert_eq!(snapshot.rejected_events, 6);
        assert_eq!(snapshot.accepted_events, 2);
    }

    #[test]
    fn queue_is_bounded_and_rejects_overflow_fail_closed() {
        let bridge = JniBridge::new();
        for index in 0..MAX_PENDING_BRIDGE_EVENTS {
            assert_eq!(bridge.push_ime_height(index as i32), Ok(index as u32));
        }
        assert_eq!(bridge.len(), MAX_PENDING_BRIDGE_EVENTS);
        assert_eq!(
            bridge.push_ime_height(MAX_PENDING_BRIDGE_EVENTS as i32),
            Err(BridgeError::QueueFull {
                limit: MAX_PENDING_BRIDGE_EVENTS
            })
        );
        assert_eq!(bridge.len(), MAX_PENDING_BRIDGE_EVENTS);
        let events = bridge.drain_events();
        assert_eq!(events.len(), MAX_PENDING_BRIDGE_EVENTS);
        for (index, event) in events.iter().enumerate() {
            assert_eq!(event, &BridgeEvent::ImeHeight(index as u32));
        }
        assert!(bridge.is_empty());
    }

    #[test]
    fn bridge_is_thread_safe_and_preserves_per_thread_order() {
        let bridge = Arc::new(JniBridge::new());
        let mut handles = Vec::new();
        for thread in 0..4_i32 {
            let bridge = Arc::clone(&bridge);
            handles.push(std::thread::spawn(move || {
                for step in 0..10_i32 {
                    bridge
                        .push_ime_height(thread * 100 + step)
                        .expect("thread push");
                }
            }));
        }
        for handle in handles {
            handle.join().expect("join thread");
        }
        assert_eq!(bridge.len(), 40);
        let events = bridge.drain_events();
        assert_eq!(events.len(), 40);
        for thread in 0..4_u32 {
            let values: Vec<u32> = events
                .iter()
                .filter_map(|event| match event {
                    BridgeEvent::ImeHeight(value) if value / 100 == thread => Some(*value),
                    _ => None,
                })
                .collect();
            let expected: Vec<u32> = (0..10).map(|step| thread * 100 + step).collect();
            assert_eq!(values, expected);
        }
        assert_eq!(bridge.snapshot().accepted_events, 40);
    }

    #[test]
    fn shared_text_is_validated_fail_closed_before_enqueue() {
        let bridge = JniBridge::new();
        let mixed = "合成タイトル\nhttps://example.invalid/novel/001）";
        assert_eq!(bridge.push_shared_text(mixed), Ok(mixed.trim().to_string()));
        assert_eq!(
            bridge.pop_event(),
            Some(BridgeEvent::SharedText(mixed.trim().to_string()))
        );

        assert_eq!(
            bridge.push_shared_text("   \n\t "),
            Err(BridgeError::SharedText(SharedTextError::Empty))
        );
        let oversized = format!(
            "https://example.invalid/novel/001/{}",
            "a".repeat(MAX_SHARED_TEXT_BYTES)
        );
        assert_eq!(
            bridge.push_shared_text(&oversized),
            Err(BridgeError::SharedText(SharedTextError::TooLong {
                size: oversized.len(),
                limit: MAX_SHARED_TEXT_BYTES,
            }))
        );
        for invalid in [
            "URL を含まない共有テキスト",
            "ftp://example.invalid/novel/001/",
            "javascript:alert(1)",
            "http://example.invalid/novel/001/",
            "https://127.0.0.1/novel/001/",
            "https://localhost/novel/001/",
            "https://novel.pixiv.net/12345",
        ] {
            assert!(
                matches!(
                    bridge.push_shared_text(invalid),
                    Err(BridgeError::SharedText(SharedTextError::InvalidUrl(_)))
                ),
                "{invalid:?} must fail closed"
            );
        }
        assert!(bridge.is_empty());
        let snapshot = bridge.snapshot();
        assert_eq!(snapshot.accepted_events, 1);
        assert_eq!(snapshot.rejected_events, 9);
    }

    #[test]
    fn shared_text_queue_is_bounded_fifo_and_rejects_overflow() {
        let bridge = JniBridge::new();
        for index in 0..MAX_PENDING_BRIDGE_EVENTS {
            let text = format!("https://example.invalid/novel/{index}");
            assert_eq!(bridge.push_shared_text(&text), Ok(text));
        }
        assert_eq!(
            bridge.push_shared_text("https://example.invalid/novel/overflow"),
            Err(BridgeError::QueueFull {
                limit: MAX_PENDING_BRIDGE_EVENTS
            })
        );
        let events = bridge.drain_events();
        assert_eq!(events.len(), MAX_PENDING_BRIDGE_EVENTS);
        for (index, event) in events.iter().enumerate() {
            assert_eq!(
                event,
                &BridgeEvent::SharedText(format!("https://example.invalid/novel/{index}"))
            );
        }
        let snapshot = bridge.snapshot();
        assert_eq!(snapshot.accepted_events, MAX_PENDING_BRIDGE_EVENTS as u64);
        assert_eq!(snapshot.rejected_events, 1);
    }

    #[test]
    fn tts_status_is_validated_and_enqueued_in_fifo_order() {
        let bridge = JniBridge::new();
        let valid = [
            (TtsPlaybackStatus::IDLE_CODE, TtsPlaybackStatus::Idle),
            (TtsPlaybackStatus::PLAYING_CODE, TtsPlaybackStatus::Playing),
            (TtsPlaybackStatus::PAUSED_CODE, TtsPlaybackStatus::Paused),
        ];
        for (code, status) in valid {
            assert_eq!(bridge.push_tts_status(code), Ok(status));
            assert_eq!(bridge.snapshot().tts_status, status);
        }
        for invalid in [-1, 3, i32::MIN, i32::MAX] {
            assert_eq!(
                bridge.push_tts_status(invalid),
                Err(BridgeError::InvalidTtsStatus(invalid))
            );
        }
        assert_eq!(
            bridge.drain_events(),
            vec![
                BridgeEvent::TtsStatus(TtsPlaybackStatus::Idle),
                BridgeEvent::TtsStatus(TtsPlaybackStatus::Playing),
                BridgeEvent::TtsStatus(TtsPlaybackStatus::Paused),
            ]
        );
        let snapshot = bridge.snapshot();
        assert_eq!(snapshot.accepted_events, 3);
        assert_eq!(snapshot.rejected_events, 4);
    }

    #[test]
    fn tts_status_queue_is_bounded_fail_closed() {
        let bridge = JniBridge::new();
        for index in 0..MAX_PENDING_BRIDGE_EVENTS {
            let code = [0, 1, 2][index % 3];
            assert!(bridge.push_tts_status(code).is_ok());
        }
        assert_eq!(
            bridge.push_tts_status(TtsPlaybackStatus::IDLE_CODE),
            Err(BridgeError::QueueFull {
                limit: MAX_PENDING_BRIDGE_EVENTS
            })
        );
        assert_eq!(bridge.len(), MAX_PENDING_BRIDGE_EVENTS);
        assert_eq!(bridge.snapshot().rejected_events, 1);
    }
}
