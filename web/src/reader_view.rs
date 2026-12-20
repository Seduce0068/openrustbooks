//! Reader のビュー描画（Leptos `view!` マクロ）。

use std::rc::Rc;

use leptos::prelude::*;
use wasm_bindgen::JsCast;

use crate::reader_search::search_count_label;
use crate::reader_settings::{FONT_SCALES, reader_focus_mode_aria_pressed};
use crate::storage::format_saved_at;

use super::reader_controls::ReaderControlsHandlers;
use super::reader_history::ReaderHistoryViewHandlers;
use super::reader_interaction::{ReaderInteractionHandlers, ReaderNavigationHandlers};
use super::reader_load::ReaderFileHandlers;
use super::reader_navigation::chapter_matches_filter;
use super::reader_state::ReaderSignals;

/// 分割した状態・ハンドラー群から Reader のビューを構築する。
pub(crate) fn reader_view(
    doc_id: Signal<String>,
    signals: ReaderSignals,
    file_handlers: ReaderFileHandlers,
    history_view: ReaderHistoryViewHandlers,
    navigation: ReaderNavigationHandlers,
    interaction: ReaderInteractionHandlers,
    controls: ReaderControlsHandlers,
) -> impl IntoView {
    let ReaderSignals {
        effective_dark,
        font_scale,
        line_height,
        sepia,
        follow_system,
        vertical,
        font_family,
        reader_width,
        focus_mode,
        dragging,
        search_query,
        search_active,
        search_total,
        continuous_scroll,
        tap_zones_enabled,
        downscale_images,
        jpeg_quality,
        swipe_threshold,
        vertical_scroll_threshold,
        can_back,
        can_forward,
        history_state,
        history_entries,
        chapters,
        chapter_filter,
        set_chapter_filter,
        current,
        landmark_options,
        page_list,
        toc_open,
        set_toc_open,
        delete_target,
        status,
        progress,
        cover_url,
        content_lang,
        content,
        ..
    } = signals;

    let ReaderFileHandlers {
        on_file_change,
        on_drag_enter,
        on_drag_over,
        on_drag_leave,
        on_drop,
        ..
    } = file_handlers;
    let ReaderHistoryViewHandlers {
        dialog_ref,
        on_history_back,
        on_history_forward,
        on_history_select,
        on_history_clear,
        on_history_delete,
        on_confirm_delete,
        on_cancel_delete,
    } = history_view;
    let ReaderNavigationHandlers {
        on_select,
        on_previous,
        on_next,
        on_touch_start,
        on_touch_end,
        on_landmark_select,
        on_page_go,
        on_page_keydown,
        on_toc_click,
        on_chapter_filter_keydown,
        ..
    } = navigation;
    let ReaderInteractionHandlers {
        on_content_click,
        on_scroll,
        on_content_wheel,
        ..
    } = interaction;
    let ReaderControlsHandlers {
        on_font_smaller,
        on_font_larger,
        on_line_spacing,
        on_toggle_dark,
        on_dark_auto,
        on_toggle_sepia,
        on_toggle_focus_mode,
        on_focus_mode_exit,
        on_toggle_vertical,
        on_toggle_continuous_scroll,
        on_toggle_tap_zones,
        on_search_input,
        on_search_prev,
        on_search_next,
        on_search_keydown,
        on_font_family_change,
        on_reader_width_change,
        on_swipe_threshold_change,
        on_vertical_scroll_threshold_change,
        on_jpeg_quality_change,
        on_downscale_toggle,
        on_reset_settings,
        on_clear_data,
        on_export,
        on_import_click,
        on_import_change,
        help_dialog,
        on_help_click,
        ..
    } = controls;

    let on_file_change = callback(on_file_change);
    let on_drag_enter = callback(on_drag_enter);
    let on_drag_over = callback(on_drag_over);
    let on_drag_leave = callback(on_drag_leave);
    let on_drop = callback(on_drop);
    let on_history_back = callback(on_history_back);
    let on_history_forward = callback(on_history_forward);
    let on_history_select = callback(on_history_select);
    let on_history_clear = callback(on_history_clear);
    let on_history_delete = callback(on_history_delete);
    let on_confirm_delete = callback(on_confirm_delete);
    let on_cancel_delete = callback(on_cancel_delete);
    let on_select = callback(on_select);
    let on_previous = callback(on_previous);
    let on_next = callback(on_next);
    let on_touch_start = callback(on_touch_start);
    let on_touch_end = callback(on_touch_end);
    let on_landmark_select = callback(on_landmark_select);
    let on_page_go = callback(on_page_go);
    let on_page_keydown = callback(on_page_keydown);
    let on_toc_click = callback(on_toc_click);
    let on_chapter_filter_keydown = callback(on_chapter_filter_keydown);
    let on_content_click = callback(on_content_click);
    let on_scroll = callback(on_scroll);
    let on_content_wheel = callback(on_content_wheel);
    let on_font_smaller = callback(on_font_smaller);
    let on_font_larger = callback(on_font_larger);
    let on_line_spacing = callback(on_line_spacing);
    let on_toggle_dark = callback(on_toggle_dark);
    let on_dark_auto = callback(on_dark_auto);
    let on_toggle_sepia = callback(on_toggle_sepia);
    let on_toggle_focus_mode = callback(on_toggle_focus_mode);
    let on_focus_mode_exit = callback(on_focus_mode_exit);
    let on_toggle_vertical = callback(on_toggle_vertical);
    let on_toggle_continuous_scroll = callback(on_toggle_continuous_scroll);
    let on_toggle_tap_zones = callback(on_toggle_tap_zones);
    let on_search_input = callback(on_search_input);
    let on_search_prev = callback(on_search_prev);
    let on_search_next = callback(on_search_next);
    let on_search_keydown = callback(on_search_keydown);
    let on_font_family_change = callback(on_font_family_change);
    let on_reader_width_change = callback(on_reader_width_change);
    let on_swipe_threshold_change = callback(on_swipe_threshold_change);
    let on_vertical_scroll_threshold_change = callback(on_vertical_scroll_threshold_change);
    let on_jpeg_quality_change = callback(on_jpeg_quality_change);
    let on_downscale_toggle = callback(on_downscale_toggle);
    let on_reset_settings = callback(on_reset_settings);
    let on_clear_data = callback(on_clear_data);
    let on_export = callback(on_export);
    let on_import_click = callback(on_import_click);
    let on_import_change = callback(on_import_change);
    let on_help_click = callback(on_help_click);

    // view マクロ内の比較で `>` を使わないよう、条件を外で計算する。
    let font_larger_disabled =
        Memo::new(move |_| font_scale.get().saturating_add(1) >= FONT_SCALES.len());
    let (tools_open, set_tools_open) = signal(false);
    let on_toggle_toc = move |_: web_sys::MouseEvent| {
        set_toc_open.set(!toc_open.get_untracked());
    };
    let on_toggle_toc_mobile = move |_: web_sys::MouseEvent| {
        set_toc_open.set(!toc_open.get_untracked());
    };
    let on_toggle_tools = move |_: web_sys::MouseEvent| {
        set_tools_open.set(!tools_open.get_untracked());
    };

    // 章タイトルの部分一致または章番号（例: 120 / #120）で絞り込む。
    // 現在の章は選択状態を保つため残す。
    let filtered_chapters = Memo::new(move |_| {
        let filter = chapter_filter.get();
        let active = current.get();
        chapters
            .get()
            .into_iter()
            .filter(|(index, title, _)| {
                *index == active || chapter_matches_filter(*index, title, &filter)
            })
            .collect::<Vec<_>>()
    });
    let current_title = Memo::new(move |_| {
        chapters
            .get()
            .iter()
            .find(|(chapter, _, _)| *chapter == current.get())
            .map(|(_, title, _)| title.clone())
            .unwrap_or_default()
    });
    view! {
        <div
            class="reader-container"
            class:reader-dark=move || effective_dark.get()
            class:reader-font-0=move || font_scale.get() == 0
            class:reader-font-1=move || font_scale.get() == 1
            class:reader-font-2=move || font_scale.get() == 2
            class:reader-font-3=move || font_scale.get() == 3
            class:reader-font-4=move || font_scale.get() == 4
            class:reader-line-0=move || line_height.get() == 0
            class:reader-line-1=move || line_height.get() == 1
            class:reader-line-2=move || line_height.get() == 2
            class:reader-sepia=move || sepia.get()
            class:reader-vertical=move || vertical.get()
            class:reader-font-sans=move || font_family.get() == 0
            class:reader-font-serif=move || font_family.get() == 1
            class:reader-width-narrow=move || reader_width.get() == 0
            class:reader-width-standard=move || reader_width.get() == 1
            class:reader-width-wide=move || reader_width.get() == 2
            class:reader-focus=move || focus_mode.get()
            class:reader-dragging=move || dragging.get()
            class:reader-toc-open=move || toc_open.get()
            class:reader-tools-open=move || tools_open.get()
            data-doc-id=move || doc_id.get()
            on:dragenter=on_drag_enter
            on:dragover=on_drag_over
            on:dragleave=on_drag_leave
            on:drop=on_drop
        >
            <button
                id="reader-focus-exit"
                type="button"
                class="btn reader-focus-exit"
                title="集中モードを終了 (f)"
                aria-label="集中モードを終了"
                on:click=on_focus_mode_exit
            >
                <span class="reader-label-long">"集中モードを終了"</span>
                <span class="reader-label-short">"終了"</span>
            </button>
            <div class="reader-toolbar">
                <div class="reader-toolbar-primary">
                    <button id="reader-back" class="btn" aria-label="前の履歴へ戻る" title="前の履歴へ戻る" aria-keyshortcuts="Alt+ArrowLeft" on:click=on_history_back disabled=move || !can_back.get()>"戻る"</button>
                    <span id="reader-chapter-title" class="reader-chapter-title">{move || current_title.get()}</span>
                    <button
                        id="reader-mobile-toc-toggle"
                        type="button"
                        class="btn reader-mobile-toc-toggle"
                        title="目次を開閉する"
                        aria-label="目次を開閉する"
                        aria-controls="reader-toc-list"
                        aria-expanded=move || if toc_open.get() { "true" } else { "false" }
                        on:click=on_toggle_toc_mobile
                    >"目次"</button>
                    <button
                        id="reader-tools-toggle"
                        type="button"
                        class="btn reader-tools-toggle"
                        title="操作と設定の表示を切り替える"
                        aria-label="操作と設定の表示を切り替える"
                        aria-controls="reader-toolbar-extra"
                        aria-expanded=move || if tools_open.get() { "true" } else { "false" }
                        on:click=on_toggle_tools
                    >"操作/設定"</button>
                    <button id="reader-focus-mode" class="btn" title="集中（没入）モードを切り替える (f)" aria-label="集中（没入）モード" aria-pressed=move || reader_focus_mode_aria_pressed(focus_mode.get()) aria-keyshortcuts="f" on:click=on_toggle_focus_mode>
                        <span class="reader-label-long">"集中モード"</span>
                        <span class="reader-label-short">"集中"</span>
                    </button>
                </div>
                <div id="reader-toolbar-extra" class="reader-toolbar-extra">
                    <button id="reader-forward" class="btn" aria-label="次の履歴へ進む" title="次の履歴へ進む" aria-keyshortcuts="Alt+ArrowRight" on:click=on_history_forward disabled=move || !can_forward.get()>"進む"</button>
                    <label class="btn btn-primary" for="epub-file">
                        "EPUB を開く"
                        <input id="epub-file" class="reader-file-input" type="file" accept=".epub,application/epub+zip" aria-label="EPUB ファイルを選択" aria-describedby="epub-file-help" on:change=on_file_change/>
                    </label>
                    <span id="epub-file-help" class="visually-hidden">"Tab キーでこの入力へ移動し、Enter キーでファイル選択ダイアログを開きます。矢印キーでファイルを選べます。"</span>
                    <button id="reader-font-smaller" class="btn" title="文字を小さくする" aria-label="Smaller text" aria-keyshortcuts="-" on:click=on_font_smaller disabled=move || font_scale.get() == 0>"A-"</button>
                    <button id="reader-font-larger" class="btn" title="文字を大きくする" aria-label="Larger text" aria-keyshortcuts="+" on:click=on_font_larger disabled=move || font_larger_disabled.get()>"A+"</button>
                    <button id="reader-line-spacing" class="btn" title="行間を切り替える" aria-label="行間を切り替える" on:click=on_line_spacing>"行間"</button>
                    <select id="reader-font-family" class="reader-chapter-select" aria-label="フォントファミリー" title="フォントファミリー（システムフォントのみ）" on:change=on_font_family_change>
                        <option value="sans" prop:selected=move || font_family.get() == 0>"ゴシック"</option>
                        <option value="serif" prop:selected=move || font_family.get() == 1>"明朝"</option>
                    </select>
                    <select id="reader-width" class="reader-chapter-select" aria-label="本文幅" title="本文幅" on:change=on_reader_width_change>
                        <option value="narrow" prop:selected=move || reader_width.get() == 0>"狭め"</option>
                        <option value="standard" prop:selected=move || reader_width.get() == 1>"標準"</option>
                        <option value="wide" prop:selected=move || reader_width.get() == 2>"広め"</option>
                    </select>
                    // aria-pressed はボタン操作対象のダーク表示が実際に有効か（effective_dark）を示す。
                    // 可視ラベルも同じ実効値に揃え、OS 追従中に状態表示と告知が食い違わないようにする。
                    // 追従の ON/OFF は隣の #reader-theme-auto が follow_system で担う。
                    <button id="reader-theme" class="btn" title="ダーク表示を切り替える" aria-label="ダーク表示を切り替える" aria-pressed=move || if effective_dark.get() { "true" } else { "false" } aria-keyshortcuts="d" on:click=on_toggle_dark>{move || if effective_dark.get() { "ライト表示" } else { "ダーク表示" }}</button>
                    <button id="reader-theme-auto" class="btn" title="OS の配色設定に追従する" aria-label="OS の配色に追従する" aria-pressed=move || if follow_system.get() { "true" } else { "false" } on:click=on_dark_auto>{move || if follow_system.get() { "自動:on" } else { "自動:off" }}</button>
                    <button id="reader-help" class="btn" title="キーボードショートカット (?)" aria-label="キーボードショートカット" aria-keyshortcuts="?" on:click=on_help_click>"?"</button>
                    <details id="reader-advanced-panel" class="reader-advanced-panel">
                        <summary class="reader-advanced-summary">"詳細設定・管理"</summary>
                        <div class="reader-advanced-content">
                            <div class="reader-search" role="search" aria-label="章内検索">
                                <input id="reader-search-input" class="reader-chapter-select reader-search-input" type="search" placeholder="章内を検索" aria-label="章内テキストを検索" prop:value=move || search_query.get() on:input=on_search_input on:keydown=on_search_keydown/>
                                <button id="reader-search-prev" type="button" class="btn" title="前の検索結果へ" aria-label="前の検索結果へ" on:click=on_search_prev disabled=move || search_total.get() == 0>"前へ"</button>
                                <button id="reader-search-next" type="button" class="btn" title="次の検索結果へ" aria-label="次の検索結果へ" on:click=on_search_next disabled=move || search_total.get() == 0>"次へ"</button>
                                <span id="reader-search-count" class="reader-search-count" aria-live="polite" aria-label="検索件数">{move || search_count_label(&search_query.get(), search_active.get(), search_total.get())}</span>
                            </div>
                            <button id="reader-sepia" class="btn" title="セピア表示を切り替える" aria-label="セピア表示を切り替える" aria-pressed=move || if sepia.get() { "true" } else { "false" } on:click=on_toggle_sepia>"セピア"</button>
                            <button id="reader-writing-mode" class="btn" title="縦書き／横書きを切り替える" aria-label=move || if vertical.get() { "横書きにする" } else { "縦書きにする" } aria-pressed=move || if vertical.get() { "true" } else { "false" } on:click=on_toggle_vertical>{move || if vertical.get() { "横書き" } else { "縦書き" }}</button>
                            <button id="reader-continuous-scroll" class="btn" title="連続スクロール（次の章を自動連結）" aria-label="連続スクロール（次の章を自動連結）" aria-pressed=move || if continuous_scroll.get() { "true" } else { "false" } on:click=on_toggle_continuous_scroll>"連続スクロール（次の章を自動連結）"</button>
                            <button id="reader-tap-zones" class="btn" title="本文タップゾーン操作（左右端で章移動・中央で集中モード切替）" aria-label="本文タップゾーン操作" aria-pressed=move || if tap_zones_enabled.get() { "true" } else { "false" } on:click=on_toggle_tap_zones>{move || if tap_zones_enabled.get() { "タップ操作:on" } else { "タップ操作:off" }}</button>
                            <button id="reader-downscale" class="btn" title="巨大画像を縮小する" aria-label="巨大画像を縮小する" aria-pressed=move || if downscale_images.get() { "true" } else { "false" } on:click=on_downscale_toggle>{move || if downscale_images.get() { "縮小:on" } else { "縮小:off" }}</button>
                            <label class="reader-input-label" for="reader-jpeg-quality">"JPEG 品質 (%)"</label>
                            <input id="reader-jpeg-quality" class="reader-chapter-select reader-input-short" type="number" min="50" max="100" aria-label="JPEG 品質" title="JPEG 品質 (%)" on:change=on_jpeg_quality_change prop:value=move || jpeg_quality.get().to_string()/>
                            <label class="reader-input-label" for="reader-swipe-threshold">"横スワイプのしきい値 (px)"</label>
                            <input id="reader-swipe-threshold" class="reader-chapter-select reader-input-short" type="number" min="30" max="120" aria-label="横スワイプのしきい値" title="横スワイプのしきい値 (px)" on:change=on_swipe_threshold_change prop:value=move || swipe_threshold.get().to_string()/>
                            <label class="reader-input-label" for="reader-vertical-threshold">"縦スクロールのしきい値 (px)"</label>
                            <input id="reader-vertical-threshold" class="reader-chapter-select reader-input-short" type="number" min="10" max="80" aria-label="縦スクロールのしきい値" title="縦スクロールのしきい値 (px)" on:change=on_vertical_scroll_threshold_change prop:value=move || vertical_scroll_threshold.get().to_string()/>
                            <button id="reader-export" class="btn" title="保存済みの読書位置を書き出す" aria-label="保存済みの読書位置を書き出す" on:click=on_export>"書き出し"</button>
                            <span class="reader-import-control">
                                <button id="reader-import" class="btn" title="読書位置のバックアップを読み込む" aria-label="読書位置のバックアップを読み込む" on:click=on_import_click>"読み込み"</button>
                                <input id="reader-import-file" class="reader-file-input" type="file" accept=".json,application/json" aria-label="読書位置バックアップファイルを選択" aria-describedby="reader-import-file-help" on:change=on_import_change/>
                            </span>
                            <span id="reader-import-file-help" class="visually-hidden">"Tab キーでこの入力へ移動し、Enter キーでファイル選択ダイアログを開きます。既存の読書位置を上書きする場合があります。"</span>
                            // 設定 import の明示的な復元オプションは今回 UI を用意しないため未配線。
                            // 現在値保護の契約は変えず、settings-notice と同じ固定文言で告知する。
                            <p class="settings-notice">"設定の明示的な復元オプション: 未配線（現在の設定は保持され、バックアップの設定を明示的に復元する UI はありません）"</p>
                            <button id="reader-reset-settings" class="btn" title="表示設定をリセットする" aria-label="表示設定をリセットする" on:click=on_reset_settings>"表示設定をリセット"</button>
                            <button id="reader-clear-data" class="btn btn-danger" title="読書データを削除（元に戻せません）" aria-label="読書データを削除（元に戻せません）" on:click=on_clear_data>"読書データを削除"</button>
                        </div>
                    </details>
                    <select id="reader-history" class="reader-chapter-select" aria-label="履歴" title="閲覧履歴" on:change=on_history_select prop:disabled=move || history_state.get().0 <= 1>
                        <For
                            each=move || history_entries.get()
                            key=|(index, chapter_index, fragment, _)| (*index, *chapter_index, fragment.clone())
                            children=move |(index, chapter_index, fragment, saved_at)| {
                                let label = chapters
                                    .get()
                                    .get(chapter_index)
                                    .map(|(_, title, _)| title.trim_start().to_string())
                                    .unwrap_or_else(|| format!("Chapter {}", chapter_index.saturating_add(1)));
                                let label = match fragment {
                                    Some(fragment) => format!("{label}#{fragment}"),
                                    None => label,
                                };
                                // 旧データ（savedAt=0）は日時を省略する。
                                let time = format_saved_at(saved_at);
                                let label = if time.is_empty() {
                                    label
                                } else {
                                    format!("{label} — {time}")
                                };
                                view! {
                                    <option value=index.to_string() prop:selected=move || history_state.get().1 == index>
                                        {label}
                                    </option>
                                }
                            }
                        />
                    </select>
                    <div class="reader-chapter-nav" role="group" aria-label="章移動">
                        <button class="btn reader-chapter-step reader-chapter-prev" aria-label="前の章へ" title="前の章へ" aria-keyshortcuts="[" on:click=on_previous disabled=move || current.get() == 0>"◀"</button>
                        <input id="reader-chapter-filter" class="reader-chapter-select reader-input-medium reader-chapter-filter" type="search" aria-label="章を絞り込む" placeholder="章を絞り込む" title="タイトルまたは章番号（例: 120 / #120）で絞り込み、Enter で移動" on:input=move |event: web_sys::Event| {
                            if let Some(input) = event.target().and_then(|target| target.dyn_into::<web_sys::HtmlInputElement>().ok()) {
                                set_chapter_filter.set(input.value());
                            }
                        } on:keydown=on_chapter_filter_keydown/>
                        <select id="reader-chapter-select" class="reader-chapter-select" aria-label="Chapter" title="章を選択" on:change=on_select prop:disabled=move || chapters.get().is_empty()>
                            <For
                                each=move || filtered_chapters.get()
                                key=|(index, _, _)| *index
                                children=move |(index, title, _)| view! {
                                    <option value=index.to_string() prop:selected=move || current.get() == index>
                                        {title}
                                    </option>
                                }
                            />
                        </select>
                        <select id="reader-landmarks" class="reader-chapter-select" aria-label="ランドマーク" title="ランドマーク" on:change=on_landmark_select prop:disabled=move || landmark_options.get().is_empty()>
                            <option value="" disabled selected>"ランドマークを選択"</option>
                            <For
                                each=move || landmark_options.get()
                                key=|(index, _)| *index
                                children=move |(index, label)| view! {
                                    <option value=index.to_string()>{label.clone()}</option>
                                }
                            />
                        </select>
                        <button class="btn reader-chapter-step reader-chapter-next" aria-label="次の章へ" title="次の章へ" aria-keyshortcuts="]" on:click=on_next disabled=move || {
                            let index = current.get();
                            !chapters.get().iter().any(|(chapter, _, _)| *chapter > index)
                        }>
                            "▶"
                        </button>
                    </div>
                    <button id="reader-history-delete" class="btn" aria-label="選択した履歴を削除" title="選択した履歴を削除" on:click=on_history_delete disabled=move || history_state.get().0 <= 1>"削除"</button>
                    <button id="reader-history-clear" class="btn" aria-label="閲覧履歴を消去" title="現在の位置を残して履歴を消去" on:click=on_history_clear disabled=move || history_state.get().0 <= 1>"履歴を消去"</button>
                    <datalist id="reader-page-options">
                        <For each=move || page_list.get() key=|entry| entry.href.clone() children=move |entry| view! { <option value=entry.title.clone()/> }/>
                    </datalist>
                    <input id="reader-page-input" class="reader-chapter-select reader-input-short" type="text" list="reader-page-options" aria-label="ページ" placeholder="ページ" on:keydown=on_page_keydown prop:disabled=move || page_list.get().is_empty()/>
                    <button id="reader-page-go" class="btn" aria-label="ページへ移動" title="ページへ移動" on:click=on_page_go prop:disabled=move || page_list.get().is_empty()>"移動"</button>
                </div>
            </div>
            <p class="reader-status" role="status" aria-live="polite">{move || status.get()}</p>
            <div class="reader-progress-wrap">
                <div id="reader-progress-bar" class="reader-progress-bar" role="progressbar" aria-label="読書進捗" aria-valuemin="0" aria-valuemax="100" aria-valuenow=move || progress.get().to_string() aria-valuetext=move || format!("{}%", progress.get())>
                    <div class="reader-progress-fill" style:width=move || format!("{}%", progress.get())></div>
                </div>
                <span class="reader-progress-label" aria-hidden="true">{move || format!("{}%", progress.get())}</span>
            </div>
            // 削除の確認ダイアログ。ネイティブ <dialog> のモーダル機能を使う。
            <dialog id="reader-delete-dialog" node_ref=dialog_ref aria-labelledby="reader-delete-title">
                <h2 id="reader-delete-title">{move || if delete_target.get() == "clear" { "すべての閲覧履歴を消去しますか？" } else { "この履歴を削除しますか？" }}</h2>
                <p>{move || if delete_target.get() == "clear" {
                    "現在の位置は残り、それ以外の履歴がすべて削除されます。この操作は元に戻せません。"
                } else {
                    "選択した履歴が削除されます。この操作は元に戻せません。"
                }}</p>
                <div class="dialog-actions">
                    // E2E が textContent === 'Cancel' で安全側ボタンを特定するため、可視文言は変更しない。
                    <button type="button" class="btn" autofocus title="キャンセル（削除を取りやめる）" aria-label="キャンセル（削除を取りやめる）" on:click=on_cancel_delete>"Cancel"</button>
                    <button type="button" class="btn btn-danger" id="reader-delete-confirm" title="削除を確定する（元に戻せません）" on:click=on_confirm_delete>"削除する"</button>
                </div>
            </dialog>
            // キーボードショートカットの一覧。
            <dialog id="reader-help-dialog" node_ref=help_dialog aria-labelledby="reader-help-title">
                <h2 id="reader-help-title">"キーボードショートカット"</h2>
                <ul class="shortcut-list">
                    // E2E が 'Previous' / 'dark mode' で主要ショートカットを検証するため残す。
                    <li><kbd>"["</kbd> " / " <kbd>"]"</kbd> " — Previous / next chapter（前の章 / 次の章へ移動）"</li>
                    <li><kbd>"+"</kbd> " / " <kbd>"-"</kbd> " — 文字を大きく / 小さくする"</li>
                    <li><kbd>"d"</kbd> " — Toggle dark mode（ダーク表示を切り替える）"</li>
                    <li><kbd>"f"</kbd> " — 集中（没入）モードを切り替える（Esc で終了）"</li>
                    <li><kbd>"Alt+←"</kbd> " / " <kbd>"Alt+→"</kbd> " — 前の履歴 / 次の履歴へ移動"</li>
                    // E2E が 'chapter filter' という文字列で検証するため英語表記を残す。
                    <li><kbd>"/"</kbd> " — 章フィルター（chapter filter）にフォーカス"</li>
                    <li><kbd>"?"</kbd> " — このヘルプを表示"</li>
                </ul>
                <div class="dialog-actions">
                    <button type="button" class="btn" autofocus on:click=move |_| {
                        if let Some(dialog) = help_dialog.get() { dialog.close(); }
                    }>"閉じる"</button>
                </div>
            </dialog>
            <div class="reader-body">
                <aside
                    class="reader-sidebar"
                    hidden=move || cover_url.get().is_none() && chapters.get().is_empty()
                >
                    <Show when=move || cover_url.get().is_some()>
                        <img class="reader-cover" src=move || cover_url.get().unwrap_or_default() alt="表紙"/>
                    </Show>
                    <nav class="reader-toc" aria-label="目次">
                        <button
                            id="reader-toc-toggle"
                            type="button"
                            class="btn reader-toc-toggle"
                            title="目次を開閉する"
                            aria-controls="reader-toc-list"
                            aria-expanded=move || if toc_open.get() { "true" } else { "false" }
                            on:click=on_toggle_toc
                        >
                            {move || if toc_open.get() { "目次を閉じる" } else { "目次" }}
                        </button>
                        <ol id="reader-toc-list" class="reader-toc-list" hidden=move || !toc_open.get() on:click=on_toc_click>
                            <For
                                each=move || filtered_chapters.get()
                                key=|(index, _, _)| *index
                                children=move |(index, title, fragment)| {
                                    let label = title.trim_start().to_string();
                                    view! {
                                        <li class="reader-toc-item">
                                            <button
                                                type="button"
                                                class="reader-toc-link"
                                                data-chapter-index=index.to_string()
                                                data-chapter-fragment=fragment.unwrap_or_default()
                                                aria-current=move || if current.get() == index { Some("page") } else { None }
                                            >
                                                {label}
                                            </button>
                                        </li>
                                    }
                                }
                            />
                        </ol>
                    </nav>
                </aside>
                <div class="reader-content" role="region" aria-labelledby="reader-chapter-title" tabindex="0" on:click=on_content_click on:scroll=on_scroll on:wheel=on_content_wheel on:touchstart=on_touch_start on:touchend=on_touch_end>
                    <div class="document-content reader-html" inner_html=move || content.get() lang=move || content_lang.get()></div>
                </div>
            </div>
        </div>
    }
}

fn callback<A: 'static>(handler: Rc<dyn Fn(A)>) -> impl Fn(A) {
    move |event| handler(event)
}
