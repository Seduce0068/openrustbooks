//! Editor, reader, and storage settings sections.

use crate::config::{SettingsView, input_checked, input_value};
use leptos::prelude::*;

#[component]
pub(super) fn EditorSettingsSection(
    config: RwSignal<Option<SettingsView>>,
    editable: RwSignal<bool>,
    saving: RwSignal<bool>,
    show_unwired: Signal<bool>,
) -> impl IntoView {
    view! {
        <Show when=move || show_unwired.get()>
            <section>
                <h3>"エディター設定"</h3>
                <p class="settings-notice">"エディタ設定: config.toml の設定値です。エディタの動作には未接続です。"</p>
                <p class="settings-notice">"タブ幅・折り返しを含むエディタ設定は未配線です。保存しても textarea の動作・描画には反映されません。"</p>
                <label for="settings-editor-font-family">"フォントファミリー"</label>
                <input id="settings-editor-font-family" type="text" readonly=move || !editable.get() || saving.get() prop:disabled=move || saving.get()
                    prop:value=move || config.get().map(|v| v.editor.font_family).unwrap_or_default()
                    on:input=move |event| {
                        if saving.get_untracked() {
                            return;
                        }
                        if let Some(value) = input_value(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.editor.font_family = value; }
                            });
                        }
                    }/>
                <label for="settings-editor-font-size">"フォントサイズ"</label>
                <input id="settings-editor-font-size" type="number" min="10" max="24" readonly=move || !editable.get() || saving.get() prop:disabled=move || saving.get()
                    prop:value=move || config.get().map(|v| v.editor.font_size.to_string()).unwrap_or_default()
                    on:input=move |event| {
                        if saving.get_untracked() {
                            return;
                        }
                        if let Some(parsed) = input_value(&event).and_then(|value| value.parse::<f32>().ok()) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.editor.font_size = parsed; }
                            });
                        }
                    }/>
                <label for="settings-editor-line-height">"行の高さ"</label>
                <input id="settings-editor-line-height" type="number" step="0.1" readonly=move || !editable.get() || saving.get() prop:disabled=move || saving.get()
                    prop:value=move || config.get().map(|v| v.editor.line_height.to_string()).unwrap_or_default()
                    on:input=move |event| {
                        if saving.get_untracked() {
                            return;
                        }
                        if let Some(parsed) = input_value(&event).and_then(|value| value.parse::<f32>().ok()) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.editor.line_height = parsed; }
                            });
                        }
                    }/>
                <label for="settings-editor-tab-size">"タブ幅"</label>
                <input id="settings-editor-tab-size" type="number" min="1" readonly=move || !editable.get() || saving.get() prop:disabled=move || saving.get()
                    prop:value=move || config.get().map(|v| v.editor.tab_size.to_string()).unwrap_or_default()
                    on:input=move |event| {
                        if saving.get_untracked() {
                            return;
                        }
                        if let Some(parsed) = input_value(&event).and_then(|value| value.parse::<usize>().ok()) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.editor.tab_size = parsed; }
                            });
                        }
                    }/>
                <p class="settings-notice">"自動保存間隔: 未配線（固定 800ms）"</p>
                <label for="settings-editor-line-numbers">"行番号を表示"</label>
                <input id="settings-editor-line-numbers" type="checkbox" prop:disabled=move || !editable.get() || saving.get()
                    prop:checked=move || config.get().map(|v| v.editor.line_numbers).unwrap_or(false)
                    on:change=move |event| {
                        if saving.get_untracked() {
                            return;
                        }
                        if let Some(checked) = input_checked(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.editor.line_numbers = checked; }
                            });
                        }
                    }/>
                <label for="settings-editor-word-wrap">"折り返し"</label>
                <input id="settings-editor-word-wrap" type="checkbox" prop:disabled=move || !editable.get() || saving.get()
                    prop:checked=move || config.get().map(|v| v.editor.word_wrap).unwrap_or(false)
                    on:change=move |event| {
                        if saving.get_untracked() {
                            return;
                        }
                        if let Some(checked) = input_checked(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.editor.word_wrap = checked; }
                            });
                        }
                    }/>
                <label for="settings-editor-minimap">"ミニマップ"</label>
                <input id="settings-editor-minimap" type="checkbox" prop:disabled=move || !editable.get() || saving.get()
                    prop:checked=move || config.get().map(|v| v.editor.minimap).unwrap_or(false)
                    on:change=move |event| {
                        if saving.get_untracked() {
                            return;
                        }
                        if let Some(checked) = input_checked(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.editor.minimap = checked; }
                            });
                        }
                    }/>
                <label for="settings-editor-insert-spaces">"スペースを挿入"</label>
                <input id="settings-editor-insert-spaces" type="checkbox" prop:disabled=move || !editable.get() || saving.get()
                    prop:checked=move || config.get().map(|v| v.editor.insert_spaces).unwrap_or(false)
                    on:change=move |event| {
                        if saving.get_untracked() {
                            return;
                        }
                        if let Some(checked) = input_checked(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.editor.insert_spaces = checked; }
                            });
                        }
                    }/>
                <label for="settings-editor-vim-mode">"Vim モード"</label>
                <input id="settings-editor-vim-mode" type="checkbox" prop:disabled=move || !editable.get() || saving.get()
                    prop:checked=move || config.get().map(|v| v.editor.vim_mode).unwrap_or(false)
                    on:change=move |event| {
                        if saving.get_untracked() {
                            return;
                        }
                        if let Some(checked) = input_checked(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.editor.vim_mode = checked; }
                            });
                        }
                    }/>
                <label for="settings-editor-match-brackets">"対応する括弧を強調"</label>
                <input id="settings-editor-match-brackets" type="checkbox" prop:disabled=move || !editable.get() || saving.get()
                    prop:checked=move || config.get().map(|v| v.editor.match_brackets).unwrap_or(false)
                    on:change=move |event| {
                        if saving.get_untracked() {
                            return;
                        }
                        if let Some(checked) = input_checked(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.editor.match_brackets = checked; }
                            });
                        }
                    }/>
                <label for="settings-editor-auto-close-brackets">"括弧を自動で閉じる"</label>
                <input id="settings-editor-auto-close-brackets" type="checkbox" prop:disabled=move || !editable.get() || saving.get()
                    prop:checked=move || config.get().map(|v| v.editor.auto_close_brackets).unwrap_or(false)
                    on:change=move |event| {
                        if saving.get_untracked() {
                            return;
                        }
                        if let Some(checked) = input_checked(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.editor.auto_close_brackets = checked; }
                            });
                        }
                    }/>
                <label for="settings-editor-indent-with-tabs">"タブでインデント"</label>
                <input id="settings-editor-indent-with-tabs" type="checkbox" prop:disabled=move || !editable.get() || saving.get()
                    prop:checked=move || config.get().map(|v| v.editor.indent_with_tabs).unwrap_or(false)
                    on:change=move |event| {
                        if saving.get_untracked() {
                            return;
                        }
                        if let Some(checked) = input_checked(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.editor.indent_with_tabs = checked; }
                            });
                        }
                    }/>
            </section>
        </Show>
    }
}

#[component]
pub(super) fn ReaderSettingsSection(
    config: RwSignal<Option<SettingsView>>,
    editable: RwSignal<bool>,
    saving: RwSignal<bool>,
    show_unwired: Signal<bool>,
) -> impl IntoView {
    view! {
        <section>
            <h3>"リーダー設定"</h3>
            <p class="settings-notice">"リーダー設定: config.toml の設定値です。実際の表示はブラウザに保存された表示設定が権威です（ADR-0211）。"</p>
            <p class="settings-notice">"フォントサイズと行の高さは、ブラウザに表示設定が無い初回のみ config.toml から初期値として適用されます。以後はブラウザ設定が権威で、反映はリロード/開き直し後に行われます。"</p>
            <Show when=move || show_unwired.get()>
                <p class="settings-notice">"それ以外のリーダー設定は未配線です。"</p>
                <label for="settings-reader-font-family">"フォントファミリー"</label>
                <input id="settings-reader-font-family" type="text" readonly=move || !editable.get() || saving.get() prop:disabled=move || saving.get()
                    prop:value=move || config.get().map(|v| v.reader.font_family).unwrap_or_default()
                    on:input=move |event| {
                        if saving.get_untracked() {
                            return;
                        }
                        if let Some(value) = input_value(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.reader.font_family = value; }
                            });
                        }
                    }/>
            </Show>
            <label for="settings-reader-font-size">"フォントサイズ"</label>
            <input id="settings-reader-font-size" type="number" min="10" max="48" readonly=move || !editable.get() || saving.get() prop:disabled=move || saving.get()
                prop:value=move || config.get().map(|v| v.reader.font_size.to_string()).unwrap_or_default()
                on:input=move |event| {
                    if saving.get_untracked() {
                        return;
                    }
                    if let Some(parsed) = input_value(&event).and_then(|value| value.parse::<f32>().ok()) {
                        config.update(|slot| {
                            if let Some(view) = slot { view.reader.font_size = parsed; }
                        });
                    }
                }/>
            <label for="settings-reader-line-height">"行の高さ"</label>
            <input id="settings-reader-line-height" type="number" step="0.1" readonly=move || !editable.get() || saving.get() prop:disabled=move || saving.get()
                prop:value=move || config.get().map(|v| v.reader.line_height.to_string()).unwrap_or_default()
                on:input=move |event| {
                    if saving.get_untracked() {
                        return;
                    }
                    if let Some(parsed) = input_value(&event).and_then(|value| value.parse::<f32>().ok()) {
                        config.update(|slot| {
                            if let Some(view) = slot { view.reader.line_height = parsed; }
                        });
                    }
                }/>
            <Show when=move || show_unwired.get()>
                <label for="settings-reader-theme">"テーマ"</label>
                <input id="settings-reader-theme" type="text" readonly=move || !editable.get() || saving.get() prop:disabled=move || saving.get()
                    prop:value=move || config.get().map(|v| v.reader.theme).unwrap_or_default()
                    on:input=move |event| {
                        if saving.get_untracked() {
                            return;
                        }
                        if let Some(value) = input_value(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.reader.theme = value; }
                            });
                        }
                    }/>
                <label for="settings-reader-column-width">"列幅"</label>
                <input id="settings-reader-column-width" type="number" min="1" readonly=move || !editable.get() || saving.get() prop:disabled=move || saving.get()
                    prop:value=move || config.get().and_then(|v| v.reader.column_width.map(|n| n.to_string())).unwrap_or_default()
                    on:input=move |event| {
                        if saving.get_untracked() {
                            return;
                        }
                        if let Some(value) = input_value(&event) {
                            let parsed = value.parse::<u32>().ok();
                            config.update(|slot| {
                                if let Some(view) = slot { view.reader.column_width = parsed; }
                            });
                        }
                    }/>
                <label for="settings-reader-scroll-mode">"スクロールモード"</label>
                <input id="settings-reader-scroll-mode" type="text" readonly=move || !editable.get() || saving.get() prop:disabled=move || saving.get()
                    prop:value=move || config.get().map(|v| v.reader.scroll_mode).unwrap_or_default()
                    on:input=move |event| {
                        if saving.get_untracked() {
                            return;
                        }
                        if let Some(value) = input_value(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.reader.scroll_mode = value; }
                            });
                        }
                    }/>
                <label for="settings-reader-hyphenation">"ハイフネーション"</label>
                <input id="settings-reader-hyphenation" type="checkbox" prop:disabled=move || !editable.get() || saving.get()
                    prop:checked=move || config.get().map(|v| v.reader.hyphenation).unwrap_or(false)
                    on:change=move |event| {
                        if saving.get_untracked() {
                            return;
                        }
                        if let Some(checked) = input_checked(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.reader.hyphenation = checked; }
                            });
                        }
                    }/>
                <label for="settings-reader-vertical-writing">"縦書き"</label>
                <input id="settings-reader-vertical-writing" type="checkbox" prop:disabled=move || !editable.get() || saving.get()
                    prop:checked=move || config.get().map(|v| v.reader.vertical_writing).unwrap_or(false)
                    on:change=move |event| {
                        if saving.get_untracked() {
                            return;
                        }
                        if let Some(checked) = input_checked(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.reader.vertical_writing = checked; }
                            });
                        }
                    }/>
                <label for="settings-reader-page-numbers">"ページ番号を表示"</label>
                <input id="settings-reader-page-numbers" type="checkbox" prop:disabled=move || !editable.get() || saving.get()
                    prop:checked=move || config.get().map(|v| v.reader.show_page_numbers).unwrap_or(false)
                    on:change=move |event| {
                        if saving.get_untracked() {
                            return;
                        }
                        if let Some(checked) = input_checked(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.reader.show_page_numbers = checked; }
                            });
                        }
                    }/>
                <label for="settings-reader-remember-position">"読書位置を記憶"</label>
                <input id="settings-reader-remember-position" type="checkbox" prop:disabled=move || !editable.get() || saving.get()
                    prop:checked=move || config.get().map(|v| v.reader.remember_position).unwrap_or(false)
                    on:change=move |event| {
                        if saving.get_untracked() {
                            return;
                        }
                        if let Some(checked) = input_checked(&event) {
                            config.update(|slot| {
                                if let Some(view) = slot { view.reader.remember_position = checked; }
                            });
                        }
                    }/>
            </Show>
        </section>
    }
}

#[component]
pub(super) fn StorageSettingsSection(show_unwired: Signal<bool>) -> impl IntoView {
    view! {
        <Show when=move || show_unwired.get()>
            <section>
                <h3>"保存先設定"</h3>
                <p class="settings-notice">"保存先設定は config.toml が権威です。path と秘密情報は画面へ表示しません。"</p>
                <p class="settings-notice">"保存先 backend: 未配線（config.toml が権威）"</p>
                <p class="settings-notice">"最近使用数: 未配線"</p>
            </section>
        </Show>
    }
}
