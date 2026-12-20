//! settings module (split from web/src/lib.rs).

mod ai_section;
mod editor_reader_section;
#[cfg(test)]
mod tests;

use crate::config::{
    SettingsView, config_fetch_status_message, fetch_config, input_checked, input_value,
    save_config,
};
use crate::converter::split_rules;
#[cfg(target_arch = "wasm32")]
use crate::reader_settings::{
    READER_SETTINGS_INIT_FAILED_MESSAGE, apply_reader_settings_from_config,
};
use ai_section::AiSettingsSection;
use editor_reader_section::{EditorSettingsSection, ReaderSettingsSection, StorageSettingsSection};
use leptos::prelude::*;

/// デスクトップ `config.toml` 向けの未配線・未接続項目を画面へ出すか。
///
/// ブラウザ単体（IPC 失敗）と Android WebView では機能する設定に絞り、
/// デスクトップの Tauri 実行時のみ既存の正直表示を維持する。
fn desktop_config_ui_available(editable: bool, user_agent: Option<&str>) -> bool {
    if !editable {
        return false;
    }
    !user_agent.is_some_and(|ua| ua.to_ascii_lowercase().contains("android"))
}

fn current_desktop_config_ui_available(editable: bool) -> bool {
    #[cfg(target_arch = "wasm32")]
    let user_agent = web_sys::window().and_then(|window| window.navigator().user_agent().ok());
    #[cfg(not(target_arch = "wasm32"))]
    let user_agent: Option<String> = None;
    desktop_config_ui_available(editable, user_agent.as_deref())
}

/// Settings form component。
///
/// browser は fetch 失敗で readonly / disabled / 常時説明のまま（ADR-0193 / 0253）。
/// desktop は `get_config` の IPC 成功を権威に編集可能へ切り替え、
/// `ConfigPatch.expected` による CAS で保存する。
#[component]
pub(crate) fn SettingsForm() -> impl IntoView {
    let status = RwSignal::new(String::new());
    let config = RwSignal::new(Option::<SettingsView>::None);
    let fetch_error_code = RwSignal::new(Option::<String>::None);
    let editable = RwSignal::new(false);
    let show_unwired = Signal::derive(move || current_desktop_config_ui_available(editable.get()));
    let saving = RwSignal::new(false);
    let revision = RwSignal::new(0u64);
    let app_update_checking = RwSignal::new(false);
    let app_update_status = RwSignal::new(String::new());
    let app_update_release_url = RwSignal::new(Option::<String>::None);
    let app_update_apk_url = RwSignal::new(Option::<String>::None);
    let app_update_browser_guide = RwSignal::new(false);
    let app_update_browser_only = !crate::app_update::is_tauri_runtime();

    Effect::new(move |_| {
        wasm_bindgen_futures::spawn_local(async move {
            match fetch_config().await {
                Ok(cfg) => {
                    revision.set(cfg.revision);
                    config.set(Some(cfg));
                    editable.set(true);
                }
                Err(error) => {
                    status.set(config_fetch_status_message(&error.code).to_string());
                    fetch_error_code.set(Some(error.code));
                }
            }
        });
    });

    let on_reload = move |_event: web_sys::MouseEvent| {
        if saving.get_untracked() {
            return;
        }
        saving.set(true);
        wasm_bindgen_futures::spawn_local(async move {
            match fetch_config().await {
                Ok(cfg) => {
                    revision.set(cfg.revision);
                    config.set(Some(cfg));
                    editable.set(true);
                    fetch_error_code.set(None);
                    status.set("設定を再読み込みしました。".to_string());
                }
                Err(error) => {
                    status.set(config_fetch_status_message(&error.code).to_string());
                    fetch_error_code.set(Some(error.code));
                }
            }
            saving.set(false);
        });
    };

    let on_save = move |_event: web_sys::MouseEvent| {
        if saving.get_untracked() {
            return;
        }
        saving.set(true);
        let Some(view) = config.get_untracked() else {
            let code = fetch_error_code
                .get_untracked()
                .unwrap_or_else(|| "desktop only".to_string());
            status.set(config_fetch_status_message(&code).to_string());
            saving.set(false);
            return;
        };
        wasm_bindgen_futures::spawn_local(async move {
            match save_config(&view).await {
                Ok(updated) => {
                    // See ADR-0217
                    #[cfg(target_arch = "wasm32")]
                    let init_failed = matches!(
                        apply_reader_settings_from_config(&updated.reader),
                        Some(Err(()))
                    );
                    revision.set(updated.revision);
                    config.set(Some(updated));
                    #[cfg(target_arch = "wasm32")]
                    if init_failed {
                        status.set(READER_SETTINGS_INIT_FAILED_MESSAGE.to_string());
                    } else {
                        status.set("設定を保存しました。".to_string());
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    status.set("設定を保存しました。".to_string());
                }
                Err(error) => status.set(error.status_message().to_string()),
            }
            saving.set(false);
        });
    };

    view! {
        <form class="settings-form">
            <Show when=move || !editable.get()>
                <p class="settings-notice">"ブラウザ版は表示のみです。設定の変更・保存はデスクトップ版で行ってください。"</p>
            </Show>
            <p class="settings-notice" role="status" aria-live="polite">{move || status.get()}</p>
            <p class="settings-revision">
                "Revision: "
                <span id="settings-revision">{move || revision.get().to_string()}</span>
            </p>
            <section>
                <h3>"一般設定"</h3>
                <Show when=move || show_unwired.get()>
                    <label for="settings-language">"言語"</label>
                    <input id="settings-language" type="text" readonly=true prop:disabled=move || saving.get()
                        prop:value=move || config.get().map(|v| v.general.language).unwrap_or_default()/>
                    <label for="settings-theme">"テーマ"</label>
                    <input id="settings-theme" type="text" readonly=true prop:disabled=move || saving.get()
                        prop:value=move || config.get().map(|v| v.general.theme).unwrap_or_default()/>
                    <label for="settings-log-level">"ログレベル"</label>
                    <input id="settings-log-level" type="text" readonly=true prop:disabled=move || saving.get()
                        prop:value=move || config.get().map(|v| v.general.log_level).unwrap_or_default()/>
                    <p class="settings-notice">"言語・テーマ・ログレベル: 未配線（表示言語・UI テーマ・ログ出力へは反映されません。設定画面には現在値を表示します）"</p>
                </Show>
                <p class="settings-notice">"テレメトリ: なし（外部へのデータ送信機能は搭載していません）"</p>
                // ADR-0222 / R6 A05 / ADR-0282: updater は未実装（plugin 未登録）のため、
                // check_updates は editable トグルを置かず固定文言で正直に表示する。
                // 値は DTO 往復のため view に残すが、desktop の merge_secrets() が
                // 現在値を復元し JS 側の変更を無視する（ADR-0277）。
                <p class="settings-notice">"更新: GitHub Releases で配布（Android は Obtainium 対応／アプリ内自動更新は未実装。手動でのアップデート確認は下のボタンから行えます）"</p>
                <button
                    id="settings-app-update-check"
                    type="button"
                    class="btn btn-secondary"
                    disabled=move || app_update_checking.get()
                    on:click=move |_| {
                        crate::app_update::start_app_update_check(
                            app_update_checking,
                            app_update_status,
                            app_update_release_url,
                            app_update_apk_url,
                            app_update_browser_guide,
                        );
                    }
                >
                    {move || if app_update_checking.get() { "確認中…" } else { "アップデートを確認" }}
                </button>
                <p
                    id="settings-app-update-status"
                    class="settings-notice"
                    role="status"
                    aria-live="polite"
                    data-browser-guide=move || if app_update_browser_guide.get() { "true" } else { "false" }
                >
                    {move || app_update_status.get()}
                </p>
                <Show when=move || app_update_browser_only && !app_update_browser_guide.get()>
                    <p class="settings-notice">"ブラウザ単独環境ではアプリ内のアップデート確認は利用できません。GitHub Releases ページで最新版を確認してください。"</p>
                </Show>
                <Show when=move || app_update_browser_only>
                    <p>
                        <a
                            href=crate::app_update::GITHUB_RELEASES_URL
                            target="_blank"
                            rel="noopener noreferrer"
                        >
                            "GitHub Releases ページを開く"
                        </a>
                    </p>
                </Show>
                <Show when=move || !app_update_browser_only && app_update_release_url.get().is_some()>
                    <p>
                        <a
                            href=move || app_update_release_url.get().unwrap_or_default()
                            target="_blank"
                            rel="noopener noreferrer"
                        >
                            "GitHub Releases ページを開く"
                        </a>
                    </p>
                </Show>
                <Show when=move || app_update_apk_url.get().is_some()>
                    <p>
                        <a
                            href=move || app_update_apk_url.get().unwrap_or_default()
                            target="_blank"
                            rel="noopener noreferrer"
                        >
                            "Android APK をダウンロード"
                        </a>
                    </p>
                </Show>
            </section>
            <AiSettingsSection
                config=config
                editable=editable
                saving=saving
                revision=revision
                status=status
                show_unwired=show_unwired
            />
            <section>
                <h3>"Lint 設定"</h3>
                <label for="settings-lint-enabled">"Lint を有効にする"</label>
                <input id="settings-lint-enabled" type="checkbox" prop:disabled=move || !editable.get() || saving.get()
                    prop:checked=move || config.get().map(|v| v.lint.enabled).unwrap_or(false)
                    on:change=move |event| {
                        if saving.get_untracked() {
                            return;
                        }
                        if let Some(checked) = input_checked(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.lint.enabled = checked; }
                            });
                        }
                    }/>
                <label for="settings-lint-enable-rules">"有効なルール (カンマ区切り)"</label>
                <input id="settings-lint-enable-rules" type="text" readonly=move || !editable.get() || saving.get() prop:disabled=move || saving.get()
                    prop:value=move || config.get().map(|v| v.lint.enable_rules.join(", ")).unwrap_or_default()
                    on:input=move |event| {
                        if saving.get_untracked() {
                            return;
                        }
                        if let Some(value) = input_value(&event) {
                            let rules = split_rules(&value);
                            config.update(|slot| {
                                if let Some(view) = slot { view.lint.enable_rules = rules; }
                            });
                        }
                    }/>
                <label for="settings-lint-disable-rules">"無効なルール (カンマ区切り)"</label>
                <input id="settings-lint-disable-rules" type="text" readonly=move || !editable.get() || saving.get() prop:disabled=move || saving.get()
                    prop:value=move || config.get().map(|v| v.lint.disable_rules.join(", ")).unwrap_or_default()
                    on:input=move |event| {
                        if saving.get_untracked() {
                            return;
                        }
                        if let Some(value) = input_value(&event) {
                            let rules = split_rules(&value);
                            config.update(|slot| {
                                if let Some(view) = slot { view.lint.disable_rules = rules; }
                            });
                        }
                    }/>
                <label for="settings-auto-fix">"保存時に自動修正"</label>
                <input id="settings-auto-fix" type="checkbox" prop:disabled=move || !editable.get() || saving.get()
                    prop:checked=move || config.get().map(|v| v.lint.auto_fix).unwrap_or(false)
                    on:change=move |event| {
                        if saving.get_untracked() {
                            return;
                        }
                        if let Some(checked) = input_checked(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.lint.auto_fix = checked; }
                            });
                        }
                    }/>
                <label for="settings-warnings-as-errors">"警告をエラーとして扱う"</label>
                <input id="settings-warnings-as-errors" type="checkbox" prop:disabled=move || !editable.get() || saving.get()
                    prop:checked=move || config.get().map(|v| v.lint.warnings_as_errors).unwrap_or(false)
                    on:change=move |event| {
                        if saving.get_untracked() {
                            return;
                        }
                        if let Some(checked) = input_checked(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.lint.warnings_as_errors = checked; }
                            });
                        }
                    }/>
            </section>
            <EditorSettingsSection
                config=config
                editable=editable
                saving=saving
                show_unwired=show_unwired
            />
            <ReaderSettingsSection
                config=config
                editable=editable
                saving=saving
                show_unwired=show_unwired
            />
            <StorageSettingsSection show_unwired=show_unwired />
            <button id="settings-save" type="button" class="btn btn-primary" prop:disabled=move || !editable.get() || saving.get() on:click=on_save>
                {move || if editable.get() { "設定を保存" } else { "保存はデスクトップ版のみ" }}
            </button>
            <button id="settings-reload" type="button" class="btn" prop:disabled=move || !editable.get() || saving.get() on:click=on_reload>
                "設定を再読み込み"
            </button>
        </form>
    }
}
