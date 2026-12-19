//! Web 小説のローカル EPUB3 変換を JavaScript へ公開する薄い Wasm ラッパー。
//!
//! 実体は [`crate::web_novel`] の純粋 Rust 実装（外部通信なし）。
//! 呼び出し元の `wasm` モジュールが wasm32 でのみコンパイルする。

use crate::web_novel::{
    NovelChapter, NovelMetadata, WritingDirection, build_epub3_bytes, convert_aozora_ruby_to_html,
    split_novel_chapters,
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

/// ローカルのタイトル・著者・本文から EPUB3 バイト列を生成する。
///
/// `auto_split` が `true` の場合は本文を見出しで複数章へ自動分割する。
/// `auto_split` が `false` の場合は従来どおり 1 章として出力する。
#[wasm_bindgen]
#[allow(clippy::too_many_arguments)]
pub fn build_web_novel_epub3_auto_chapters_wasm(
    title: &str,
    author: &str,
    chapter_title: &str,
    body_text: &str,
    vertical: bool,
    auto_split: bool,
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
    let chapters = if auto_split {
        let mut chapters = split_novel_chapters(body_text, chapter_title);
        if chapters.is_empty() {
            chapters.push(NovelChapter {
                title: chapter_title.to_string(),
                body_text: body_text.to_string(),
            });
        }
        chapters
    } else {
        vec![NovelChapter {
            title: chapter_title.to_string(),
            body_text: body_text.to_string(),
        }]
    };
    build_epub3_bytes(&metadata, &chapters).map_err(|error| JsValue::from_str(&error.to_string()))
}

/// WebNovelReader バックアップ JSON を解析し、書籍データと EPUB3 バイト列を返す。
#[wasm_bindgen]
pub fn import_web_novel_backup_json_wasm(raw: &str, vertical: bool) -> Result<JsValue, JsValue> {
    let report = crate::novel_archive::import_web_novel_backup_json(raw, vertical)
        .map_err(|error| JsValue::from_str(&error.to_string()))?;
    serde_wasm_bindgen::to_value(&report)
        .map_err(|_| JsValue::from_str(super::SERIALIZATION_FAILED_MESSAGE))
}

/// WebNovelReader バックアップ ZIP を解析し、書籍データと EPUB3 バイト列を返す。
#[wasm_bindgen]
pub fn import_web_novel_backup_zip_wasm(
    bytes: &[u8],
    fallback_title: &str,
    vertical: bool,
) -> Result<JsValue, JsValue> {
    let report = crate::novel_archive::import_web_novel_backup_zip(bytes, fallback_title, vertical)
        .map_err(|error| JsValue::from_str(&error.to_string()))?;
    serde_wasm_bindgen::to_value(&report)
        .map_err(|_| JsValue::from_str(super::SERIALIZATION_FAILED_MESSAGE))
}

fn parse_wasm_max_bytes(max_bytes: Option<f64>) -> Result<Option<usize>, JsValue> {
    match max_bytes {
        None => Ok(None),
        Some(value) => {
            if !value.is_finite() || value < 0.0 {
                return Err(JsValue::from_str("取り込みサイズ上限が不正です"));
            }
            if value >= usize::MAX as f64 {
                Ok(Some(usize::MAX))
            } else {
                Ok(Some(value.floor() as usize))
            }
        }
    }
}

/// 任意のサイズ上限を指定して WebNovelReader バックアップ JSON を解析する。
#[wasm_bindgen]
pub fn import_web_novel_backup_json_with_limit_wasm(
    raw: &str,
    vertical: bool,
    max_bytes: Option<f64>,
) -> Result<JsValue, JsValue> {
    let limit = parse_wasm_max_bytes(max_bytes)?;
    let report =
        crate::novel_archive::import_web_novel_backup_json_with_limit(raw, vertical, limit)
            .map_err(|error| JsValue::from_str(&error.to_string()))?;
    serde_wasm_bindgen::to_value(&report)
        .map_err(|_| JsValue::from_str(super::SERIALIZATION_FAILED_MESSAGE))
}

/// 任意のサイズ上限を指定して WebNovelReader バックアップ ZIP を解析する。
#[wasm_bindgen]
pub fn import_web_novel_backup_zip_with_limit_wasm(
    bytes: &[u8],
    fallback_title: &str,
    vertical: bool,
    max_bytes: Option<f64>,
) -> Result<JsValue, JsValue> {
    let limit = parse_wasm_max_bytes(max_bytes)?;
    let report = crate::novel_archive::import_web_novel_backup_zip_with_limit(
        bytes,
        fallback_title,
        vertical,
        limit,
    )
    .map_err(|error| JsValue::from_str(&error.to_string()))?;
    serde_wasm_bindgen::to_value(&report)
        .map_err(|_| JsValue::from_str(super::SERIALIZATION_FAILED_MESSAGE))
}
