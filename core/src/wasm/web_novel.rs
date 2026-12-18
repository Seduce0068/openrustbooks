//! Web 小説のローカル EPUB3 変換を JavaScript へ公開する薄い Wasm ラッパー。
//!
//! 実体は [`crate::web_novel`] の純粋 Rust 実装（外部通信なし）。
//! 呼び出し元の `wasm` モジュールが wasm32 でのみコンパイルする。

use crate::web_novel::{
    NovelChapter, NovelMetadata, WritingDirection, build_epub3_bytes, convert_aozora_ruby_to_html,
};
use wasm_bindgen::prelude::*;

/// 青空文庫形式のルビ記法（`｜漢字《かんじ》` / `漢字《かんじ》`）を
/// XML エスケープ済みの HTML `<ruby>` へ変換する。
#[wasm_bindgen]
pub fn convert_aozora_ruby_wasm(text: &str) -> String {
    convert_aozora_ruby_to_html(text)
}

/// ローカルのタイトル・著者・1 章本文から EPUB3 バイト列を生成する。
///
/// `body_text` の青空文庫ルビは自動で HTML へ変換される。外部通信は行わない。
#[wasm_bindgen]
#[allow(clippy::too_many_arguments)]
pub fn build_web_novel_epub3_wasm(
    title: &str,
    author: &str,
    chapter_title: &str,
    body_text: &str,
    vertical: bool,
) -> Result<Vec<u8>, JsValue> {
    let metadata = NovelMetadata {
        title: title.to_string(),
        author: author.to_string(),
        language: "ja".to_string(),
        identifier: String::new(),
        source_url: None,
        direction: if vertical {
            WritingDirection::VerticalRtl
        } else {
            WritingDirection::HorizontalLtr
        },
    };
    let chapter = NovelChapter {
        title: chapter_title.to_string(),
        body_text: body_text.to_string(),
    };
    build_epub3_bytes(&metadata, &[chapter]).map_err(|error| JsValue::from_str(&error.to_string()))
}
