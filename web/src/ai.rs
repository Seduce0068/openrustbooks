//! ai module (split from web/src/lib.rs).

// Shared crate-level imports used by this module.
use crate::config::internal_error;
use crate::config::invoke_update;
use crate::errors::CommandError;
use wasm_bindgen::prelude::*;

/// AI コマンド結果の mirror DTO。既知 5 フィールド以外は受け付けず、
/// code / message / 生本文断片などを IPC 境界で捨てる（fail-closed）。
#[derive(serde::Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub(crate) struct AiResultView {
    pub(crate) content: String,
    /// desktop の DiffResult は構造を固定せず JSON として受け取る。
    pub(crate) diff: serde_json::Value,
    pub(crate) lint_passed: bool,
    /// 契約上 mirror するが画面には出さない。
    #[allow(dead_code)]
    pub(crate) attempts: usize,
    #[allow(dead_code)]
    pub(crate) tokens_used: usize,
}

/// 実行中の AI 操作。内容は signal とメモリだけに保持し、DOM 属性へは出さない。
#[derive(Clone)]
pub(crate) enum AiOperation {
    Generate {
        prompt: String,
    },
    Refine {
        content: String,
        instruction: String,
    },
}

pub(crate) const AI_GENERATE_STARTED_MESSAGE: &str = "AI 生成を開始しました";
pub(crate) const AI_REFINE_STARTED_MESSAGE: &str = "AI 推敲を開始しました";
pub(crate) const AI_PROMPT_REQUIRED_MESSAGE: &str = "生成する内容を入力してください";
pub(crate) const AI_INSTRUCTION_REQUIRED_MESSAGE: &str = "推敲の指示を入力してください";
pub(crate) const AI_SAVED_MESSAGE: &str = "AI の結果を反映しました";
pub(crate) const AI_DISCARDED_MESSAGE: &str = "AI の結果を破棄しました";
pub(crate) const AI_LINT_UNCONFIRMED_MESSAGE: &str =
    "静的検査に合格しませんでした。結果を確認してください。";
pub(crate) const AI_FAILED_MESSAGE: &str =
    "AI の処理に失敗しました。しばらくしてからもう一度お試しください。";

/// desktop ランタイム判定。invoke_update と同じ Reflect 経路で
/// __TAURI__.core.invoke の存在を確認する。ブラウザでは false 固定。
pub(crate) fn is_desktop_runtime() -> bool {
    let Some(window) = web_sys::window() else {
        return false;
    };
    let window: JsValue = window.into();
    let Ok(tauri) = js_sys::Reflect::get(&window, &JsValue::from_str("__TAURI__")) else {
        return false;
    };
    if tauri.is_undefined() || tauri.is_null() {
        return false;
    }
    let Ok(core) = js_sys::Reflect::get(&tauri, &JsValue::from_str("core")) else {
        return false;
    };
    if core.is_undefined() || core.is_null() {
        return false;
    }
    matches!(
        js_sys::Reflect::get(&core, &JsValue::from_str("invoke")),
        Ok(value) if value.is_function()
    )
}

/// AI command の引数を JSON から JsValue へ変換する。
pub(crate) fn ai_command_args(args: serde_json::Value) -> Result<JsValue, CommandError> {
    serde_wasm_bindgen::to_value(&args).map_err(|_| internal_error())
}

/// invoke_update を再利用し、結果を mirror DTO へ変換する薄いラッパ。
pub(crate) async fn ai_command_result(
    command: &str,
    args: &JsValue,
) -> Result<AiResultView, CommandError> {
    let value = invoke_update(command, args).await?;
    serde_wasm_bindgen::from_value(value).map_err(|_| internal_error())
}

/// generate_markdown(prompt, context, template) の呼び出し。
pub(crate) async fn invoke_generate_markdown(
    prompt: String,
    context: Option<String>,
    template: Option<String>,
) -> Result<AiResultView, CommandError> {
    let args = ai_command_args(serde_json::json!({
        "prompt": prompt,
        "context": context,
        "template": template,
    }))?;
    ai_command_result("generate_markdown", &args).await
}

/// refine_markdown(content, instruction, context) の呼び出し。
pub(crate) async fn invoke_refine_markdown(
    content: String,
    instruction: String,
    context: Option<String>,
) -> Result<AiResultView, CommandError> {
    let args = ai_command_args(serde_json::json!({
        "content": content,
        "instruction": instruction,
        "context": context,
    }))?;
    ai_command_result("refine_markdown", &args).await
}

/// 差分は行数だけをテキストで返す。内容（本文片・secret・path）は DOM へ出さない。
pub(crate) fn ai_diff_excerpt(diff: &serde_json::Value) -> String {
    let count = diff
        .get("hunks")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|hunk| hunk.get("lines").and_then(serde_json::Value::as_array))
        .flatten()
        .filter_map(|line| line.get("content").and_then(serde_json::Value::as_str))
        .count();
    format!("差分: {count} 行（全文は適用後にエディターで確認してください）")
}

/// AI 入力の値を DOM から直接読む（signal と属性へ本文を残さない）。
pub(crate) fn ai_input_text(id: &str) -> String {
    web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| document.get_element_by_id(id))
        .and_then(|element| element.dyn_into::<web_sys::HtmlInputElement>().ok())
        .map(|input| input.value().trim().to_string())
        .unwrap_or_default()
}

/// await の結果を現在の文書へ適用してよいか。
///
/// 非同期処理の開始時点と完了時点で文書 ID または自動保存世代が変わっていれば、
/// 結果は別文書を上書きし得るため破棄する。
pub(crate) fn async_result_is_current(
    doc_now: &str,
    doc_at_start: &str,
    generation_now: u32,
    generation_at_start: u32,
) -> bool {
    doc_now == doc_at_start && generation_now == generation_at_start
}

/// デバウンス中のタイマーハンドルと Closure をまとめて保持するスロット。
///
/// 解除時に両方を drop することで、`Closure::once_into_js` が
/// タイマー解除後に永久リークする問題を避ける。
pub(crate) type DebounceSlot = std::rc::Rc<std::cell::RefCell<Option<(i32, Closure<dyn FnMut()>)>>>;

#[cfg(test)]
mod ai_contract_tests {
    use super::{AiResultView, ai_diff_excerpt, async_result_is_current};

    #[test]
    fn async_result_is_discarded_after_document_or_generation_change() {
        assert!(async_result_is_current("doc-a", "doc-a", 3, 3));
        assert!(!async_result_is_current("doc-b", "doc-a", 3, 3));
        assert!(!async_result_is_current("doc-a", "doc-a", 4, 3));
    }

    fn sample_result() -> serde_json::Value {
        serde_json::json!({
            "content": "# 見出し",
            "diff": { "hunks": [{ "lines": [{ "content": "+ 先頭の行" }] }] },
            "lint_passed": false,
            "attempts": 2,
            "tokens_used": 42,
        })
    }

    #[test]
    fn mirror_accepts_only_the_five_fields() {
        let view: AiResultView = serde_json::from_value(sample_result()).expect("valid mirror");
        assert!(!view.lint_passed);
        assert_eq!(view.attempts, 2);
        assert_eq!(view.tokens_used, 42);
        let mut extra = sample_result();
        extra
            .as_object_mut()
            .expect("object")
            .insert("code".to_string(), serde_json::json!("SECRET"));
        assert!(serde_json::from_value::<AiResultView>(extra).is_err());
    }

    #[test]
    fn diff_excerpt_never_echoes_content() {
        let diff = serde_json::json!({
            "hunks": [{ "lines": [
                { "content": "+ sk-SECRET0123456789" },
                { "content": "  /home/user/private.txt" },
                { "content": "- 末尾の行" }
            ] }]
        });
        let text = ai_diff_excerpt(&diff);
        assert!(text.contains("3 行"), "{text}");
        assert!(!text.contains("sk-"), "{text}");
        assert!(!text.contains("/home"), "{text}");
        assert!(!text.contains("末尾"), "{text}");
        assert_eq!(
            ai_diff_excerpt(&serde_json::json!({})),
            "差分: 0 行（全文は適用後にエディターで確認してください）"
        );
    }
}
