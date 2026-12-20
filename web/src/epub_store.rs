//! EPUB バイト列の IndexedDB 永続化（fail-closed）。
//!
//! DB 名 `openrustbooks-epub-cache`、object store `epubs`、
//! キーは本棚アイテム ID。値は EPUB バイト列（`Uint8Array`）をそのまま保存する。

/// EPUB キャッシュ用 IndexedDB のデータベース名。
pub(crate) const EPUB_CACHE_DB_NAME: &str = "openrustbooks-epub-cache";

/// EPUB キャッシュ用 object store 名。
pub(crate) const EPUB_CACHE_STORE_NAME: &str = "epubs";

/// EPUB キャッシュ用 IndexedDB のバージョン。
pub(crate) const EPUB_CACHE_DB_VERSION: u32 = 1;

/// IndexedDB 永続化の失敗種別。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EpubPersistenceError {
    /// IndexedDB 非対応・利用不可（プライベートモード制限など）。
    Unsupported,
    /// 容量超過（`QuotaExceededError` 等）。
    QuotaExceeded,
    /// その他の保存・読み取り失敗。
    Failed,
}

impl EpubPersistenceError {
    /// ユーザーへ表示する固定文言を返す（内部エラー詳細は出さない）。
    pub(crate) fn user_message(self) -> &'static str {
        match self {
            Self::Unsupported => {
                "IndexedDB を利用できないため EPUB はメモリ内のみに保持されます（リロード後に失われる可能性があります）。"
            }
            Self::QuotaExceeded => {
                "ストレージ容量が不足しているため EPUB を保存できませんでした。メモリ内のみに保持されます（リロード後に失われる可能性があります）。"
            }
            Self::Failed => {
                "EPUB の IndexedDB 保存に失敗したため、メモリ内のみに保持されます（リロード後に失われる可能性があります）。"
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod wasm_impl {
    use super::{
        EPUB_CACHE_DB_NAME, EPUB_CACHE_DB_VERSION, EPUB_CACHE_STORE_NAME, EpubPersistenceError,
    };
    use wasm_bindgen::{JsCast, JsValue};
    use wasm_bindgen_futures::JsFuture;
    use web_sys::{IdbDatabase, IdbOpenDbRequest, IdbRequest, IdbTransaction, IdbTransactionMode};

    thread_local! {
        static IDB_CONNECTION: std::cell::RefCell<Option<IdbDatabase>> =
            const { std::cell::RefCell::new(None) };
    }

    fn invalidate_connection() {
        IDB_CONNECTION.with(|connection| {
            connection.borrow_mut().take();
        });
    }

    fn js_error_name(value: &JsValue) -> String {
        js_sys::Reflect::get(value, &JsValue::from_str("name"))
            .ok()
            .and_then(|name| name.as_string())
            .unwrap_or_default()
    }

    fn classify_js_error(value: &JsValue) -> EpubPersistenceError {
        let name = js_error_name(value);
        if matches!(
            name.as_str(),
            "QuotaExceededError" | "NS_ERROR_DOM_QUOTA_REACHED"
        ) || value
            .as_string()
            .is_some_and(|message| message.contains("QuotaExceeded"))
        {
            return EpubPersistenceError::QuotaExceeded;
        }
        if matches!(
            name.as_str(),
            "SecurityError" | "NotSupportedError" | "InvalidAccessError"
        ) {
            return EpubPersistenceError::Unsupported;
        }
        EpubPersistenceError::Failed
    }

    fn error_reason_from_request(request: &IdbRequest, fallback: &str) -> JsValue {
        request
            .error()
            .ok()
            .flatten()
            .map(JsValue::from)
            .unwrap_or_else(|| JsValue::from_str(fallback))
    }

    fn error_reason_from_transaction(transaction: &IdbTransaction, fallback: &str) -> JsValue {
        transaction
            .error()
            .map(JsValue::from)
            .unwrap_or_else(|| JsValue::from_str(fallback))
    }

    fn open_request_promise(request: &IdbOpenDbRequest) -> js_sys::Promise {
        let request = request.clone();
        js_sys::Promise::new(&mut |resolve, reject| {
            let upgrade_request = request.clone();
            let on_upgrade =
                wasm_bindgen::closure::Closure::once_into_js(move |_: web_sys::Event| {
                    if let Ok(result) = upgrade_request.result()
                        && let Ok(database) = result.dyn_into::<IdbDatabase>()
                    {
                        let _ = database.create_object_store(EPUB_CACHE_STORE_NAME);
                    }
                });
            request.set_onupgradeneeded(Some(on_upgrade.unchecked_ref()));

            let success_request = request.clone();
            let success_resolve = resolve.clone();
            let success_reject = reject.clone();
            let on_success =
                wasm_bindgen::closure::Closure::once_into_js(move |_: web_sys::Event| {
                    match success_request.result() {
                        Ok(value) => {
                            let _ = success_resolve.call1(&JsValue::NULL, &value);
                        }
                        Err(error) => {
                            let _ = success_reject.call1(&JsValue::UNDEFINED, &error);
                        }
                    }
                });
            request.set_onsuccess(Some(on_success.unchecked_ref()));

            let error_request = request.clone();
            let error_reject = reject;
            let on_error =
                wasm_bindgen::closure::Closure::once_into_js(move |_: web_sys::Event| {
                    let reason = error_reason_from_request(&error_request, "IndexedDB open failed");
                    let _ = error_reject.call1(&JsValue::UNDEFINED, &reason);
                });
            request.set_onerror(Some(on_error.unchecked_ref()));
        })
    }

    fn request_promise(request: &IdbRequest) -> js_sys::Promise {
        let request = request.clone();
        js_sys::Promise::new(&mut |resolve, reject| {
            let success_request = request.clone();
            let success_resolve = resolve;
            let success_reject = reject.clone();
            let on_success =
                wasm_bindgen::closure::Closure::once_into_js(move |_: web_sys::Event| {
                    match success_request.result() {
                        Ok(value) => {
                            let _ = success_resolve.call1(&JsValue::NULL, &value);
                        }
                        Err(error) => {
                            let _ = success_reject.call1(&JsValue::UNDEFINED, &error);
                        }
                    }
                });
            request.set_onsuccess(Some(on_success.unchecked_ref()));

            let error_request = request.clone();
            let error_reject = reject;
            let on_error =
                wasm_bindgen::closure::Closure::once_into_js(move |_: web_sys::Event| {
                    let reason =
                        error_reason_from_request(&error_request, "IndexedDB request failed");
                    let _ = error_reject.call1(&JsValue::UNDEFINED, &reason);
                });
            request.set_onerror(Some(on_error.unchecked_ref()));
        })
    }

    fn transaction_done_promise(transaction: &IdbTransaction) -> js_sys::Promise {
        let transaction = transaction.clone();
        js_sys::Promise::new(&mut |resolve, reject| {
            let complete_resolve = resolve;
            let on_complete =
                wasm_bindgen::closure::Closure::once_into_js(move |_: web_sys::Event| {
                    let _ = complete_resolve.call0(&JsValue::UNDEFINED);
                });
            transaction.set_oncomplete(Some(on_complete.unchecked_ref()));

            let error_transaction = transaction.clone();
            let error_reject = reject.clone();
            let on_error =
                wasm_bindgen::closure::Closure::once_into_js(move |_: web_sys::Event| {
                    let reason = error_reason_from_transaction(
                        &error_transaction,
                        "IndexedDB transaction failed",
                    );
                    let _ = error_reject.call1(&JsValue::UNDEFINED, &reason);
                });
            transaction.set_onerror(Some(on_error.unchecked_ref()));

            let abort_transaction = transaction.clone();
            let abort_reject = reject;
            let on_abort =
                wasm_bindgen::closure::Closure::once_into_js(move |_: web_sys::Event| {
                    let reason = error_reason_from_transaction(
                        &abort_transaction,
                        "IndexedDB transaction aborted",
                    );
                    let _ = abort_reject.call1(&JsValue::UNDEFINED, &reason);
                });
            transaction.set_onabort(Some(on_abort.unchecked_ref()));
        })
    }

    async fn open_database() -> Result<IdbDatabase, EpubPersistenceError> {
        if let Some(database) = IDB_CONNECTION.with(|connection| connection.borrow().clone()) {
            return Ok(database);
        }
        let window = web_sys::window().ok_or(EpubPersistenceError::Failed)?;
        let factory = window
            .indexed_db()
            .map_err(|error| classify_js_error(&error))?
            .ok_or(EpubPersistenceError::Unsupported)?;
        let request = factory
            .open_with_u32(EPUB_CACHE_DB_NAME, EPUB_CACHE_DB_VERSION)
            .map_err(|error| classify_js_error(&error))?;
        let value = JsFuture::from(open_request_promise(&request))
            .await
            .map_err(|error| classify_js_error(&error))?;
        let database: IdbDatabase = value.dyn_into().map_err(|_| EpubPersistenceError::Failed)?;
        IDB_CONNECTION.with(|connection| {
            *connection.borrow_mut() = Some(database.clone());
        });
        Ok(database)
    }

    async fn execute_delete(database: &IdbDatabase, id: &str) -> Result<(), EpubPersistenceError> {
        let transaction = database
            .transaction_with_str_and_mode(EPUB_CACHE_STORE_NAME, IdbTransactionMode::Readwrite)
            .map_err(|error| classify_js_error(&error))?;
        let done = transaction_done_promise(&transaction);
        let store = transaction
            .object_store(EPUB_CACHE_STORE_NAME)
            .map_err(|error| classify_js_error(&error))?;
        store
            .delete(&JsValue::from_str(id))
            .map_err(|error| classify_js_error(&error))?;
        JsFuture::from(done)
            .await
            .map_err(|error| classify_js_error(&error))?;
        Ok(())
    }

    pub(super) async fn put_epub(id: &str, bytes: &[u8]) -> Result<(), EpubPersistenceError> {
        if id.trim().is_empty() || bytes.is_empty() {
            return Err(EpubPersistenceError::Failed);
        }
        let database = open_database().await?;
        let result: Result<(), EpubPersistenceError> = async {
            let transaction = database
                .transaction_with_str_and_mode(EPUB_CACHE_STORE_NAME, IdbTransactionMode::Readwrite)
                .map_err(|error| classify_js_error(&error))?;
            let done = transaction_done_promise(&transaction);
            let store = transaction
                .object_store(EPUB_CACHE_STORE_NAME)
                .map_err(|error| classify_js_error(&error))?;
            let array = js_sys::Uint8Array::from(bytes);
            store
                .put_with_key(&array, &JsValue::from_str(id))
                .map_err(|error| classify_js_error(&error))?;
            JsFuture::from(done)
                .await
                .map_err(|error| classify_js_error(&error))?;
            Ok(())
        }
        .await;
        if result.is_err() {
            invalidate_connection();
        }
        result
    }

    pub(super) async fn get_epub(id: &str) -> Result<Option<Vec<u8>>, EpubPersistenceError> {
        if id.trim().is_empty() {
            return Ok(None);
        }
        let database = open_database().await?;
        let result: Result<Option<Vec<u8>>, EpubPersistenceError> = async {
            let transaction = database
                .transaction_with_str_and_mode(EPUB_CACHE_STORE_NAME, IdbTransactionMode::Readonly)
                .map_err(|error| classify_js_error(&error))?;
            let store = transaction
                .object_store(EPUB_CACHE_STORE_NAME)
                .map_err(|error| classify_js_error(&error))?;
            let request = store
                .get(&JsValue::from_str(id))
                .map_err(|error| classify_js_error(&error))?;
            let value = JsFuture::from(request_promise(&request))
                .await
                .map_err(|error| classify_js_error(&error))?;
            if value.is_null() || value.is_undefined() {
                return Ok(None);
            }
            if let Ok(array) = value.clone().dyn_into::<js_sys::Uint8Array>() {
                return Ok(Some(array.to_vec()));
            }
            if value.clone().dyn_into::<js_sys::ArrayBuffer>().is_ok() {
                return Ok(Some(js_sys::Uint8Array::new(&value).to_vec()));
            }
            Err(EpubPersistenceError::Failed)
        }
        .await;
        if result.is_err() {
            invalidate_connection();
        }
        result
    }

    pub(super) async fn delete_epub(id: &str) -> Result<(), EpubPersistenceError> {
        if id.trim().is_empty() {
            return Ok(());
        }
        let database = open_database().await?;
        let result = execute_delete(&database, id).await;
        if result.is_err() {
            invalidate_connection();
        }
        result
    }

    pub(super) async fn get_all_keys() -> Result<Vec<String>, EpubPersistenceError> {
        let database = open_database().await?;
        let result: Result<Vec<String>, EpubPersistenceError> = async {
            let transaction = database
                .transaction_with_str_and_mode(EPUB_CACHE_STORE_NAME, IdbTransactionMode::Readonly)
                .map_err(|error| classify_js_error(&error))?;
            let store = transaction
                .object_store(EPUB_CACHE_STORE_NAME)
                .map_err(|error| classify_js_error(&error))?;
            let request = store
                .get_all_keys()
                .map_err(|error| classify_js_error(&error))?;
            let value = JsFuture::from(request_promise(&request))
                .await
                .map_err(|error| classify_js_error(&error))?;
            let array = value
                .dyn_into::<js_sys::Array>()
                .map_err(|_| EpubPersistenceError::Failed)?;
            let mut keys = Vec::with_capacity(array.length() as usize);
            for item in array.iter() {
                if let Some(key) = item.as_string() {
                    keys.push(key);
                }
            }
            Ok(keys)
        }
        .await;
        if result.is_err() {
            invalidate_connection();
        }
        result
    }
}

#[cfg(target_arch = "wasm32")]
pub(crate) async fn put_epub(id: &str, bytes: &[u8]) -> Result<(), EpubPersistenceError> {
    wasm_impl::put_epub(id, bytes).await
}

#[cfg(target_arch = "wasm32")]
pub(crate) async fn get_epub(id: &str) -> Result<Option<Vec<u8>>, EpubPersistenceError> {
    wasm_impl::get_epub(id).await
}

#[cfg(target_arch = "wasm32")]
pub(crate) async fn delete_epub(id: &str) -> Result<(), EpubPersistenceError> {
    wasm_impl::delete_epub(id).await
}

#[cfg(target_arch = "wasm32")]
pub(crate) async fn get_all_keys() -> Result<Vec<String>, EpubPersistenceError> {
    wasm_impl::get_all_keys().await
}

#[cfg(test)]
mod tests {
    use super::{
        EPUB_CACHE_DB_NAME, EPUB_CACHE_DB_VERSION, EPUB_CACHE_STORE_NAME, EpubPersistenceError,
    };

    #[test]
    fn epub_store_constants_match_contract() {
        assert_eq!(EPUB_CACHE_DB_NAME, "openrustbooks-epub-cache");
        assert_eq!(EPUB_CACHE_STORE_NAME, "epubs");
        assert_eq!(EPUB_CACHE_DB_VERSION, 1);
    }

    #[test]
    fn persistence_error_messages_are_user_facing_and_mention_fallback() {
        for error in [
            EpubPersistenceError::Unsupported,
            EpubPersistenceError::QuotaExceeded,
            EpubPersistenceError::Failed,
        ] {
            let message = error.user_message();
            assert!(message.contains("メモリ内"));
            assert!(message.contains("リロード後"));
        }
        assert!(
            EpubPersistenceError::QuotaExceeded
                .user_message()
                .contains("容量")
        );
        assert!(
            EpubPersistenceError::Unsupported
                .user_message()
                .contains("IndexedDB")
        );
    }
}
