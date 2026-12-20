//! UI-independent drawing models and the Android GPUI root view.
//!
//! The view models in this module compile and test on every host target. The
//! concrete GPUI root view is compiled only for Android with the `mobile`
//! feature, and connects `gpui_mobile::gpui` to these host-tested snapshots.

pub mod bookmark_tts;
pub mod bookshelf_view;
pub mod reader_view;
pub mod theme_palette;
pub mod view_model;

#[cfg(all(target_os = "android", feature = "mobile"))]
pub mod gpui_view;

#[cfg(test)]
mod bookmark_tts_tests;

#[cfg(test)]
mod web_novel_view_tests;

pub use bookmark_tts::TtsView;
pub use bookshelf_view::{BookshelfBookView, BookshelfView, WebNovelView};
pub use reader_view::{ReaderView, TocItemView};
pub use theme_palette::ThemePalette;
pub use view_model::{AppViewModel, SafeAreaView, UiAction, UiEffect, UiError, UiSnapshot};
