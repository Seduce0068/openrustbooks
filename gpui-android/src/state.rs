//! Type-safe screen state connecting the shelf and reader models.

use crate::bookmarks::{
    Bookmark, MAX_BOOKMARKS, MAX_READING_HISTORY, sanitize_bookmark_label, sanitize_bookmarks,
    sanitize_reading_history,
};
use crate::persistence::{
    LineHeight, PersistedState, ReaderSettings, ReadingPosition, Theme, WidthPreset,
    load_state_from_path, save_state_to_path,
};
use crate::reader::{AndroidReaderSession, SearchHit};
use crate::shelf::Shelf;
use crate::tts::TtsSettings;
use openrustbooks_core::{CoreError, CoreResult, DocumentId};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Top-level screen in the GPUI Android host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Bookshelf,
    Reader,
}

/// Application state for shelf/reader transitions.
pub struct AppState {
    shelf: Shelf,
    screen: Screen,
    reader: Option<AndroidReaderSession>,
    settings: ReaderSettings,
    positions: BTreeMap<String, ReadingPosition>,
    bookmarks: Vec<Bookmark>,
    tts_settings: TtsSettings,
    reading_history: Vec<String>,
    persistence_path: Option<PathBuf>,
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

impl AppState {
    pub fn new() -> Self {
        Self {
            shelf: Shelf::new(),
            screen: Screen::Bookshelf,
            reader: None,
            settings: ReaderSettings::default(),
            positions: BTreeMap::new(),
            bookmarks: Vec::new(),
            tts_settings: TtsSettings::default(),
            reading_history: Vec::new(),
            persistence_path: None,
        }
    }

    /// Create state and load positions/settings from `path` fail-closed.
    pub fn with_persistence_path(path: impl Into<PathBuf>) -> Self {
        let mut state = Self::new();
        state.enable_persistence(path.into());
        state
    }

    /// Attach a persistence file and load saved state, falling back to defaults
    /// when the file is missing or malformed.
    pub fn enable_persistence(&mut self, path: PathBuf) {
        self.persistence_path = Some(path.clone());
        let loaded = load_state_from_path(&path);
        self.settings = loaded.settings;
        self.bookmarks = loaded.bookmarks;
        self.tts_settings = loaded.tts_settings;
        self.reading_history = loaded.reading_history;
        for (book_id, position) in loaded.positions {
            self.positions.insert(book_id, position);
        }
        if let Some(reader) = self.reader.as_mut() {
            reader.set_settings(self.settings.clone());
        }
    }

    pub fn persistence_path(&self) -> Option<&Path> {
        self.persistence_path.as_deref()
    }

    pub fn settings(&self) -> &ReaderSettings {
        &self.settings
    }

    pub fn persisted_state(&self) -> PersistedState {
        PersistedState {
            positions: self.positions.clone(),
            settings: self.settings.clone(),
            bookmarks: self.bookmarks.clone(),
            tts_settings: self.tts_settings.clone(),
            reading_history: self.reading_history.clone(),
        }
        .sanitized()
    }

    /// Explicitly save the current state when a persistence path is attached.
    pub fn save_persistence(&self) -> Result<(), crate::persistence::PersistenceError> {
        match self.persistence_path.as_deref() {
            Some(path) => save_state_to_path(path, &self.persisted_state()),
            None => Ok(()),
        }
    }

    fn persist_if_configured(&self) -> CoreResult<()> {
        self.save_persistence().map_err(Into::into)
    }

    pub fn bookmarks(&self) -> &[Bookmark] {
        &self.bookmarks
    }

    pub fn tts_settings(&self) -> &TtsSettings {
        &self.tts_settings
    }

    pub fn reading_history(&self) -> &[String] {
        &self.reading_history
    }

    /// Add or relabel a bookmark, rejecting unknown books/chapters and overflow.
    pub fn add_bookmark(
        &mut self,
        book_id: &DocumentId,
        chapter_index: usize,
        label: &str,
    ) -> CoreResult<Bookmark> {
        let shelf_book = self
            .shelf
            .get(book_id)
            .ok_or_else(|| CoreError::DocumentNotFound(book_id.as_str().to_string()))?;
        if chapter_index >= shelf_book.chapter_count {
            return Err(CoreError::validation("しおりの章番号が範囲外です"));
        }
        let label = sanitize_bookmark_label(label)
            .ok_or_else(|| CoreError::validation("しおりのラベルが空です"))?;
        let bookmark = Bookmark {
            book_id: book_id.as_str().to_string(),
            chapter_index,
            label,
        };
        if let Some(existing) = self.bookmarks.iter_mut().find(|existing| {
            existing.book_id == bookmark.book_id && existing.chapter_index == bookmark.chapter_index
        }) {
            *existing = bookmark.clone();
        } else {
            if self.bookmarks.len() >= MAX_BOOKMARKS {
                return Err(CoreError::validation("しおりの上限に達しています"));
            }
            self.bookmarks.push(bookmark.clone());
        }
        self.bookmarks = sanitize_bookmarks(std::mem::take(&mut self.bookmarks));
        self.persist_if_configured()?;
        Ok(bookmark)
    }

    /// Remove a bookmark fail-closed when it does not exist.
    pub fn remove_bookmark(
        &mut self,
        book_id: &DocumentId,
        chapter_index: usize,
    ) -> CoreResult<()> {
        let before = self.bookmarks.len();
        self.bookmarks.retain(|bookmark| {
            !(bookmark.book_id == book_id.as_str() && bookmark.chapter_index == chapter_index)
        });
        if self.bookmarks.len() == before {
            return Err(CoreError::validation("しおりが見つかりません"));
        }
        self.persist_if_configured()
    }

    /// Open the bookmark's book and jump to its chapter across screen states.
    pub fn jump_to_bookmark(
        &mut self,
        book_id: &DocumentId,
        chapter_index: usize,
    ) -> CoreResult<()> {
        let exists = self.bookmarks.iter().any(|bookmark| {
            bookmark.book_id == book_id.as_str() && bookmark.chapter_index == chapter_index
        });
        if !exists {
            return Err(CoreError::validation("しおりが見つかりません"));
        }
        let chapter_count = self
            .shelf
            .get(book_id)
            .ok_or_else(|| CoreError::DocumentNotFound(book_id.as_str().to_string()))?
            .chapter_count;
        if chapter_index >= chapter_count {
            return Err(CoreError::validation("しおりの章番号が範囲外です"));
        }
        if self.screen == Screen::Reader {
            let already_open = self
                .reader
                .as_ref()
                .is_some_and(|reader| reader.book_id() == book_id);
            if !already_open {
                self.return_to_bookshelf()?;
            }
        }
        if self.screen == Screen::Bookshelf {
            self.open_book(book_id)?;
        }
        self.jump_to_chapter(chapter_index)
    }

    /// Clamp and persist TTS settings, returning the sanitized values.
    pub fn set_tts_settings(
        &mut self,
        rate: f32,
        pitch: f32,
        auto_next_chapter: bool,
    ) -> CoreResult<TtsSettings> {
        self.tts_settings = TtsSettings {
            rate,
            pitch,
            auto_next_chapter,
        }
        .sanitized();
        self.persist_if_configured()?;
        Ok(self.tts_settings.clone())
    }

    pub fn shelf(&self) -> &Shelf {
        &self.shelf
    }

    pub(crate) fn shelf_mut(&mut self) -> &mut Shelf {
        &mut self.shelf
    }

    pub fn screen(&self) -> Screen {
        self.screen
    }

    pub fn reader(&self) -> Option<&AndroidReaderSession> {
        self.reader.as_ref()
    }

    /// Register an EPUB on the shelf while remaining on the bookshelf screen.
    pub fn import_epub(&mut self, id: DocumentId, bytes: &[u8]) -> CoreResult<()> {
        if self.screen != Screen::Bookshelf {
            return Err(CoreError::validation("本棚画面でのみ EPUB を追加できます"));
        }
        self.shelf.import_epub(id.clone(), bytes)?;
        let saved = self.positions.get(id.as_str()).cloned();
        if let Some(position) = saved {
            let chapter_count = self.shelf.get(&id).map_or(0, |book| book.chapter_count);
            if position.chapter_index < chapter_count {
                self.shelf.restore_chapter_position(
                    &id,
                    position.chapter_index,
                    position.last_viewed_system_time(),
                )?;
            }
        }
        Ok(())
    }

    /// Open a shelf book in the reader at its saved chapter.
    pub fn open_book(&mut self, id: &DocumentId) -> CoreResult<()> {
        if self.screen != Screen::Bookshelf {
            return Err(CoreError::validation("既にリーダーを開いています"));
        }
        let shelf_book = self
            .shelf
            .get(id)
            .ok_or_else(|| CoreError::DocumentNotFound(id.as_str().to_string()))?;
        let chapter_count = shelf_book.chapter_count;
        let shelf_index = shelf_book.chapter_index;
        let saved_index = self.positions.get(id.as_str()).map(|p| p.chapter_index);
        let start_chapter = match saved_index {
            Some(index) if index < chapter_count => index,
            _ if shelf_index < chapter_count => shelf_index,
            _ => 0,
        };
        let reader = {
            let bytes = self.shelf.epub_bytes(id)?;
            let mut reader = AndroidReaderSession::open_at(id.clone(), bytes, start_chapter)?;
            reader.set_settings(self.settings.clone());
            reader
        };
        self.reader = Some(reader);
        self.screen = Screen::Reader;
        self.sync_reader_to_shelf()?;
        Ok(())
    }

    /// Move forward and mirror the resulting progress onto the shelf.
    pub fn next_chapter(&mut self) -> CoreResult<bool> {
        let moved = self.active_reader_mut()?.next_chapter()?;
        if moved {
            self.sync_reader_to_shelf()?;
        }
        Ok(moved)
    }

    /// Move backward and mirror the resulting progress onto the shelf.
    pub fn previous_chapter(&mut self) -> CoreResult<bool> {
        let moved = self.active_reader_mut()?.previous_chapter()?;
        if moved {
            self.sync_reader_to_shelf()?;
        }
        Ok(moved)
    }

    /// Jump to a chapter and mirror the resulting progress onto the shelf.
    pub fn jump_to_chapter(&mut self, index: usize) -> CoreResult<()> {
        self.active_reader_mut()?.jump_to_chapter(index)?;
        self.sync_reader_to_shelf()
    }

    /// Return to the bookshelf after persisting the latest chapter position.
    pub fn return_to_bookshelf(&mut self) -> CoreResult<()> {
        if self.reader.is_some() {
            self.sync_reader_to_shelf()?;
        }
        self.reader = None;
        self.screen = Screen::Bookshelf;
        Ok(())
    }

    pub fn theme(&self) -> Theme {
        self.settings.theme
    }

    pub fn set_theme(&mut self, theme: Theme) -> CoreResult<()> {
        self.settings.theme = theme;
        self.apply_settings_to_reader();
        self.persist_if_configured()
    }

    pub fn cycle_theme(&mut self) -> CoreResult<Theme> {
        let theme = self.settings.theme.next();
        self.set_theme(theme)?;
        Ok(theme)
    }

    pub fn increase_font_size(&mut self) -> CoreResult<u8> {
        self.settings.increase_font_size();
        self.apply_settings_to_reader();
        self.persist_if_configured()?;
        Ok(self.settings.font_size_step)
    }

    pub fn decrease_font_size(&mut self) -> CoreResult<u8> {
        self.settings.decrease_font_size();
        self.apply_settings_to_reader();
        self.persist_if_configured()?;
        Ok(self.settings.font_size_step)
    }

    pub fn set_line_height(&mut self, line_height: LineHeight) -> CoreResult<()> {
        self.settings.line_height = line_height;
        self.apply_settings_to_reader();
        self.persist_if_configured()
    }

    pub fn cycle_line_height(&mut self) -> CoreResult<LineHeight> {
        let line_height = self.settings.line_height.next();
        self.set_line_height(line_height)?;
        Ok(line_height)
    }

    pub fn set_width_preset(&mut self, width_preset: WidthPreset) -> CoreResult<()> {
        self.settings.width_preset = width_preset;
        self.apply_settings_to_reader();
        self.persist_if_configured()
    }

    pub fn cycle_width_preset(&mut self) -> CoreResult<WidthPreset> {
        let width_preset = self.settings.width_preset.next();
        self.set_width_preset(width_preset)?;
        Ok(width_preset)
    }

    pub fn search_current_chapter(&mut self, query: &str) -> CoreResult<usize> {
        self.active_reader_mut()?.search_current_chapter(query)
    }

    pub fn search_all_chapters(&mut self, query: &str) -> CoreResult<usize> {
        self.active_reader_mut()?.search_all_chapters(query)
    }

    pub fn search_hit_count(&self) -> usize {
        self.reader
            .as_ref()
            .map_or(0, AndroidReaderSession::search_hit_count)
    }

    pub fn next_search_hit(&mut self) -> CoreResult<Option<SearchHit>> {
        let (hit, chapter_changed) = {
            let reader = self.active_reader_mut()?;
            let before = reader.chapter_index();
            let hit = reader.next_search_hit()?;
            (hit, reader.chapter_index() != before)
        };
        if chapter_changed {
            self.sync_reader_to_shelf()?;
        }
        Ok(hit)
    }

    pub fn previous_search_hit(&mut self) -> CoreResult<Option<SearchHit>> {
        let (hit, chapter_changed) = {
            let reader = self.active_reader_mut()?;
            let before = reader.chapter_index();
            let hit = reader.previous_search_hit()?;
            (hit, reader.chapter_index() != before)
        };
        if chapter_changed {
            self.sync_reader_to_shelf()?;
        }
        Ok(hit)
    }

    fn active_reader_mut(&mut self) -> CoreResult<&mut AndroidReaderSession> {
        if self.screen != Screen::Reader {
            return Err(CoreError::validation("リーダーが開かれていません"));
        }
        self.reader
            .as_mut()
            .ok_or_else(|| CoreError::validation("リーダーが開かれていません"))
    }

    fn sync_reader_to_shelf(&mut self) -> CoreResult<()> {
        let reader = self
            .reader
            .as_ref()
            .ok_or_else(|| CoreError::validation("リーダーが開かれていません"))?;
        let id = reader.book_id().clone();
        let index = reader.chapter_index();
        let progress = reader.progress_percent();
        self.shelf.set_chapter_index(&id, index)?;
        let last_viewed_at = self.shelf.get(&id).and_then(|book| book.last_viewed_at);
        let position = ReadingPosition::new(index, progress, last_viewed_at);
        self.positions.insert(id.as_str().to_string(), position);
        self.record_reading_history(&id);
        self.persist_if_configured()
    }

    fn record_reading_history(&mut self, book_id: &DocumentId) {
        let id = book_id.as_str().to_string();
        self.reading_history.retain(|existing| existing != &id);
        self.reading_history.insert(0, id);
        self.reading_history = sanitize_reading_history(std::mem::take(&mut self.reading_history));
        self.reading_history.truncate(MAX_READING_HISTORY);
    }

    fn apply_settings_to_reader(&mut self) {
        if let Some(reader) = self.reader.as_mut() {
            reader.set_settings(self.settings.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::persistence::{
        MAX_FONT_SIZE_STEP, MIN_FONT_SIZE_STEP, STATE_FILE_NAME, load_state_from_path,
    };
    use crate::test_support::{search_epub_bytes, three_chapter_epub_bytes};
    use std::sync::atomic::{AtomicUsize, Ordering};

    static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn id(value: &str) -> DocumentId {
        DocumentId::from_string(value.to_string())
    }

    fn temp_path(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "openrustbooks-gpui-android-state-{}-{}-{}",
            name,
            std::process::id(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).expect("temporary directory");
        dir.join(STATE_FILE_NAME)
    }

    #[test]
    fn bookshelf_to_reader_flow_updates_progress_and_returns() {
        let mut state = AppState::new();
        let book_id = id("flow-book");

        assert_eq!(state.screen(), Screen::Bookshelf);
        assert!(state.reader().is_none());
        state
            .import_epub(book_id.clone(), &three_chapter_epub_bytes())
            .expect("shelf import");
        assert_eq!(state.shelf().len(), 1);
        assert!(
            state
                .shelf()
                .get(&book_id)
                .expect("book exists")
                .last_viewed_at
                .is_none()
        );

        state.open_book(&book_id).expect("open book");
        assert_eq!(state.screen(), Screen::Reader);
        let reader = state.reader().expect("reader active");
        assert_eq!(reader.chapter_index(), 0);
        assert!(reader.current_text().contains("第一章の本文"));
        assert_eq!(reader.progress_percent(), 0);
        let shelf_book = state.shelf().get(&book_id).expect("book exists");
        assert_eq!(shelf_book.chapter_index, 0);
        assert_eq!(shelf_book.progress_percent(), 0);
        assert!(shelf_book.last_viewed_at.is_some());

        assert!(state.next_chapter().expect("next chapter"));
        let shelf_book = state.shelf().get(&book_id).expect("book exists");
        assert_eq!(shelf_book.chapter_index, 1);
        assert_eq!(shelf_book.progress_percent(), 50);
        assert_eq!(shelf_book.position_label(), "2 / 3");
        let reader = state.reader().expect("reader active");
        assert!(reader.current_text().contains("第二章の本文"));
        assert_eq!(reader.progress_percent(), 50);

        state.jump_to_chapter(2).expect("jump to last chapter");
        let shelf_book = state.shelf().get(&book_id).expect("book exists");
        assert_eq!(shelf_book.chapter_index, 2);
        assert_eq!(shelf_book.progress_percent(), 100);
        assert_eq!(shelf_book.position_label(), "3 / 3");
        assert!(
            state
                .reader()
                .unwrap()
                .current_text()
                .contains("第三章の本文")
        );

        assert!(!state.next_chapter().expect("already at end"));
        assert!(state.previous_chapter().expect("previous chapter"));
        assert_eq!(state.reader().unwrap().chapter_index(), 1);
        assert_eq!(state.shelf().get(&book_id).unwrap().progress_percent(), 50);
        assert!(state.jump_to_chapter(0).is_ok());
        assert!(state.jump_to_chapter(9).is_err());
        assert_eq!(state.reader().unwrap().chapter_index(), 0);

        assert!(state.next_chapter().expect("next chapter"));
        state.return_to_bookshelf().expect("return to shelf");
        assert_eq!(state.screen(), Screen::Bookshelf);
        assert!(state.reader().is_none());
        let shelf_book = state.shelf().get(&book_id).expect("book exists");
        assert_eq!(shelf_book.chapter_index, 1);
        assert_eq!(shelf_book.progress_percent(), 50);
        assert!(shelf_book.last_viewed_at.is_some());

        state.open_book(&book_id).expect("reopen at saved chapter");
        let reader = state.reader().expect("reader active");
        assert_eq!(reader.chapter_index(), 1);
        assert!(reader.current_text().contains("第二章の本文"));
    }

    #[test]
    fn state_rejects_invalid_screen_transitions_without_mutation() {
        let mut state = AppState::new();
        let book_id = id("state-book");
        assert!(state.next_chapter().is_err());
        assert!(state.previous_chapter().is_err());
        assert!(state.jump_to_chapter(0).is_err());

        let missing = id("missing");
        assert!(matches!(
            state.open_book(&missing).err(),
            Some(CoreError::DocumentNotFound(_))
        ));
        state.return_to_bookshelf().expect("idempotent return");
        assert_eq!(state.screen(), Screen::Bookshelf);

        state
            .import_epub(book_id.clone(), &three_chapter_epub_bytes())
            .expect("shelf import");
        state.open_book(&book_id).expect("open book");
        assert!(
            state
                .import_epub(id("second"), &three_chapter_epub_bytes())
                .is_err()
        );
        assert!(state.open_book(&book_id).is_err());
    }

    #[test]
    fn persisted_position_and_settings_restore_on_reopen() {
        let path = temp_path("restore");
        let book_id = id("persisted-book");
        {
            let mut state = AppState::with_persistence_path(&path);
            state
                .import_epub(book_id.clone(), &three_chapter_epub_bytes())
                .expect("shelf import");
            state.open_book(&book_id).expect("open book");
            state.jump_to_chapter(2).expect("jump to last chapter");
            state.set_theme(Theme::Sepia).expect("theme");
            for _ in 0..10 {
                state.increase_font_size().expect("font up");
            }
            state
                .set_line_height(LineHeight::Relaxed)
                .expect("line height");
            state
                .set_width_preset(WidthPreset::Narrow)
                .expect("width preset");
            state.return_to_bookshelf().expect("return");

            let persisted = load_state_from_path(&path);
            let position = persisted.position(book_id.as_str()).expect("position");
            assert_eq!(position.chapter_index, 2);
            assert_eq!(position.progress_percent, 100);
            assert!(position.last_viewed_at.is_some());
            assert_eq!(persisted.settings.theme, Theme::Sepia);
        }

        let mut reopened = AppState::with_persistence_path(&path);
        assert_eq!(reopened.theme(), Theme::Sepia);
        assert_eq!(reopened.settings().font_size_step, MAX_FONT_SIZE_STEP);
        assert_eq!(reopened.settings().line_height, LineHeight::Relaxed);
        assert_eq!(reopened.settings().width_preset, WidthPreset::Narrow);

        reopened
            .import_epub(book_id.clone(), &three_chapter_epub_bytes())
            .expect("reimport");
        let shelf_book = reopened.shelf().get(&book_id).expect("shelf book");
        assert_eq!(shelf_book.chapter_index, 2);
        assert_eq!(shelf_book.progress_percent(), 100);

        reopened.open_book(&book_id).expect("reopen");
        assert_eq!(reopened.reader().unwrap().chapter_index(), 2);
        assert_eq!(reopened.theme(), Theme::Sepia);
        assert!(reopened.reader().unwrap().current_text().contains("第三章"));

        for _ in 0..10 {
            reopened.decrease_font_size().expect("font down");
        }
        assert_eq!(reopened.settings().font_size_step, MIN_FONT_SIZE_STEP);
        assert_eq!(
            reopened.reader().unwrap().font_size_step(),
            MIN_FONT_SIZE_STEP
        );
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[test]
    fn corrupt_persistence_file_and_invalid_saved_chapter_fail_closed() {
        let path = temp_path("corrupt");
        std::fs::write(&path, b"{not json").expect("write corrupt file");
        let state = AppState::with_persistence_path(&path);
        assert_eq!(state.settings(), &ReaderSettings::default());

        let mut state = AppState::with_persistence_path(&path);
        state.positions.insert(
            "bad-position-book".to_string(),
            ReadingPosition {
                chapter_index: 99,
                progress_percent: 90,
                last_viewed_at: None,
            },
        );
        let book_id = id("bad-position-book");
        state
            .import_epub(book_id.clone(), &three_chapter_epub_bytes())
            .expect("import");
        assert_eq!(state.shelf().get(&book_id).unwrap().chapter_index, 0);
        state
            .open_book(&book_id)
            .expect("open falls back to chapter zero");
        assert_eq!(state.reader().unwrap().chapter_index(), 0);
        assert_eq!(state.settings(), &ReaderSettings::default());
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[test]
    fn app_state_settings_and_search_delegate_to_active_reader() {
        let path = temp_path("search");
        let mut state = AppState::with_persistence_path(&path);
        assert!(state.search_current_chapter("alpha").is_err());
        assert!(state.next_search_hit().is_err());

        let book_id = id("search-book");
        state
            .import_epub(book_id.clone(), &search_epub_bytes())
            .expect("import");
        state.open_book(&book_id).expect("open");

        assert_eq!(state.theme(), Theme::Dark);
        assert_eq!(state.cycle_theme().expect("cycle theme"), Theme::Light);
        assert_eq!(state.reader().unwrap().theme(), Theme::Light);
        assert_eq!(state.cycle_theme().expect("cycle theme"), Theme::Sepia);
        assert_eq!(
            state.cycle_line_height().expect("line"),
            LineHeight::Relaxed
        );
        assert_eq!(
            state.cycle_width_preset().expect("width"),
            WidthPreset::Wide
        );

        assert_eq!(state.search_all_chapters("alpha").expect("search"), 3);
        assert_eq!(state.search_hit_count(), 3);
        state.jump_to_chapter(1).expect("second chapter");
        assert_eq!(state.search_current_chapter("ärger").expect("search"), 2);
        assert_eq!(state.search_all_chapters("ALPHA").expect("search"), 3);
        let first = state.next_search_hit().expect("next").expect("hit");
        assert_eq!(first.chapter_index, 0);
        let _second = state.next_search_hit().expect("next").expect("hit");
        let third = state.next_search_hit().expect("next").expect("hit");
        assert_eq!(third.chapter_index, 1);
        assert_eq!(state.reader().unwrap().chapter_index(), 1);
        assert_eq!(state.shelf().get(&book_id).unwrap().chapter_index, 1);
        assert_eq!(
            state
                .persisted_state()
                .position(book_id.as_str())
                .unwrap()
                .chapter_index,
            1
        );

        let previous = state.previous_search_hit().expect("previous").expect("hit");
        assert_eq!(previous.chapter_index, 0);
        assert_eq!(state.reader().unwrap().chapter_index(), 0);
        assert_eq!(state.shelf().get(&book_id).unwrap().chapter_index, 0);
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[test]
    fn save_persistence_is_noop_without_path_and_reports_io_errors() {
        let mut state = AppState::new();
        assert!(state.persistence_path().is_none());
        assert!(state.save_persistence().is_ok());
        assert!(state.set_theme(Theme::Light).is_ok());

        let dir = temp_path("error-parent");
        let parent = dir.parent().unwrap();
        let blocking_file = parent.join("blocked");
        std::fs::write(&blocking_file, b"x").unwrap();
        let invalid_path = blocking_file.join("state.json");
        state.enable_persistence(invalid_path);
        assert!(state.set_theme(Theme::Sepia).is_err());
        std::fs::remove_dir_all(parent).ok();
    }
}
