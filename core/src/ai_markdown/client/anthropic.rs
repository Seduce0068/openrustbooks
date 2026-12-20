use super::{
    AiClient, AiResponse, EMPTY_AI_RESPONSE, ProviderKind, TokenStream, validate_base_url,
};
use crate::{CoreError, CoreResult, config::OpenAiConfig};
use async_trait::async_trait;
use std::time::Duration;
use tiktoken_rs::{CoreBPE, cl100k_base_singleton};

/// 非ストリーミング Anthropic 応答の最大バイト数（4 MiB）。
const MAX_ANTHROPIC_RESPONSE_BYTES: usize = 4 * 1024 * 1024;

/// Anthropic Messages API version header.
const ANTHROPIC_API_VERSION: &str = "2023-06-01";

/// Anthropic レスポンスからテキストブロックを取り出す。
///
/// `content` 配列が欠落・空・テキストブロックが空文字の場合は固定文言で拒否する。
pub(super) fn anthropic_response_content(result: &serde_json::Value) -> CoreResult<String> {
    let blocks = result["content"]
        .as_array()
        .ok_or_else(|| CoreError::ai_provider(EMPTY_AI_RESPONSE))?;
    let mut text = String::new();
    for block in blocks {
        if block["type"].as_str() == Some("text")
            && let Some(segment) = block["text"].as_str()
        {
            text.push_str(segment);
        }
    }
    if text.is_empty() {
        return Err(CoreError::ai_provider(EMPTY_AI_RESPONSE));
    }
    Ok(text)
}

/// Anthropic 応答本文を上限つきで読み取り JSON としてパースする。
async fn read_anthropic_json_bounded(
    mut response: reqwest::Response,
    max_bytes: usize,
) -> CoreResult<serde_json::Value> {
    if response
        .content_length()
        .is_some_and(|len| len > max_bytes as u64)
    {
        return Err(CoreError::ai_provider(
            "Anthropic response exceeds size limit",
        ));
    }
    let mut buf = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| CoreError::ai_provider("Failed to read Anthropic response"))?
    {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err(CoreError::ai_provider(
                "Anthropic response exceeds size limit",
            ));
        }
        buf.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&buf)
        .map_err(|_| CoreError::ai_provider("Anthropic returned invalid JSON response"))
}

/// Anthropic Claude Messages API client
pub struct AnthropicClient {
    client: reqwest::Client,
    base_url: String,
    api_key: String,
    model: String,
    tokenizer: &'static CoreBPE,
}

impl AnthropicClient {
    pub async fn new(config: &OpenAiConfig, timeout_secs: u64) -> CoreResult<Self> {
        validate_base_url(&config.base_url, ProviderKind::Anthropic)?;
        Self::new_unchecked(config, timeout_secs)
    }

    pub(super) fn new_unchecked(config: &OpenAiConfig, timeout_secs: u64) -> CoreResult<Self> {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(timeout_secs))
            .build()
            .map_err(|_| CoreError::ai_provider("Failed to initialize Anthropic HTTP client"))?;

        Ok(Self {
            client,
            base_url: config.base_url.trim_end_matches('/').to_string(),
            api_key: config.api_key.clone().unwrap_or_default(),
            model: config.model.clone(),
            tokenizer: cl100k_base_singleton(),
        })
    }
}

struct SingleChunkTokenStream {
    chunk: Option<String>,
}

#[async_trait]
impl TokenStream for SingleChunkTokenStream {
    async fn next_token(&mut self) -> CoreResult<Option<String>> {
        Ok(self.chunk.take())
    }
}

#[async_trait]
impl AiClient for AnthropicClient {
    async fn complete(
        &self,
        prompt: &str,
        max_tokens: usize,
        _streaming: bool,
    ) -> CoreResult<AiResponse> {
        let api_key = reqwest::header::HeaderValue::from_str(&self.api_key)
            .map_err(|_| CoreError::ai_provider("Anthropic API key is invalid"))?;
        let request = serde_json::json!({
            "model": self.model,
            "max_tokens": u32::try_from(max_tokens).unwrap_or(u32::MAX),
            "messages": [
                {
                    "role": "user",
                    "content": prompt,
                }
            ],
        });

        let response = self
            .client
            .post(format!("{}/messages", self.base_url))
            .header("x-api-key", api_key)
            .header("anthropic-version", ANTHROPIC_API_VERSION)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .json(&request)
            .send()
            .await
            .map_err(|_| CoreError::ai_provider("Anthropic request failed"))?;

        if response.status().is_redirection() {
            return Err(CoreError::ai_provider(
                "Anthropic endpoint returned a redirect, which is not allowed",
            ));
        }
        if !response.status().is_success() {
            return Err(CoreError::ai_provider(format!(
                "Anthropic API returned HTTP {}",
                response.status().as_u16()
            )));
        }

        let result = read_anthropic_json_bounded(response, MAX_ANTHROPIC_RESPONSE_BYTES).await?;
        let content = anthropic_response_content(&result)?;
        let tokens_used = result["usage"]
            .as_object()
            .and_then(|usage| {
                let input = usage
                    .get("input_tokens")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                let output = usage
                    .get("output_tokens")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                let total = input.saturating_add(output);
                (total > 0).then(|| usize::try_from(total).unwrap_or(usize::MAX))
            })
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
        let response = self.complete(prompt, max_tokens, false).await?;
        Ok(Box::new(SingleChunkTokenStream {
            chunk: Some(response.content),
        }))
    }

    fn count_tokens(&self, text: &str) -> CoreResult<usize> {
        Ok(self.tokenizer.encode_with_special_tokens(text).len())
    }

    fn model_name(&self) -> &str {
        &self.model
    }
}
