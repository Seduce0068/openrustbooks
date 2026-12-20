//! Android 共有インテント / PWA share_target で受け取った共有 URL の本棚取り込み。

use leptos::prelude::*;

use super::status::{BookshelfStatus, url_input_error_status};
use super::web_novel::handle_web_novel_url_submit;
use crate::share_target::{
    SharedUrlInbox, extract_shared_url, extract_shared_url_from_query, query_has_share_parameter,
};
use crate::storage_bookshelf::{BookshelfItem, validate_web_novel_url_input};

const SHARED_URL_BUSY_MESSAGE: &str = "共有された URL の取得が進行中のため二重送信しませんでした。URL を入力欄に設定したので、現在の取得完了後に登録してください。";

fn clear_shared_query_from_location() {
    let Some(window) = web_sys::window() else {
        return;
    };
    let pathname = window
        .location()
        .pathname()
        .unwrap_or_else(|_| "/".to_string());
    let pathname = if pathname.is_empty() {
        "/".to_string()
    } else {
        pathname
    };
    let hash = window.location().hash().unwrap_or_default();
    let clean = format!("{pathname}{hash}");
    if let Ok(history) = window.history() {
        let _ = history.replace_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some(&clean));
    }
}

#[allow(clippy::too_many_arguments)]
fn submit_validated_shared_url(
    validated_url: String,
    items: ReadSignal<Vec<BookshelfItem>>,
    set_items: WriteSignal<Vec<BookshelfItem>>,
    set_url_input: WriteSignal<String>,
    set_url_input_invalid: WriteSignal<bool>,
    url_busy: ReadSignal<bool>,
    set_url_busy: WriteSignal<bool>,
    set_cache_revision: WriteSignal<u64>,
    set_status: WriteSignal<BookshelfStatus>,
) {
    set_url_input_invalid.set(false);
    set_url_input.set(validated_url.clone());
    if url_busy.get_untracked() {
        set_status.set(BookshelfStatus::warning(SHARED_URL_BUSY_MESSAGE));
        return;
    }
    handle_web_novel_url_submit(
        validated_url,
        items,
        set_items,
        set_url_input,
        set_url_busy,
        set_cache_revision,
        set_status,
    );
}

fn reject_shared_url_candidate(
    candidate: &str,
    set_url_input: WriteSignal<String>,
    set_url_input_invalid: WriteSignal<bool>,
    set_status: WriteSignal<BookshelfStatus>,
    message: &'static str,
) {
    set_url_input.set(candidate.to_string());
    set_url_input_invalid.set(true);
    set_status.set(url_input_error_status(message));
}

#[allow(clippy::too_many_arguments)]
fn process_shared_url(
    raw_text: &str,
    items: ReadSignal<Vec<BookshelfItem>>,
    set_items: WriteSignal<Vec<BookshelfItem>>,
    set_url_input: WriteSignal<String>,
    set_url_input_invalid: WriteSignal<bool>,
    url_busy: ReadSignal<bool>,
    set_url_busy: WriteSignal<bool>,
    set_cache_revision: WriteSignal<u64>,
    set_status: WriteSignal<BookshelfStatus>,
) {
    let trimmed = raw_text.trim();
    let candidate = extract_shared_url(trimmed).unwrap_or_else(|| trimmed.to_string());
    let candidate = candidate.trim().to_string();
    if candidate.is_empty() {
        let message = validate_web_novel_url_input("")
            .err()
            .unwrap_or("共有されたデータに URL が含まれていません。");
        reject_shared_url_candidate(
            "",
            set_url_input,
            set_url_input_invalid,
            set_status,
            message,
        );
        return;
    }
    match validate_web_novel_url_input(&candidate) {
        Ok(validated_url) => submit_validated_shared_url(
            validated_url,
            items,
            set_items,
            set_url_input,
            set_url_input_invalid,
            url_busy,
            set_url_busy,
            set_cache_revision,
            set_status,
        ),
        Err(message) => reject_shared_url_candidate(
            &candidate,
            set_url_input,
            set_url_input_invalid,
            set_status,
            message,
        ),
    }
}

#[allow(clippy::too_many_arguments)]
fn process_shared_query(
    query: &str,
    items: ReadSignal<Vec<BookshelfItem>>,
    set_items: WriteSignal<Vec<BookshelfItem>>,
    set_url_input: WriteSignal<String>,
    set_url_input_invalid: WriteSignal<bool>,
    url_busy: ReadSignal<bool>,
    set_url_busy: WriteSignal<bool>,
    set_cache_revision: WriteSignal<u64>,
    set_status: WriteSignal<BookshelfStatus>,
) -> bool {
    if !query_has_share_parameter(query) {
        return false;
    }
    let Some(candidate) = extract_shared_url_from_query(query) else {
        let message = validate_web_novel_url_input("")
            .err()
            .unwrap_or("共有されたデータに URL が含まれていません。");
        reject_shared_url_candidate(
            "",
            set_url_input,
            set_url_input_invalid,
            set_status,
            message,
        );
        return true;
    };
    match validate_web_novel_url_input(&candidate) {
        Ok(validated_url) => {
            clear_shared_query_from_location();
            submit_validated_shared_url(
                validated_url,
                items,
                set_items,
                set_url_input,
                set_url_input_invalid,
                url_busy,
                set_url_busy,
                set_cache_revision,
                set_status,
            );
            true
        }
        Err(message) => {
            reject_shared_url_candidate(
                &candidate,
                set_url_input,
                set_url_input_invalid,
                set_status,
                message,
            );
            true
        }
    }
}

pub(super) fn initialize_shared_url_intake(
    items: ReadSignal<Vec<BookshelfItem>>,
    set_items: WriteSignal<Vec<BookshelfItem>>,
    set_url_input: WriteSignal<String>,
    set_url_input_invalid: WriteSignal<bool>,
    url_busy: ReadSignal<bool>,
    set_url_busy: WriteSignal<bool>,
    set_cache_revision: WriteSignal<u64>,
    set_status: WriteSignal<BookshelfStatus>,
) {
    if let Some(window) = web_sys::window()
        && let Ok(search) = window.location().search()
    {
        let _ = process_shared_query(
            &search,
            items,
            set_items,
            set_url_input,
            set_url_input_invalid,
            url_busy,
            set_url_busy,
            set_cache_revision,
            set_status,
        );
    }

    if let Some(inbox) = use_context::<SharedUrlInbox>() {
        Effect::new(move |_| {
            if let Some(raw) = inbox.take() {
                process_shared_url(
                    &raw,
                    items,
                    set_items,
                    set_url_input,
                    set_url_input_invalid,
                    url_busy,
                    set_url_busy,
                    set_cache_revision,
                    set_status,
                );
            }
        });
    }
}
