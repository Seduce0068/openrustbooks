//! UI-independent GPUI Android view model and action dispatcher.
//!
//! Host tests drive the same actions and snapshots the Android GPUI root view
//! consumes, without requiring Android SDK/NDK or `gpui-pre`.

use crate::bookmarks::Bookmark;
use crate::mobile::insets::{InsetsError, RawWindowInsets, ViewportSize, WindowInsets};
use crate::mobile::saf::{
    SafDocumentSelection, SafError, ValidatedSafDocument, validate_saf_byte_len,
    validate_saf_selection,
};
use crate::persistence::{PersistedState, Theme};
use crate::state::{AppState, Screen};
use crate::tts::{TtsPlaybackStatus, TtsState};
use crate::ui::bookmark_tts::TtsView;
use crate::ui::bookshelf_view::{BookshelfView, WebNovelView};
use crate::ui::reader_view::ReaderView;
use crate::web_novel::{
    LocalHtmlNovelSource, NovelUrlError, WebNovelSession, WebNovelSessionError,
    resolve_public_novel_url, web_novel_document_id,
};
use openrustbooks_core::{CoreError, DocumentId};
use std::fmt;
use std::path::PathBuf;

/// Actions emitted by the bookshelf, reader, and search bar controls.
#[derive(Debug, Clone, PartialEq)]
pub enum UiAction {
    ImportEpub {
        id: String,
        bytes: Vec<u8>,
    },
    ImportSafEpub {
        uri: String,
        display_name: String,
        size_bytes: Option<u64>,
        bytes: Vec<u8>,
    },
    RequestSafImport,
    OpenBook {
        id: String,
    },
    ReturnToBookshelf,
    NextChapter,
    PreviousChapter,
    JumpToChapter(usize),
    SetTheme(Theme),
    CycleTheme,
    IncreaseFontSize,
    DecreaseFontSize,
    SetSearchQuery(String),
    SearchCurrentChapter,
    SearchAllChapters,
    NextSearchHit,
    PreviousSearchHit,
    ClearSearch,
    FocusSearch,
    BlurSearch,
    SetWebNovelUrlInput(String),
    RegisterWebNovel {
        url: String,
    },
    RegisterWebNovelFromInput,
    UpdateWebNovel {
        url: String,
    },
    UpdateWebNovelFromInput,
    ReceiveSharedText {
        text: String,
    },
    AddBookmark {
        book_id: String,
        chapter_index: usize,
        label: String,
    },
    RemoveBookmark {
        book_id: String,
        chapter_index: usize,
    },
    JumpToBookmark {
        book_id: String,
        chapter_index: usize,
    },
    UpdateTtsSettings {
        rate: f32,
        pitch: f32,
        auto_next_chapter: bool,
    },
    SaveTtsSettings,
    TtsSpeak,
    TtsPause,
    TtsStop,
    SyncTtsStatus(TtsPlaybackStatus),
}

/// Side effects the Android host executes after a successful dispatch.
#[derive(Debug, Clone, PartialEq)]
pub enum UiEffect {
    OpenEpubPicker,
    ShowSoftInput,
    HideSoftInput,
    SpeakTts { text: String, rate: f32, pitch: f32 },
    PauseTts,
    StopTts,
}

/// Fail-closed view model error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiError {
    EmptyBookId,
    State(String),
    Saf(SafError),
    Insets(InsetsError),
    InvalidImeHeight(i32),
    WebNovelUrl(NovelUrlError),
    WebNovel(WebNovelSessionError),
}

impl fmt::Display for UiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyBookId => write!(f, "book id is empty"),
            Self::State(message) => write!(f, "{message}"),
            Self::Saf(error) => write!(f, "{error}"),
            Self::Insets(error) => write!(f, "{error}"),
            Self::InvalidImeHeight(value) => write!(f, "negative IME height: {value}"),
            Self::WebNovelUrl(error) => write!(f, "{error}"),
            Self::WebNovel(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for UiError {}

impl From<CoreError> for UiError {
    fn from(error: CoreError) -> Self {
        Self::State(error.to_string())
    }
}

impl From<SafError> for UiError {
    fn from(error: SafError) -> Self {
        Self::Saf(error)
    }
}

impl From<InsetsError> for UiError {
    fn from(error: InsetsError) -> Self {
        Self::Insets(error)
    }
}

impl From<NovelUrlError> for UiError {
    fn from(error: NovelUrlError) -> Self {
        Self::WebNovelUrl(error)
    }
}

impl From<WebNovelSessionError> for UiError {
    fn from(error: WebNovelSessionError) -> Self {
        Self::WebNovel(error)
    }
}

/// Validated safe-area state and root padding for the GPUI root view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SafeAreaView {
    pub insets: WindowInsets,
    pub ime_bottom: u32,
    pub root_top: u32,
    pub root_bottom: u32,
    pub root_left: u32,
    pub root_right: u32,
    pub keyboard_visible: bool,
    pub viewport: Option<ViewportSize>,
    pub content_size: Option<ViewportSize>,
}

impl SafeAreaView {
    fn new(insets: WindowInsets, ime_bottom: u32, viewport: Option<ViewportSize>) -> Self {
        let content_size = viewport.and_then(|size| insets.content_size(size).ok());
        Self {
            insets,
            ime_bottom,
            root_top: insets.top,
            root_bottom: insets.bottom.max(ime_bottom),
            root_left: insets.left,
            root_right: insets.right,
            keyboard_visible: ime_bottom > 0,
            viewport,
            content_size,
        }
    }
}

/// Complete UI snapshot consumed by bookshelf/reader rendering.
#[derive(Debug, Clone, PartialEq)]
pub struct UiSnapshot {
    pub screen: Screen,
    pub bookshelf: BookshelfView,
    pub reader: Option<ReaderView>,
    pub safe_area: SafeAreaView,
    pub search_query: String,
    pub status_message: Option<String>,
    pub error_message: Option<String>,
    pub saf_document: Option<ValidatedSafDocument>,
    pub persisted_state: PersistedState,
    pub bookmarks: Vec<Bookmark>,
    pub reading_history: Vec<String>,
    pub tts: TtsView,
}

/// Host-testable view model driving the existing `AppState` and Android models.
pub struct AppViewModel {
    pub(crate) state: AppState,
    insets: WindowInsets,
    ime_bottom: u32,
    viewport: Option<ViewportSize>,
    search_query: String,
    pub(crate) status_message: Option<String>,
    error_message: Option<String>,
    saf_document: Option<ValidatedSafDocument>,
    web_novel_session: WebNovelSession<LocalHtmlNovelSource>,
    web_novel_input: String,
    web_novel_last_shared_url: Option<String>,
    web_novel_last_registered_id: Option<String>,
    web_novel_last_updated_id: Option<String>,
    pub(crate) tts: TtsState,
}

impl Default for AppViewModel {
    fn default() -> Self {
        Self::new()
    }
}

impl AppViewModel {
    pub fn new() -> Self {
        Self {
            state: AppState::new(),
            insets: WindowInsets::ZERO,
            ime_bottom: 0,
            viewport: None,
            search_query: String::new(),
            status_message: None,
            error_message: None,
            saf_document: None,
            web_novel_session: WebNovelSession::new(LocalHtmlNovelSource::new()),
            web_novel_input: String::new(),
            web_novel_last_shared_url: None,
            web_novel_last_registered_id: None,
            web_novel_last_updated_id: None,
            tts: TtsState::default(),
        }
    }

    pub fn with_local_novel_pages<I>(pages: I) -> Result<Self, NovelUrlError>
    where
        I: IntoIterator<Item = (String, String)>,
    {
        let mut model = Self::new();
        for (url, html) in pages {
            model.add_local_novel_page(&url, html)?;
        }
        Ok(model)
    }

    pub fn add_local_novel_page(
        &mut self,
        url: &str,
        html: impl Into<String>,
    ) -> Result<(), NovelUrlError> {
        self.web_novel_session.source_mut().insert(url, html)
    }

    pub fn with_persistence_path(path: impl Into<PathBuf>) -> Self {
        let mut model = Self::new();
        model.enable_persistence(path.into());
        model
    }

    pub fn enable_persistence(&mut self, path: PathBuf) {
        self.state.enable_persistence(path);
        self.sync_tts_settings_from_state();
    }

    pub fn state(&self) -> &AppState {
        &self.state
    }

    pub fn screen(&self) -> Screen {
        self.state.screen()
    }

    pub fn set_window_insets(&mut self, insets: WindowInsets, ime_bottom: u32) {
        self.insets = insets;
        self.ime_bottom = ime_bottom;
    }

    /// Validate raw JNI insets fail-closed before updating the safe area.
    pub fn apply_raw_insets(
        &mut self,
        raw: RawWindowInsets,
        ime_bottom: i32,
    ) -> Result<WindowInsets, UiError> {
        let insets = WindowInsets::from_raw(raw)?;
        let ime_bottom =
            u32::try_from(ime_bottom).map_err(|_| UiError::InvalidImeHeight(ime_bottom))?;
        self.set_window_insets(insets, ime_bottom);
        Ok(insets)
    }

    pub fn set_ime_height(&mut self, ime_bottom: u32) {
        self.ime_bottom = ime_bottom;
    }

    pub fn set_viewport(&mut self, viewport: Option<ViewportSize>) {
        self.viewport = viewport;
    }

    pub fn safe_area(&self) -> SafeAreaView {
        SafeAreaView::new(self.insets, self.ime_bottom, self.viewport)
    }

    pub fn content_size(&self, viewport: ViewportSize) -> Result<ViewportSize, UiError> {
        self.insets.content_size(viewport).map_err(UiError::Insets)
    }

    pub fn search_query(&self) -> &str {
        &self.search_query
    }

    pub fn status_message(&self) -> Option<&str> {
        self.status_message.as_deref()
    }

    pub fn error_message(&self) -> Option<&str> {
        self.error_message.as_deref()
    }

    pub fn persisted_state(&self) -> PersistedState {
        self.state.persisted_state()
    }

    pub fn web_novel_input(&self) -> &str {
        &self.web_novel_input
    }

    pub fn record_saf_selection(&mut self, document: ValidatedSafDocument) {
        self.error_message = None;
        self.status_message = Some(format!("EPUB を選択しました: {}", document.display_name));
        self.saf_document = Some(document);
    }

    /// Validate a SAF selection and reported payload size before any import.
    pub fn validate_saf_import(
        selection: &SafDocumentSelection,
        actual_byte_len: u64,
    ) -> Result<ValidatedSafDocument, UiError> {
        let validated = validate_saf_selection(selection)?;
        validate_saf_byte_len(actual_byte_len)?;
        Ok(validated)
    }

    pub fn import_saf_epub(
        &mut self,
        uri: String,
        display_name: String,
        size_bytes: Option<u64>,
        bytes: Vec<u8>,
    ) -> Result<String, UiError> {
        let id = format!("saf:{uri}");
        self.dispatch(UiAction::ImportSafEpub {
            uri,
            display_name,
            size_bytes,
            bytes,
        })?;
        Ok(id)
    }

    pub fn dispatch(&mut self, action: UiAction) -> Result<Vec<UiEffect>, UiError> {
        self.error_message = None;
        self.status_message = None;
        match self.apply_action(action) {
            Ok(effects) => Ok(effects),
            Err(error) => {
                self.error_message = Some(error.to_string());
                Err(error)
            }
        }
    }

    pub fn snapshot(&self) -> UiSnapshot {
        let reader = self.state.reader().map(|reader| {
            ReaderView::from_reader(reader, &self.search_query, self.state.settings())
        });
        UiSnapshot {
            screen: self.state.screen(),
            bookshelf: BookshelfView::from_shelf_with_web_novel(
                self.state.shelf(),
                WebNovelView {
                    url_input: self.web_novel_input.clone(),
                    last_shared_url: self.web_novel_last_shared_url.clone(),
                    last_registered_id: self.web_novel_last_registered_id.clone(),
                    last_updated_id: self.web_novel_last_updated_id.clone(),
                    ..WebNovelView::default()
                },
            ),
            reader,
            safe_area: self.safe_area(),
            search_query: self.search_query.clone(),
            status_message: self.status_message.clone(),
            error_message: self.error_message.clone(),
            saf_document: self.saf_document.clone(),
            persisted_state: self.state.persisted_state(),
            bookmarks: self.state.bookmarks().to_vec(),
            reading_history: self.state.reading_history().to_vec(),
            tts: self.tts_view(),
        }
    }

    fn apply_action(&mut self, action: UiAction) -> Result<Vec<UiEffect>, UiError> {
        match action {
            UiAction::ImportEpub { id, bytes } => {
                if id.trim().is_empty() {
                    return Err(UiError::EmptyBookId);
                }
                self.state
                    .import_epub(DocumentId::from_string(id), &bytes)?;
                self.status_message = Some("EPUB を本棚に追加しました".to_string());
                Ok(Vec::new())
            }
            UiAction::ImportSafEpub {
                uri,
                display_name,
                size_bytes,
                bytes,
            } => {
                let selection = SafDocumentSelection {
                    uri,
                    display_name,
                    size_bytes,
                };
                let validated = Self::validate_saf_import(&selection, bytes.len() as u64)?;
                let id = format!("saf:{}", validated.uri);
                self.state
                    .import_epub(DocumentId::from_string(id), &bytes)?;
                self.status_message =
                    Some(format!("EPUB を取り込みました: {}", validated.display_name));
                self.saf_document = Some(validated);
                Ok(Vec::new())
            }
            UiAction::RequestSafImport => {
                self.status_message = Some("EPUB ファイルを選択してください".to_string());
                Ok(vec![UiEffect::OpenEpubPicker])
            }
            UiAction::OpenBook { id } => {
                if id.trim().is_empty() {
                    return Err(UiError::EmptyBookId);
                }
                self.state.open_book(&DocumentId::from_string(id))?;
                self.search_query.clear();
                Ok(Vec::new())
            }
            UiAction::ReturnToBookshelf => {
                self.state.return_to_bookshelf()?;
                self.search_query.clear();
                self.status_message = Some("本棚へ戻りました".to_string());
                Ok(Vec::new())
            }
            UiAction::NextChapter => {
                let moved = self.state.next_chapter()?;
                if !moved {
                    self.status_message = Some("最終章です".to_string());
                }
                Ok(Vec::new())
            }
            UiAction::PreviousChapter => {
                let moved = self.state.previous_chapter()?;
                if !moved {
                    self.status_message = Some("最初の章です".to_string());
                }
                Ok(Vec::new())
            }
            UiAction::JumpToChapter(index) => {
                self.state.jump_to_chapter(index)?;
                Ok(Vec::new())
            }
            UiAction::SetTheme(theme) => {
                self.state.set_theme(theme)?;
                Ok(Vec::new())
            }
            UiAction::CycleTheme => {
                self.state.cycle_theme()?;
                Ok(Vec::new())
            }
            UiAction::IncreaseFontSize => {
                self.state.increase_font_size()?;
                Ok(Vec::new())
            }
            UiAction::DecreaseFontSize => {
                self.state.decrease_font_size()?;
                Ok(Vec::new())
            }
            UiAction::SetSearchQuery(query) => {
                self.search_query = query;
                Ok(Vec::new())
            }
            UiAction::SearchCurrentChapter => {
                let count = self.state.search_current_chapter(&self.search_query)?;
                self.status_message = Some(format!("現在章の検索結果: {count} 件"));
                Ok(Vec::new())
            }
            UiAction::SearchAllChapters => {
                let count = self.state.search_all_chapters(&self.search_query)?;
                self.status_message = Some(format!("全章の検索結果: {count} 件"));
                Ok(Vec::new())
            }
            UiAction::NextSearchHit => {
                let hit = self.state.next_search_hit()?;
                self.status_message = Some(if hit.is_some() {
                    "次の検索ヒットへ移動しました".to_string()
                } else {
                    "検索結果はありません".to_string()
                });
                Ok(Vec::new())
            }
            UiAction::PreviousSearchHit => {
                let hit = self.state.previous_search_hit()?;
                self.status_message = Some(if hit.is_some() {
                    "前の検索ヒットへ移動しました".to_string()
                } else {
                    "検索結果はありません".to_string()
                });
                Ok(Vec::new())
            }
            UiAction::ClearSearch => {
                self.search_query.clear();
                self.state.search_current_chapter("")?;
                Ok(Vec::new())
            }
            UiAction::FocusSearch => Ok(vec![UiEffect::ShowSoftInput]),
            UiAction::BlurSearch => Ok(vec![UiEffect::HideSoftInput]),
            UiAction::SetWebNovelUrlInput(input) => {
                self.web_novel_input = input;
                Ok(Vec::new())
            }
            UiAction::RegisterWebNovel { url } => {
                let validated = resolve_public_novel_url(&url)?;
                self.web_novel_input = validated.clone();
                self.register_web_novel_url(&validated)?;
                Ok(Vec::new())
            }
            UiAction::RegisterWebNovelFromInput => {
                let raw = self.web_novel_input.clone();
                let validated = resolve_public_novel_url(&raw)?;
                self.web_novel_input = validated.clone();
                self.register_web_novel_url(&validated)?;
                Ok(Vec::new())
            }
            UiAction::UpdateWebNovel { url } => {
                let validated = resolve_public_novel_url(&url)?;
                self.web_novel_input = validated.clone();
                self.update_web_novel_url(&validated)?;
                Ok(Vec::new())
            }
            UiAction::UpdateWebNovelFromInput => {
                let raw = self.web_novel_input.clone();
                let validated = resolve_public_novel_url(&raw)?;
                self.web_novel_input = validated.clone();
                self.update_web_novel_url(&validated)?;
                Ok(Vec::new())
            }
            UiAction::ReceiveSharedText { text } => {
                let validated = resolve_public_novel_url(&text)?;
                self.web_novel_input = validated.clone();
                self.web_novel_last_shared_url = Some(validated.clone());
                let document_id = web_novel_document_id(&validated);
                if self.state.shelf().get(&document_id).is_some() {
                    self.update_web_novel_url(&validated)?;
                } else {
                    self.register_web_novel_url(&validated)?;
                }
                Ok(Vec::new())
            }
            other => self.apply_bookmark_tts_action(other),
        }
    }

    fn ensure_bookshelf_for_web_novel(&self) -> Result<(), UiError> {
        if self.state.screen() != Screen::Bookshelf {
            return Err(UiError::State(
                "本棚画面でのみ Web 小説を登録・更新できます".to_string(),
            ));
        }
        Ok(())
    }

    fn register_web_novel_url(&mut self, validated_url: &str) -> Result<String, UiError> {
        self.ensure_bookshelf_for_web_novel()?;
        let normalized = resolve_public_novel_url(validated_url)?;
        let document_id = web_novel_document_id(&normalized);
        if self.state.shelf().get(&document_id).is_some() {
            return Err(UiError::WebNovel(WebNovelSessionError::AlreadyRegistered(
                document_id.as_str().to_string(),
            )));
        }
        let fetched = self
            .web_novel_session
            .build_registration(&normalized)
            .map_err(UiError::WebNovel)?;
        self.state
            .import_epub(document_id.clone(), &fetched.epub_bytes)?;
        self.web_novel_last_registered_id = Some(document_id.as_str().to_string());
        self.status_message = Some(format!("Web 小説を登録しました: {}", fetched.title));
        Ok(document_id.as_str().to_string())
    }

    fn update_web_novel_url(&mut self, validated_url: &str) -> Result<String, UiError> {
        self.ensure_bookshelf_for_web_novel()?;
        let outcome = {
            let state = &mut self.state;
            let session = &mut self.web_novel_session;
            session
                .update_in_shelf(state.shelf_mut(), validated_url)
                .map_err(UiError::WebNovel)?
        };
        let document_id = outcome.document_id.as_str().to_string();
        self.web_novel_last_updated_id = Some(document_id.clone());
        self.status_message = Some(if outcome.fetched.has_updates {
            format!(
                "Web 小説を更新しました: {} 話追加",
                outcome.fetched.new_chapters_count
            )
        } else {
            "Web 小説に新しい話はありません".to_string()
        });
        Ok(document_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::persistence::{
        FONT_SIZES, LineHeight, MAX_FONT_SIZE_STEP, MIN_FONT_SIZE_STEP, STATE_FILE_NAME, Theme,
        WidthPreset, load_state_from_path,
    };
    use crate::test_support::{search_epub_bytes, three_chapter_epub_bytes};
    use std::sync::atomic::{AtomicUsize, Ordering};

    static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn temp_path(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "openrustbooks-gpui-android-view-model-{}-{}-{}",
            name,
            std::process::id(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).expect("temporary directory");
        dir.join(STATE_FILE_NAME)
    }

    fn import_and_open(model: &mut AppViewModel, id: &str, bytes: Vec<u8>) {
        model
            .dispatch(UiAction::ImportEpub {
                id: id.to_string(),
                bytes,
            })
            .expect("import");
        model
            .dispatch(UiAction::OpenBook { id: id.to_string() })
            .expect("open");
    }

    #[test]
    fn bookshelf_to_reader_chapter_theme_font_and_return_flow() {
        let mut model = AppViewModel::new();
        let empty = model.snapshot();
        assert_eq!(empty.screen, Screen::Bookshelf);
        assert!(empty.bookshelf.empty);
        assert!(empty.reader.is_none());

        let effects = model
            .dispatch(UiAction::RequestSafImport)
            .expect("saf request");
        assert_eq!(effects, vec![UiEffect::OpenEpubPicker]);
        assert!(model.status_message().is_some());

        model
            .dispatch(UiAction::ImportEpub {
                id: "flow-book".to_string(),
                bytes: three_chapter_epub_bytes(),
            })
            .expect("import");
        let shelf = model.snapshot();
        assert_eq!(shelf.bookshelf.total_books, 1);
        assert_eq!(shelf.bookshelf.books[0].title, "テスト本");
        assert_eq!(shelf.bookshelf.books[0].position_label, "1 / 3");
        assert_eq!(shelf.bookshelf.books[0].progress_percent, 0);

        model
            .dispatch(UiAction::OpenBook {
                id: "flow-book".to_string(),
            })
            .expect("open");
        let reader = model.snapshot();
        assert_eq!(reader.screen, Screen::Reader);
        let view = reader.reader.expect("reader snapshot");
        assert_eq!(view.chapter_title, "第一章");
        assert!(view.chapter_body.contains("第一章の本文"));
        assert_eq!(view.position_label, "1 / 3");
        assert!(view.can_go_next);
        assert!(!view.can_go_previous);
        assert_eq!(view.toc.len(), 3);

        model.dispatch(UiAction::NextChapter).expect("next");
        let view = model.snapshot().reader.expect("reader");
        assert_eq!(view.chapter_title, "第二章");
        assert_eq!(view.progress_percent, 50);
        assert_eq!(view.position_label, "2 / 3");

        model.dispatch(UiAction::PreviousChapter).expect("previous");
        assert_eq!(
            model.snapshot().reader.expect("reader").chapter_title,
            "第一章"
        );

        model.dispatch(UiAction::JumpToChapter(2)).expect("jump");
        let view = model.snapshot().reader.expect("reader");
        assert_eq!(view.chapter_title, "第三章");
        assert_eq!(view.progress_percent, 100);
        assert!(view.chapter_body.contains("第三章の本文"));
        assert!(!view.can_go_next);
        model.dispatch(UiAction::NextChapter).expect("no-op next");

        model
            .dispatch(UiAction::SetTheme(Theme::Light))
            .expect("light");
        assert_eq!(model.snapshot().reader.expect("reader").theme, Theme::Light);
        model.dispatch(UiAction::CycleTheme).expect("cycle");
        assert_eq!(model.snapshot().reader.expect("reader").theme, Theme::Sepia);
        model
            .dispatch(UiAction::SetTheme(Theme::Dark))
            .expect("dark");
        assert_eq!(model.snapshot().reader.expect("reader").theme, Theme::Dark);

        let before_font = model.snapshot().reader.expect("reader").font_size;
        model.dispatch(UiAction::IncreaseFontSize).expect("font up");
        let after_font = model.snapshot().reader.expect("reader").font_size;
        assert!(after_font > before_font);
        for _ in 0..12 {
            model.dispatch(UiAction::IncreaseFontSize).expect("font up");
        }
        assert_eq!(
            model.snapshot().reader.expect("reader").font_size_step,
            MAX_FONT_SIZE_STEP
        );
        for _ in 0..12 {
            model
                .dispatch(UiAction::DecreaseFontSize)
                .expect("font down");
        }
        let view = model.snapshot().reader.expect("reader");
        assert_eq!(view.font_size_step, MIN_FONT_SIZE_STEP);
        assert_eq!(view.font_size, FONT_SIZES[MIN_FONT_SIZE_STEP as usize]);
        model
            .dispatch(UiAction::SetTheme(Theme::Sepia))
            .expect("theme sepia");
        model
            .dispatch(UiAction::JumpToChapter(2))
            .expect("jump back to last");
        model.dispatch(UiAction::ReturnToBookshelf).expect("return");
        let shelf = model.snapshot();
        assert_eq!(shelf.screen, Screen::Bookshelf);
        assert!(shelf.reader.is_none());
        let book = &shelf.bookshelf.books[0];
        assert_eq!(book.chapter_index, 2);
        assert_eq!(book.progress_percent, 100);
        assert_eq!(book.position_label, "3 / 3");

        model
            .dispatch(UiAction::OpenBook {
                id: "flow-book".to_string(),
            })
            .expect("reopen");
        let view = model.snapshot().reader.expect("reader");
        assert_eq!(view.chapter_title, "第三章");
        assert_eq!(view.theme, Theme::Sepia);
    }

    #[test]
    fn search_bar_hits_navigation_and_clear_update_snapshot() {
        let mut model = AppViewModel::new();
        import_and_open(&mut model, "search-book", search_epub_bytes());

        assert!(matches!(
            model.dispatch(UiAction::FocusSearch),
            Ok(effects) if effects == vec![UiEffect::ShowSoftInput]
        ));
        assert!(matches!(
            model.dispatch(UiAction::BlurSearch),
            Ok(effects) if effects == vec![UiEffect::HideSoftInput]
        ));

        model
            .dispatch(UiAction::SetSearchQuery("ALPHA".to_string()))
            .expect("query");
        assert_eq!(model.search_query(), "ALPHA");
        assert_eq!(
            model.status_message(),
            None,
            "setting a query alone emits no status"
        );
        let effects = model
            .dispatch(UiAction::SearchAllChapters)
            .expect("search all");
        assert!(effects.is_empty());
        let view = model.snapshot().reader.expect("reader");
        assert_eq!(view.search_query, "ALPHA");
        assert_eq!(view.search_hit_count, 3);
        assert!(view.search_has_hits);
        assert_eq!(view.search_cursor, None);

        model.dispatch(UiAction::NextSearchHit).expect("next hit");
        let view = model.snapshot().reader.expect("reader");
        assert_eq!(view.search_cursor, Some(0));
        assert!(
            view.search_hit_snippet
                .as_deref()
                .is_some_and(|snippet| snippet.contains("Alpha"))
        );
        model.dispatch(UiAction::NextSearchHit).expect("second hit");
        model.dispatch(UiAction::NextSearchHit).expect("third hit");
        let view = model.snapshot().reader.expect("reader");
        assert_eq!(view.chapter_index, 1);
        assert_eq!(view.search_cursor, Some(2));
        assert_eq!(view.progress_percent, 100);

        model
            .dispatch(UiAction::PreviousSearchHit)
            .expect("previous hit");
        let view = model.snapshot().reader.expect("reader");
        assert_eq!(view.chapter_index, 0);
        assert_eq!(view.search_cursor, Some(1));

        model
            .dispatch(UiAction::JumpToChapter(1))
            .expect("chapter 2");
        model
            .dispatch(UiAction::SetSearchQuery("ärger".to_string()))
            .expect("query");
        model
            .dispatch(UiAction::SearchCurrentChapter)
            .expect("search current");
        let view = model.snapshot().reader.expect("reader");
        assert_eq!(view.search_hit_count, 2);
        assert_eq!(view.chapter_index, 1);

        model.dispatch(UiAction::ClearSearch).expect("clear");
        let view = model.snapshot().reader.expect("reader");
        assert_eq!(view.search_query, "");
        assert_eq!(view.search_hit_count, 0);
        assert!(!view.search_has_hits);
        assert_eq!(view.search_hit_snippet, None);
    }

    #[test]
    fn saf_import_validates_fail_closed_through_action() {
        let mut model = AppViewModel::new();
        let bytes = three_chapter_epub_bytes();
        let id = model
            .import_saf_epub(
                "content://com.example.provider/documents/sample-book".to_string(),
                "sample-book.epub".to_string(),
                Some(bytes.len() as u64),
                bytes,
            )
            .expect("valid saf import");
        assert_eq!(
            id,
            "saf:content://com.example.provider/documents/sample-book"
        );
        let snapshot = model.snapshot();
        assert_eq!(snapshot.bookshelf.total_books, 1);
        assert!(snapshot.saf_document.is_some());
        assert!(snapshot.error_message.is_none());

        let before = model.snapshot().bookshelf.total_books;
        let invalid_cases = [
            ("file:///sdcard/book.epub", "sample-book.epub", Some(0)),
            (
                "content://com.example.provider/%2e%2e/evil.epub",
                "sample-book.epub",
                None,
            ),
            (
                "content://com.example.provider/documents/other",
                "sample-book.pdf",
                None,
            ),
            (
                "content://com.example.provider/documents/other",
                "sample-book.epub",
                Some(crate::mobile::saf::MAX_SAF_DOCUMENT_BYTES + 1),
            ),
        ];
        for (uri, name, size) in invalid_cases {
            assert!(
                model
                    .dispatch(UiAction::ImportSafEpub {
                        uri: uri.to_string(),
                        display_name: name.to_string(),
                        size_bytes: size,
                        bytes: three_chapter_epub_bytes(),
                    })
                    .is_err()
            );
            assert!(model.error_message().is_some());
        }
        assert_eq!(model.snapshot().bookshelf.total_books, before);

        let selection = SafDocumentSelection {
            uri: "content://com.example.provider/documents/sample-book".to_string(),
            display_name: "sample-book.epub".to_string(),
            size_bytes: Some(10),
        };
        assert!(AppViewModel::validate_saf_import(&selection, 10).is_ok());
        assert!(matches!(
            AppViewModel::validate_saf_import(
                &selection,
                crate::mobile::saf::MAX_SAF_DOCUMENT_BYTES + 1
            ),
            Err(UiError::Saf(SafError::TooLarge { .. }))
        ));
    }

    #[test]
    fn invalid_actions_fail_closed_and_surface_messages() {
        let mut model = AppViewModel::new();
        assert!(matches!(
            model.dispatch(UiAction::NextChapter),
            Err(UiError::State(_))
        ));
        assert!(model.error_message().is_some());

        assert!(matches!(
            model.dispatch(UiAction::OpenBook {
                id: "missing-book".to_string()
            }),
            Err(UiError::State(_))
        ));
        assert_eq!(model.screen(), Screen::Bookshelf);

        assert!(matches!(
            model.dispatch(UiAction::OpenBook {
                id: " ".to_string()
            }),
            Err(UiError::EmptyBookId)
        ));
        assert!(matches!(
            model.dispatch(UiAction::ImportEpub {
                id: "bad-book".to_string(),
                bytes: b"not an epub".to_vec(),
            }),
            Err(UiError::State(_))
        ));
        assert!(model.snapshot().bookshelf.empty);
        assert!(model.snapshot().error_message.is_some());
    }

    #[test]
    fn safe_area_tracks_insets_and_ime_and_rejects_negative_raw_values() {
        let mut model = AppViewModel::new();
        let raw = RawWindowInsets {
            left: 12,
            top: 40,
            right: 8,
            bottom: 24,
        };
        assert_eq!(
            model.apply_raw_insets(raw, 300),
            Ok(WindowInsets::new(40, 24, 12, 8))
        );
        model.set_ime_height(300);
        model.set_viewport(Some(ViewportSize {
            width: 800,
            height: 600,
        }));
        let safe = model.snapshot().safe_area;
        assert_eq!(safe.root_top, 40);
        assert_eq!(safe.root_bottom, 300);
        assert_eq!(safe.root_left, 12);
        assert_eq!(safe.root_right, 8);
        assert!(safe.keyboard_visible);
        assert_eq!(
            safe.content_size,
            Some(ViewportSize {
                width: 780,
                height: 536
            })
        );

        model.set_ime_height(0);
        let safe = model.snapshot().safe_area;
        assert_eq!(safe.root_bottom, 24);
        assert!(!safe.keyboard_visible);
        assert_eq!(
            model.content_size(ViewportSize {
                width: 10,
                height: 10
            }),
            Err(UiError::Insets(InsetsError::InsetsExceedViewport {
                horizontal: 20,
                vertical: 64,
                viewport_width: 10,
                viewport_height: 10,
            }))
        );

        let negative = RawWindowInsets {
            left: -1,
            top: 0,
            right: 0,
            bottom: 0,
        };
        assert!(matches!(
            model.apply_raw_insets(negative, 0),
            Err(UiError::Insets(InsetsError::NegativeEdge {
                edge: "left",
                value: -1
            }))
        ));
        assert!(matches!(
            model.apply_raw_insets(raw, -5),
            Err(UiError::InvalidImeHeight(-5))
        ));
        assert_eq!(
            model.snapshot().safe_area.insets,
            WindowInsets::new(40, 24, 12, 8)
        );
    }

    #[test]
    fn persisted_state_is_exposed_and_restored_into_snapshot() {
        let path = temp_path("restore");
        {
            let mut model = AppViewModel::with_persistence_path(&path);
            import_and_open(
                &mut model,
                "persisted-view-book",
                three_chapter_epub_bytes(),
            );
            model.dispatch(UiAction::JumpToChapter(2)).expect("jump");
            model
                .dispatch(UiAction::SetTheme(Theme::Sepia))
                .expect("theme");
            model.dispatch(UiAction::IncreaseFontSize).expect("font");
            model.dispatch(UiAction::ClearSearch).expect("clear search");
            model.dispatch(UiAction::ReturnToBookshelf).expect("return");
            let snapshot = model.snapshot();
            let position = snapshot
                .persisted_state
                .position("persisted-view-book")
                .expect("persisted position");
            assert_eq!(position.chapter_index, 2);
            assert_eq!(position.progress_percent, 100);
            assert_eq!(snapshot.persisted_state.settings.theme, Theme::Sepia);
            assert_eq!(
                snapshot.persisted_state.settings.font_size_step,
                crate::persistence::DEFAULT_FONT_SIZE_STEP + 1
            );
            let persisted = load_state_from_path(&path);
            assert_eq!(persisted, snapshot.persisted_state);
        }

        let mut reopened = AppViewModel::with_persistence_path(&path);
        let snapshot = reopened.snapshot();
        assert_eq!(snapshot.persisted_state.settings.theme, Theme::Sepia);
        assert_eq!(
            snapshot.persisted_state.settings.line_height,
            LineHeight::Normal
        );
        assert_eq!(
            snapshot.persisted_state.settings.width_preset,
            WidthPreset::Medium
        );
        reopened
            .dispatch(UiAction::ImportEpub {
                id: "persisted-view-book".to_string(),
                bytes: three_chapter_epub_bytes(),
            })
            .expect("reimport");
        reopened
            .dispatch(UiAction::OpenBook {
                id: "persisted-view-book".to_string(),
            })
            .expect("reopen");
        let view = reopened.snapshot().reader.expect("reader");
        assert_eq!(view.chapter_index, 2);
        assert_eq!(view.theme, Theme::Sepia);
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[test]
    fn saf_selection_record_updates_status_without_import() {
        let mut model = AppViewModel::new();
        let selection = SafDocumentSelection {
            uri: "content://com.example.provider/documents/sample-book".to_string(),
            display_name: "sample-book.epub".to_string(),
            size_bytes: Some(1024),
        };
        let validated = selection.validate().expect("valid selection");
        model.record_saf_selection(validated);
        assert_eq!(model.snapshot().bookshelf.total_books, 0);
        assert!(model.status_message().is_some());
        assert!(model.snapshot().saf_document.is_some());
    }
}
