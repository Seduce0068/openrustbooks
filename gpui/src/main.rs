//! openrustbooks GPUI viewer (prototype).
//!
//! Kept outside the root Cargo workspace so the existing Tauri/Android/PWA
//! gates and MSRV 1.95 stay untouched. See
//! docs/decisions/0354-gpui-viewer-prototype.md.

mod book;
mod reader;
mod settings;

use gpui::{App, Bounds, WindowBounds, WindowOptions, prelude::*, px, size};
use gpui_platform::application;

use reader::ReaderView;

/// Environment fallback for the EPUB path (same name as the CLI argument).
pub const EPUB_PATH_ENV: &str = "OPENRUSTBOOKS_EPUB";

fn main() {
    let path = std::env::args()
        .nth(1)
        .or_else(|| std::env::var(EPUB_PATH_ENV).ok());

    application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1000.), px(760.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some("openrustbooks — GPUI".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |window, cx| {
                let view = cx.new(|cx| ReaderView::new(path.clone(), cx));
                let focus_handle = view.read(cx).focus_handle.clone();
                window.focus(&focus_handle, cx);
                view
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
