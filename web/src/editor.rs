//! editor module (split from web/src/lib.rs).

// Shared crate-level imports used by this module.
use crate::ai::{
    AI_DISCARDED_MESSAGE, AI_FAILED_MESSAGE, AI_GENERATE_STARTED_MESSAGE,
    AI_INSTRUCTION_REQUIRED_MESSAGE, AI_LINT_UNCONFIRMED_MESSAGE, AI_PROMPT_REQUIRED_MESSAGE,
    AI_REFINE_STARTED_MESSAGE, AI_SAVED_MESSAGE, AiOperation, AiResultView, DebounceSlot,
    ai_diff_excerpt, ai_input_text, async_result_is_current, invoke_generate_markdown,
    invoke_refine_markdown, is_desktop_runtime,
};
use crate::config::invoke_update;
use crate::errors::{SAVE_ERROR_MESSAGE, SaveErrorTarget, report_save_failure};
use crate::file_tree::{fetch_document_content, is_uuid_id};
use crate::pages::Preview;
use leptos::prelude::*;
use send_wrapper::SendWrapper;
use wasm_bindgen::prelude::*;

/// 最小構成のエディタ（ADR-0127: CodeMirror は導入しない）。
///
/// `on:input` で textarea の値を `content` シグナルへ反映し、`<Preview/>`
/// が同じシグナルを読むためリアルタイムに更新される。`prop:value` は
/// 意図的に使わない: 同じ文字列を再代入するとブラウザがキャレットを
/// 末尾へ戻すため、textarea 自身を入力値の唯一の保持元とする（ADR-0161）。
/// そのため下書きの復元時は `textarea.set_value` と `set_content` の両方を行う。
/// 上限超の下書きを復元した場合は本文をそのまま戻し、固定文言の警告だけを
/// status へ出す（本文・サイズ値は出さない）。
/// Save はブラウザ内の localStorage へ下書きを保存し、失敗は ADR-0154 の
/// 共通通知で利用者へ伝える。入力後は 800ms のデバウンスでも自動保存し、
/// 保存が完了するまで status に未保存状態を出す（R6 TD-H05）。
/// 他のデスクトップ専用操作は disabled にする。
#[component]
pub(crate) fn Editor(doc_id: Signal<String>) -> impl IntoView {
    let (content, set_content) = signal(String::new());
    let (status, set_status) = signal(String::new());

    // AI 操作は desktop ランタイム（__TAURI__.core.invoke）でのみ有効。
    // 状態は signal とメモリだけに保持し、DOM 属性や status へ本文・code は出さない。
    let is_desktop = is_desktop_runtime();
    let (ai_busy, set_ai_busy) = signal(false);
    let (ai_pending, set_ai_pending) = signal(None::<AiOperation>);
    let (ai_result, set_ai_result) = signal(None::<AiResultView>);
    let (ai_diff_text, set_ai_diff_text) = signal(String::new());
    let ai_dialog_ref: NodeRef<leptos::html::Dialog> = NodeRef::new();
    let ai_discard_ref: NodeRef<leptos::html::Button> = NodeRef::new();

    // 自動保存のタイマー・世代・直前の保存本文は、AI 適用時の下書き保存と
    // 入力デバウンスの両方から使うため、ハンドラより先に定義する。
    // タイマーと Closure を同じスロットで保持し、解除時に必ず drop する
    // （Closure::once_into_js はタイマー解除後に永久リークする）。
    let autosave_slot: DebounceSlot = std::rc::Rc::new(std::cell::RefCell::new(None));
    let autosave_generation = std::rc::Rc::new(std::cell::Cell::new(0_u32));
    let autosave_last_text = std::rc::Rc::new(std::cell::RefCell::new(None::<String>));
    // 未保存の変更があるか。beforeunload の離脱警告に使う。
    let is_dirty = std::rc::Rc::new(std::cell::Cell::new(false));
    // 静的検査の結果を表示中か。直後の自動保存の完了文言で上書きしないために使う。
    let lint_result_visible = std::rc::Rc::new(std::cell::Cell::new(false));

    let apply_ai_content: std::rc::Rc<dyn Fn(String)> = {
        let generation = std::rc::Rc::clone(&autosave_generation);
        let last_text = std::rc::Rc::clone(&autosave_last_text);
        let dirty = std::rc::Rc::clone(&is_dirty);
        std::rc::Rc::new(move |text: String| {
            set_content.set(text.clone());
            if let Some(window) = web_sys::window()
                && let Some(document) = window.document()
                && let Some(element) = document.get_element_by_id("editor-input")
                && let Ok(textarea) = element.dyn_into::<web_sys::HtmlTextAreaElement>()
            {
                textarea.set_value(&text);
            }
            // AI の適用で下書きが消えないよう、適用時点で下書きを保存する。
            // 保存できた場合だけ世代を進め、保留中の古い自動保存を無効化する。
            let id = doc_id.get_untracked();
            if text.len() <= EDITOR_DRAFT_MAX_BYTES && save_editor_draft(&id, &text) {
                *last_text.borrow_mut() = Some(text);
                generation.set(generation.get().wrapping_add(1));
                dirty.set(false);
            }
        })
    };

    let apply_for_run = std::rc::Rc::clone(&apply_ai_content);
    let run_ai_generation = std::rc::Rc::clone(&autosave_generation);
    let run_ai: std::rc::Rc<dyn Fn(AiOperation)> =
        std::rc::Rc::new(move |operation: AiOperation| {
            if !is_desktop || ai_busy.get_untracked() {
                return;
            }
            // await 中に文書が切り替わった場合に別文書へ結果を書き込まないよう、
            // 開始時点の doc_id と自動保存世代を捕捉する。
            let doc_at_start = doc_id.get_untracked();
            let generation_at_start = run_ai_generation.get();
            set_ai_busy.set(true);
            set_ai_result.set(None);
            set_ai_diff_text.set(String::new());
            set_ai_pending.set(Some(operation.clone()));
            set_status.set(
                match &operation {
                    AiOperation::Generate { .. } => AI_GENERATE_STARTED_MESSAGE,
                    AiOperation::Refine { .. } => AI_REFINE_STARTED_MESSAGE,
                }
                .to_string(),
            );
            let apply = std::rc::Rc::clone(&apply_for_run);
            let generation_for_run = std::rc::Rc::clone(&run_ai_generation);
            wasm_bindgen_futures::spawn_local(async move {
                let result = match operation {
                    AiOperation::Generate { prompt } => {
                        invoke_generate_markdown(prompt, None, None).await
                    }
                    AiOperation::Refine {
                        content,
                        instruction,
                    } => invoke_refine_markdown(content, instruction, None).await,
                };
                set_ai_busy.set(false);
                // 文書切替・自動保存（AI 適用やディスク保存）が挟まった結果は、
                // 現在の文書を上書きし得るため破棄する。
                if !async_result_is_current(
                    &doc_id.get_untracked(),
                    &doc_at_start,
                    generation_for_run.get(),
                    generation_at_start,
                ) {
                    set_ai_pending.set(None);
                    set_ai_result.set(None);
                    set_ai_diff_text.set(String::new());
                    if let Some(dialog) = ai_dialog_ref.get() {
                        dialog.close();
                    }
                    return;
                }
                match result {
                    Ok(view) if view.lint_passed => {
                        set_ai_pending.set(None);
                        apply(view.content);
                        set_status.set(AI_SAVED_MESSAGE.to_string());
                    }
                    Ok(view) => {
                        set_ai_diff_text.set(ai_diff_excerpt(&view.diff));
                        set_ai_result.set(Some(view));
                        set_status.set(AI_LINT_UNCONFIRMED_MESSAGE.to_string());
                        if let Some(dialog) = ai_dialog_ref.get() {
                            let _ = dialog.show_modal();
                        }
                        if let Some(button) = ai_discard_ref.get() {
                            let _ = button.focus();
                        }
                    }
                    Err(_) => {
                        set_ai_pending.set(None);
                        set_status.set(AI_FAILED_MESSAGE.to_string());
                    }
                }
            });
        });

    let on_ai_generate = {
        let run = std::rc::Rc::clone(&run_ai);
        move |_: web_sys::MouseEvent| {
            let prompt = ai_input_text("editor-ai-prompt");
            if prompt.is_empty() {
                set_status.set(AI_PROMPT_REQUIRED_MESSAGE.to_string());
                return;
            }
            run(AiOperation::Generate { prompt });
        }
    };
    let on_ai_refine = {
        let run = std::rc::Rc::clone(&run_ai);
        move |_: web_sys::MouseEvent| {
            let instruction = ai_input_text("editor-ai-instruction");
            if instruction.is_empty() {
                set_status.set(AI_INSTRUCTION_REQUIRED_MESSAGE.to_string());
                return;
            }
            run(AiOperation::Refine {
                content: content.get_untracked(),
                instruction,
            });
        }
    };
    let on_ai_keep = {
        let apply = std::rc::Rc::clone(&apply_ai_content);
        move |_: web_sys::MouseEvent| {
            if let Some(view) = ai_result.get_untracked() {
                apply(view.content);
            }
            set_ai_result.set(None);
            set_ai_pending.set(None);
            set_ai_diff_text.set(String::new());
            set_status.set(AI_SAVED_MESSAGE.to_string());
            if let Some(dialog) = ai_dialog_ref.get() {
                dialog.close();
            }
        }
    };
    let on_ai_regenerate = {
        let run = std::rc::Rc::clone(&run_ai);
        move |_: web_sys::MouseEvent| {
            let operation = ai_pending.get_untracked();
            set_ai_result.set(None);
            if let Some(dialog) = ai_dialog_ref.get() {
                dialog.close();
            }
            if let Some(operation) = operation {
                run(operation);
            }
        }
    };
    let on_ai_discard = move |_: web_sys::MouseEvent| {
        set_ai_result.set(None);
        set_ai_pending.set(None);
        set_ai_diff_text.set(String::new());
        set_status.set(AI_DISCARDED_MESSAGE.to_string());
        if let Some(dialog) = ai_dialog_ref.get() {
            dialog.close();
        }
    };

    // 保存失敗（ADR-0154 / 0164）のうち Editor 向けだけを受け取り、
    // 利用者向けの status に表示する。Reader 向けイベントは受け取らない。
    // dispatch_event は同期なので、Save ハンドラの report_save_failure の
    // 直後にこのリスナーが走る。本文はイベントにも status にも載せない。
    if let Some(window) = web_sys::window() {
        let event_name = SaveErrorTarget::Editor.event_name();
        let on_save_error = Closure::wrap(Box::new(move |_event: web_sys::Event| {
            set_status.set(SAVE_ERROR_MESSAGE.to_string());
        }) as Box<dyn FnMut(web_sys::Event)>);
        let _ = window
            .add_event_listener_with_callback(event_name, on_save_error.as_ref().unchecked_ref());
        // SPA 再マウントで古い signal への set が残らないよう、Owner 破棄時に解除する。
        // on_cleanup は Send + Sync を要求するため、!Send な Window/Closure を
        // SendWrapper で包んだ Option で保持し、remove の後に drop する。
        let listener = SendWrapper::new(Some((window, event_name, on_save_error)));
        on_cleanup(move || {
            if let Some((window, event_name, callback)) = listener.take() {
                let _ = window.remove_event_listener_with_callback(
                    event_name,
                    callback.as_ref().unchecked_ref(),
                );
            }
        });
    }

    // 未保存の変更がある間は、タブを閉じる・再読み込みする前に
    // ブラウザ標準の確認ダイアログを出す（beforeunload）。
    if let Some(window) = web_sys::window() {
        let dirty = std::rc::Rc::clone(&is_dirty);
        let on_before_unload = Closure::wrap(Box::new(move |event: web_sys::Event| {
            if !dirty.get() {
                return;
            }
            event.prevent_default();
            // 一部のブラウザは returnValue の設定を必要とする。
            let _ = js_sys::Reflect::set(
                event.unchecked_ref::<JsValue>(),
                &JsValue::from_str("returnValue"),
                &JsValue::from_str(""),
            );
        }) as Box<dyn FnMut(web_sys::Event)>);
        let _ = window.add_event_listener_with_callback(
            "beforeunload",
            on_before_unload.as_ref().unchecked_ref(),
        );
        let listener = SendWrapper::new(Some((window, on_before_unload)));
        on_cleanup(move || {
            if let Some((window, callback)) = listener.take() {
                let _ = window.remove_event_listener_with_callback(
                    "beforeunload",
                    callback.as_ref().unchecked_ref(),
                );
            }
        });
    }

    // 入力を EDITOR_AUTOSAVE_DELAY_MS だけデバウンスして自動保存する。
    // タイマーは doc_id 変更時と Owner 破棄時に必ず解除し、別ドキュメントへ
    // 本文を書き込まないようにする。世代カウンタで、解除直前にキューされた
    // 古いコールバックの発火も無効化する。
    {
        let slot = std::rc::Rc::clone(&autosave_slot);
        let generation = std::rc::Rc::clone(&autosave_generation);
        let last_text = std::rc::Rc::clone(&autosave_last_text);
        Effect::new(move |_| {
            let _ = doc_id.get(); // doc_id 変更を購読するためだけに読む
            if let Some(window) = web_sys::window()
                && let Some((handle, _)) = slot.borrow_mut().take()
            {
                window.clear_timeout_with_handle(handle);
            }
            generation.set(generation.get().wrapping_add(1));
            // 別文書へ切り替えたら直前の自動保存本文も破棄する。残っていると
            // 同じ本文を入力したときに自動保存がスキップされる（lost update）。
            *last_text.borrow_mut() = None;
        });
    }

    {
        // on_cleanup は Send + Sync を要求するため、!Send な Rc を
        // SendWrapper で包んで保持する（既存のイベントリスナーと同じ方式）。
        let state = SendWrapper::new(std::rc::Rc::clone(&autosave_slot));
        on_cleanup(move || {
            if let Some(window) = web_sys::window()
                && let Some((handle, _)) = (**state).borrow_mut().take()
            {
                window.clear_timeout_with_handle(handle);
            }
        });
    }

    // view! 内の各ハンドラへ個別に clone を渡し、move による所有権競合を避ける。
    let save_click_slot = std::rc::Rc::clone(&autosave_slot);
    let save_click_last_text = std::rc::Rc::clone(&autosave_last_text);
    let save_click_dirty = std::rc::Rc::clone(&is_dirty);
    let input_slot = std::rc::Rc::clone(&autosave_slot);
    let input_generation = std::rc::Rc::clone(&autosave_generation);
    let input_last_text = std::rc::Rc::clone(&autosave_last_text);
    let input_dirty = std::rc::Rc::clone(&is_dirty);
    let input_lint_visible = std::rc::Rc::clone(&lint_result_visible);
    let lint_click_visible = std::rc::Rc::clone(&lint_result_visible);

    // ディスク保存（desktop 専用）。クリック時に runtime を再確認し、
    // 保留中の自動保存タイマーを止めて世代を進めることで、保存後に古い
    // コールバックが下書きを再作成しないようにする。
    let on_save_to_disk = {
        let slot = std::rc::Rc::clone(&autosave_slot);
        let generation = std::rc::Rc::clone(&autosave_generation);
        let last_text = std::rc::Rc::clone(&autosave_last_text);
        let dirty = std::rc::Rc::clone(&is_dirty);
        // 二重送信を防ぐ。in flight 中の再クリックは無視する。
        let saving = std::rc::Rc::new(std::cell::Cell::new(false));
        move |_: web_sys::MouseEvent| {
            if !is_desktop_runtime() || saving.get() {
                return;
            }
            let id = doc_id.get_untracked();
            let text = content.get_untracked();
            let Some(request) = save_document_request(&id, &text) else {
                set_status.set(SAVE_TO_DISK_ERROR_MESSAGE.to_string());
                return;
            };
            let Ok(args) = serde_wasm_bindgen::to_value(&request) else {
                set_status.set(SAVE_TO_DISK_ERROR_MESSAGE.to_string());
                return;
            };
            saving.set(true);
            if let Some(window) = web_sys::window()
                && let Some((handle, _)) = slot.borrow_mut().take()
            {
                window.clear_timeout_with_handle(handle);
            }
            generation.set(generation.get().wrapping_add(1));
            let saved_generation = generation.get();
            let generation_cell = std::rc::Rc::clone(&generation);
            let id_for_save = id.clone();
            let text_for_save = text.clone();
            let last_text_for_save = std::rc::Rc::clone(&last_text);
            let dirty_for_save = std::rc::Rc::clone(&dirty);
            let saving_cell = std::rc::Rc::clone(&saving);
            wasm_bindgen_futures::spawn_local(async move {
                let result = invoke_update("save_document", &args).await;
                // 保存中に別文書へ遷移／本文が変わった場合は後始末をしない。
                if generation_cell.get() != saved_generation
                    || doc_id.get_untracked() != id_for_save
                    || content.get_untracked() != text_for_save
                {
                    saving_cell.set(false);
                    return;
                }
                match result {
                    Ok(_) => {
                        let cleared = remove_editor_draft(&id_for_save);
                        *last_text_for_save.borrow_mut() = Some(text_for_save);
                        dirty_for_save.set(false);
                        set_status.set(
                            if cleared {
                                SAVE_TO_DISK_SUCCESS_MESSAGE
                            } else {
                                SAVE_TO_DISK_DRAFT_CLEAR_FAILED_MESSAGE
                            }
                            .to_string(),
                        );
                    }
                    Err(_) => {
                        set_status.set(SAVE_TO_DISK_ERROR_MESSAGE.to_string());
                    }
                }
                saving_cell.set(false);
            });
        }
    };

    // 表示本文を textarea と content シグナルへ同時に入れる。prop:value を使わない
    // 契約を保つため textarea 自身へ set_value する（本文は DOM 属性へ出さない）。
    let apply_body: std::rc::Rc<dyn Fn(String)> = std::rc::Rc::new(move |text: String| {
        set_content.set(text.clone());
        if let Some(window) = web_sys::window()
            && let Some(document) = window.document()
            && let Some(element) = document.get_element_by_id("editor-input")
            && let Ok(textarea) = element.dyn_into::<web_sys::HtmlTextAreaElement>()
        {
            textarea.set_value(&text);
        }
    });

    // 下書きの復元と sample / e2e 以外の本文取得。IPC が遅れて届いても
    // 古い世代の結果は新しい doc_id の本文を上書きしない。
    let content_generation = std::rc::Rc::clone(&autosave_generation);
    Effect::new(move |_| {
        let id = doc_id.get();
        if let Some(draft) = load_editor_draft(&id) {
            apply_body(draft.clone());
            // 上限超の下書きでも本文はそのまま復元し、固定文言だけで警告する。
            // 本文・サイズ値は status / console へ出さない。
            if draft.len() > EDITOR_DRAFT_MAX_BYTES {
                set_status.set(EDITOR_DRAFT_TOO_LARGE_RESTORED_MESSAGE.to_string());
            }
        } else {
            // 下書きが無い文書へ切り替えたとき、前文書の本文が textarea に
            // 残らないよう即座に空へする。IPC 取得結果はこの後に上書きする。
            apply_body(String::new());
            set_status.set(String::new());
        }
        if is_placeholder_doc_id(&id) {
            return;
        }
        if !is_desktop_runtime() || !is_uuid_id(&id) {
            set_status.set("文書 ID が不正です".to_string());
            return;
        }
        let generation = content_generation.get();
        let generation_cell = std::rc::Rc::clone(&content_generation);
        let id_for_fetch = id.clone();
        let apply = std::rc::Rc::clone(&apply_body);
        // 取得開始時点の本文を控え、IPC 応答前にユーザーが入力していれば適用しない。
        let text_at_request = content.get();
        wasm_bindgen_futures::spawn_local(async move {
            let Ok(ipc_text) = fetch_document_content(&id_for_fetch).await else {
                // 失敗時は生エラーを status へ出さず、下書き復元の文言を維持する。
                return;
            };
            if generation_cell.get() != generation
                || doc_id.get_untracked() != id_for_fetch
                || content.get_untracked() != text_at_request
            {
                return;
            }
            let draft_notice = EDITOR_DRAFT_RESTORED_DIFFERENT_MESSAGE;
            let (text, notice) = match load_editor_draft(&id_for_fetch) {
                Some(draft) if draft != ipc_text => (draft, Some(draft_notice)),
                _ => (ipc_text, None),
            };
            apply(text);
            if let Some(notice) = notice {
                set_status.set(notice.to_string());
            }
        });
    });

    view! {
        <div class="editor-container" data-doc-id=move || {
            let id = doc_id.get();
            if is_placeholder_doc_id(&id) || is_uuid_id(&id) { id } else { "invalid".to_string() }
        }>
            <div class="editor-toolbar">
                <button
                    class="btn"
                    title="Save draft（ブラウザー内に下書きを保存 / browser local）"
                    aria-label="Save draft（下書きを保存）"
                    on:click=move |_| {
                        // 手動保存が保留中の自動保存に置き換わるためタイマーを解除する。
                        // これで「下書きを保存しました」が自動保存の文言へ上書きされない。
                        if let Some(window) = web_sys::window()
                            && let Some((handle, _)) = save_click_slot.borrow_mut().take()
                        {
                            window.clear_timeout_with_handle(handle);
                        }
                        let id = doc_id.get_untracked();
                        let text = content.get_untracked();
                        if save_editor_draft(&id, &text) {
                            // 手動保存した本文を自動保存の比較基準へ同期する。
                            // 保存済みのため、同一本文の自動保存はスキップされる。
                            *save_click_last_text.borrow_mut() = Some(text.clone());
                            save_click_dirty.set(false);
                            set_status.set("下書きを保存しました".to_string());
                        } else if text.len() > EDITOR_DRAFT_MAX_BYTES {
                            // 本文・サイズ値は status へ出さず、理由は固定文言だけで伝える。
                            set_status.set(EDITOR_DRAFT_TOO_LARGE_MESSAGE.to_string());
                        } else {
                            set_status.set(SAVE_ERROR_MESSAGE.to_string());
                        }
                    }
                >
                    "下書きを保存"
                </button>
                <button
                    class="btn"
                    disabled=move || !is_desktop || ai_busy.get()
                    title="AI 生成（desktop only, not implemented in the browser build）"
                    aria-label="AI 生成（デスクトップ版のみ・ブラウザー版では未実装）"
                    on:click=on_ai_generate
                >
                    "AI 生成"
                </button>
                <button
                    class="btn"
                    disabled=move || !is_desktop || ai_busy.get()
                    title="AI 推敲（desktop only, not implemented in the browser build）"
                    aria-label="AI 推敲（デスクトップ版のみ・ブラウザー版では未実装）"
                    on:click=on_ai_refine
                >
                    "AI 推敲"
                </button>
                <button
                    class="btn"
                    title="静的検査（ブラウザー内の Markdown を検査）"
                    aria-label="静的検査"
                    on:click=move |_| {
                        #[cfg(target_arch = "wasm32")]
                        let message = {
                            let source = content.get_untracked();
                            match openrustbooks_core::WasmMarkdownLinter::new(JsValue::NULL)
                                .and_then(|linter| linter.lint(source))
                            {
                                Ok(value) => match value.dyn_into::<js_sys::Array>() {
                                    Ok(issues) => {
                                        Some(format!("静的検査: {} 件", issues.length()))
                                    }
                                    Err(_) => Some("静的検査に失敗しました".to_string()),
                                },
                                Err(_) => Some("静的検査に失敗しました".to_string()),
                            }
                        };
                        #[cfg(not(target_arch = "wasm32"))]
                        let message: Option<String> = None;
                        if let Some(message) = message {
                            set_status.set(message);
                            // 直後の自動保存が同じ status を上書きしないよう記録する。
                            lint_click_visible.set(true);
                        }
                    }
                >
                    "静的検査"
                </button>
                <select
                    class="format-select"
                    disabled=true
                    title="書式選択（desktop only, not implemented in the browser build）"
                    aria-label="書式選択（デスクトップ版のみ・ブラウザー版では未実装）"
                >
                    <option value="markdown">"Markdown"</option>
                    <option value="txt">"プレーンテキスト"</option>
                </select>
            </div>
            // ディスク保存はツールバー外に置く（ツールバー子要素 5 個を不変に保つ）。
            // ブラウザでは disabled にし、title / aria に desktop only を明示する。
            <div class="save-to-disk">
                <button
                    id="save-to-disk"
                    class="btn"
                    disabled=move || !is_desktop
                    title="ディスクに保存（desktop only, not implemented in the browser build）"
                    aria-label="ディスクに保存（desktop only / デスクトップ版のみ・ブラウザー版では無効）"
                    on:click=on_save_to_disk
                >
                    "ディスクに保存"
                </button>
            </div>
            // AI の入力はツールバー外に置く（ツールバー子要素 5 個を不変に保つ）。
            <div class="ai-inputs">
                <label for="editor-ai-prompt">"生成プロンプト"</label>
                <input id="editor-ai-prompt" class="ai-input" type="text" aria-label="生成プロンプト" placeholder="生成する内容を入力" disabled=move || !is_desktop || ai_busy.get()/>
                <label for="editor-ai-instruction">"推敲指示"</label>
                <input id="editor-ai-instruction" class="ai-input" type="text" aria-label="推敲指示" placeholder="推敲の指示を入力" disabled=move || !is_desktop || ai_busy.get()/>
            </div>
            <p class="editor-status" role="status" aria-live="polite">{move || status.get()}</p>
            <textarea
                id="editor-input"
                class="editor-pane"
                aria-label="文書エディター"
                placeholder="ここに入力するとプレビューへ反映されます…"
                on:input=move |event: web_sys::Event| {
                    if let Some(textarea) = event
                        .target()
                        .and_then(|target| target.dyn_into::<web_sys::HtmlTextAreaElement>().ok())
                    {
                        set_content.set(textarea.value());
                        input_dirty.set(true);
                        // 新しい入力で静的検査の結果表示は古くなるため解除する。
                        input_lint_visible.set(false);
                        // 保存が完了するまでは未保存状態を伝える。aria-live="polite" の
                        // 既存領域なので、同じ文言の再 set は読み上げの無駄を避け
                        // スキップする（modern-web-guidance: accessibility）。
                        if status.get_untracked() != EDITOR_UNSAVED_MESSAGE {
                            set_status.set(EDITOR_UNSAVED_MESSAGE.to_string());
                        }

                        // 古いタイマーを解除してから作り直す（デバウンス）。
                        // 解除時は保持中の Closure も drop し、リークを防ぐ。
                        if let Some(window) = web_sys::window() {
                            if let Some((handle, _)) = input_slot.borrow_mut().take() {
                                window.clear_timeout_with_handle(handle);
                            }
                            let generation = input_generation.get();
                            let slot = std::rc::Rc::clone(&input_slot);
                            let generation_cell = std::rc::Rc::clone(&input_generation);
                            let last_text = std::rc::Rc::clone(&input_last_text);
                            let dirty = std::rc::Rc::clone(&input_dirty);
                            let lint_visible = std::rc::Rc::clone(&input_lint_visible);
                            let id = doc_id.get_untracked();
                            let callback = Closure::wrap(Box::new(move || {
                                // doc_id 変更 / cleanup で無効化された古い発火は捨てる。
                                if generation_cell.get() != generation
                                    || doc_id.get_untracked() != id
                                {
                                    return;
                                }
                                let text = content.get_untracked();
                                // 同一本文の再試行は保存も通知もしない（失敗時の
                                // console.error 連発を防ぐ）。
                                if last_text.borrow().as_deref() == Some(text.as_str()) {
                                    return;
                                }
                                *last_text.borrow_mut() = Some(text.clone());
                                // 上限超は自動保存しない（setItem も共通通知も出さず、
                                // 手動 Save と同じ固定文言だけを表示する）。
                                if text.len() > EDITOR_DRAFT_MAX_BYTES {
                                    if status.get_untracked() != EDITOR_DRAFT_TOO_LARGE_MESSAGE {
                                        set_status.set(EDITOR_DRAFT_TOO_LARGE_MESSAGE.to_string());
                                    }
                                    return;
                                }
                                if save_editor_draft(&id, &text) {
                                    dirty.set(false);
                                    // 静的検査の結果を表示中は、その文言を上書きしない。
                                    if !lint_visible.get()
                                        && status.get_untracked() != EDITOR_AUTOSAVED_MESSAGE
                                    {
                                        set_status.set(EDITOR_AUTOSAVED_MESSAGE.to_string());
                                    }
                                }
                                // 失敗時は save_editor_draft の共通通知（イベント
                                // リスナーが SAVE_ERROR_MESSAGE を status へ出す）に任せ、
                                // 自動保存固有の成功文言は出さない。
                            })
                                as Box<dyn FnMut()>);
                            if let Ok(handle) = window
                                .set_timeout_with_callback_and_timeout_and_arguments_0(
                                    callback.as_ref().unchecked_ref(),
                                    EDITOR_AUTOSAVE_DELAY_MS,
                                )
                            {
                                *slot.borrow_mut() = Some((handle, callback));
                            }
                        }
                    }
                }
            ></textarea>
            <div class="preview-pane">
                <Preview content=content set_content=set_content/>
            </div>
            // lint 不合格のときだけ開く確認ダイアログ。本文・パス・code は属性へ出さない。
            <dialog
                id="editor-ai-dialog"
                class="ai-confirm-dialog"
                node_ref=ai_dialog_ref
                aria-labelledby="editor-ai-title"
                on:cancel=move |_: web_sys::Event| {
                    // Esc で閉じたときも確認待ちの状態を残さない。
                    set_ai_result.set(None);
                    set_ai_pending.set(None);
                    set_ai_diff_text.set(String::new());
                }
            >
                <h2 id="editor-ai-title">"AI の結果を確認してください"</h2>
                <p>"静的検査に合格しませんでした。差分の抜粋を確認してください。"</p>
                <p class="ai-diff-excerpt">{move || ai_diff_text.get()}</p>
                <div class="dialog-actions">
                    <button type="button" class="btn" on:click=on_ai_keep>"このまま保存"</button>
                    <button type="button" class="btn" on:click=on_ai_regenerate>"再生成"</button>
                    <button type="button" class="btn" node_ref=ai_discard_ref autofocus on:click=on_ai_discard>"破棄"</button>
                </div>
            </dialog>
        </div>
    }
}
/// 下書きの最大サイズ（UTF-8 バイト数）。これを超える本文は保存しない。
pub(crate) const EDITOR_DRAFT_MAX_BYTES: usize = 1_048_576;

/// 下書きが上限を超えたときの固定文言。本文・サイズ値は載せない。
pub(crate) const EDITOR_DRAFT_TOO_LARGE_MESSAGE: &str = "下書きが大きすぎて保存できません";

/// 上限超の下書きを復元したときの固定文言。本文・サイズ値は載せない。
pub(crate) const EDITOR_DRAFT_TOO_LARGE_RESTORED_MESSAGE: &str =
    "保存済みの下書きが大きすぎます。編集して保存してください。";

/// 入力から自動保存までの固定遅延（ms）。Web 側から設定が渡されていないため
/// 固定値を使う（設定連携は将来の契約変更として ADR に記録する）。
/// 連続入力で status の aria-live 通知が溢れないようデバウンスする。
pub(crate) const EDITOR_AUTOSAVE_DELAY_MS: i32 = 800;

/// 入力直後に未保存状態を伝える文言。
pub(crate) const EDITOR_UNSAVED_MESSAGE: &str = "未保存の変更があります";

/// 自動保存に成功したことを伝える文言。
pub(crate) const EDITOR_AUTOSAVED_MESSAGE: &str = "下書きを自動保存しました";

/// IPC 本文と異なるローカル下書きを復元したときの固定文言。
/// 本文・サイズ・path は一切含まない。
pub(crate) const EDITOR_DRAFT_RESTORED_DIFFERENT_MESSAGE: &str =
    "ローカルの下書きを復元しました。保存済みの内容と異なります";

/// ディスク保存の成否を伝える固定日本語文言。IPC の code / message / path は出さない。
pub(crate) const SAVE_TO_DISK_SUCCESS_MESSAGE: &str = "文書を保存しました";
pub(crate) const SAVE_TO_DISK_ERROR_MESSAGE: &str = "文書を保存できませんでした";
/// 保存自体は成功したがローカル下書きを消せなかった場合の固定文言。
pub(crate) const SAVE_TO_DISK_DRAFT_CLEAR_FAILED_MESSAGE: &str =
    "文書を保存しましたが、ローカルの下書きを削除できませんでした";

/// sample / e2e の固定 id は IPC を持たないため get_document_content を呼ばない。
pub(crate) fn is_placeholder_doc_id(id: &str) -> bool {
    matches!(id, "sample" | "e2e")
}

/// `save_document` へ渡す引数を組み立てる。有効 UUID 以外は受け付けない。
/// placeholder は desktop に登録されていないため IPC へ渡さない（fail-closed）。
/// 引数は id と content の 2 つだけに固定する。
pub(crate) fn save_document_request(id: &str, content: &str) -> Option<serde_json::Value> {
    if !is_uuid_id(id) {
        return None;
    }
    Some(serde_json::json!({ "id": id, "content": content }))
}

/// エディタの下書きを保存する localStorage キーの接頭辞。
pub(crate) const EDITOR_DRAFT_KEY_PREFIX: &str = "openrustbooks:editor:";

/// ドキュメント ID から下書きキーを作る。
pub(crate) fn editor_draft_key(doc_id: &str) -> String {
    format!("{EDITOR_DRAFT_KEY_PREFIX}{doc_id}")
}

/// 下書き本文を読み込む。localStorage が使えない・キーが無い場合は `None`。
pub(crate) fn load_editor_draft(doc_id: &str) -> Option<String> {
    let storage = web_sys::window()?.local_storage().ok()??;
    storage.get_item(&editor_draft_key(doc_id)).ok()?
}

/// 下書き本文を保存する。本文は status / console に出さず、失敗時は
/// ADR-0154 の共通通知（カスタムイベント + console.error）だけを発行する。
pub(crate) fn save_editor_draft(doc_id: &str, content: &str) -> bool {
    // 上限超は set_item を一切呼ばずに失敗通知だけ出す（本文・サイズは渡さない）。
    if content.len() > EDITOR_DRAFT_MAX_BYTES {
        report_save_failure("下書き", SaveErrorTarget::Editor);
        return false;
    }
    let Some(window) = web_sys::window() else {
        report_save_failure("下書き", SaveErrorTarget::Editor);
        return false;
    };
    let Ok(Some(storage)) = window.local_storage() else {
        report_save_failure("下書き", SaveErrorTarget::Editor);
        return false;
    };
    if storage.set_item(&editor_draft_key(doc_id), content).is_ok() {
        true
    } else {
        report_save_failure("下書き", SaveErrorTarget::Editor);
        false
    }
}

/// ディスク保存の成功後に、その文書のローカル下書きだけを削除する。
/// localStorage が使えない場合も利用者へは何も出さない（固定文言のみ）。
pub(crate) fn remove_editor_draft(doc_id: &str) -> bool {
    let Some(window) = web_sys::window() else {
        return false;
    };
    let Ok(Some(storage)) = window.local_storage() else {
        return false;
    };
    storage.remove_item(&editor_draft_key(doc_id)).is_ok()
}

#[cfg(test)]
mod save_to_disk_tests {
    use super::{
        SAVE_TO_DISK_DRAFT_CLEAR_FAILED_MESSAGE, SAVE_TO_DISK_ERROR_MESSAGE,
        SAVE_TO_DISK_SUCCESS_MESSAGE, is_placeholder_doc_id, is_uuid_id, save_document_request,
    };

    const VALID_UUID: &str = "3f4c9a2e-6b7d-4c81-9f0a-2b5d8e1c7a44";

    #[test]
    fn request_accepts_only_valid_uuid() {
        for id in ["sample", "e2e"] {
            assert!(
                save_document_request(id, "本文").is_none(),
                "placeholder は却下: {id}"
            );
        }
        let id = VALID_UUID;
        let args = save_document_request(id, "本文").expect("UUID は許可");
        assert_eq!(args["id"].as_str(), Some(id));
        assert_eq!(args["content"].as_str(), Some("本文"));
        assert_eq!(args.as_object().map_or(0, |object| object.len()), 2);
        assert!(!args.to_string().contains("path"), "path は渡さない: {id}");
    }

    #[test]
    fn request_rejects_raw_path_and_arbitrary_id() {
        for id in [
            "/home/alice/notes.md",
            "C:\\Users\\alice\\notes.md",
            "../notes.md",
            "..",
            "/",
            "sample/../../etc/passwd",
            "file:///etc/passwd",
            "not-a-uuid",
            "",
        ] {
            assert!(
                save_document_request(id, "本文").is_none(),
                "path 由来 / 不正な id は拒否: {id}"
            );
            assert!(
                !is_placeholder_doc_id(id) && !is_uuid_id(id),
                "不正な id を検証で通さない: {id}"
            );
        }
    }

    #[test]
    fn status_messages_are_fixed_without_error_details() {
        assert_eq!(SAVE_TO_DISK_SUCCESS_MESSAGE, "文書を保存しました");
        assert_eq!(SAVE_TO_DISK_ERROR_MESSAGE, "文書を保存できませんでした");
        assert_eq!(
            SAVE_TO_DISK_DRAFT_CLEAR_FAILED_MESSAGE,
            "文書を保存しましたが、ローカルの下書きを削除できませんでした"
        );
        for message in [
            SAVE_TO_DISK_SUCCESS_MESSAGE,
            SAVE_TO_DISK_ERROR_MESSAGE,
            SAVE_TO_DISK_DRAFT_CLEAR_FAILED_MESSAGE,
        ] {
            assert!(!message.contains("code"));
            assert!(!message.contains("message"));
            assert!(!message.contains("/"));
        }
    }
}
