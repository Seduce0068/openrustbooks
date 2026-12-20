//! リーダーの UI signal と実行時状態をまとめた共有コンテキスト。

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use leptos::prelude::*;
use openrustbooks_core::WasmEpubBook;

use crate::ai::DebounceSlot;
use crate::reader_continuous::{ContinuousChapterChain, MAX_CONNECTED_CHAPTERS};
use crate::reader_settings::{load_settings, system_prefers_dark};
use crate::storage::HistoryEntry;

use crate::reader::TocEntry;

/// 履歴一覧 UI の 1 行（履歴インデックス, 章インデックス, フラグメント, 保存時刻）。
pub(crate) type HistoryEntryView = (usize, usize, Option<String>, f64);

/// Reader コンポーネントが保持する signal 群。
#[derive(Clone, Copy)]
pub(crate) struct ReaderSignals {
    pub(crate) history_state: ReadSignal<(usize, usize)>,
    pub(crate) set_history_state: WriteSignal<(usize, usize)>,
    pub(crate) delete_target: ReadSignal<String>,
    pub(crate) set_delete_target: WriteSignal<String>,
    pub(crate) history_entries: ReadSignal<Vec<HistoryEntryView>>,
    pub(crate) set_history_entries: WriteSignal<Vec<HistoryEntryView>>,
    pub(crate) can_back: Memo<bool>,
    pub(crate) can_forward: Memo<bool>,
    pub(crate) chapters: ReadSignal<Vec<(usize, String, Option<String>)>>,
    pub(crate) set_chapters: WriteSignal<Vec<(usize, String, Option<String>)>>,
    pub(crate) chapter_filter: ReadSignal<String>,
    pub(crate) set_chapter_filter: WriteSignal<String>,
    pub(crate) chapter_hrefs: ReadSignal<Vec<String>>,
    pub(crate) set_chapter_hrefs: WriteSignal<Vec<String>>,
    pub(crate) landmarks: ReadSignal<Vec<TocEntry>>,
    pub(crate) set_landmarks: WriteSignal<Vec<TocEntry>>,
    pub(crate) landmark_options: ReadSignal<Vec<(usize, String)>>,
    pub(crate) set_landmark_options: WriteSignal<Vec<(usize, String)>>,
    pub(crate) page_list: ReadSignal<Vec<TocEntry>>,
    pub(crate) set_page_list: WriteSignal<Vec<TocEntry>>,
    pub(crate) current: ReadSignal<usize>,
    pub(crate) set_current: WriteSignal<usize>,
    pub(crate) content: ReadSignal<String>,
    pub(crate) set_content: WriteSignal<String>,
    pub(crate) status: ReadSignal<String>,
    pub(crate) set_status: WriteSignal<String>,
    pub(crate) set_book_title: WriteSignal<String>,
    pub(crate) cover_url: ReadSignal<Option<String>>,
    pub(crate) set_cover_url: WriteSignal<Option<String>>,
    pub(crate) content_lang: ReadSignal<Option<String>>,
    pub(crate) set_content_lang: WriteSignal<Option<String>>,
    pub(crate) remote_resources_warning: ReadSignal<Option<String>>,
    pub(crate) set_remote_resources_warning: WriteSignal<Option<String>>,
    pub(crate) font_scale: ReadSignal<usize>,
    pub(crate) set_font_scale: WriteSignal<usize>,
    pub(crate) line_height: ReadSignal<usize>,
    pub(crate) set_line_height: WriteSignal<usize>,
    pub(crate) dark: ReadSignal<bool>,
    pub(crate) set_dark: WriteSignal<bool>,
    pub(crate) follow_system: ReadSignal<bool>,
    pub(crate) set_follow_system: WriteSignal<bool>,
    pub(crate) swipe_threshold: ReadSignal<usize>,
    pub(crate) set_swipe_threshold: WriteSignal<usize>,
    pub(crate) vertical_scroll_threshold: ReadSignal<usize>,
    pub(crate) set_vertical_scroll_threshold: WriteSignal<usize>,
    pub(crate) downscale_images: ReadSignal<bool>,
    pub(crate) set_downscale_images: WriteSignal<bool>,
    pub(crate) jpeg_quality: ReadSignal<usize>,
    pub(crate) set_jpeg_quality: WriteSignal<usize>,
    pub(crate) font_family: ReadSignal<usize>,
    pub(crate) set_font_family: WriteSignal<usize>,
    pub(crate) reader_width: ReadSignal<usize>,
    pub(crate) set_reader_width: WriteSignal<usize>,
    pub(crate) sepia: ReadSignal<bool>,
    pub(crate) set_sepia: WriteSignal<bool>,
    pub(crate) focus_mode: ReadSignal<bool>,
    pub(crate) set_focus_mode: WriteSignal<bool>,
    pub(crate) vertical: ReadSignal<bool>,
    pub(crate) set_vertical: WriteSignal<bool>,
    pub(crate) continuous_scroll: ReadSignal<bool>,
    pub(crate) set_continuous_scroll: WriteSignal<bool>,
    pub(crate) tap_zones_enabled: ReadSignal<bool>,
    pub(crate) set_tap_zones_enabled: WriteSignal<bool>,
    pub(crate) toc_open: ReadSignal<bool>,
    pub(crate) set_toc_open: WriteSignal<bool>,
    pub(crate) search_query: ReadSignal<String>,
    pub(crate) set_search_query: WriteSignal<String>,
    pub(crate) search_total: ReadSignal<usize>,
    pub(crate) set_search_total: WriteSignal<usize>,
    pub(crate) search_active: ReadSignal<Option<usize>>,
    pub(crate) set_search_active: WriteSignal<Option<usize>>,
    pub(crate) progress: ReadSignal<u8>,
    pub(crate) set_progress: WriteSignal<u8>,
    pub(crate) dragging: ReadSignal<bool>,
    pub(crate) set_dragging: WriteSignal<bool>,
    pub(crate) set_system_dark: WriteSignal<bool>,
    pub(crate) effective_dark: Memo<bool>,
}

impl ReaderSignals {
    pub(crate) fn new(set_book_title: WriteSignal<String>) -> Self {
        let history_state = signal((0_usize, 0_usize));
        let delete_target = signal(String::new());
        let history_entries = signal(Vec::<HistoryEntryView>::new());
        let can_back = Memo::new(move |_| history_state.0.get().1 > 0);
        let can_forward = Memo::new(move |_| {
            let (len, index) = history_state.0.get();
            index + 1 < len
        });
        let chapters = signal(Vec::<(usize, String, Option<String>)>::new());
        let chapter_filter = signal(String::new());
        let chapter_hrefs = signal(Vec::<String>::new());
        let landmarks = signal(Vec::<TocEntry>::new());
        let landmark_options = signal(Vec::<(usize, String)>::new());
        let page_list = signal(Vec::<TocEntry>::new());
        let current = signal(0_usize);
        let content = signal(String::new());
        let status = signal(String::from("EPUB ファイルを選択してください。"));
        let cover_url = signal(None::<String>);
        let content_lang = signal(None::<String>);
        let remote_resources_warning = signal(None::<String>);
        let initial_settings = load_settings();
        let font_scale = signal(initial_settings.font_scale);
        let line_height = signal(initial_settings.line_height);
        let dark = signal(initial_settings.dark);
        let follow_system = signal(initial_settings.follow_system);
        let swipe_threshold = signal(initial_settings.swipe_threshold);
        let vertical_scroll_threshold = signal(initial_settings.vertical_scroll_threshold);
        let downscale_images = signal(initial_settings.downscale_images);
        let jpeg_quality = signal(initial_settings.jpeg_quality);
        let font_family = signal(initial_settings.font_family);
        let reader_width = signal(initial_settings.reader_width);
        let sepia = signal(initial_settings.sepia);
        let focus_mode = signal(false);
        let vertical = signal(initial_settings.vertical);
        let continuous_scroll = signal(initial_settings.continuous_scroll);
        let tap_zones_enabled = signal(initial_settings.tap_zones_enabled);
        let toc_open = signal(false);
        let search_query = signal(String::new());
        let search_total = signal(0_usize);
        let search_active = signal(None::<usize>);
        let progress = signal(0_u8);
        let dragging = signal(false);
        let system_dark = signal(system_prefers_dark());
        let effective_dark = Memo::new(move |_| {
            if sepia.0.get() {
                false
            } else if follow_system.0.get() {
                system_dark.0.get()
            } else {
                dark.0.get()
            }
        });

        Self {
            history_state: history_state.0,
            set_history_state: history_state.1,
            delete_target: delete_target.0,
            set_delete_target: delete_target.1,
            history_entries: history_entries.0,
            set_history_entries: history_entries.1,
            can_back,
            can_forward,
            chapters: chapters.0,
            set_chapters: chapters.1,
            chapter_filter: chapter_filter.0,
            set_chapter_filter: chapter_filter.1,
            chapter_hrefs: chapter_hrefs.0,
            set_chapter_hrefs: chapter_hrefs.1,
            landmarks: landmarks.0,
            set_landmarks: landmarks.1,
            landmark_options: landmark_options.0,
            set_landmark_options: landmark_options.1,
            page_list: page_list.0,
            set_page_list: page_list.1,
            current: current.0,
            set_current: current.1,
            content: content.0,
            set_content: content.1,
            status: status.0,
            set_status: status.1,
            set_book_title,
            cover_url: cover_url.0,
            set_cover_url: cover_url.1,
            content_lang: content_lang.0,
            set_content_lang: content_lang.1,
            remote_resources_warning: remote_resources_warning.0,
            set_remote_resources_warning: remote_resources_warning.1,
            font_scale: font_scale.0,
            set_font_scale: font_scale.1,
            line_height: line_height.0,
            set_line_height: line_height.1,
            dark: dark.0,
            set_dark: dark.1,
            follow_system: follow_system.0,
            set_follow_system: follow_system.1,
            swipe_threshold: swipe_threshold.0,
            set_swipe_threshold: swipe_threshold.1,
            vertical_scroll_threshold: vertical_scroll_threshold.0,
            set_vertical_scroll_threshold: vertical_scroll_threshold.1,
            downscale_images: downscale_images.0,
            set_downscale_images: downscale_images.1,
            jpeg_quality: jpeg_quality.0,
            set_jpeg_quality: jpeg_quality.1,
            font_family: font_family.0,
            set_font_family: font_family.1,
            reader_width: reader_width.0,
            set_reader_width: reader_width.1,
            sepia: sepia.0,
            set_sepia: sepia.1,
            focus_mode: focus_mode.0,
            set_focus_mode: focus_mode.1,
            vertical: vertical.0,
            set_vertical: vertical.1,
            continuous_scroll: continuous_scroll.0,
            set_continuous_scroll: continuous_scroll.1,
            tap_zones_enabled: tap_zones_enabled.0,
            set_tap_zones_enabled: tap_zones_enabled.1,
            toc_open: toc_open.0,
            set_toc_open: toc_open.1,
            search_query: search_query.0,
            set_search_query: search_query.1,
            search_total: search_total.0,
            set_search_total: search_total.1,
            search_active: search_active.0,
            set_search_active: search_active.1,
            progress: progress.0,
            set_progress: progress.1,
            dragging: dragging.0,
            set_dragging: dragging.1,
            set_system_dark: system_dark.1,
            effective_dark,
        }
    }
}

/// Reader 内で共有する非 reactive な実行時状態。
pub(crate) struct ReaderRuntime {
    pub(crate) book: Rc<RefCell<Option<WasmEpubBook>>>,
    pub(crate) load_generation: Rc<Cell<u64>>,
    pub(crate) object_urls: Rc<RefCell<Vec<String>>>,
    pub(crate) cover_url_state: Rc<RefCell<Option<String>>>,
    pub(crate) position_key_state: Rc<RefCell<Option<String>>>,
    pub(crate) history_key_state: Rc<RefCell<Option<String>>>,
    pub(crate) touch_start: Rc<Cell<Option<(f64, f64)>>>,
    pub(crate) current_fragment: Rc<RefCell<Option<String>>>,
    pub(crate) history: Rc<RefCell<Vec<HistoryEntry>>>,
    pub(crate) history_index: Rc<Cell<usize>>,
    pub(crate) scroll_save_slot: DebounceSlot,
    pub(crate) applying_position: Rc<Cell<bool>>,
    pub(crate) last_apply_time: Rc<Cell<f64>>,
    pub(crate) current_generation: Rc<Cell<u32>>,
    pub(crate) current_chapter: Rc<Cell<usize>>,
    pub(crate) continuous_chain: Rc<RefCell<ContinuousChapterChain>>,
}

impl ReaderRuntime {
    pub(crate) fn new() -> Self {
        Self {
            book: Rc::new(RefCell::new(None::<WasmEpubBook>)),
            load_generation: Rc::new(Cell::new(0_u64)),
            object_urls: Rc::new(RefCell::new(Vec::<String>::new())),
            cover_url_state: Rc::new(RefCell::new(None::<String>)),
            position_key_state: Rc::new(RefCell::new(None::<String>)),
            history_key_state: Rc::new(RefCell::new(None::<String>)),
            touch_start: Rc::new(Cell::new(None::<(f64, f64)>)),
            current_fragment: Rc::new(RefCell::new(None::<String>)),
            history: Rc::new(RefCell::new(Vec::<HistoryEntry>::new())),
            history_index: Rc::new(Cell::new(0_usize)),
            scroll_save_slot: Rc::new(std::cell::RefCell::new(None)),
            applying_position: Rc::new(Cell::new(false)),
            last_apply_time: Rc::new(Cell::new(0.0_f64)),
            current_generation: Rc::new(Cell::new(0_u32)),
            current_chapter: Rc::new(Cell::new(0_usize)),
            continuous_chain: Rc::new(RefCell::new(ContinuousChapterChain::new(
                MAX_CONNECTED_CHAPTERS,
            ))),
        }
    }
}
