//! GPUI reader view: a minimal native window that opens an EPUB via the
//! shared core crate and displays the current chapter as plain text.

use gpui::{
    App, ClickEvent, Context, FocusHandle, Focusable, IntoElement, KeyDownEvent, ParentElement,
    Render, Role, SharedString, Styled, Window, div, prelude::*, px, relative, rgb,
};

use crate::book::{
    MAX_INPUT_BYTES, OPEN_ERROR, OpenedBook, TocItem, chapter_label, next_index, previous_index,
};
use crate::settings::{self, MAX_FONT_SIZE, MIN_FONT_SIZE, ReaderSettings, Theme};
use std::io::Read;
use std::path::PathBuf;

const FONT_SIZE_STEP: f32 = 2.0;
const MAX_TOC_INDENT_DEPTH: usize = 8;

impl Theme {
    fn palette(self) -> ThemePalette {
        match self {
            Self::Dark => ThemePalette {
                bg: 0x1e1e1e,
                fg: 0xe0e0e0,
                muted: 0xa0a0a0,
                control_bg: 0x3a3a3a,
                control_fg: 0xffffff,
                next_bg: 0x2e7d32,
                next_fg: 0xffffff,
                progress_bg: 0x3a3a3a,
                progress_fill: 0x2e7d32,
            },
            Self::Light => ThemePalette {
                bg: 0xffffff,
                fg: 0x1a1a2e,
                muted: 0x6b7280,
                control_bg: 0xe5e7eb,
                control_fg: 0x1a1a2e,
                next_bg: 0x2563eb,
                next_fg: 0xffffff,
                progress_bg: 0xe5e7eb,
                progress_fill: 0x2563eb,
            },
            Self::Sepia => ThemePalette {
                bg: 0xf4ecd8,
                fg: 0x5b4636,
                muted: 0x7a6450,
                control_bg: 0xe8ddc4,
                control_fg: 0x5b4636,
                next_bg: 0x8a5a2b,
                next_fg: 0xffffff,
                progress_bg: 0xd8cbb0,
                progress_fill: 0x8a5a2b,
            },
        }
    }
}

#[derive(Clone, Copy)]
struct ThemePalette {
    bg: u32,
    fg: u32,
    muted: u32,
    control_bg: u32,
    control_fg: u32,
    next_bg: u32,
    next_fg: u32,
    progress_bg: u32,
    progress_fill: u32,
}

/// 章位置から 0.0〜1.0 の進捗率を返す。章数 0 のときは 0。
fn chapter_progress_ratio(index: usize, total: usize) -> f32 {
    if total == 0 {
        return 0.0;
    }
    let completed = index.min(total - 1).saturating_add(1);
    completed as f32 / total as f32
}

/// EPUB バイト列を上限付きで読む。core は入力長の制限を呼び出し側へ委譲する
/// （core/src/archive.rs:32-34）ため、ここで事前検査と読み取り量の制限を行う。
fn read_epub_bytes(path: &str) -> Result<Vec<u8>, &'static str> {
    // FIFO での open ブロックを防ぐため、open 前に通常ファイルであることを確認する。
    let pre_meta = std::fs::metadata(path).map_err(|_| OPEN_ERROR)?;
    if !pre_meta.is_file() || pre_meta.len() > MAX_INPUT_BYTES {
        return Err(OPEN_ERROR);
    }
    let file = std::fs::File::open(path).map_err(|_| OPEN_ERROR)?;
    let metadata = file.metadata().map_err(|_| OPEN_ERROR)?;
    if !metadata.is_file() || metadata.len() > MAX_INPUT_BYTES {
        return Err(OPEN_ERROR);
    }
    let mut bytes = Vec::new();
    file.take(MAX_INPUT_BYTES.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|_| OPEN_ERROR)?;
    if bytes.len() as u64 > MAX_INPUT_BYTES {
        return Err(OPEN_ERROR);
    }
    Ok(bytes)
}
/// ビューの読み込み状態。未指定・失敗・読込済みを型で分離し、
/// 「本は無いが status は成功文言」のような矛盾した組み合わせを作れなくする
/// （ADR-0366）。
enum ReaderState {
    /// 起動引数にも環境変数にもパスが無い。
    Missing,
    /// 読み込みに失敗した。理由は固定文言のみを保持する（生エラーは持たない）。
    Failed(&'static str),
    /// 読み込み済み。`OpenedBook` は他 variant より大きいため Box で保持し、
    /// enum 全体のサイズを小さく保つ。
    Loaded(Box<OpenedBook>),
}

pub struct ReaderView {
    path: SharedString,
    status: SharedString,
    state: ReaderState,
    theme: Theme,
    font_size: f32,
    toc_open: bool,
    settings_path: Option<PathBuf>,
    pub(crate) focus_handle: FocusHandle,
}

impl ReaderState {
    fn book(&self) -> Option<&OpenedBook> {
        match self {
            Self::Loaded(book) => Some(book),
            Self::Missing | Self::Failed(_) => None,
        }
    }

    fn book_mut(&mut self) -> Option<&mut OpenedBook> {
        match self {
            Self::Loaded(book) => Some(book),
            Self::Missing | Self::Failed(_) => None,
        }
    }
}

impl ReaderView {
    pub fn new(path: Option<String>, cx: &mut Context<Self>) -> Self {
        Self::new_with_settings_path(path, settings::default_settings_path(), cx)
    }

    fn new_with_settings_path(
        path: Option<String>,
        settings_path: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) -> Self {
        let settings = match settings_path.as_deref() {
            Some(path) => settings::load_from_path(path),
            None => ReaderSettings::default(),
        };
        match path {
            None => Self {
                path: "（ファイル未指定）".into(),
                status: format!(
                    "起動引数または {} に EPUB のパスを指定してください",
                    crate::EPUB_PATH_ENV
                )
                .into(),
                state: ReaderState::Missing,
                theme: settings.theme,
                font_size: settings.font_size,
                toc_open: settings.toc_open,
                settings_path,
                focus_handle: cx.focus_handle(),
            },
            Some(path) => Self::open(path, &settings, settings_path, cx),
        }
    }

    fn open(
        path: String,
        settings: &ReaderSettings,
        settings_path: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        match read_epub_bytes(&path).and_then(OpenedBook::open) {
            Ok(book) => {
                let status = format!(
                    "{} — 章 {}",
                    book.title(),
                    chapter_label(book.index(), book.total())
                );
                Self {
                    path: path.into(),
                    status: status.into(),
                    state: ReaderState::Loaded(Box::new(book)),
                    theme: settings.theme,
                    font_size: settings.font_size,
                    toc_open: settings.toc_open,
                    settings_path,
                    focus_handle,
                }
            }
            Err(error) => Self {
                path: path.into(),
                status: error.into(),
                state: ReaderState::Failed(error),
                theme: settings.theme,
                font_size: settings.font_size,
                toc_open: settings.toc_open,
                settings_path,
                focus_handle,
            },
        }
    }

    fn current_settings(&self) -> ReaderSettings {
        ReaderSettings {
            theme: self.theme,
            font_size: self.font_size,
            toc_open: self.toc_open,
        }
    }

    fn persist_settings(&self) {
        if let Some(path) = self.settings_path.as_deref() {
            let _ = settings::save_to_path(path, &self.current_settings());
        }
    }

    fn move_to(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(book) = self.state.book_mut() else {
            return;
        };
        let index = if index >= book.total() {
            book.index()
        } else {
            index
        };
        if let Err(error) = book.goto(index) {
            self.status = error.into();
        } else {
            self.status = format!(
                "{} — 章 {}",
                book.title(),
                chapter_label(book.index(), book.total())
            )
            .into();
        }
        cx.notify();
    }

    fn adjust_font_size(&mut self, delta: f32, cx: &mut Context<Self>) {
        self.font_size = (self.font_size + delta).clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
        self.persist_settings();
        cx.notify();
    }

    fn cycle_theme(&mut self, cx: &mut Context<Self>) {
        self.theme = self.theme.next();
        self.persist_settings();
        cx.notify();
    }

    fn toggle_toc(&mut self, cx: &mut Context<Self>) {
        self.toc_open = !self.toc_open;
        self.persist_settings();
        cx.notify();
    }
}

impl ReaderView {
    /// 読み込み済みの本（テスト専用。描画は `ReaderState` を直接参照する）。
    #[cfg(test)]
    fn book(&self) -> Option<&OpenedBook> {
        self.state.book()
    }
}

fn toc_item_row(
    position: usize,
    item: &TocItem,
    current: usize,
    palette: ThemePalette,
    cx: &mut Context<ReaderView>,
) -> impl IntoElement {
    let index = item.index;
    let title = item.title.clone();
    let selected = index == current;
    div()
        .id(SharedString::from(format!("toc-item-{position}")))
        .focusable()
        .role(Role::Button)
        .aria_label(title.clone())
        .aria_selected(selected)
        .pl(px(8.0 + item.depth.min(MAX_TOC_INDENT_DEPTH) as f32 * 12.0))
        .pr_2()
        .py_1()
        .rounded_md()
        .bg(rgb(if selected {
            palette.control_bg
        } else {
            palette.bg
        }))
        .text_color(rgb(if selected {
            palette.control_fg
        } else {
            palette.fg
        }))
        .cursor_pointer()
        .child(SharedString::from(title))
        .on_click(cx.listener(move |view, _: &ClickEvent, _window, cx| {
            view.move_to(index, cx);
        }))
}

impl Focusable for ReaderView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for ReaderView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.theme.palette();
        let font_size = self.font_size;
        let theme_label = format!("テーマ: {}", self.theme.label());

        let mut body = div()
            .id(SharedString::from("reader-body"))
            .flex()
            .flex_1()
            .flex_col()
            .gap_3()
            .p_2()
            .overflow_y_scroll();

        match &self.state {
            ReaderState::Loaded(book) => {
                // `Arc<str>` は参照カウントの複製だけで `SharedString` へ変換できる。
                // 毎フレーム `String` を作り直さない（ADR-0366）。
                body = body
                    .child(
                        div()
                            .text_xl()
                            .child(SharedString::from(book.title().clone())),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(palette.muted))
                            .child(SharedString::from(book.authors().clone())),
                    )
                    .child(
                        div()
                            .text_lg()
                            .child(SharedString::from(book.chapter_title().clone())),
                    )
                    .child(
                        div()
                            .whitespace_normal()
                            .line_height(relative(1.7))
                            .text_size(px(font_size))
                            .child(SharedString::from(book.text().clone())),
                    );
            }
            ReaderState::Failed(reason) => {
                body = body.child(div().child(SharedString::from(*reason)));
            }
            ReaderState::Missing => {
                body = body.child(div().child("EPUB を開けませんでした。"));
            }
        }

        let current = self.state.book().map_or(0, OpenedBook::index);
        let total = self.state.book().map_or(0, OpenedBook::total);
        let progress_ratio = chapter_progress_ratio(current, total);

        let previous = div()
            .id(SharedString::from("previous-chapter"))
            .focusable()
            .role(Role::Button)
            .aria_label(SharedString::from("前の章"))
            .px_3()
            .py_1()
            .rounded_md()
            .bg(rgb(palette.control_bg))
            .text_color(rgb(palette.control_fg))
            .cursor_pointer()
            .child("前の章")
            .on_click(cx.listener(move |view, _: &ClickEvent, _window, cx| {
                if let Some(book) = view.state.book()
                    && book.total() > 1
                {
                    let index = previous_index(book.index());
                    view.move_to(index, cx);
                }
            }));

        let next = div()
            .id(SharedString::from("next-chapter"))
            .focusable()
            .role(Role::Button)
            .aria_label(SharedString::from("次の章"))
            .px_3()
            .py_1()
            .rounded_md()
            .bg(rgb(palette.next_bg))
            .text_color(rgb(palette.next_fg))
            .cursor_pointer()
            .child("次の章")
            .on_click(cx.listener(move |view, _: &ClickEvent, _window, cx| {
                if let Some(book) = view.state.book()
                    && book.total() > 1
                {
                    let index = next_index(book.index(), book.total());
                    view.move_to(index, cx);
                }
            }));

        let font_smaller = div()
            .id(SharedString::from("font-smaller"))
            .focusable()
            .role(Role::Button)
            .aria_label(SharedString::from("文字を小さく"))
            .px_3()
            .py_1()
            .rounded_md()
            .bg(rgb(palette.control_bg))
            .text_color(rgb(palette.control_fg))
            .cursor_pointer()
            .child("A-")
            .on_click(cx.listener(move |view, _: &ClickEvent, _window, cx| {
                view.adjust_font_size(-FONT_SIZE_STEP, cx);
            }));

        let font_larger = div()
            .id(SharedString::from("font-larger"))
            .focusable()
            .role(Role::Button)
            .aria_label(SharedString::from("文字を大きく"))
            .px_3()
            .py_1()
            .rounded_md()
            .bg(rgb(palette.control_bg))
            .text_color(rgb(palette.control_fg))
            .cursor_pointer()
            .child("A+")
            .on_click(cx.listener(move |view, _: &ClickEvent, _window, cx| {
                view.adjust_font_size(FONT_SIZE_STEP, cx);
            }));

        let theme_toggle = div()
            .id(SharedString::from("theme-toggle"))
            .focusable()
            .role(Role::Button)
            .aria_label(SharedString::from("テーマを切り替える"))
            .px_3()
            .py_1()
            .rounded_md()
            .bg(rgb(palette.control_bg))
            .text_color(rgb(palette.control_fg))
            .cursor_pointer()
            .child(theme_label)
            .on_click(cx.listener(move |view, _: &ClickEvent, _window, cx| {
                view.cycle_theme(cx);
            }));

        let toc_toggle = div()
            .id(SharedString::from("toc-toggle"))
            .focusable()
            .role(Role::Button)
            .aria_label(SharedString::from("目次を開閉する"))
            .aria_selected(self.toc_open)
            .px_3()
            .py_1()
            .rounded_md()
            .bg(rgb(palette.control_bg))
            .text_color(rgb(palette.control_fg))
            .cursor_pointer()
            .child(if self.toc_open {
                "目次を閉じる"
            } else {
                "目次"
            })
            .on_click(cx.listener(move |view, _: &ClickEvent, _window, cx| {
                view.toggle_toc(cx);
            }));

        let toc_panel = if self.toc_open {
            self.state.book().and_then(|book| {
                if book.toc().is_empty() {
                    return None;
                }
                let current = book.index();
                let mut list = div()
                    .id(SharedString::from("toc-list"))
                    .flex()
                    .flex_col()
                    .gap_1();
                for (position, item) in book.toc().iter().enumerate() {
                    list = list.child(toc_item_row(position, item, current, palette, cx));
                }
                Some(
                    div()
                        .id(SharedString::from("toc-panel"))
                        .w(px(220.))
                        .flex()
                        .flex_col()
                        .gap_2()
                        .overflow_y_scroll()
                        .child(div().text_sm().text_color(rgb(palette.muted)).child("目次"))
                        .child(list),
                )
            })
        } else {
            None
        };

        let progress_bar = div()
            .id(SharedString::from("chapter-progress"))
            .role(Role::ProgressIndicator)
            .aria_label(SharedString::from("章の進捗"))
            .w_full()
            .h(px(8.))
            .rounded_full()
            .bg(rgb(palette.progress_bg))
            .overflow_hidden()
            .child(
                div()
                    .h_full()
                    .w(relative(progress_ratio))
                    .rounded_full()
                    .bg(rgb(palette.progress_fill)),
            );

        div()
            .id(SharedString::from("reader-root"))
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(move |view, event: &KeyDownEvent, _window, cx| {
                let modifiers = event.keystroke.modifiers;
                if modifiers.control || modifiers.alt || modifiers.platform || modifiers.function {
                    return;
                }
                match event.keystroke.key.as_str() {
                    "right" if !modifiers.shift => {
                        let Some(book) = view.state.book() else {
                            return;
                        };
                        if book.total() <= 1 {
                            return;
                        }
                        let index = next_index(book.index(), book.total());
                        view.move_to(index, cx);
                    }
                    "left" if !modifiers.shift => {
                        let Some(book) = view.state.book() else {
                            return;
                        };
                        if book.total() <= 1 {
                            return;
                        }
                        let index = previous_index(book.index());
                        view.move_to(index, cx);
                    }
                    "+" | "=" => view.adjust_font_size(FONT_SIZE_STEP, cx),
                    "-" | "_" => view.adjust_font_size(-FONT_SIZE_STEP, cx),
                    "t" if !modifiers.shift => view.cycle_theme(cx),
                    "g" if !modifiers.shift => view.toggle_toc(cx),
                    _ => {}
                }
            }))
            .size_full()
            .flex()
            .flex_col()
            .gap_4()
            .p_6()
            .bg(rgb(palette.bg))
            .text_color(rgb(palette.fg))
            .child(div().text_sm().child(self.status.clone()))
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(palette.muted))
                    .child(self.path.clone()),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .child(previous)
                    .child(format!("章 {}", chapter_label(current, total)))
                    .child(next)
                    .child(font_smaller)
                    .child(font_larger)
                    .child(theme_toggle)
                    .child(toc_toggle),
            )
            .child(progress_bar)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .flex_row()
                    .gap_4()
                    .overflow_hidden()
                    .when_some(toc_panel, |row, panel| row.child(panel))
                    .child(body),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::DEFAULT_FONT_SIZE;
    use gpui::{Background, TestAppContext, rgb};
    use std::io::{Cursor, Write};
    use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

    #[gpui::test]
    fn reader_view_paints_expected_backgrounds(cx: &mut TestAppContext) {
        let (_view, cx) =
            cx.add_window_view(|_, cx| ReaderView::new_with_settings_path(None, None, cx));
        let quads = cx.update(|window, _| window.painted_quads());

        assert!(
            quads
                .iter()
                .any(|quad| quad.background == Background::from(rgb(0x1e1e1e))),
            "ルート背景 0x1e1e1e が描画クワッドにありません"
        );
        assert!(
            quads
                .iter()
                .any(|quad| quad.background == Background::from(rgb(0x3a3a3a))),
            "前の章ボタン 0x3a3a3a が描画クワッドにありません"
        );
        assert!(
            quads
                .iter()
                .any(|quad| quad.background == Background::from(rgb(0x2e7d32))),
            "次の章ボタン 0x2e7d32 が描画クワッドにありません"
        );
    }

    #[gpui::test]
    fn reader_view_without_path_has_fixed_status(cx: &mut TestAppContext) {
        let (view, cx) =
            cx.add_window_view(|_, cx| ReaderView::new_with_settings_path(None, None, cx));
        cx.update(|_, app| {
            let view = view.read(app);
            assert!(
                view.status.contains(crate::EPUB_PATH_ENV),
                "パス未指定時の案内に環境変数名が含まれていません: {}",
                view.status
            );
            assert!(view.book().is_none(), "パス未指定時に本が開かれています");
        });
    }

    #[test]
    fn chapter_progress_ratio_spans_full_range() {
        assert_eq!(chapter_progress_ratio(0, 0), 0.0);
        assert_eq!(chapter_progress_ratio(0, 4), 0.25);
        assert_eq!(chapter_progress_ratio(1, 4), 0.5);
        assert_eq!(chapter_progress_ratio(3, 4), 1.0);
        assert_eq!(chapter_progress_ratio(9, 4), 1.0);
        assert_eq!(chapter_progress_ratio(usize::MAX, usize::MAX), 1.0);
    }

    #[test]
    fn read_epub_bytes_rejects_directories() {
        let dir = std::env::temp_dir();
        let err = read_epub_bytes(dir.to_str().unwrap()).unwrap_err();
        assert_eq!(err, OPEN_ERROR);
    }

    #[test]
    fn themes_have_distinct_palettes_and_labels() {
        let dark = Theme::Dark.palette();
        let light = Theme::Light.palette();
        let sepia = Theme::Sepia.palette();
        assert_ne!(dark.bg, light.bg);
        assert_ne!(light.bg, sepia.bg);
        assert_ne!(dark.bg, sepia.bg);
        assert_eq!(Theme::Dark.label(), "ダーク");
        assert_eq!(Theme::Light.label(), "ライト");
        assert_eq!(Theme::Sepia.label(), "セピア");
    }

    #[gpui::test]
    fn font_size_and_theme_keys_update_view(cx: &mut TestAppContext) {
        let (view, cx) =
            cx.add_window_view(|_, cx| ReaderView::new_with_settings_path(None, None, cx));
        let focus_handle = cx.update(|_, app| view.read(app).focus_handle.clone());
        cx.update(|window, app| window.focus(&focus_handle, app));

        let font_size =
            |cx: &mut gpui::VisualTestContext| cx.update(|_, app| view.read(app).font_size);
        let theme = |cx: &mut gpui::VisualTestContext| cx.update(|_, app| view.read(app).theme);

        assert_eq!(font_size(cx), DEFAULT_FONT_SIZE);
        cx.simulate_keystrokes("+");
        assert_eq!(font_size(cx), DEFAULT_FONT_SIZE + FONT_SIZE_STEP);
        cx.simulate_keystrokes("-");
        assert_eq!(font_size(cx), DEFAULT_FONT_SIZE);
        cx.simulate_keystrokes("+ + + + + + + + + +");
        assert_eq!(font_size(cx), MAX_FONT_SIZE);
        cx.simulate_keystrokes("-");
        assert_eq!(font_size(cx), MAX_FONT_SIZE - FONT_SIZE_STEP);

        assert_eq!(theme(cx), Theme::Dark);
        cx.simulate_keystrokes("t");
        assert_eq!(theme(cx), Theme::Light);
        cx.simulate_keystrokes("t");
        assert_eq!(theme(cx), Theme::Sepia);
        cx.simulate_keystrokes("t");
        assert_eq!(theme(cx), Theme::Dark);
    }

    const CONTAINER: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>
"#;

    /// spinal に 2 つの itemref を持つ最小の OPF。
    const OPF: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="pub-id">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title>テスト本</dc:title>
    <dc:creator>Alice</dc:creator>
    <dc:language>ja</dc:language>
    <dc:identifier id="pub-id">urn:uuid:0000</dc:identifier>
  </metadata>
  <manifest>
    <item id="ch1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
    <item id="ch2" href="ch2.xhtml" media-type="application/xhtml+xml"/>
  </manifest>
  <spine>
    <itemref idref="ch1"/>
    <itemref idref="ch2"/>
  </spine>
</package>
"#;

    const CH1: &str = r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>第一章</title></head><body><p>第一章の本文</p></body></html>"#;
    const CH2: &str = r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>第二章</title></head><body><p>第二章の本文</p></body></html>"#;

    /// mimetype を Stored で先頭に書き、他を Deflated で書いた 2 章 EPUB。
    fn two_chapter_epub() -> Vec<u8> {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        writer
            .start_file(
                "mimetype",
                SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
            )
            .unwrap();
        writer.write_all(b"application/epub+zip").unwrap();
        for (path, data) in [
            ("META-INF/container.xml", CONTAINER.as_bytes()),
            ("OEBPS/content.opf", OPF.as_bytes()),
            ("OEBPS/ch1.xhtml", CH1.as_bytes()),
            ("OEBPS/ch2.xhtml", CH2.as_bytes()),
        ] {
            writer
                .start_file(
                    path,
                    SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
                )
                .unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    impl ReaderView {
        /// バイト列から直接ビューを作るテストヘルパ（一時ファイルを使わない）。
        fn from_bytes(cx: &mut Context<Self>, bytes: Vec<u8>) -> Self {
            let book = OpenedBook::open(bytes).expect("テスト用 EPUB が開けませんでした");
            let status = format!(
                "{} — 章 {}",
                book.title(),
                chapter_label(book.index(), book.total())
            );
            Self {
                path: "test.epub".into(),
                status: status.into(),
                state: ReaderState::Loaded(Box::new(book)),
                theme: Theme::Dark,
                font_size: DEFAULT_FONT_SIZE,
                toc_open: true,
                settings_path: None,
                focus_handle: cx.focus_handle(),
            }
        }
    }

    #[gpui::test]
    fn display_settings_persist_and_restore_across_views(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!(
            "openrustbooks-gpui-reader-settings-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("一時ディレクトリを作成できませんでした");
        let path = dir.join("gpui-reader.json");
        let (view, cx) = cx.add_window_view(|_, cx| {
            ReaderView::new_with_settings_path(None, Some(path.clone()), cx)
        });
        let focus_handle = cx.update(|_, app| view.read(app).focus_handle.clone());
        cx.update(|window, app| window.focus(&focus_handle, app));

        cx.simulate_keystrokes("t g +");
        cx.update(|_, app| {
            let view = view.read(app);
            assert_eq!(view.theme, Theme::Light);
            assert!(!view.toc_open);
            assert_eq!(view.font_size, DEFAULT_FONT_SIZE + FONT_SIZE_STEP);
        });

        let settings = settings::load_from_path(&path);
        assert_eq!(settings.theme, Theme::Light);
        assert!(!settings.toc_open);
        assert_eq!(settings.font_size, DEFAULT_FONT_SIZE + FONT_SIZE_STEP);

        let (restored, cx) = cx.add_window_view(|_, cx| {
            ReaderView::new_with_settings_path(None, Some(path.clone()), cx)
        });
        cx.update(|_, app| {
            let view = restored.read(app);
            assert_eq!(view.theme, Theme::Light);
            assert!(!view.toc_open);
            assert_eq!(view.font_size, DEFAULT_FONT_SIZE + FONT_SIZE_STEP);
        });
        std::fs::remove_dir_all(&dir).ok();
    }

    #[gpui::test]
    fn arrow_keys_move_chapter(cx: &mut TestAppContext) {
        let bytes = two_chapter_epub();
        let (view, cx) = cx.add_window_view(|_, cx| ReaderView::from_bytes(cx, bytes));
        let focus_handle = cx.update(|_, app| view.read(app).focus_handle.clone());
        cx.update(|window, app| window.focus(&focus_handle, app));

        let current_index = |cx: &mut gpui::VisualTestContext| {
            cx.update(|_, app| {
                view.read(app)
                    .book()
                    .expect("テスト用の本が開かれていません")
                    .index()
            })
        };

        assert_eq!(current_index(cx), 0);
        cx.simulate_keystrokes("right");
        assert_eq!(current_index(cx), 1);
        cx.simulate_keystrokes("right");
        assert_eq!(current_index(cx), 1);
        cx.simulate_keystrokes("left");
        assert_eq!(current_index(cx), 0);
    }

    #[gpui::test]
    fn g_key_toggles_toc_and_toc_lists_chapters(cx: &mut TestAppContext) {
        let bytes = two_chapter_epub();
        let (view, cx) = cx.add_window_view(|_, cx| ReaderView::from_bytes(cx, bytes));
        let focus_handle = cx.update(|_, app| view.read(app).focus_handle.clone());
        cx.update(|window, app| window.focus(&focus_handle, app));

        let toc_open =
            |cx: &mut gpui::VisualTestContext| cx.update(|_, app| view.read(app).toc_open);
        let toc_len = |cx: &mut gpui::VisualTestContext| {
            cx.update(|_, app| {
                view.read(app)
                    .book()
                    .expect("テスト用の本が開かれていません")
                    .toc()
                    .len()
            })
        };
        assert!(toc_open(cx));
        assert_eq!(toc_len(cx), 2);
        cx.simulate_keystrokes("g");
        assert!(!toc_open(cx));
        cx.simulate_keystrokes("g");
        assert!(toc_open(cx));

        view.update(cx, |view, cx| {
            view.move_to(1, cx);
            assert_eq!(
                view.book().expect("本が開かれていません").index(),
                1,
                "目次クリック相当の章移動ができませんでした"
            );
        });
    }

    #[test]
    fn oversized_epub_is_rejected_before_read() {
        let path = std::env::temp_dir().join(format!(
            "openrustbooks-gpui-oversized-{}.epub",
            std::process::id()
        ));
        let file = std::fs::File::create(&path).expect("一時ファイルを作成できませんでした");
        file.set_len(MAX_INPUT_BYTES + 1)
            .expect("スパースファイルのサイズを設定できませんでした");
        drop(file);

        let result = read_epub_bytes(path.to_str().expect("パスを変換できませんでした"));
        let _ = std::fs::remove_file(&path);
        assert_eq!(
            result.err(),
            Some(OPEN_ERROR),
            "上限超過が事前拒否されませんでした"
        );
    }
}
