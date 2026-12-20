use super::{
    AiClient, AiResponse, EMPTY_AI_RESPONSE, ProviderKind, TokenStream, validate_base_url,
};
use crate::{CoreError, CoreResult, config::OpenAiConfig};
use async_openai::types::chat::{
    ChatCompletionRequestUserMessageArgs, ChatCompletionResponseStream,
    CreateChatCompletionRequest, CreateChatCompletionResponse,
};
use async_openai::{Client, config::OpenAIConfig};
use async_trait::async_trait;
use futures::StreamExt;
use std::time::Duration;
use tiktoken_rs::{CoreBPE, bpe_for_model, cl100k_base_singleton};

/// OpenAI レスポンスから本文を取り出す。
///
/// `choices` が空、`message.content` が None、本文が空文字のいずれも固定文言で拒否する。
pub(super) fn openai_response_content(
    response: &CreateChatCompletionResponse,
) -> CoreResult<String> {
    let content = response
        .choices
        .first()
        .and_then(|choice| choice.message.content.as_deref())
        .ok_or_else(|| CoreError::ai_provider(EMPTY_AI_RESPONSE))?;
    if content.is_empty() {
        return Err(CoreError::ai_provider(EMPTY_AI_RESPONSE));
    }
    Ok(content.to_string())
}

/// OpenAI-compatible client
pub struct OpenAiClient {
    client: Client<OpenAIConfig>,
    model: String,
    tokenizer: &'static CoreBPE,
}

/// OpenAI チャットリクエストを組み立てる。
///
/// system role は使わず、渡された prompt を user message 1 件として送る。
/// テンプレート由来の system_prompt は `render()` が prompt 文字列へ挿入するため、
/// ここで別途 system message を付けると指示が二重になる。Ollama 側もテンプレート
/// 経由のみなので、両プロバイダで同じ user 1 件の意味に揃える。
pub(super) fn build_openai_request(
    prompt: &str,
    model: &str,
    max_tokens: usize,
    stream: bool,
) -> CoreResult<CreateChatCompletionRequest> {
    let messages = vec![
        ChatCompletionRequestUserMessageArgs::default()
            .content(prompt)
            .build()?
            .into(),
    ];

    Ok(CreateChatCompletionRequest {
        model: model.to_string(),
        messages,
        max_completion_tokens: Some(u32::try_from(max_tokens).unwrap_or(u32::MAX)),
        temperature: Some(0.3),
        top_p: Some(0.9),
        stream: Some(stream),
        ..Default::default()
    })
}

/// `extra_headers` の検証失敗時に返す固定文言。
///
/// ヘッダ名・値を一切含めないことで、機微値がエラー文言や Debug へ漏れることを防ぐ（ADR-0102）。
const INVALID_EXTRA_HEADER: &str = "OpenAI extra header is invalid";

/// 予約ヘッダを拒否した際の固定文言（キー・値を含めない）。
const RESERVED_EXTRA_HEADER: &str = "OpenAI extra header is reserved";

/// async-openai の custom headers は既存ヘッダを上書きする
/// （`async-openai-0.42.2/src/config.rs` の `with_header` 参照）。
/// `authorization` / `openai-organization` / `openai-project` / `openai-beta` を
/// config から差し込めると `with_api_key` / `with_org_id` の認証情報を上書きできるため、
/// 大文字小文字を問わず拒否する（ADR-0221）。
fn is_reserved_extra_header(name: &reqwest::header::HeaderName) -> bool {
    let name = name.as_str();
    name.eq_ignore_ascii_case("authorization")
        || name.eq_ignore_ascii_case("openai-organization")
        || name.eq_ignore_ascii_case("openai-project")
        || name.eq_ignore_ascii_case("openai-beta")
}

/// OpenAiClient::new() で明示されない場合の既定タイムアウト（AiConfig 既定値と一致）。
const DEFAULT_OPENAI_TIMEOUT_SECS: u64 = 60;

impl OpenAiClient {
    pub async fn new(config: &OpenAiConfig) -> CoreResult<Self> {
        Self::new_with_timeout(config, DEFAULT_OPENAI_TIMEOUT_SECS).await
    }

    pub async fn new_with_timeout(config: &OpenAiConfig, timeout_secs: u64) -> CoreResult<Self> {
        Self::new_for_provider(config, timeout_secs, ProviderKind::OpenAi).await
    }

    pub async fn new_for_provider(
        config: &OpenAiConfig,
        timeout_secs: u64,
        provider: ProviderKind,
    ) -> CoreResult<Self> {
        validate_base_url(&config.base_url, provider)?;
        Self::new_unchecked(config, timeout_secs)
    }

    pub(super) fn new_unchecked(config: &OpenAiConfig, timeout_secs: u64) -> CoreResult<Self> {
        let openai_config = OpenAIConfig::new()
            .with_api_base(config.base_url.trim_end_matches('/'))
            .with_api_key(config.api_key.as_deref().unwrap_or(""))
            .with_org_id(config.organization.as_deref().unwrap_or(""));

        // config.toml の extra_headers を全リクエストへ付与する（ADR-0102）。
        // HashMap の反復順に依存しないようキーでソートし、順序を決定的にする。
        // キーは `HeaderName` にパースしてから渡す（`String` は `IntoHeaderName` ではない）。
        // 認証情報を上書きし得る予約ヘッダは拒否し、それ以外の検証失敗も含め
        // 固定文言で fail-closed として値を漏らさない（ADR-0221）。
        let mut headers: Vec<_> = config.extra_headers.iter().collect();
        headers.sort_by(|a, b| a.0.cmp(b.0));
        let mut openai_config = openai_config;
        for (name, value) in headers {
            let header_name = reqwest::header::HeaderName::from_bytes(name.as_bytes())
                .map_err(|_| CoreError::ai_provider(INVALID_EXTRA_HEADER))?;
            if is_reserved_extra_header(&header_name) {
                return Err(CoreError::ai_provider(RESERVED_EXTRA_HEADER));
            }
            openai_config = openai_config
                .with_header(header_name, value)
                .map_err(|_| CoreError::ai_provider(INVALID_EXTRA_HEADER))?;
        }

        // validate_base_url をリダイレクトで迂回されないようリダイレクトを無効化し、
        // AiConfig.timeout_secs を確実に適用する。
        let http_client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(timeout_secs))
            .build()
            .map_err(|e| CoreError::ai_provider(e.to_string()))?;

        let client = Client::with_config(openai_config).with_http_client(http_client);
        let tokenizer = bpe_for_model(&config.model).unwrap_or_else(|_| cl100k_base_singleton());

        Ok(Self {
            client,
            model: config.model.clone(),
            tokenizer,
        })
    }
}

#[async_trait]
impl AiClient for OpenAiClient {
    async fn complete(
        &self,
        prompt: &str,
        max_tokens: usize,
        _streaming: bool,
    ) -> CoreResult<AiResponse> {
        let request = build_openai_request(prompt, &self.model, max_tokens, false)?;

        let response = self
            .client
            .chat()
            .create(request)
            .await
            .map_err(|e| CoreError::ai_provider(e.to_string()))?;

        let content = openai_response_content(&response)?;

        let tokens_used = response
            .usage
            .map(|u| u.total_tokens as usize)
            .unwrap_or_else(|| self.count_tokens(&content).unwrap_or(0));

        Ok(AiResponse {
            content,
            tokens_used,
            model: self.model.clone(),
        })
    }

    async fn stream_complete(
        &self,
        prompt: &str,
        max_tokens: usize,
    ) -> CoreResult<Box<dyn TokenStream + Send>> {
        let request = build_openai_request(prompt, &self.model, max_tokens, true)?;

        let stream = self
            .client
            .chat()
            .create_stream(request)
            .await
            .map_err(|e| CoreError::ai_provider(e.to_string()))?;

        Ok(Box::new(OpenAiTokenStream { stream }))
    }

    fn count_tokens(&self, text: &str) -> CoreResult<usize> {
        Ok(self.tokenizer.encode_with_special_tokens(text).len())
    }

    fn model_name(&self) -> &str {
        &self.model
    }
}

/// OpenAI token stream
struct OpenAiTokenStream {
    stream: ChatCompletionResponseStream,
}

impl std::fmt::Debug for OpenAiTokenStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenAiTokenStream").finish()
    }
}

#[async_trait]
impl TokenStream for OpenAiTokenStream {
    async fn next_token(&mut self) -> CoreResult<Option<String>> {
        while let Some(chunk) = self.stream.next().await {
            let chunk = chunk.map_err(|e| CoreError::ai_provider(e.to_string()))?;
            if let Some(choice) = chunk.choices.first() {
                if let Some(delta) = &choice.delta.content {
                    return Ok(Some(delta.to_string()));
                }
                if choice.finish_reason.is_some() {
                    return Ok(None);
                }
            }
        }
        Ok(None)
    }
}
