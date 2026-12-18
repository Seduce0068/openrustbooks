//! Reader の履歴移動・検索ハイライトの遅延適用。

use std::cell::RefCell;
use std::rc::Rc;

use leptos::prelude::*;
use send_wrapper::SendWrapper;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

use crate::ai::DebounceSlot;
use crate::reader_progress::{content_scroll_left, content_scroll_top, saved_scroll_left};
use crate::reader_search::{activate_reader_search_hit, apply_reader_search};
use crate::storage::{HistoryEntry, RenderChapter, now_millis, save_history};

use super::reader_state::{HistoryEntryView, ReaderRuntime, ReaderSignals};

const HISTORY_LIMIT: usize = 50;

/// 章表示・検索入力の変化に応じて DOM へ検索ハイライトを適用する。
pub(crate) fn init_reader_search_effect(signals: &ReaderSignals) {
    let ReaderSignals {
        content,
        search_query,
        set_search_total,
        set_search_active,
        ..
    } = *signals;

    // 検索入力・章切り替え後に DOM へ安全にハイライトを適用する。
    let search_slot: DebounceSlot = Rc::new(RefCell::new(None));
    {
        let slot = SendWrapper::new(Rc::clone(&search_slot));
        on_cleanup(move || {
            if let Some(window) = web_sys::window()
                && let Some((handle, _)) = (**slot).borrow_mut().take()
            {
                window.clear_timeout_with_handle(handle);
            }
        });
    }
    Effect::new(move |_| {
        let _ = content.get();
        let query = search_query.get();
        if let Some(window) = web_sys::window()
            && let Some((handle, _)) = search_slot.borrow_mut().take()
        {
            window.clear_timeout_with_handle(handle);
        }
        let callback = Closure::wrap(Box::new(move || {
            let total = apply_reader_search(&query);
            set_search_total.set(total);
            if total == 0 {
                set_search_active.set(None);
            } else {
                set_search_active.set(Some(0));
                activate_reader_search_hit(0);
            }
        }) as Box<dyn FnMut()>);
        if let Some(window) = web_sys::window()
            && let Ok(handle) = window.set_timeout_with_callback_and_timeout_and_arguments_0(
                callback.as_ref().unchecked_ref(),
                0,
            )
        {
            *search_slot.borrow_mut() = Some((handle, callback));
        }
    });
}

/// 履歴操作のコアとなるクロージャ群。
#[derive(Clone)]
pub(crate) struct ReaderHistoryActions {
    pub(crate) sync_history: Rc<dyn Fn()>,
    pub(crate) push_history_entry: Rc<dyn Fn(usize, Option<String>, i32, Option<i32>)>,
    pub(crate) navigate_to: Rc<dyn Fn(usize, Option<String>)>,
    pub(crate) jump_to_history: Rc<dyn Fn(usize)>,
    pub(crate) back_action: Rc<dyn Fn()>,
    pub(crate) forward_action: Rc<dyn Fn()>,
    pub(crate) clear_history: Rc<dyn Fn()>,
    pub(crate) delete_entry: Rc<dyn Fn()>,
}

/// 履歴操作クロージャを構築する。
pub(crate) fn build_history_actions(
    runtime: &ReaderRuntime,
    signals: &ReaderSignals,
    render_chapter: RenderChapter,
) -> ReaderHistoryActions {
    let history = Rc::clone(&runtime.history);
    let history_index = Rc::clone(&runtime.history_index);
    let history_key_state = Rc::clone(&runtime.history_key_state);
    let current_fragment = Rc::clone(&runtime.current_fragment);
    let ReaderSignals {
        set_history_state,
        set_history_entries,
        current,
        vertical,
        ..
    } = *signals;

    // 履歴の件数と現在位置を UI 用の signal に反映する。
    let sync_history: Rc<dyn Fn()> = {
        let history = Rc::clone(&history);
        let history_index = Rc::clone(&history_index);
        Rc::new(move || {
            set_history_state.set((history.borrow().len(), history_index.get()));
            let entries: Vec<HistoryEntryView> = history
                .borrow()
                .iter()
                .enumerate()
                .map(|(index, entry)| {
                    (
                        index,
                        entry.chapter_index,
                        entry.fragment.clone(),
                        entry.saved_at,
                    )
                })
                .collect();
            set_history_entries.set(entries);
        })
    };

    // 現在位置を記録して移動先を履歴に積む（再描画は呼び出し側が行う）。
    let push_history_entry: Rc<dyn Fn(usize, Option<String>, i32, Option<i32>)> = {
        let history = Rc::clone(&history);
        let history_index = Rc::clone(&history_index);
        let sync_history = Rc::clone(&sync_history);
        let history_key_state = Rc::clone(&history_key_state);
        Rc::new(
            move |index: usize,
                  fragment: Option<String>,
                  scroll_top: i32,
                  scroll_left: Option<i32>| {
                let current_index = history_index.get();
                {
                    let mut entries = history.borrow_mut();
                    // 移動前の位置を現在エントリへ記録する。
                    if let Some(entry) = entries.get_mut(current_index)
                        && entry.chapter_index == current.get_untracked()
                    {
                        entry.fragment = None;
                        entry.scroll_top = content_scroll_top();
                        entry.scroll_left =
                            saved_scroll_left(vertical.get_untracked(), content_scroll_left());
                    }
                    // 戻った後に新しい移動をしたら、進む方向は捨てる。
                    entries.truncate(current_index.saturating_add(1));
                    entries.push(HistoryEntry {
                        chapter_index: index,
                        fragment,
                        scroll_top,
                        scroll_left,
                        saved_at: now_millis(),
                    });
                    if entries.len() > HISTORY_LIMIT {
                        let overflow = entries.len() - HISTORY_LIMIT;
                        entries.drain(0..overflow);
                    }
                    history_index.set(entries.len() - 1);
                }
                sync_history();
                if let Some(key) = history_key_state.borrow().as_ref() {
                    save_history(key, &history.borrow(), history_index.get());
                }
            },
        )
    };

    // 章を移動し、履歴に積む。
    let navigate_to: Rc<dyn Fn(usize, Option<String>)> = {
        let push_history_entry = Rc::clone(&push_history_entry);
        let render_chapter = Rc::clone(&render_chapter);
        Rc::new(move |index, fragment| {
            push_history_entry(index, fragment.clone(), 0, None);
            render_chapter(index, fragment, None, None);
        })
    };

    // 指定した履歴インデックスへジャンプする。戻る・進む・一覧選択で使う。
    let jump_to_history: Rc<dyn Fn(usize)> = {
        let history = Rc::clone(&history);
        let history_index = Rc::clone(&history_index);
        let sync_history = Rc::clone(&sync_history);
        let render_chapter = Rc::clone(&render_chapter);
        let history_key_state = Rc::clone(&history_key_state);
        Rc::new(move |new_index| {
            let entry = history.borrow().get(new_index).cloned();
            let Some(entry) = entry else {
                return;
            };
            let index = history_index.get();
            // 移動前の位置を現在エントリへ記録する。
            if let Some(previous) = history.borrow_mut().get_mut(index)
                && previous.chapter_index == current.get_untracked()
            {
                previous.fragment = None;
                previous.scroll_top = content_scroll_top();
                previous.scroll_left =
                    saved_scroll_left(vertical.get_untracked(), content_scroll_left());
            }
            history_index.set(new_index);
            sync_history();
            if let Some(key) = history_key_state.borrow().as_ref() {
                save_history(key, &history.borrow(), history_index.get());
            }
            render_chapter(
                entry.chapter_index,
                entry.fragment,
                Some(entry.scroll_top),
                entry.scroll_left,
            );
        })
    };

    let back_action: Rc<dyn Fn()> = {
        let history_index = Rc::clone(&history_index);
        let jump_to_history = Rc::clone(&jump_to_history);
        Rc::new(move || {
            let index = history_index.get();
            if index == 0 {
                return;
            }
            jump_to_history(index - 1);
        })
    };

    let forward_action: Rc<dyn Fn()> = {
        let history = Rc::clone(&history);
        let history_index = Rc::clone(&history_index);
        let jump_to_history = Rc::clone(&jump_to_history);
        Rc::new(move || {
            let index = history_index.get();
            if index.saturating_add(1) >= history.borrow().len() {
                return;
            }
            jump_to_history(index + 1);
        })
    };

    let clear_history: Rc<dyn Fn()> = {
        let history = Rc::clone(&history);
        let history_index = Rc::clone(&history_index);
        let sync_history = Rc::clone(&sync_history);
        let history_key_state = Rc::clone(&history_key_state);
        let current_fragment = Rc::clone(&current_fragment);
        Rc::new(move || {
            // 現在位置だけを残して履歴を消す。
            let entry = HistoryEntry {
                chapter_index: current.get_untracked(),
                fragment: current_fragment.borrow().clone(),
                scroll_top: content_scroll_top(),
                scroll_left: saved_scroll_left(vertical.get_untracked(), content_scroll_left()),
                saved_at: now_millis(),
            };
            *history.borrow_mut() = vec![entry];
            history_index.set(0);
            sync_history();
            if let Some(key) = history_key_state.borrow().as_ref() {
                save_history(key, &history.borrow(), history_index.get());
            }
        })
    };

    let delete_entry: Rc<dyn Fn()> = {
        let history = Rc::clone(&history);
        let history_index = Rc::clone(&history_index);
        let sync_history = Rc::clone(&sync_history);
        let history_key_state = Rc::clone(&history_key_state);
        Rc::new(move || {
            let mut entries = history.borrow_mut();
            if entries.len() <= 1 {
                return;
            }
            let index = history_index.get();
            if index >= entries.len() {
                return;
            }
            entries.remove(index);
            // 削除した位置に次のエントリが繰り上がる。最後を消した場合は
            // 1 つ前へ戻す。
            let next_index = if index >= entries.len() {
                entries.len() - 1
            } else {
                index
            };
            history_index.set(next_index);
            let raw = entries.clone();
            drop(entries);
            sync_history();
            if let Some(key) = history_key_state.borrow().as_ref() {
                save_history(key, &raw, next_index);
            }
        })
    };

    ReaderHistoryActions {
        sync_history,
        push_history_entry,
        navigate_to,
        jump_to_history,
        back_action,
        forward_action,
        clear_history,
        delete_entry,
    }
}

/// 履歴 UI のクリック・変更ハンドラーと確認ダイアログ。
pub(crate) struct ReaderHistoryViewHandlers {
    pub(crate) dialog_ref: NodeRef<leptos::html::Dialog>,
    pub(crate) on_history_back: Rc<dyn Fn(web_sys::MouseEvent)>,
    pub(crate) on_history_forward: Rc<dyn Fn(web_sys::MouseEvent)>,
    pub(crate) on_history_select: Rc<dyn Fn(web_sys::Event)>,
    pub(crate) on_history_clear: Rc<dyn Fn(web_sys::MouseEvent)>,
    pub(crate) on_history_delete: Rc<dyn Fn(web_sys::MouseEvent)>,
    pub(crate) on_confirm_delete: Rc<dyn Fn(web_sys::MouseEvent)>,
    pub(crate) on_cancel_delete: Rc<dyn Fn(web_sys::MouseEvent)>,
}

/// 履歴 UI ハンドラーを構築する。
pub(crate) fn build_history_view_handlers(
    signals: &ReaderSignals,
    actions: &ReaderHistoryActions,
) -> ReaderHistoryViewHandlers {
    let ReaderSignals {
        delete_target,
        set_delete_target,
        ..
    } = *signals;

    let on_history_back: Rc<dyn Fn(web_sys::MouseEvent)> = {
        let back_action = Rc::clone(&actions.back_action);
        Rc::new(move |_: web_sys::MouseEvent| back_action())
    };
    let on_history_forward: Rc<dyn Fn(web_sys::MouseEvent)> = {
        let forward_action = Rc::clone(&actions.forward_action);
        Rc::new(move |_: web_sys::MouseEvent| forward_action())
    };
    let on_history_select: Rc<dyn Fn(web_sys::Event)> = {
        let jump_to_history = Rc::clone(&actions.jump_to_history);
        Rc::new(move |event: web_sys::Event| {
            let Some(select) = event
                .target()
                .and_then(|target| target.dyn_into::<web_sys::HtmlSelectElement>().ok())
            else {
                return;
            };
            let Ok(new_index) = select.value().parse::<usize>() else {
                return;
            };
            jump_to_history(new_index);
        })
    };

    // 削除ボタンは確認ダイアログを開くだけにする。
    let dialog_ref: NodeRef<leptos::html::Dialog> = NodeRef::new();
    let open_delete_dialog = move |target: &str| {
        set_delete_target.set(target.to_string());
        if let Some(dialog) = dialog_ref.get() {
            let _ = dialog.show_modal();
        }
    };
    let on_history_clear: Rc<dyn Fn(web_sys::MouseEvent)> = {
        let open = open_delete_dialog;
        Rc::new(move |_: web_sys::MouseEvent| open("clear"))
    };
    let on_history_delete: Rc<dyn Fn(web_sys::MouseEvent)> = {
        let open = open_delete_dialog;
        Rc::new(move |_: web_sys::MouseEvent| open("entry"))
    };
    let on_confirm_delete: Rc<dyn Fn(web_sys::MouseEvent)> = {
        let clear = Rc::clone(&actions.clear_history);
        let delete = Rc::clone(&actions.delete_entry);
        Rc::new(move |_: web_sys::MouseEvent| {
            match delete_target.get_untracked().as_str() {
                "clear" => clear(),
                "entry" => delete(),
                _ => {}
            }
            set_delete_target.set(String::new());
            if let Some(dialog) = dialog_ref.get() {
                dialog.close();
            }
        })
    };
    let on_cancel_delete: Rc<dyn Fn(web_sys::MouseEvent)> =
        Rc::new(move |_: web_sys::MouseEvent| {
            set_delete_target.set(String::new());
            if let Some(dialog) = dialog_ref.get() {
                dialog.close();
            }
        });

    ReaderHistoryViewHandlers {
        dialog_ref,
        on_history_back,
        on_history_forward,
        on_history_select,
        on_history_clear,
        on_history_delete,
        on_confirm_delete,
        on_cancel_delete,
    }
}
