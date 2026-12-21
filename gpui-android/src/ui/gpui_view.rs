//! GPUI root view for the Android host.
//!
//! Matches the public API of `gpui-pre` 0.3.5 / `gpui-pre-mobile` 0.1.0. The
//! view consumes [`UiSnapshot`] and dispatches [`UiAction`] through the shared
//! [`AppViewModel`]; JNI-bridge events and the validated safe-area insets are
//! drained into the same view model.

use crate::mobile::jni_bridge::{BridgeEvent, global_bridge};
use crate::state::Screen;
use crate::tts::TtsPlaybackStatus;
use crate::ui::theme_palette::ThemePalette;
use crate::ui::view_model::{AppViewModel, UiAction, UiEffect, UiSnapshot};
use gpui_mobile::gpui::{
    App, Context, Div, FontWeight, Render, SharedString, Stateful, Task, Window, WindowOptions,
    div, prelude::*, px, rgb,
};
use std::time::Duration;

/// Open the root GPUI window for the Android host.
pub fn open_root_window(
    cx: &mut App,
    persistence_path: Option<std::path::PathBuf>,
) -> Result<(), String> {
    cx.open_window(WindowOptions::default(), move |_window, cx| {
        cx.new(|cx| GpuiAndroidRoot::new(cx, persistence_path))
    })
    .map(|_handle| ())
    .map_err(|error| error.to_string())
}

struct GpuiAndroidRoot {
    model: AppViewModel,
    _bridge_poll_task: Task<()>,
}

impl GpuiAndroidRoot {
    fn new(cx: &mut Context<Self>, persistence_path: Option<std::path::PathBuf>) -> Self {
        let mut model = match persistence_path {
            Some(path) => AppViewModel::with_persistence_path(path),
            None => AppViewModel::new(),
        };
        let bridge = global_bridge();
        for event in bridge.drain_events() {
            apply_bridge_event(&mut model, event);
        }
        let poll_task = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                let result = this.update(cx, |root, cx| {
                    if root.sync_bridge_events() {
                        cx.notify();
                    }
                });
                if result.is_err() {
                    break;
                }
            }
        });
        Self {
            model,
            _bridge_poll_task: poll_task,
        }
    }

    fn sync_bridge_events(&mut self) -> bool {
        let events = global_bridge().drain_events();
        if events.is_empty() {
            return false;
        }
        for event in events {
            apply_bridge_event(&mut self.model, event);
        }
        true
    }

    fn handle_action(&mut self, action: UiAction, cx: &mut Context<Self>) {
        if matches!(&action, UiAction::ReturnToBookshelf)
            && self.model.tts_playback() != TtsPlaybackStatus::Idle
        {
            stop_tts();
            let _ = self.model.dispatch(UiAction::TtsStop);
        }
        if let Ok(effects) = self.model.dispatch(action) {
            for effect in effects {
                match effect {
                    UiEffect::OpenEpubPicker => open_epub_picker(),
                    UiEffect::ShowSoftInput => show_soft_input(),
                    UiEffect::HideSoftInput => hide_soft_input(),
                    UiEffect::SpeakTts { text, rate, pitch } => {
                        speak_tts(&text, rate, pitch);
                    }
                    UiEffect::PauseTts => pause_tts(),
                    UiEffect::StopTts => stop_tts(),
                }
            }
        }
        cx.notify();
    }
}

fn apply_bridge_event(model: &mut AppViewModel, event: BridgeEvent) {
    match event {
        BridgeEvent::WindowInsets { insets, ime_bottom } => {
            model.set_window_insets(insets, ime_bottom)
        }
        BridgeEvent::ImeHeight(ime_bottom) => model.set_ime_height(ime_bottom),
        BridgeEvent::SafPicked(document) => model.record_saf_selection(document),
        BridgeEvent::SharedText(text) => {
            if model.screen() == Screen::Reader {
                if model.tts_playback() != TtsPlaybackStatus::Idle {
                    stop_tts();
                    let _ = model.dispatch(UiAction::TtsStop);
                }
                let _ = model.dispatch(UiAction::ReturnToBookshelf);
            }
            let _ = model.dispatch(UiAction::ReceiveSharedText { text });
        }
        BridgeEvent::TtsStatus(status) => {
            let _ = model.dispatch(UiAction::SyncTtsStatus(status));
        }
    }
}

fn open_epub_picker() {
    crate::mobile::jni_bridge::open_epub_picker();
}

fn show_soft_input() {
    crate::mobile::jni_bridge::show_soft_input();
}

fn hide_soft_input() {
    crate::mobile::jni_bridge::hide_soft_input();
}

fn speak_tts(text: &str, rate: f32, pitch: f32) {
    crate::mobile::jni_bridge::speak_text(text, rate, pitch);
}

fn pause_tts() {
    crate::mobile::jni_bridge::pause_speaking();
}

fn stop_tts() {
    crate::mobile::jni_bridge::stop_speaking();
}

impl Render for GpuiAndroidRoot {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_bridge_events();
        let snapshot = self.model.snapshot();
        let palette = snapshot.reader.as_ref().map_or_else(
            || ThemePalette::for_theme(snapshot.persisted_state.settings.theme),
            |view| view.palette,
        );
        let safe = snapshot.safe_area;
        let root = div()
            .id("gpui-android-root")
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(palette.background))
            .text_color(rgb(palette.text))
            .pt(px(safe.root_top as f32))
            .pb(px(safe.root_bottom as f32))
            .pl(px(safe.root_left as f32))
            .pr(px(safe.root_right as f32));
        match snapshot.screen {
            Screen::Bookshelf => root.child(render_bookshelf(&snapshot, cx)),
            Screen::Reader => root.child(render_reader(&snapshot, cx)),
        }
    }
}

fn action_button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    palette: ThemePalette,
) -> Stateful<Div> {
    let id: SharedString = id.into();
    div()
        .id(id)
        .flex_none()
        .px(px(12.))
        .py(px(8.))
        .rounded_lg()
        .bg(rgb(palette.surface))
        .border_1()
        .border_color(rgb(palette.border))
        .cursor_pointer()
        .text_color(rgb(palette.text))
        .child(label.into())
}

fn render_bookshelf(snapshot: &UiSnapshot, cx: &mut Context<GpuiAndroidRoot>) -> Div {
    let palette = ThemePalette::for_theme(snapshot.persisted_state.settings.theme);
    let header = div()
        .flex()
        .flex_row()
        .justify_between()
        .items_center()
        .w_full()
        .gap(px(12.))
        .child(
            div()
                .text_size(px(22.))
                .font_weight(FontWeight::BOLD)
                .child(snapshot.bookshelf.title),
        )
        .child(
            action_button(
                "saf-import-button",
                snapshot.bookshelf.import_button_label,
                palette,
            )
            .on_click(cx.listener(|root, _, _, cx| {
                root.handle_action(UiAction::RequestSafImport, cx);
            })),
        );

    let mut column = div()
        .flex()
        .flex_col()
        .flex_1()
        .w_full()
        .gap(px(12.))
        .p(px(16.))
        .child(header)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .w_full()
                .gap(px(8.))
                .px(px(10.))
                .py(px(8.))
                .rounded_lg()
                .bg(rgb(palette.surface))
                .border_1()
                .border_color(rgb(palette.border))
                .child(
                    div()
                        .flex_1()
                        .text_size(px(13.))
                        .text_color(rgb(palette.muted_text))
                        .child(if snapshot.bookshelf.web_novel.url_input.is_empty() {
                            SharedString::from(snapshot.bookshelf.web_novel.input_placeholder)
                        } else {
                            SharedString::from(snapshot.bookshelf.web_novel.url_input.clone())
                        }),
                )
                .child(
                    action_button(
                        "web-novel-register",
                        snapshot.bookshelf.web_novel.register_label,
                        palette,
                    )
                    .on_click(cx.listener(|root, _, _, cx| {
                        root.handle_action(UiAction::RegisterWebNovelFromInput, cx);
                    })),
                ),
        );
    if let Some(shared_url) = snapshot.bookshelf.web_novel.last_shared_url.as_ref() {
        column = column.child(
            div()
                .text_size(px(12.))
                .text_color(rgb(palette.muted_text))
                .child(format!("共有 URL: {shared_url}")),
        );
    }

    if snapshot.bookshelf.empty {
        column = column.child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(px(18.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(snapshot.bookshelf.empty_title),
                )
                .child(
                    div()
                        .text_color(rgb(palette.muted_text))
                        .child(snapshot.bookshelf.empty_hint),
                ),
        );
    } else {
        let cards: Vec<Div> = snapshot
            .bookshelf
            .books
            .iter()
            .map(|book| {
                let book_id = book.id.clone();
                let update_url = book
                    .id
                    .strip_prefix(crate::ui::bookshelf_view::WEB_NOVEL_PREFIX)
                    .map(str::to_string);
                let mut card_actions = div().flex().flex_row().items_center().gap(px(8.));
                if let Some(update_url) = update_url {
                    card_actions = card_actions.child(
                        action_button(
                            SharedString::from(format!("update-web-novel-{}", book.id)),
                            snapshot.bookshelf.web_novel.update_label,
                            palette,
                        )
                        .on_click(cx.listener(move |root, _, _, cx| {
                            root.handle_action(
                                UiAction::UpdateWebNovel {
                                    url: update_url.clone(),
                                },
                                cx,
                            );
                        })),
                    );
                }
                card_actions = card_actions.child(
                    action_button(
                        SharedString::from(format!("open-book-{}", book.id)),
                        snapshot.bookshelf.open_button_label,
                        palette,
                    )
                    .on_click(cx.listener(move |root, _, _, cx| {
                        root.handle_action(
                            UiAction::OpenBook {
                                id: book_id.clone(),
                            },
                            cx,
                        );
                    })),
                );
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .w_full()
                    .gap(px(12.))
                    .p(px(12.))
                    .rounded_lg()
                    .bg(rgb(palette.surface))
                    .border_1()
                    .border_color(rgb(palette.border))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_size(px(16.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(book.title.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(rgb(palette.muted_text))
                                    .child(book.authors.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(rgb(palette.muted_text))
                                    .child(format!(
                                        "{} / {}%",
                                        book.position_label, book.progress_percent
                                    )),
                            ),
                    )
                    .child(card_actions)
            })
            .collect();
        column = column.child(
            div()
                .id("bookshelf-list")
                .flex()
                .flex_col()
                .flex_1()
                .gap(px(10.))
                .overflow_y_scroll()
                .children(cards),
        );
    }

    if let Some(status) = snapshot.status_message.as_ref() {
        column = column.child(
            div()
                .text_size(px(13.))
                .text_color(rgb(palette.muted_text))
                .child(status.clone()),
        );
    }
    if let Some(error) = snapshot.error_message.as_ref() {
        column = column.child(
            div()
                .text_size(px(13.))
                .text_color(rgb(palette.accent))
                .child(error.clone()),
        );
    }
    column
}

fn render_reader(snapshot: &UiSnapshot, cx: &mut Context<GpuiAndroidRoot>) -> Div {
    let Some(view) = snapshot.reader.as_ref() else {
        return div().p(px(16.)).child("リーダーが開かれていません");
    };
    let palette = view.palette;

    let top_bar = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .w_full()
        .gap(px(8.))
        .child(
            action_button("reader-back", view.back_button_label, palette).on_click(cx.listener(
                |root, _, _, cx| {
                    root.handle_action(UiAction::ReturnToBookshelf, cx);
                },
            )),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.))
                .child(
                    action_button("reader-font-decrease", view.decrease_font_label, palette)
                        .on_click(cx.listener(|root, _, _, cx| {
                            root.handle_action(UiAction::DecreaseFontSize, cx);
                        })),
                )
                .child(
                    action_button("reader-font-increase", view.increase_font_label, palette)
                        .on_click(cx.listener(|root, _, _, cx| {
                            root.handle_action(UiAction::IncreaseFontSize, cx);
                        })),
                )
                .child(
                    action_button("reader-theme-cycle", view.cycle_theme_label, palette).on_click(
                        cx.listener(|root, _, _, cx| {
                            root.handle_action(UiAction::CycleTheme, cx);
                        }),
                    ),
                ),
        );

    let title_row = div()
        .flex()
        .flex_col()
        .w_full()
        .gap(px(4.))
        .child(
            div()
                .text_size(px(18.))
                .font_weight(FontWeight::BOLD)
                .child(view.book_title.clone()),
        )
        .child(
            div()
                .text_size(px(13.))
                .text_color(rgb(palette.muted_text))
                .child(format!(
                    "{} / {}  テーマ: {}  文字: {:.0}px  進捗: {}%",
                    view.authors,
                    view.chapter_title,
                    view.theme_label,
                    view.font_size,
                    view.progress_percent
                )),
        );

    let search_bar = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .w_full()
        .gap(px(8.))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .flex_1()
                .gap(px(8.))
                .px(px(10.))
                .py(px(8.))
                .rounded_lg()
                .bg(rgb(palette.surface))
                .border_1()
                .border_color(rgb(palette.border))
                .child(div().flex_1().child(if view.search_query.is_empty() {
                    SharedString::from(view.search_placeholder)
                } else {
                    SharedString::from(view.search_query.clone())
                }))
                .child(
                    action_button("reader-search-focus", view.focus_search_label, palette)
                        .on_click(cx.listener(|root, _, _, cx| {
                            root.handle_action(UiAction::FocusSearch, cx);
                        })),
                ),
        )
        .child(
            action_button("reader-search-current", view.search_current_label, palette).on_click(
                cx.listener(|root, _, _, cx| {
                    root.handle_action(UiAction::SearchCurrentChapter, cx);
                }),
            ),
        )
        .child(
            action_button("reader-search-all", view.search_all_label, palette).on_click(
                cx.listener(|root, _, _, cx| {
                    root.handle_action(UiAction::SearchAllChapters, cx);
                }),
            ),
        );

    let search_nav = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .w_full()
        .gap(px(8.))
        .child(
            div()
                .flex_1()
                .text_size(px(13.))
                .text_color(rgb(palette.muted_text))
                .child(if let Some(snippet) = view.search_hit_snippet.clone() {
                    SharedString::from(format!(
                        "ヒット {}/{}: {}",
                        view.search_cursor.map_or(0, |cursor| cursor + 1),
                        view.search_hit_count,
                        snippet
                    ))
                } else if view.search_has_hits {
                    SharedString::from(format!("検索ヒット: {} 件", view.search_hit_count))
                } else {
                    SharedString::from("検索ヒットはありません")
                }),
        )
        .child(
            action_button("reader-hit-previous", view.previous_hit_label, palette).on_click(
                cx.listener(|root, _, _, cx| {
                    root.handle_action(UiAction::PreviousSearchHit, cx);
                }),
            ),
        )
        .child(
            action_button("reader-hit-next", view.next_hit_label, palette).on_click(cx.listener(
                |root, _, _, cx| {
                    root.handle_action(UiAction::NextSearchHit, cx);
                },
            )),
        )
        .child(
            action_button("reader-search-clear", view.clear_search_label, palette).on_click(
                cx.listener(|root, _, _, cx| {
                    root.handle_action(UiAction::ClearSearch, cx);
                }),
            ),
        );

    let body = div()
        .id("reader-body")
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.))
        .w_full()
        .overflow_y_scroll()
        .p(px(12.))
        .gap(px(10.))
        .child(
            div()
                .text_size(px(view.font_size))
                .font_weight(FontWeight::BOLD)
                .child(view.chapter_title.clone()),
        )
        .child(
            div()
                .text_size(px(view.font_size))
                .line_height(px(view.font_size * view.line_height.multiplier()))
                .whitespace_normal()
                .child(view.chapter_body.clone()),
        );

    let toc_cards: Vec<Stateful<Div>> = view
        .toc
        .iter()
        .map(|item| {
            let index = item.index;
            action_button(
                SharedString::from(format!("toc-item-{}", item.index)),
                item.title.clone(),
                palette,
            )
            .when(item.current, |this| this.bg(rgb(palette.accent)))
            .on_click(cx.listener(move |root, _, _, cx| {
                root.handle_action(UiAction::JumpToChapter(index), cx);
            }))
        })
        .collect();
    let toc = div()
        .id("reader-toc")
        .flex()
        .flex_row()
        .flex_wrap()
        .w_full()
        .gap(px(8.))
        .max_h(px(96.))
        .overflow_y_scroll()
        .children(toc_cards);

    let chapter_nav = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .w_full()
        .gap(px(8.))
        .child(
            action_button("reader-previous", view.previous_chapter_label, palette)
                .when(!view.can_go_previous, |this| {
                    this.bg(rgb(palette.surface))
                        .text_color(rgb(palette.muted_text))
                })
                .on_click(cx.listener(|root, _, _, cx| {
                    root.handle_action(UiAction::PreviousChapter, cx);
                })),
        )
        .child(
            div()
                .text_size(px(13.))
                .text_color(rgb(palette.muted_text))
                .child(view.position_label.clone()),
        )
        .child(
            action_button("reader-next", view.next_chapter_label, palette)
                .when(!view.can_go_next, |this| {
                    this.bg(rgb(palette.surface))
                        .text_color(rgb(palette.muted_text))
                })
                .on_click(cx.listener(|root, _, _, cx| {
                    root.handle_action(UiAction::NextChapter, cx);
                })),
        );

    let bookmark_label = format!("しおり {}", view.chapter_index + 1);
    let bookmark_book_id = view.book_id.clone();
    let bookmark_chapter = view.chapter_index;
    let bookmark_cards: Vec<Div> = snapshot
        .bookmarks
        .iter()
        .filter(|bookmark| bookmark.book_id == view.book_id)
        .enumerate()
        .map(|(index, bookmark)| {
            let jump_book_id = bookmark.book_id.clone();
            let jump_chapter = bookmark.chapter_index;
            let remove_book_id = bookmark.book_id.clone();
            let remove_chapter = bookmark.chapter_index;
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(palette.muted_text))
                        .child(format!(
                            "{} ({}章)",
                            bookmark.label,
                            bookmark.chapter_index + 1
                        )),
                )
                .child(
                    action_button(
                        SharedString::from(format!("bookmark-jump-{index}")),
                        crate::ui::bookmark_tts::JUMP_BOOKMARK_LABEL,
                        palette,
                    )
                    .on_click(cx.listener(move |root, _, _, cx| {
                        root.handle_action(
                            UiAction::JumpToBookmark {
                                book_id: jump_book_id.clone(),
                                chapter_index: jump_chapter,
                            },
                            cx,
                        );
                    })),
                )
                .child(
                    action_button(
                        SharedString::from(format!("bookmark-remove-{index}")),
                        crate::ui::bookmark_tts::REMOVE_BOOKMARK_LABEL,
                        palette,
                    )
                    .on_click(cx.listener(move |root, _, _, cx| {
                        root.handle_action(
                            UiAction::RemoveBookmark {
                                book_id: remove_book_id.clone(),
                                chapter_index: remove_chapter,
                            },
                            cx,
                        );
                    })),
                )
        })
        .collect();
    let bookmark_bar =
        div()
            .flex()
            .flex_col()
            .w_full()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .w_full()
                    .gap(px(8.))
                    .child(
                        action_button(
                            "reader-add-bookmark",
                            crate::ui::bookmark_tts::ADD_BOOKMARK_LABEL,
                            palette,
                        )
                        .on_click(cx.listener(move |root, _, _, cx| {
                            root.handle_action(
                                UiAction::AddBookmark {
                                    book_id: bookmark_book_id.clone(),
                                    chapter_index: bookmark_chapter,
                                    label: bookmark_label.clone(),
                                },
                                cx,
                            );
                        })),
                    )
                    .child(
                        action_button("reader-tts-speak", snapshot.tts.speak_label, palette)
                            .on_click(cx.listener(|root, _, _, cx| {
                                root.handle_action(UiAction::TtsSpeak, cx);
                            })),
                    )
                    .child(
                        action_button("reader-tts-pause", snapshot.tts.pause_label, palette)
                            .on_click(cx.listener(|root, _, _, cx| {
                                root.handle_action(UiAction::TtsPause, cx);
                            })),
                    )
                    .child(
                        action_button("reader-tts-stop", snapshot.tts.stop_label, palette)
                            .on_click(cx.listener(|root, _, _, cx| {
                                root.handle_action(UiAction::TtsStop, cx);
                            })),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(palette.muted_text))
                            .child(format!("TTS: {}", snapshot.tts.playback_label)),
                    ),
            )
            .child(
                div()
                    .id("reader-bookmarks")
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .max_h(px(96.))
                    .overflow_y_scroll()
                    .children(bookmark_cards),
            );

    let mut column = div()
        .flex()
        .flex_col()
        .flex_1()
        .w_full()
        .gap(px(10.))
        .p(px(12.))
        .child(top_bar)
        .child(title_row)
        .child(bookmark_bar)
        .child(toc)
        .child(search_bar)
        .child(search_nav)
        .child(body)
        .child(chapter_nav);
    if let Some(status) = snapshot.status_message.as_ref() {
        column = column.child(
            div()
                .text_size(px(13.))
                .text_color(rgb(palette.muted_text))
                .child(status.clone()),
        );
    }
    if let Some(error) = snapshot.error_message.as_ref() {
        column = column.child(
            div()
                .text_size(px(13.))
                .text_color(rgb(palette.accent))
                .child(error.clone()),
        );
    }
    column
}
