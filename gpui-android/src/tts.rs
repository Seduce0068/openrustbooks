//! Host-testable TTS controller and playback state transitions.
//!
//! This module stays free of JNI and Android types so the clamping and state
//! machine can be verified on every host target. Values pushed by the platform
//! are validated fail-closed before reaching [`TtsState`].

use serde::{Deserialize, Serialize};
use std::fmt;

pub const MIN_TTS_RATE: f32 = 0.5;
pub const MAX_TTS_RATE: f32 = 2.0;
pub const DEFAULT_TTS_RATE: f32 = 1.0;
pub const MIN_TTS_PITCH: f32 = 0.5;
pub const MAX_TTS_PITCH: f32 = 2.0;
pub const DEFAULT_TTS_PITCH: f32 = 1.0;
pub const MAX_TTS_TEXT_CHARS: usize = 4096;

/// Clamp a speech-rate request, mapping non-finite values to the default.
pub fn clamp_tts_rate(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(MIN_TTS_RATE, MAX_TTS_RATE)
    } else {
        DEFAULT_TTS_RATE
    }
}

/// Clamp a pitch request, mapping non-finite values to the default.
pub fn clamp_tts_pitch(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(MIN_TTS_PITCH, MAX_TTS_PITCH)
    } else {
        DEFAULT_TTS_PITCH
    }
}

/// Persisted TTS preferences.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TtsSettings {
    pub rate: f32,
    pub pitch: f32,
    pub auto_next_chapter: bool,
}

impl Default for TtsSettings {
    fn default() -> Self {
        Self {
            rate: DEFAULT_TTS_RATE,
            pitch: DEFAULT_TTS_PITCH,
            auto_next_chapter: false,
        }
    }
}

impl TtsSettings {
    /// Clamp rate and pitch so hostile persisted values cannot escape bounds.
    pub fn sanitized(mut self) -> Self {
        self.rate = clamp_tts_rate(self.rate);
        self.pitch = clamp_tts_pitch(self.pitch);
        self
    }
}

/// Playback state exposed in snapshots and mirrored by Android callbacks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TtsPlaybackStatus {
    #[default]
    Idle,
    Playing,
    Paused,
}

impl TtsPlaybackStatus {
    pub const IDLE_CODE: i32 = 0;
    pub const PLAYING_CODE: i32 = 1;
    pub const PAUSED_CODE: i32 = 2;

    pub fn code(self) -> i32 {
        match self {
            Self::Idle => Self::IDLE_CODE,
            Self::Playing => Self::PLAYING_CODE,
            Self::Paused => Self::PAUSED_CODE,
        }
    }

    pub fn from_code(code: i32) -> Option<Self> {
        match code {
            Self::IDLE_CODE => Some(Self::Idle),
            Self::PLAYING_CODE => Some(Self::Playing),
            Self::PAUSED_CODE => Some(Self::Paused),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Idle => "停止中",
            Self::Playing => "再生中",
            Self::Paused => "一時停止",
        }
    }
}

/// Command emitted by the UI toward the platform TTS engine.
#[derive(Debug, Clone, PartialEq)]
pub enum TtsCommand {
    Speak { text: String, rate: f32, pitch: f32 },
    Pause,
    Stop,
}

/// Fail-closed TTS controller error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TtsError {
    EmptyText,
    TextTooLong { chars: usize, limit: usize },
    NoActivePlayback,
}

impl fmt::Display for TtsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyText => write!(f, "TTS text is empty"),
            Self::TextTooLong { chars, limit } => {
                write!(f, "TTS text is too long ({chars} chars, limit: {limit})")
            }
            Self::NoActivePlayback => write!(f, "no active TTS playback to pause"),
        }
    }
}

impl std::error::Error for TtsError {}

/// Pure Rust TTS state machine driving Idle / Playing / Paused transitions.
#[derive(Debug, Clone, PartialEq)]
pub struct TtsState {
    settings: TtsSettings,
    playback: TtsPlaybackStatus,
}

impl Default for TtsState {
    fn default() -> Self {
        Self::new(TtsSettings::default())
    }
}

impl TtsState {
    pub fn new(settings: TtsSettings) -> Self {
        Self {
            settings: settings.sanitized(),
            playback: TtsPlaybackStatus::Idle,
        }
    }

    pub fn settings(&self) -> &TtsSettings {
        &self.settings
    }

    pub fn playback(&self) -> TtsPlaybackStatus {
        self.playback
    }

    pub fn update_settings(&mut self, settings: TtsSettings) {
        self.settings = settings.sanitized();
    }

    /// Mirror a player state reported by the Android `TextToSpeech` callback.
    pub fn sync_playback(&mut self, status: TtsPlaybackStatus) {
        self.playback = status;
    }

    /// Validate and apply one command, returning the sanitized command to send.
    pub fn handle_command(&mut self, command: TtsCommand) -> Result<TtsCommand, TtsError> {
        match command {
            TtsCommand::Speak { text, rate, pitch } => {
                let text = text.trim();
                if text.is_empty() {
                    return Err(TtsError::EmptyText);
                }
                let chars = text.chars().count();
                if chars > MAX_TTS_TEXT_CHARS {
                    return Err(TtsError::TextTooLong {
                        chars,
                        limit: MAX_TTS_TEXT_CHARS,
                    });
                }
                let sanitized = TtsCommand::Speak {
                    text: text.to_string(),
                    rate: clamp_tts_rate(rate),
                    pitch: clamp_tts_pitch(pitch),
                };
                self.playback = TtsPlaybackStatus::Playing;
                Ok(sanitized)
            }
            TtsCommand::Pause => {
                if self.playback == TtsPlaybackStatus::Idle {
                    return Err(TtsError::NoActivePlayback);
                }
                self.playback = TtsPlaybackStatus::Paused;
                Ok(TtsCommand::Pause)
            }
            TtsCommand::Stop => {
                self.playback = TtsPlaybackStatus::Idle;
                Ok(TtsCommand::Stop)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_and_pitch_clamp_fail_closed() {
        assert_eq!(clamp_tts_rate(0.1), MIN_TTS_RATE);
        assert_eq!(clamp_tts_rate(0.5), MIN_TTS_RATE);
        assert_eq!(clamp_tts_rate(1.25), 1.25);
        assert_eq!(clamp_tts_rate(9.0), MAX_TTS_RATE);
        assert_eq!(clamp_tts_rate(f32::NAN), DEFAULT_TTS_RATE);
        assert_eq!(clamp_tts_rate(f32::INFINITY), DEFAULT_TTS_RATE);
        assert_eq!(clamp_tts_rate(f32::NEG_INFINITY), DEFAULT_TTS_RATE);

        assert_eq!(clamp_tts_pitch(0.1), MIN_TTS_PITCH);
        assert_eq!(clamp_tts_pitch(1.75), 1.75);
        assert_eq!(clamp_tts_pitch(9.0), MAX_TTS_PITCH);
        assert_eq!(clamp_tts_pitch(f32::NAN), DEFAULT_TTS_PITCH);

        let settings = TtsSettings {
            rate: 100.0,
            pitch: -4.0,
            auto_next_chapter: true,
        }
        .sanitized();
        assert_eq!(settings.rate, MAX_TTS_RATE);
        assert_eq!(settings.pitch, MIN_TTS_PITCH);
        assert!(settings.auto_next_chapter);
    }

    #[test]
    fn speak_validates_text_length_and_sanitizes_parameters() {
        let mut state = TtsState::default();
        let command = state
            .handle_command(TtsCommand::Speak {
                text: "  合成テキスト  ".to_string(),
                rate: 3.0,
                pitch: 0.1,
            })
            .expect("valid speak");
        assert_eq!(
            command,
            TtsCommand::Speak {
                text: "合成テキスト".to_string(),
                rate: MAX_TTS_RATE,
                pitch: MIN_TTS_PITCH,
            }
        );
        assert_eq!(state.playback(), TtsPlaybackStatus::Playing);

        let mut empty = TtsState::default();
        assert_eq!(
            empty.handle_command(TtsCommand::Speak {
                text: "   ".to_string(),
                rate: 1.0,
                pitch: 1.0,
            }),
            Err(TtsError::EmptyText)
        );
        assert_eq!(empty.playback(), TtsPlaybackStatus::Idle);

        let exact = "あ".repeat(MAX_TTS_TEXT_CHARS);
        assert!(
            state
                .handle_command(TtsCommand::Speak {
                    text: exact.clone(),
                    rate: 1.0,
                    pitch: 1.0,
                })
                .is_ok()
        );
        let too_long = "あ".repeat(MAX_TTS_TEXT_CHARS + 1);
        assert_eq!(
            state.handle_command(TtsCommand::Speak {
                text: too_long,
                rate: 1.0,
                pitch: 1.0,
            }),
            Err(TtsError::TextTooLong {
                chars: MAX_TTS_TEXT_CHARS + 1,
                limit: MAX_TTS_TEXT_CHARS,
            })
        );
    }

    #[test]
    fn speak_pause_stop_transitions_are_fail_closed() {
        let mut state = TtsState::default();
        assert_eq!(
            state.handle_command(TtsCommand::Pause),
            Err(TtsError::NoActivePlayback)
        );
        assert_eq!(state.handle_command(TtsCommand::Stop), Ok(TtsCommand::Stop));
        assert_eq!(state.playback(), TtsPlaybackStatus::Idle);

        let speak = TtsCommand::Speak {
            text: "合成本文".to_string(),
            rate: 1.0,
            pitch: 1.0,
        };
        assert!(state.handle_command(speak.clone()).is_ok());
        assert_eq!(state.playback(), TtsPlaybackStatus::Playing);

        assert_eq!(
            state.handle_command(TtsCommand::Pause),
            Ok(TtsCommand::Pause)
        );
        assert_eq!(state.playback(), TtsPlaybackStatus::Paused);
        assert_eq!(
            state.handle_command(TtsCommand::Pause),
            Ok(TtsCommand::Pause)
        );
        assert!(state.handle_command(speak.clone()).is_ok());
        assert_eq!(state.playback(), TtsPlaybackStatus::Playing);
        assert_eq!(state.handle_command(TtsCommand::Stop), Ok(TtsCommand::Stop));
        assert_eq!(state.playback(), TtsPlaybackStatus::Idle);
    }

    #[test]
    fn playback_status_codes_round_trip_and_reject_invalid_values() {
        for status in [
            TtsPlaybackStatus::Idle,
            TtsPlaybackStatus::Playing,
            TtsPlaybackStatus::Paused,
        ] {
            assert_eq!(TtsPlaybackStatus::from_code(status.code()), Some(status));
            assert!(!status.label().is_empty());
        }
        for invalid in [-1, 3, i32::MIN, i32::MAX] {
            assert_eq!(TtsPlaybackStatus::from_code(invalid), None);
        }
    }
}
