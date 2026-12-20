//! Bookmark, reading-history, and TTS view-model actions and snapshots.

use crate::bookmarks::Bookmark;
use crate::state::Screen;
use crate::tts::{TtsCommand, TtsPlaybackStatus, TtsSettings};
use crate::ui::view_model::{AppViewModel, UiAction, UiEffect, UiError};
use openrustbooks_core::{CoreError, DocumentId};

pub const ADD_BOOKMARK_LABEL: &str = "しおりを追加";
pub const REMOVE_BOOKMARK_LABEL: &str = "削除";
pub const JUMP_BOOKMARK_LABEL: &str = "移動";
pub const TTS_SPEAK_LABEL: &str = "読み上げ";
pub const TTS_PAUSE_LABEL: &str = "一時停止";
pub const TTS_STOP_LABEL: &str = "停止";

/// TTS settings and playback state consumed by the reader view.
#[derive(Debug, Clone, PartialEq)]
pub struct TtsView {
    pub rate: f32,
    pub pitch: f32,
    pub auto_next_chapter: bool,
    pub playback: TtsPlaybackStatus,
    pub playback_label: &'static str,
    pub speak_label: &'static str,
    pub pause_label: &'static str,
    pub stop_label: &'static str,
}

impl TtsView {
    fn from_state(settings: &TtsSettings, playback: TtsPlaybackStatus) -> Self {
        Self {
            rate: settings.rate,
            pitch: settings.pitch,
            auto_next_chapter: settings.auto_next_chapter,
            playback,
            playback_label: playback.label(),
            speak_label: TTS_SPEAK_LABEL,
            pause_label: TTS_PAUSE_LABEL,
            stop_label: TTS_STOP_LABEL,
        }
    }
}

impl AppViewModel {
    pub(crate) fn sync_tts_settings_from_state(&mut self) {
        self.tts.update_settings(self.state.tts_settings().clone());
    }

    pub(crate) fn tts_view(&self) -> TtsView {
        let settings = self.tts.settings();
        TtsView::from_state(settings, self.tts.playback())
    }

    pub fn bookmarks(&self) -> &[Bookmark] {
        self.state.bookmarks()
    }

    pub fn reading_history(&self) -> &[String] {
        self.state.reading_history()
    }

    pub fn tts_settings(&self) -> &TtsSettings {
        self.state.tts_settings()
    }

    pub fn tts_playback(&self) -> TtsPlaybackStatus {
        self.tts.playback()
    }

    pub(crate) fn apply_bookmark_tts_action(
        &mut self,
        action: UiAction,
    ) -> Result<Vec<UiEffect>, UiError> {
        match action {
            UiAction::AddBookmark {
                book_id,
                chapter_index,
                label,
            } => {
                let id = Self::bookmark_document_id(&book_id)?;
                let bookmark = self.state.add_bookmark(&id, chapter_index, &label)?;
                self.status_message = Some(format!("しおりを追加しました: {}", bookmark.label));
                Ok(Vec::new())
            }
            UiAction::RemoveBookmark {
                book_id,
                chapter_index,
            } => {
                let id = Self::bookmark_document_id(&book_id)?;
                self.state.remove_bookmark(&id, chapter_index)?;
                self.status_message = Some("しおりを削除しました".to_string());
                Ok(Vec::new())
            }
            UiAction::JumpToBookmark {
                book_id,
                chapter_index,
            } => {
                let id = Self::bookmark_document_id(&book_id)?;
                self.state.jump_to_bookmark(&id, chapter_index)?;
                self.status_message = Some("しおりへ移動しました".to_string());
                Ok(Vec::new())
            }
            UiAction::UpdateTtsSettings {
                rate,
                pitch,
                auto_next_chapter,
            } => {
                let settings = self
                    .state
                    .set_tts_settings(rate, pitch, auto_next_chapter)?;
                self.tts.update_settings(settings.clone());
                self.status_message = Some(format!(
                    "TTS 設定を更新しました (速度 {:.2}, ピッチ {:.2})",
                    settings.rate, settings.pitch
                ));
                Ok(Vec::new())
            }
            UiAction::SaveTtsSettings => {
                self.state.save_persistence().map_err(CoreError::from)?;
                self.sync_tts_settings_from_state();
                self.status_message = Some("TTS 設定を保存しました".to_string());
                Ok(Vec::new())
            }
            UiAction::TtsSpeak => self.tts_speak(),
            UiAction::TtsPause => {
                self.tts
                    .handle_command(TtsCommand::Pause)
                    .map_err(|error| UiError::State(error.to_string()))?;
                self.status_message = Some("読み上げを一時停止しました".to_string());
                Ok(vec![UiEffect::PauseTts])
            }
            UiAction::TtsStop => {
                self.tts
                    .handle_command(TtsCommand::Stop)
                    .map_err(|error| UiError::State(error.to_string()))?;
                self.status_message = Some("読み上げを停止しました".to_string());
                Ok(vec![UiEffect::StopTts])
            }
            UiAction::SyncTtsStatus(status) => {
                self.tts.sync_playback(status);
                Ok(Vec::new())
            }
            other => Err(UiError::State(format!(
                "TTS/しおり操作ではありません: {other:?}"
            ))),
        }
    }

    fn bookmark_document_id(book_id: &str) -> Result<DocumentId, UiError> {
        if book_id.trim().is_empty() {
            return Err(UiError::EmptyBookId);
        }
        Ok(DocumentId::from_string(book_id.to_string()))
    }

    fn tts_speak(&mut self) -> Result<Vec<UiEffect>, UiError> {
        if self.state.screen() != Screen::Reader {
            return Err(UiError::State("リーダーが開かれていません".to_string()));
        }
        let (text, settings) = {
            let reader = self
                .state
                .reader()
                .ok_or_else(|| UiError::State("リーダーが開かれていません".to_string()))?;
            (
                reader.current_text().to_string(),
                self.state.tts_settings().clone(),
            )
        };
        let command = self.tts.handle_command(TtsCommand::Speak {
            text,
            rate: settings.rate,
            pitch: settings.pitch,
        });
        let sanitized = command.map_err(|error| UiError::State(error.to_string()))?;
        let TtsCommand::Speak { text, rate, pitch } = sanitized else {
            return Err(UiError::State("不正な TTS コマンドです".to_string()));
        };
        self.status_message = Some("読み上げを開始しました".to_string());
        Ok(vec![UiEffect::SpeakTts { text, rate, pitch }])
    }
}
