//! Bookshelf import panel component (backup import, URL registration, and converter).

use leptos::prelude::*;

use super::import::handle_backup_file_selection;
use super::status::{BookshelfStatus, url_input_error_status};
use super::web_novel::handle_web_novel_url_submit;
use crate::converter::{WebNovelConverter, event_input_value};
use crate::storage_bookshelf::{
    BackupImportLimit, BookshelfItem, load_backup_import_limit, save_backup_import_limit,
    validate_web_novel_url_input,
};

#[component]
pub(super) fn BookshelfImportPanel(
    import_open: ReadSignal<bool>,
    items: ReadSignal<Vec<BookshelfItem>>,
    set_items: WriteSignal<Vec<BookshelfItem>>,
    set_cache_revision: WriteSignal<u64>,
    set_status: WriteSignal<BookshelfStatus>,
) -> impl IntoView {
    let initial_import_limit = load_backup_import_limit();
    let (import_limit, set_import_limit) = signal(initial_import_limit);
    let (custom_mib_input, set_custom_mib_input) = signal(match initial_import_limit {
        BackupImportLimit::Custom(mib) => mib.to_string(),
        _ => "128".to_string(),
    });
    let (import_busy, set_import_busy) = signal(false);
    let (url_input, set_url_input) = signal(String::new());
    let (url_input_invalid, set_url_input_invalid) = signal(false);
    let (url_busy, set_url_busy) = signal(false);

    #[cfg(target_arch = "wasm32")]
    super::share::initialize_shared_url_intake(
        items,
        set_items,
        set_url_input,
        set_url_input_invalid,
        url_busy,
        set_url_busy,
        set_cache_revision,
        set_status,
    );

    view! {
        <div
            id="bookshelf-import-panel"
            class="bookshelf-import-panel"
            hidden=move || !import_open.get()
        >
            <div class="bookshelf-import-controls">
                <label class="bookshelf-import-limit-label" for="bookshelf-import-limit">
                    <span>"取り込み上限"</span>
                    <select
                        id="bookshelf-import-limit"
                        class="bookshelf-import-limit-select"
                        prop:value=move || import_limit.get().select_value()
                        on:change=move |ev| {
                            let val = event_input_value(&ev);
                            let custom_mib = BackupImportLimit::parse_custom_mib(
                                &custom_mib_input.get_untracked(),
                            )
                            .unwrap_or(128);
                            let next =
                                BackupImportLimit::from_select_value(&val, custom_mib);
                            set_import_limit.set(next);
                            save_backup_import_limit(next);
                        }
                    >
                        <option value="64">"64 MiB（標準）"</option>
                        <option value="256">"256 MiB（大きめ）"</option>
                        <option value="512">"512 MiB（大容量）"</option>
                        <option value="1024">"1 GiB"</option>
                        <option value="unlimited">"制限なし（自己責任）"</option>
                        <option value="custom">"カスタム（MiB 指定）"</option>
                    </select>
                </label>

                <Show when=move || matches!(import_limit.get(), BackupImportLimit::Custom(_))>
                    <label
                        class="bookshelf-import-custom-label"
                        for="bookshelf-import-limit-custom"
                    >
                        <input
                            id="bookshelf-import-limit-custom"
                            class="bookshelf-import-custom-input"
                            type="number"
                            inputmode="numeric"
                            min="1"
                            max="4096"
                            step="1"
                            aria-label="カスタム取り込み上限（MiB）"
                            prop:value=move || custom_mib_input.get()
                            on:input=move |ev| {
                                let raw = event_input_value(&ev);
                                set_custom_mib_input.set(raw.clone());
                                if let Some(mib) = BackupImportLimit::parse_custom_mib(&raw) {
                                    let next = BackupImportLimit::Custom(mib);
                                    set_import_limit.set(next);
                                    save_backup_import_limit(next);
                                }
                            }
                            on:change=move |ev| {
                                let raw = event_input_value(&ev);
                                if let Some(mib) = BackupImportLimit::parse_custom_mib(&raw) {
                                    let next = BackupImportLimit::Custom(mib);
                                    set_custom_mib_input.set(mib.to_string());
                                    set_import_limit.set(next);
                                    save_backup_import_limit(next);
                                } else if let BackupImportLimit::Custom(current) =
                                    import_limit.get_untracked()
                                {
                                    set_custom_mib_input.set(current.to_string());
                                }
                            }
                        />
                        <span>"MiB"</span>
                    </label>
                </Show>

                <label
                    class="btn btn-primary bookshelf-import-label"
                    for="bookshelf-backup-import"
                    data-busy=move || if import_busy.get() { "true" } else { "false" }
                    aria-busy=move || if import_busy.get() { "true" } else { "false" }
                >
                    {move || {
                        if import_busy.get() {
                            "バックアップ解析中…"
                        } else {
                            "バックアップ取込（JSON / ZIP）"
                        }
                    }}
                    <input
                        id="bookshelf-backup-import"
                        class="visually-hidden"
                        type="file"
                        accept=".json,.zip,application/json,application/zip"
                        disabled=move || import_busy.get()
                        on:change=move |ev| {
                            handle_backup_file_selection(
                                ev,
                                import_limit.get_untracked(),
                                import_busy,
                                set_import_busy,
                                items,
                                set_items,
                                set_cache_revision,
                                set_status,
                            )
                        }
                    />
                </label>
            </div>

            <Show when=move || import_limit.get().needs_memory_warning()>
                <p
                    id="bookshelf-import-limit-warning"
                    class="bookshelf-import-warning"
                    role="note"
                >
                    "注意: 256 MiB 以上または「制限なし」を選択中は、端末メモリや WASM / WebView の上限を超えるファイルで読み込みが失敗する場合があります。"
                </p>
            </Show>

            <form
                id="bookshelf-url-form"
                class="bookshelf-url-form"
                novalidate=true
                on:submit=move |ev: web_sys::SubmitEvent| {
                    ev.prevent_default();
                    if url_busy.get_untracked() {
                        return;
                    }
                    let raw = url_input.get_untracked();
                    match validate_web_novel_url_input(&raw) {
                        Ok(validated_url) => {
                            set_url_input_invalid.set(false);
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
                        Err(msg) => {
                            set_url_input_invalid.set(true);
                            set_status.set(url_input_error_status(msg));
                        }
                    }
                }
            >
                <div class="bookshelf-url-input-wrap">
                    <label class="visually-hidden" for="bookshelf-url-input">
                        "Web 小説 URL を登録・取得"
                    </label>
                    <input
                        id="bookshelf-url-input"
                        class="bookshelf-url-input"
                        type="url"
                        inputmode="url"
                        placeholder="Web 小説 URL（https://ncode.syosetu.com/... や https://kakuyomu.jp/...）"
                        aria-invalid=move || if url_input_invalid.get() { "true" } else { "false" }
                        aria-describedby="bookshelf-status"
                        prop:value=move || url_input.get()
                        on:input=move |ev| {
                            set_url_input.set(event_input_value(&ev));
                            if url_input_invalid.get_untracked() {
                                set_url_input_invalid.set(false);
                            }
                        }
                    />
                </div>
                <button
                    id="bookshelf-url-submit"
                    type="submit"
                    class="btn btn-primary bookshelf-url-submit"
                    disabled=move || url_busy.get()
                >
                    {move || if url_busy.get() { "取得中…" } else { "URL 登録・取得" }}
                </button>
            </form>
            <WebNovelConverter/>
        </div>
    }
}
