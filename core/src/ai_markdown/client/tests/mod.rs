mod ollama;
mod openai_and_anthropic;
mod url_and_factory;

use super::EMPTY_AI_RESPONSE;
use crate::CoreError;

fn assert_empty_response_error(error: &CoreError) {
    assert!(
        matches!(error, CoreError::AiProvider(_)),
        "AiProvider 以外のエラー: {error:?}"
    );
    // 固定文言のみで、host / body / secret が一切含まれないことを確認する。
    assert_eq!(
        error.to_string(),
        format!("AI provider error: {EMPTY_AI_RESPONSE}"),
        "固定文言以外が含まれる: {error}"
    );
}
