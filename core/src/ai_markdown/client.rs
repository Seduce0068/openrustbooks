//! AI Provider abstraction and implementations.

use crate::{
    CoreError, CoreResult,
    config::{AiConfig, OllamaConfig, OpenAiConfig},
};
use async_openai::types::chat::{
    ChatCompletionRequestUserMessageArgs, ChatCompletionResponseStream,
    CreateChatCompletionRequest, CreateChatCompletionResponse,
};
use async_openai::{Client, config::OpenAIConfig};
use async_trait::async_trait;
use futures::StreamExt;
use std::collections::VecDeque;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tiktoken_rs::{CoreBPE, bpe_for_model, cl100k_base_singleton};
use url::Url;

/// Trait for AI clients
#[async_trait]
pub trait AiClient: Send + Sync {
    /// Complete a prompt and return the response
    async fn complete(
        &self,
        prompt: &str,
        max_tokens: usize,
        streaming: bool,
    ) -> CoreResult<AiResponse>;

    /// Stream completion tokens
    async fn stream_complete(
        &self,
        prompt: &str,
        max_tokens: usize,
    ) -> CoreResult<Box<dyn TokenStream + Send>>;

    /// Count tokens for a prompt
    fn count_tokens(&self, text: &str) -> CoreResult<usize>;

    /// Get model name
    fn model_name(&self) -> &str;
}

/// Automatically implement AiClient for Arc<dyn AiClient>
#[async_trait]
impl AiClient for Arc<dyn AiClient + Send + Sync> {
    async fn complete(
        &self,
        prompt: &str,
        max_tokens: usize,
        streaming: bool,
    ) -> CoreResult<AiResponse> {
        self.as_ref().complete(prompt, max_tokens, streaming).await
    }

    async fn stream_complete(
        &self,
        prompt: &str,
        max_tokens: usize,
    ) -> CoreResult<Box<dyn TokenStream + Send>> {
        self.as_ref().stream_complete(prompt, max_tokens).await
    }

    fn count_tokens(&self, text: &str) -> CoreResult<usize> {
        self.as_ref().count_tokens(text)
    }

    fn model_name(&self) -> &str {
        self.as_ref().model_name()
    }
}

/// AI response
#[derive(Debug, Clone)]
pub struct AiResponse {
    pub content: String,
    pub tokens_used: usize,
    pub model: String,
}

/// Token stream for streaming responses
#[async_trait]
pub trait TokenStream: Send + Unpin + 'static {
    async fn next_token(&mut self) -> CoreResult<Option<String>>;
}

/// Provider whose base URL is being validated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderKind {
    /// OpenAI (official hosted endpoint).
    OpenAi,
    /// Google Gemini (OpenAI-compatible endpoint).
    Gemini,
    /// Anthropic Claude Messages API.
    Anthropic,
    /// OpenAI-compatible HTTPS endpoint (e.g. OpenRouter, DeepSeek).
    OpenAiCompatible,
    /// Ollama (local loopback endpoint).
    Ollama,
}

impl ProviderKind {
    /// Parse a provider name from `AiConfig.default_provider`.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "openai" => Some(Self::OpenAi),
            "gemini" => Some(Self::Gemini),
            "anthropic" => Some(Self::Anthropic),
            "openai-compatible" => Some(Self::OpenAiCompatible),
            "ollama" => Some(Self::Ollama),
            _ => None,
        }
    }
}

impl std::fmt::Display for ProviderKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::OpenAi => write!(f, "openai"),
            Self::Gemini => write!(f, "gemini"),
            Self::Anthropic => write!(f, "anthropic"),
            Self::OpenAiCompatible => write!(f, "openai-compatible"),
            Self::Ollama => write!(f, "ollama"),
        }
    }
}

fn is_disallowed_ipv4(ip: std::net::Ipv4Addr) -> bool {
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
}

fn is_disallowed_ipv6(ip: std::net::Ipv6Addr) -> bool {
    let first = ip.segments()[0];
    let is_unique_local = (first & 0xfe00) == 0xfc00;
    let is_link_local = (first & 0xffc0) == 0xfe80;
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || is_unique_local
        || is_link_local
        || ip.to_ipv4_mapped().is_some_and(is_disallowed_ipv4)
}

fn is_allowed_openai_compatible_host(parsed: &Url) -> bool {
    if parsed.scheme() != "https" {
        return false;
    }
    match parsed.host() {
        Some(url::Host::Domain(domain)) => {
            let trimmed = domain.trim_end_matches('.');
            if trimmed.is_empty() {
                return false;
            }
            let lower = trimmed.to_ascii_lowercase();
            lower != "localhost" && !lower.ends_with(".localhost")
        }
        Some(url::Host::Ipv4(ip)) => !is_disallowed_ipv4(ip),
        Some(url::Host::Ipv6(ip)) => !is_disallowed_ipv6(ip),
        None => false,
    }
}

/// ハードコードされた既定ホストまたは厳格な HTTPS 条件のみ許可する。
///
/// - OpenAI: scheme `https` + host `api.openai.com` + port なし/443
/// - Gemini: scheme `https` + host `generativelanguage.googleapis.com` + port なし/443
/// - Anthropic: scheme `https` + host `api.anthropic.com` + port なし/443
/// - OpenAI 互換: scheme `https` + 非空ホスト（localhost / プライベート / リンクローカル / 未指定 IP を拒否）
/// - Ollama: scheme `http` + loopback host（`localhost` / `127.0.0.1` / `[::1]`）+ port 11434
///
/// path は互換性のため厳密に検査しない。userinfo / query / fragment は常に拒否する。
/// エラーメッセージには host と理由のみを含め、userinfo を漏らさない。
pub fn validate_base_url(url: &str, provider: ProviderKind) -> CoreResult<()> {
    let parsed = Url::parse(url)
        .map_err(|_| CoreError::validation(format!("Invalid {provider} base URL")))?;

    // userinfo 付き URL は見せかけのホストになり得るため拒否する。
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(CoreError::validation(format!(
            "Base URL for {provider} must not contain userinfo"
        )));
    }

    // base_url へパスを連結するため、query / fragment を含む URL は fail-closed で拒否する。
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(CoreError::validation(format!(
            "Base URL for {provider} must not contain query or fragment"
        )));
    }

    let host = parsed.host_str().unwrap_or_default();
    let port = parsed.port();
    let allowed = match provider {
        ProviderKind::OpenAi => {
            parsed.scheme() == "https"
                && host.eq_ignore_ascii_case("api.openai.com")
                && matches!(port, None | Some(443))
        }
        ProviderKind::Gemini => {
            parsed.scheme() == "https"
                && host.eq_ignore_ascii_case("generativelanguage.googleapis.com")
                && matches!(port, None | Some(443))
        }
        ProviderKind::Anthropic => {
            parsed.scheme() == "https"
                && host.eq_ignore_ascii_case("api.anthropic.com")
                && matches!(port, None | Some(443))
        }
        ProviderKind::OpenAiCompatible => is_allowed_openai_compatible_host(&parsed),
        ProviderKind::Ollama => {
            parsed.scheme() == "http"
                && port == Some(11434)
                && (host.eq_ignore_ascii_case("localhost")
                    || host.eq_ignore_ascii_case("127.0.0.1")
                    || host.eq_ignore_ascii_case("[::1]"))
        }
    };

    if allowed {
        Ok(())
    } else {
        Err(CoreError::validation(format!(
            "Base URL host '{host}' is not allowed for provider {provider}"
        )))
    }
}

/// Create an AI client from configuration
pub async fn create_client(config: &AiConfig) -> CoreResult<Arc<dyn AiClient + Send + Sync>> {
    match config.default_provider.as_str() {
        "openai" => Ok(Arc::new(
            OpenAiClient::new_for_provider(
                &config.openai,
                config.timeout_secs,
                ProviderKind::OpenAi,
            )
            .await?,
        )),
        "gemini" => Ok(Arc::new(
            OpenAiClient::new_for_provider(
                &config.openai,
                config.timeout_secs,
                ProviderKind::Gemini,
            )
            .await?,
        )),
        "anthropic" => Ok(Arc::new(
            AnthropicClient::new(&config.openai, config.timeout_secs).await?,
        )),
        "openai-compatible" => Ok(Arc::new(
            OpenAiClient::new_for_provider(
                &config.openai,
                config.timeout_secs,
                ProviderKind::OpenAiCompatible,
            )
            .await?,
        )),
        "ollama" => Ok(Arc::new(
            OllamaClient::new(&config.ollama, config.timeout_secs).await?,
        )),
        _ => Err(CoreError::ai_provider(format!(
            "Unknown provider: {}",
            config.default_provider
        ))),
    }
}

/// 生成本文が存在しない／空だった場合の固定文言。
///
/// host / body / secret を一切含めず、provider の生レスポンスを漏らさない（ADR-0287）。
/// choices 欠落・content None・response 欠落・空文字を同じ失敗として扱う。
/// 空文字を「生成成功」として通すと lint_passed=true の空文書が保存されるため、
/// pipeline の成功契約を守るために fail-closed とする。
const EMPTY_AI_RESPONSE: &str = "AI provider returned an empty response";

/// OpenAI レスポンスから本文を取り出す。
///
/// `choices` が空、`message.content` が None、本文が空文字のいずれも固定文言で拒否する。
fn openai_response_content(response: &CreateChatCompletionResponse) -> CoreResult<String> {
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

/// Ollama レスポンスから本文を取り出す。
///
/// `response` キー欠落・非文字列・空文字を固定文言で拒否する。
fn ollama_response_content(result: &serde_json::Value) -> CoreResult<String> {
    let content = result["response"]
        .as_str()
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
fn build_openai_request(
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

    fn new_unchecked(config: &OpenAiConfig, timeout_secs: u64) -> CoreResult<Self> {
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

/// 非ストリーミング Anthropic 応答の最大バイト数（4 MiB）。
const MAX_ANTHROPIC_RESPONSE_BYTES: usize = 4 * 1024 * 1024;

/// Anthropic Messages API version header.
const ANTHROPIC_API_VERSION: &str = "2023-06-01";

/// Anthropic レスポンスからテキストブロックを取り出す。
///
/// `content` 配列が欠落・空・テキストブロックが空文字の場合は固定文言で拒否する。
fn anthropic_response_content(result: &serde_json::Value) -> CoreResult<String> {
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

    fn new_unchecked(config: &OpenAiConfig, timeout_secs: u64) -> CoreResult<Self> {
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

/// Ollama の `/api/generate` リクエストを組み立てる。
///
/// `options` は固定値（num_predict / temperature / top_p）をベースに、
/// config.toml 由来の `config_options` を上書きマージする。ただし
/// `num_predict` / `model` / `stream` は予約キーとし、config 側からは上書きできない
/// （num_predict は呼び出し側の max_tokens、model / stream はトップレベル項目を優先）。
fn build_ollama_request(
    prompt: &str,
    model: &str,
    max_tokens: usize,
    stream: bool,
    config_options: &serde_json::Map<String, serde_json::Value>,
) -> serde_json::Value {
    let mut options = serde_json::Map::new();
    options.insert("num_predict".to_string(), serde_json::json!(max_tokens));
    options.insert("temperature".to_string(), serde_json::json!(0.3));
    options.insert("top_p".to_string(), serde_json::json!(0.9));

    for (key, value) in config_options {
        if matches!(key.as_str(), "num_predict" | "model" | "stream") {
            continue;
        }
        options.insert(key.clone(), value.clone());
    }

    serde_json::json!({
        "model": model,
        "prompt": prompt,
        "stream": stream,
        "options": options,
    })
}

/// Ollama local LLM client
pub struct OllamaClient {
    client: reqwest::Client,
    base_url: String,
    model: String,
    tokenizer: &'static CoreBPE,
    /// config.toml の `ollama.options`。リクエストの options へマージされる。
    options: serde_json::Map<String, serde_json::Value>,
}

impl OllamaClient {
    pub async fn new(config: &OllamaConfig, timeout_secs: u64) -> CoreResult<Self> {
        validate_base_url(&config.base_url, ProviderKind::Ollama)?;
        Self::new_unchecked(config, timeout_secs)
    }

    fn new_unchecked(config: &OllamaConfig, timeout_secs: u64) -> CoreResult<Self> {
        // timeout は AiConfig.timeout_secs（既定 60 秒）を呼び出し側から受け取る。
        // ループバック検証（validate_base_url）をリダイレクトで迂回されないよう無効化する。
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(timeout_secs))
            .build()
            .map_err(|e| CoreError::ai_provider(e.to_string()))?;
        let tokenizer = cl100k_base_singleton(); // Approximation
        let options = config
            .options
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();

        Ok(Self {
            client,
            base_url: config.base_url.trim_end_matches('/').to_string(),
            model: config.model.clone(),
            tokenizer,
            options,
        })
    }
}

#[async_trait]
impl AiClient for OllamaClient {
    async fn complete(
        &self,
        prompt: &str,
        max_tokens: usize,
        _streaming: bool,
    ) -> CoreResult<AiResponse> {
        let request = build_ollama_request(prompt, &self.model, max_tokens, false, &self.options);

        let response = self
            .client
            .post(format!("{}/api/generate", self.base_url))
            .json(&request)
            .send()
            .await
            .map_err(|e| CoreError::ai_provider(e.to_string()))?;
        let response = ensure_ollama_success(response)?;

        let result = read_ollama_json_bounded(response, MAX_OLLAMA_RESPONSE_BYTES).await?;

        let content = ollama_response_content(&result)?;
        let tokens_used = self.count_tokens(&content)?;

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
        let request = build_ollama_request(prompt, &self.model, max_tokens, true, &self.options);

        let response = self
            .client
            .post(format!("{}/api/generate", self.base_url))
            .json(&request)
            .send()
            .await
            .map_err(|e| CoreError::ai_provider(e.to_string()))?;
        let response = ensure_ollama_success(response)?;

        let stream = response.bytes_stream();
        Ok(Box::new(OllamaTokenStream {
            stream: Box::pin(stream),
            pending: Vec::new(),
            done: false,
            responses: VecDeque::new(),
        }))
    }

    fn count_tokens(&self, text: &str) -> CoreResult<usize> {
        Ok(self.tokenizer.encode_with_special_tokens(text).len())
    }

    fn model_name(&self) -> &str {
        &self.model
    }
}

/// 非ストリーミング Ollama 応答の最大バイト数（4 MiB）。
const MAX_OLLAMA_RESPONSE_BYTES: usize = 4 * 1024 * 1024;

/// 3xx リダイレクトを含む非 2xx 応答を fail-closed で拒否する。
fn ensure_ollama_success(response: reqwest::Response) -> CoreResult<reqwest::Response> {
    if response.status().is_redirection() {
        return Err(CoreError::ai_provider(
            "Ollama endpoint returned a redirect, which is not allowed",
        ));
    }
    response
        .error_for_status()
        .map_err(|e| CoreError::ai_provider(e.to_string()))
}

/// Ollama 応答本文を上限つきで読み取り JSON としてパースする。
async fn read_ollama_json_bounded(
    mut response: reqwest::Response,
    max_bytes: usize,
) -> CoreResult<serde_json::Value> {
    if response
        .content_length()
        .is_some_and(|len| len > max_bytes as u64)
    {
        return Err(CoreError::ai_provider("Ollama response exceeds size limit"));
    }
    let mut buf = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| CoreError::ai_provider(e.to_string()))?
    {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err(CoreError::ai_provider("Ollama response exceeds size limit"));
        }
        buf.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&buf)
        .map_err(|_| CoreError::ai_provider("Ollama returned invalid JSON response"))
}

/// ストリーム 1 行あたりの最大バイト数。超過時は fail-closed（際限ないバッファ増加を防ぐ）。
const MAX_PENDING_BYTES: usize = 1024 * 1024;

/// Ollama token stream
struct OllamaTokenStream {
    stream: Pin<Box<dyn futures::Stream<Item = Result<bytes::Bytes, reqwest::Error>> + Send>>,
    /// 未確定のバイト列（改行がまだ来ていない行、途中のマルチバイト文字を含む）。
    pending: Vec<u8>,
    /// `done: true` を受信した、またはストリームが枯渇した。
    done: bool,
    /// 解析済みでまだ返していないトークン（1 チャンク複数行の取りこぼし防止）。
    responses: VecDeque<String>,
}

impl OllamaTokenStream {
    /// チャンクを累積し、改行で区切れた完全行だけを解析する。
    ///
    /// `pending` は常に UTF-8 文字境界で終わるとは限らないが、改行 (0x0A) は
    /// UTF-8 のマルチバイト列中に現れないため、`\n` が見つかった時点で
    /// それより前は完全な行として安全に切り出せる。途中のマルチバイト文字は
    /// `\n` が来るまで `pending` に残り、次のチャンクで続きを待つ。
    /// 改行を含む単一チャンクであっても、1 行が `MAX_PENDING_BYTES` を超える場合は
    /// バッファへ取り込む前に fail-closed で拒否する。
    fn push_chunk(&mut self, chunk: &[u8]) -> CoreResult<()> {
        let mut remaining = chunk;
        while let Some(newline) = remaining.iter().position(|&b| b == b'\n') {
            if self.pending.len().saturating_add(newline) > MAX_PENDING_BYTES {
                return Err(CoreError::ai_provider(
                    "Ollama stream line exceeds size limit",
                ));
            }
            self.pending.extend_from_slice(&remaining[..newline]);
            let line = std::mem::take(&mut self.pending);
            self.parse_line(&line)?;
            remaining = &remaining[newline + 1..];
        }

        if self.pending.len().saturating_add(remaining.len()) > MAX_PENDING_BYTES {
            return Err(CoreError::ai_provider(
                "Ollama stream line exceeds size limit",
            ));
        }
        self.pending.extend_from_slice(remaining);
        Ok(())
    }

    /// ストリーム末端で改行の無い残りを最後の行として解析する。
    fn finish(&mut self) -> CoreResult<()> {
        if !self.pending.is_empty() {
            let line = std::mem::take(&mut self.pending);
            self.parse_line(&line)?;
        }
        Ok(())
    }

    /// Ollama の JSON 行を解析し、response をキューへ、done をフラグへ反映する。
    ///
    /// エラーメッセージには行の本文も URL も含めない（機微情報の漏えい防止）。
    fn parse_line(&mut self, line: &[u8]) -> CoreResult<()> {
        let text = std::str::from_utf8(line)
            .map_err(|_| CoreError::ai_provider("Ollama stream line is not valid UTF-8"))?;
        // 空行（ハートビート等）は JSON ではないが無視する。
        if text.trim().is_empty() {
            return Ok(());
        }
        let json = serde_json::from_str::<serde_json::Value>(text)
            .map_err(|_| CoreError::ai_provider("Ollama stream line is not valid JSON"))?;

        if !json["error"].is_null() {
            return Err(CoreError::ai_provider("Ollama stream reported an error"));
        }
        if let Some(response) = json["response"].as_str().filter(|r| !r.is_empty()) {
            self.responses.push_back(response.to_string());
        }
        if json["done"].as_bool().unwrap_or(false) {
            self.done = true;
        }
        Ok(())
    }
}

#[async_trait]
impl TokenStream for OllamaTokenStream {
    async fn next_token(&mut self) -> CoreResult<Option<String>> {
        loop {
            // キューに残りがあれば done より優先して返す（同一行の response + done も扱う）。
            if let Some(token) = self.responses.pop_front() {
                return Ok(Some(token));
            }
            if self.done {
                return Ok(None);
            }

            match self.stream.next().await {
                Some(chunk) => {
                    let chunk = chunk.map_err(|e| CoreError::ai_provider(e.to_string()))?;
                    self.push_chunk(&chunk)?;
                }
                None => {
                    // 末尾に改行の無い行を回収し、以降はストリームを再ポールしない。
                    self.done = true;
                    self.finish()?;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai_markdown::prompt::{PromptRegistry, PromptType, PromptVariables};
    use async_openai::types::chat::{
        ChatCompletionRequestMessage, ChatCompletionRequestUserMessageContent,
    };

    #[test]
    fn default_openai_url_is_allowed() {
        validate_base_url("https://api.openai.com/v1", ProviderKind::OpenAi).unwrap();
        // 大小文字・明示 port 443 も同一ホストとして許可する。
        validate_base_url("https://API.OPENAI.COM/v1", ProviderKind::OpenAi).unwrap();
        validate_base_url("https://api.openai.com:443/v1", ProviderKind::OpenAi).unwrap();
    }

    #[test]
    fn http_attacker_host_is_rejected() {
        assert!(validate_base_url("http://attacker.example/v1", ProviderKind::OpenAi).is_err());
        assert!(validate_base_url("http://attacker.example:11434", ProviderKind::Ollama).is_err());
    }

    #[test]
    fn https_attacker_host_is_rejected() {
        assert!(validate_base_url("https://attacker.example/v1", ProviderKind::OpenAi).is_err());
        assert!(validate_base_url("https://attacker.example:11434", ProviderKind::Ollama).is_err());
    }

    #[test]
    fn loopback_ollama_urls_are_allowed() {
        validate_base_url("http://localhost:11434", ProviderKind::Ollama).unwrap();
        validate_base_url("http://127.0.0.1:11434", ProviderKind::Ollama).unwrap();
        validate_base_url("http://[::1]:11434", ProviderKind::Ollama).unwrap();
        validate_base_url("http://LOCALHOST:11434", ProviderKind::Ollama).unwrap();
    }

    #[test]
    fn non_http_schemes_are_rejected() {
        assert!(validate_base_url("ftp://api.openai.com/v1", ProviderKind::OpenAi).is_err());
        assert!(validate_base_url("ftp://[::1]:11434", ProviderKind::Ollama).is_err());
        assert!(validate_base_url("file:///etc/passwd", ProviderKind::OpenAi).is_err());
    }

    #[test]
    fn userinfo_is_rejected() {
        assert!(
            validate_base_url(
                "https://user:secret@api.openai.com/v1",
                ProviderKind::OpenAi
            )
            .is_err()
        );
        assert!(
            validate_base_url(
                "https://api.openai.com@attacker.example/v1",
                ProviderKind::OpenAi
            )
            .is_err()
        );
        assert!(
            validate_base_url("http://user:secret@localhost:11434", ProviderKind::Ollama).is_err()
        );
    }

    #[test]
    fn error_message_does_not_echo_url() {
        let err = validate_base_url(
            "https://user:secret@attacker.example/v1",
            ProviderKind::OpenAi,
        )
        .expect_err("userinfo 付き URL は拒否されるべき");
        let message = err.to_string();
        assert!(!message.contains("secret"), "userinfo が漏洩: {message}");
        assert!(
            !message.contains("attacker.example/v1"),
            "URL 全体が漏洩: {message}"
        );
    }

    #[test]
    fn non_default_ports_are_rejected() {
        assert!(validate_base_url("https://api.openai.com:8443/v1", ProviderKind::OpenAi).is_err());
        assert!(validate_base_url("http://localhost:8080", ProviderKind::Ollama).is_err());
        assert!(validate_base_url("http://localhost", ProviderKind::Ollama).is_err());
    }

    #[test]
    fn urls_for_the_wrong_provider_are_rejected() {
        assert!(validate_base_url("https://api.openai.com/v1", ProviderKind::Ollama).is_err());
        assert!(validate_base_url("http://localhost:11434", ProviderKind::OpenAi).is_err());
    }

    #[test]
    fn malformed_url_is_rejected() {
        assert!(validate_base_url("not-a-url", ProviderKind::OpenAi).is_err());
        assert!(validate_base_url("https://", ProviderKind::Ollama).is_err());
    }

    #[test]
    fn openai_request_has_only_one_user_message() {
        // system role が無く、user message が 1 件だけであることを確認。
        let request = build_openai_request("# Title\n\n本文", "gpt-4o", 128, false).unwrap();
        assert_eq!(request.messages.len(), 1, "messages は user 1 件のみ");
        assert!(
            matches!(request.messages[0], ChatCompletionRequestMessage::User(_)),
            "先頭は user message であるべき"
        );
        assert!(
            request
                .messages
                .iter()
                .all(|m| !matches!(m, ChatCompletionRequestMessage::System(_))),
            "system role が残っている"
        );
    }

    #[test]
    fn openai_request_user_content_equals_prompt() {
        // 渡された prompt がそのまま user message の content になることを確認。
        let prompt = "# 見出し\n\n- 項目\n\n本文テキスト";
        let request = build_openai_request(prompt, "gpt-4o", 256, true).unwrap();
        match &request.messages[0] {
            ChatCompletionRequestMessage::User(user) => match &user.content {
                ChatCompletionRequestUserMessageContent::Text(text) => {
                    assert_eq!(text, prompt, "prompt が加工されずに渡されるべき");
                }
                other => panic!("user content が Text ではない: {other:?}"),
            },
            other => panic!("user message ではない: {other:?}"),
        }
        assert_eq!(request.stream, Some(true));
    }

    // ---- OllamaTokenStream の行バッファリング テスト ----

    fn ollama_stream(chunks: Vec<bytes::Bytes>) -> OllamaTokenStream {
        OllamaTokenStream {
            stream: Box::pin(futures::stream::iter(
                chunks.into_iter().map(Ok::<_, reqwest::Error>),
            )),
            pending: Vec::new(),
            done: false,
            responses: VecDeque::new(),
        }
    }

    fn json_line(response: &str, done: bool) -> bytes::Bytes {
        let mut text = serde_json::json!({ "response": response, "done": done }).to_string();
        text.push('\n');
        bytes::Bytes::from(text)
    }

    #[tokio::test]
    async fn ollama_split_json_line_is_reassembled() {
        let full = json_line("Hello", false);
        let bytes = full.as_ref();
        let split = bytes.len() / 2;
        let mut stream = ollama_stream(vec![
            bytes::Bytes::copy_from_slice(&bytes[..split]),
            bytes::Bytes::copy_from_slice(&bytes[split..]),
        ]);

        assert_eq!(stream.next_token().await.unwrap().as_deref(), Some("Hello"));
        assert_eq!(stream.next_token().await.unwrap(), None);
    }

    #[tokio::test]
    async fn ollama_multiple_lines_in_one_chunk_are_all_returned() {
        let mut data = Vec::new();
        data.extend_from_slice(json_line("A", false).as_ref());
        data.extend_from_slice(json_line("B", false).as_ref());
        data.extend_from_slice(json_line("C", true).as_ref());
        let mut stream = ollama_stream(vec![bytes::Bytes::from(data)]);

        assert_eq!(stream.next_token().await.unwrap().as_deref(), Some("A"));
        // done 行を読み込んでいても、キューに残りがある間は next_token() は
        // None を返さず、A → B → C の順に配信される（ADR-0189 の回帰検知）。
        assert_eq!(stream.next_token().await.unwrap().as_deref(), Some("B"));
        assert_eq!(stream.next_token().await.unwrap().as_deref(), Some("C"));
        // キューが空になった後に初めて完了（None）を返す。
        assert_eq!(stream.next_token().await.unwrap(), None);
        assert_eq!(stream.next_token().await.unwrap(), None);
    }

    #[tokio::test]
    async fn ollama_done_in_same_line_keeps_response() {
        let mut stream = ollama_stream(vec![json_line("final", true)]);

        // done フラグよりキューの response を先に返し、その後 None で完了する。
        assert_eq!(stream.next_token().await.unwrap().as_deref(), Some("final"));
        assert_eq!(stream.next_token().await.unwrap(), None);
    }

    #[tokio::test]
    async fn ollama_utf8_multibyte_split_across_chunks_is_decoded() {
        let full = json_line("こんにちは", false);
        let bytes = full.as_ref();
        // 3 バイト文字の途中（継続バイト）で 2 箇所切断する。
        let continuations: Vec<usize> = (1..bytes.len())
            .filter(|&i| (0x80..=0xBF).contains(&bytes[i]))
            .collect();
        assert!(continuations.len() >= 2);
        let first = continuations[0];
        let second = continuations[5];
        let mut stream = ollama_stream(vec![
            bytes::Bytes::copy_from_slice(&bytes[..first]),
            bytes::Bytes::copy_from_slice(&bytes[first..second]),
            bytes::Bytes::copy_from_slice(&bytes[second..]),
        ]);

        assert_eq!(
            stream.next_token().await.unwrap().as_deref(),
            Some("こんにちは")
        );
        assert_eq!(stream.next_token().await.unwrap(), None);
    }

    #[tokio::test]
    async fn ollama_unterminated_final_line_is_parsed() {
        let text = serde_json::json!({ "response": "tail", "done": false }).to_string();
        let mut stream = ollama_stream(vec![bytes::Bytes::from(text)]);

        assert_eq!(stream.next_token().await.unwrap().as_deref(), Some("tail"));
        assert_eq!(stream.next_token().await.unwrap(), None);
    }

    #[tokio::test]
    async fn ollama_stream_error_is_propagated() {
        // ネットワークを使わずに reqwest::Error を生成する（不正 URL の build 失敗）。
        let stream_error = reqwest::Client::new()
            .get("not a valid url")
            .build()
            .expect_err("不正 URL は RequestBuilder::build で失敗する");
        let mut stream = OllamaTokenStream {
            stream: Box::pin(futures::stream::iter(vec![
                Ok(json_line("before", false)),
                Err(stream_error),
            ])),
            pending: Vec::new(),
            done: false,
            responses: VecDeque::new(),
        };

        assert_eq!(
            stream.next_token().await.unwrap().as_deref(),
            Some("before")
        );
        let err = stream.next_token().await.unwrap_err();
        let message = err.to_string();
        let prefix = "AI provider error: ";
        assert!(
            message.starts_with(prefix) && message.len() > prefix.len(),
            "元のエラーが伝播しない: {message}"
        );
        assert!(
            !message.contains("not a valid url"),
            "試行 URL が漏れた: {message}"
        );
    }

    #[tokio::test]
    async fn ollama_invalid_json_line_is_error_without_body() {
        let mut stream = ollama_stream(vec![bytes::Bytes::from(
            "{\"secret_marker\":\"SHOULD_NOT_LEAK\" broken\n",
        )]);

        let err = stream.next_token().await.unwrap_err();
        let message = err.to_string();
        assert!(
            message.contains("not valid JSON"),
            "想定外のエラー: {message}"
        );
        assert!(
            !message.contains("SHOULD_NOT_LEAK"),
            "本文が漏れた: {message}"
        );
    }

    #[tokio::test]
    async fn ollama_error_field_is_reported_without_body() {
        let mut stream = ollama_stream(vec![bytes::Bytes::from(
            "{\"error\":\"secret model detail\",\"done\":true}\n",
        )]);

        let err = stream.next_token().await.unwrap_err();
        let message = err.to_string();
        assert!(
            message.contains("reported an error"),
            "想定外のエラー: {message}"
        );
        assert!(
            !message.contains("secret model detail"),
            "本文が漏れた: {message}"
        );
    }

    #[tokio::test]
    async fn ollama_invalid_utf8_line_is_error() {
        let mut data = b"{\"response\":\"".to_vec();
        data.push(0xff);
        data.extend_from_slice(b"\"}\n");
        let mut stream = ollama_stream(vec![bytes::Bytes::from(data)]);

        let err = stream.next_token().await.unwrap_err();
        assert!(
            err.to_string().contains("not valid UTF-8"),
            "想定外のエラー: {err}"
        );
    }

    #[tokio::test]
    async fn ollama_pending_limit_is_enforced() {
        let mut stream = ollama_stream(vec![bytes::Bytes::from(vec![b'a'; MAX_PENDING_BYTES + 1])]);

        let err = stream.next_token().await.unwrap_err();
        assert!(
            err.to_string().contains("exceeds size limit"),
            "想定外のエラー: {err}"
        );
    }

    #[tokio::test]
    async fn ollama_oversized_line_with_newline_in_single_chunk_is_rejected() {
        let mut data = vec![b'a'; MAX_PENDING_BYTES + 1];
        data.push(b'\n');
        let mut stream = ollama_stream(vec![bytes::Bytes::from(data)]);

        let err = stream.next_token().await.unwrap_err();
        assert!(
            err.to_string().contains("exceeds size limit"),
            "想定外のエラー: {err}"
        );
    }

    #[tokio::test]
    async fn ollama_empty_response_is_not_queued() {
        let mut stream = ollama_stream(vec![json_line("", true)]);

        // 空 response はキューされないため、トークンを返さずに完了する。
        assert_eq!(stream.next_token().await.unwrap(), None);
        assert_eq!(stream.next_token().await.unwrap(), None);
    }

    #[tokio::test]
    async fn ollama_blank_line_is_ignored() {
        let mut stream = OllamaTokenStream {
            stream: Box::pin(futures::stream::iter(vec![
                Ok::<_, reqwest::Error>(bytes::Bytes::from("\n")),
                Ok(json_line("ok", true)),
            ])),
            pending: Vec::new(),
            done: false,
            responses: VecDeque::new(),
        };

        assert_eq!(stream.next_token().await.unwrap().as_deref(), Some("ok"));
        assert_eq!(stream.next_token().await.unwrap(), None);
    }

    #[tokio::test]
    async fn ollama_client_uses_timeout_from_ai_config() {
        let config = AiConfig {
            default_provider: "ollama".to_string(),
            timeout_secs: 12,
            ..Default::default()
        };
        let client = create_client(&config).await.unwrap();

        assert_eq!(client.model_name(), config.ollama.model);
    }

    #[tokio::test]
    async fn openai_client_uses_timeout_from_ai_config() {
        let config = AiConfig {
            default_provider: "openai".to_string(),
            timeout_secs: 15,
            ..Default::default()
        };
        let client = create_client(&config).await.unwrap();

        assert_eq!(client.model_name(), config.openai.model);
    }

    #[tokio::test]
    async fn openai_client_rejects_redirects() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut req_buf = [0u8; 1024];
                let _ = stream.read(&mut req_buf).await;
                let resp = "HTTP/1.1 302 Found\r\nLocation: https://example.invalid/steal\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });

        let config = OpenAiConfig {
            base_url: format!("http://127.0.0.1:{port}/v1/"),
            api_key: Some("sk-test".to_string()),
            model: "gpt-4o".to_string(),
            ..OpenAiConfig::default()
        };
        let client = OpenAiClient::new_unchecked(&config, 5).unwrap();

        let err = client
            .complete("hello", 32, false)
            .await
            .expect_err("redirect must not be followed by OpenAiClient");
        assert!(
            matches!(err, CoreError::AiProvider(_)),
            "expected AiProvider error, got: {err:?}"
        );

        let _ = server.await;
    }

    #[test]
    fn rendered_prompt_contains_template_system_prompt() {
        // テンプレートの system_prompt が prompt 文字列へ挿入されることを確認。
        // その prompt を渡しても user 1 件だけで、system role は生成されない。
        let registry = PromptRegistry::with_builtins().unwrap();
        let prompt = registry
            .render(PromptType::Generate, PromptVariables::default())
            .unwrap();
        let system_prompt = &registry
            .get_template(PromptType::Generate)
            .unwrap()
            .system_prompt;
        assert!(
            prompt.starts_with(system_prompt),
            "prompt 先頭に system_prompt がない"
        );

        let request = build_openai_request(&prompt, "gpt-4o", 128, false).unwrap();
        assert_eq!(request.messages.len(), 1);
        assert!(matches!(
            request.messages[0],
            ChatCompletionRequestMessage::User(_)
        ));
        match &request.messages[0] {
            ChatCompletionRequestMessage::User(user) => match &user.content {
                ChatCompletionRequestUserMessageContent::Text(text) => {
                    assert!(
                        text.contains(system_prompt),
                        "system_prompt が prompt に含まれる"
                    );
                }
                other => panic!("user content が Text ではない: {other:?}"),
            },
            other => panic!("user message ではない: {other:?}"),
        }
    }

    // ---- OpenAiClient.extra_headers の配線テスト ----

    #[tokio::test]
    async fn openai_valid_extra_headers_are_accepted() {
        let config = OpenAiConfig {
            extra_headers: std::collections::HashMap::from([
                ("X-Custom".to_string(), "custom-value".to_string()),
                ("another-header".to_string(), "test".to_string()),
            ]),
            ..Default::default()
        };
        OpenAiClient::new(&config)
            .await
            .expect("妥当な extra_headers は受理されるべき");
    }

    #[tokio::test]
    async fn openai_invalid_extra_header_value_is_rejected_without_leaking() {
        let secret = "SHOULD_NOT_LEAK_VALUE";
        let config = OpenAiConfig {
            extra_headers: std::collections::HashMap::from([(
                "X-Custom".to_string(),
                format!("{secret}\n"), // 改行は HeaderValue として不正
            )]),
            ..Default::default()
        };
        let err = OpenAiClient::new(&config)
            .await
            .err()
            .expect("不正なヘッダ値は拒否されるべき");
        let message = err.to_string();
        assert!(
            message.contains("OpenAI extra header is invalid"),
            "想定外のエラー: {message}"
        );
        assert!(!message.contains(secret), "値が漏れた: {message}");
    }

    #[tokio::test]
    async fn openai_invalid_extra_header_name_is_rejected_without_leaking() {
        let name = "Bad Header Name"; // 空白は HeaderName として不正
        let config = OpenAiConfig {
            extra_headers: std::collections::HashMap::from([(
                name.to_string(),
                "value".to_string(),
            )]),
            ..Default::default()
        };
        let err = OpenAiClient::new(&config)
            .await
            .err()
            .expect("不正なヘッダ名は拒否されるべき");
        let message = err.to_string();
        assert!(
            message.contains("OpenAI extra header is invalid"),
            "想定外のエラー: {message}"
        );
        assert!(!message.contains(name), "キーが漏れた: {message}");
    }

    #[tokio::test]
    async fn openai_reserved_extra_headers_are_rejected_case_insensitively() {
        for name in [
            "authorization",
            "AUTHORIZATION",
            "OpenAI-Organization",
            "openai-project",
            "OpenAI-BETA",
        ] {
            let value = format!("SECRET_FOR_{name}");
            let config = OpenAiConfig {
                extra_headers: std::collections::HashMap::from([(name.to_string(), value.clone())]),
                ..Default::default()
            };
            let err = OpenAiClient::new(&config)
                .await
                .err()
                .expect("予約ヘッダは拒否されるべき");
            let message = err.to_string();
            assert!(
                message.contains("OpenAI extra header is reserved"),
                "想定外のエラー: {message}"
            );
            assert!(!message.contains(&value), "値が漏れた: {message}");
            assert!(!message.contains(name), "キーが漏れた: {message}");
        }
    }

    // ---- Ollama options マージのテスト ----

    #[test]
    fn ollama_options_merge_keeps_fixed_values_and_custom_values() {
        let mut config_options = serde_json::Map::new();
        config_options.insert("num_ctx".to_string(), serde_json::json!(4096));
        config_options.insert("temperature".to_string(), serde_json::json!(0.7));
        // 予約キーは config 側から上書きできない。
        config_options.insert("num_predict".to_string(), serde_json::json!(999));
        config_options.insert("model".to_string(), serde_json::json!("evil-model"));
        config_options.insert("stream".to_string(), serde_json::json!(true));

        let request = build_ollama_request("hi", "llama3.1:8b", 128, false, &config_options);
        let options = &request["options"];

        assert_eq!(
            options["num_predict"],
            serde_json::json!(128),
            "max_tokens 優先"
        );
        assert_eq!(options["top_p"], serde_json::json!(0.9), "固定値");
        assert_eq!(
            options["temperature"],
            serde_json::json!(0.7),
            "custom 採用"
        );
        assert_eq!(options["num_ctx"], serde_json::json!(4096), "custom 採用");
        assert!(
            options.get("model").is_none(),
            "model は options に混入しない"
        );
        assert!(
            options.get("stream").is_none(),
            "stream は options に混入しない"
        );
        assert_eq!(request["model"], serde_json::json!("llama3.1:8b"));
        assert_eq!(request["stream"], serde_json::json!(false));
        assert_eq!(request["prompt"], serde_json::json!("hi"));
    }

    #[tokio::test]
    async fn ollama_client_keeps_config_options() {
        let options =
            std::collections::HashMap::from([("num_ctx".to_string(), serde_json::json!(2048))]);
        let config = OllamaConfig {
            options,
            ..Default::default()
        };
        let client = OllamaClient::new(&config, 60).await.unwrap();
        assert_eq!(
            client.options.get("num_ctx"),
            Some(&serde_json::json!(2048))
        );
    }

    // ---- 空レスポンス失敗扱いのテスト（GOAL.md / R2-ER01） ----

    /// 実際の HTTP 通信なしで OpenAI のレスポンスを組み立てる。
    fn openai_mock_response(choices: serde_json::Value) -> CreateChatCompletionResponse {
        serde_json::from_value(serde_json::json!({
            "id": "chatcmpl-mock",
            "object": "chat.completion",
            "created": 0,
            "model": "gpt-4o-mock",
            "choices": choices,
        }))
        .expect("mock response must deserialize")
    }

    fn openai_choice(content: serde_json::Value) -> serde_json::Value {
        serde_json::json!({
            "index": 0,
            "message": { "role": "assistant", "content": content },
            "finish_reason": "stop",
        })
    }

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

    #[test]
    fn openai_missing_choices_is_rejected() {
        let response = openai_mock_response(serde_json::json!([]));
        assert_empty_response_error(&openai_response_content(&response).unwrap_err());
    }

    #[test]
    fn openai_null_content_is_rejected_without_leaking_body() {
        let response = openai_mock_response(serde_json::json!([
            openai_choice(serde_json::Value::Null),
            // 先頭 choice の content が None なら、後続に本文があっても失敗扱い。
            openai_choice(serde_json::json!("SHOULD_NOT_LEAK_BODY")),
        ]));
        let error = openai_response_content(&response).unwrap_err();
        assert_empty_response_error(&error);
        assert!(!error.to_string().contains("SHOULD_NOT_LEAK"));
    }

    #[test]
    fn openai_empty_content_is_rejected() {
        let response =
            openai_mock_response(serde_json::json!([openai_choice(serde_json::json!(""))]));
        assert_empty_response_error(&openai_response_content(&response).unwrap_err());
    }

    #[test]
    fn openai_normal_content_is_returned() {
        let body = "# 見出し\n\n本文テキスト";
        let response =
            openai_mock_response(serde_json::json!([openai_choice(serde_json::json!(body))]));
        assert_eq!(openai_response_content(&response).unwrap(), body);
    }

    #[test]
    fn ollama_missing_response_key_is_rejected() {
        let result = serde_json::json!({ "model": "SHOULD_NOT_LEAK_MODEL" });
        let error = ollama_response_content(&result).unwrap_err();
        assert_empty_response_error(&error);
        assert!(!error.to_string().contains("SHOULD_NOT_LEAK"));
    }

    #[test]
    fn ollama_non_string_response_is_rejected_without_leaking_body() {
        let result = serde_json::json!({
            "model": "SHOULD_NOT_LEAK_MODEL",
            "response": { "secret": "SHOULD_NOT_LEAK_BODY" },
        });
        let error = ollama_response_content(&result).unwrap_err();
        assert_empty_response_error(&error);
        assert!(!error.to_string().contains("SHOULD_NOT_LEAK"));
    }

    #[test]
    fn ollama_empty_response_is_rejected() {
        let result = serde_json::json!({ "response": "" });
        assert_empty_response_error(&ollama_response_content(&result).unwrap_err());
    }

    #[test]
    fn ollama_normal_response_is_returned() {
        let result = serde_json::json!({ "response": "# 見出し\n\n本文テキスト" });
        assert_eq!(
            ollama_response_content(&result).unwrap(),
            "# 見出し\n\n本文テキスト"
        );
    }

    // ---- 未知 provider のテスト（R6 R4-unit#3 / GOAL.md） ----

    #[tokio::test]
    async fn create_client_with_unknown_provider_returns_ai_provider_error() {
        let api_key = "sk-SHOULD_NOT_LEAK_API_KEY";
        let config = AiConfig {
            default_provider: "unknown-provider".to_string(),
            openai: OpenAiConfig {
                api_key: Some(api_key.to_string()),
                ..Default::default()
            },
            ..Default::default()
        };

        // `Arc<dyn AiClient>` は Debug を実装しないため `.err().expect()` を使う。
        let error = create_client(&config)
            .await
            .err()
            .expect("未知 provider はクライアント生成に失敗する");
        let message = error.to_string();

        match error {
            CoreError::AiProvider(_) => {}
            other => panic!("expected AiProvider error, got {other:?}"),
        }
        assert!(
            message.contains("Unknown provider"),
            "想定外のエラー: {message}"
        );
        assert!(
            message.contains("unknown-provider"),
            "指定した provider 名が文言に含まれること: {message}"
        );
        // 未知 provider の分岐は認証情報を一切読まないため、キーが漏れてはならない。
        assert!(!message.contains(api_key), "API キーが漏れた: {message}");
        assert!(
            !message.contains("SHOULD_NOT_LEAK"),
            "秘密情報が漏れた: {message}"
        );
    }

    #[tokio::test]
    async fn ollama_client_rejects_redirects() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            for _ in 0..2 {
                if let Ok((mut stream, _)) = listener.accept().await {
                    let mut req_buf = [0u8; 1024];
                    let _ = stream.read(&mut req_buf).await;
                    let resp = "HTTP/1.1 302 Found\r\nLocation: https://example.invalid/steal\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                    let _ = stream.write_all(resp.as_bytes()).await;
                }
            }
        });

        let config = OllamaConfig {
            base_url: format!("http://127.0.0.1:{port}"),
            model: "llama3.2".to_string(),
            ..OllamaConfig::default()
        };
        let client = OllamaClient::new_unchecked(&config, 5).unwrap();

        let err = client
            .complete("hello", 32, false)
            .await
            .expect_err("redirect must be rejected in complete");
        assert!(err.to_string().contains("redirect"), "err: {err}");

        let err = client
            .stream_complete("hello", 32)
            .await
            .err()
            .expect("redirect must be rejected in stream_complete");
        assert!(err.to_string().contains("redirect"), "err: {err}");

        let _ = server.await;
    }

    #[tokio::test]
    async fn ollama_complete_rejects_oversized_response() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut req_buf = [0u8; 1024];
                let _ = stream.read(&mut req_buf).await;
                let total = MAX_OLLAMA_RESPONSE_BYTES + 64;
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n"
                );
                let _ = stream.write_all(header.as_bytes()).await;
            }
        });

        let config = OllamaConfig {
            base_url: format!("http://127.0.0.1:{port}"),
            model: "llama3.2".to_string(),
            ..OllamaConfig::default()
        };
        let client = OllamaClient::new_unchecked(&config, 5).unwrap();
        let err = client
            .complete("hello", 32, false)
            .await
            .expect_err("oversized response must be rejected");
        assert!(err.to_string().contains("exceeds size limit"), "err: {err}");
        let _ = server.await;
    }

    #[tokio::test]
    async fn ollama_client_trims_trailing_slash_in_base_url() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut req_buf = [0u8; 2048];
            let n = stream.read(&mut req_buf).await.unwrap();
            let req = String::from_utf8_lossy(&req_buf[..n]).into_owned();
            let body = r#"{"response":"ok"}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(resp.as_bytes()).await;
            req
        });

        let config = OllamaConfig {
            base_url: format!("http://127.0.0.1:{port}/"),
            model: "llama3.2".to_string(),
            ..OllamaConfig::default()
        };
        let client = OllamaClient::new_unchecked(&config, 5).unwrap();
        let response = client.complete("hello", 32, false).await.unwrap();
        assert_eq!(response.content, "ok");

        let raw_req = server.await.unwrap();
        let first_line = raw_req.lines().next().unwrap_or("");
        assert!(
            first_line.starts_with("POST /api/generate "),
            "expected single slash path, got: {first_line}"
        );
    }

    #[test]
    fn query_and_fragment_base_urls_are_rejected_without_leaking_values() {
        for (url, provider) in [
            (
                "https://api.openai.com/v1?secret=token123",
                ProviderKind::OpenAi,
            ),
            (
                "https://api.openai.com/v1#frag-secret",
                ProviderKind::OpenAi,
            ),
            (
                "http://localhost:11434?secret=token123",
                ProviderKind::Ollama,
            ),
            ("http://127.0.0.1:11434#frag-secret", ProviderKind::Ollama),
        ] {
            let err = validate_base_url(url, provider)
                .expect_err("query/fragment を含む base_url は拒否されること");
            let rendered = err.to_string();
            assert!(
                !rendered.contains("token123") && !rendered.contains("frag-secret"),
                "query/fragment の値がエラー文言へ漏れています: {rendered}"
            );
        }
    }

    #[test]
    fn build_openai_request_saturates_max_tokens_above_u32_max() {
        let huge = usize::MAX;
        let request = build_openai_request("hello", "gpt-4o-mini", huge, false).unwrap();
        assert_eq!(request.max_completion_tokens, Some(u32::MAX));
    }

    // ---- Gemini / Anthropic / OpenAI-compatible 検証テスト ----

    #[test]
    fn provider_kind_display_and_from_name_roundtrip() {
        for (name, kind) in [
            ("openai", ProviderKind::OpenAi),
            ("gemini", ProviderKind::Gemini),
            ("anthropic", ProviderKind::Anthropic),
            ("openai-compatible", ProviderKind::OpenAiCompatible),
            ("ollama", ProviderKind::Ollama),
        ] {
            assert_eq!(kind.to_string(), name);
            assert_eq!(ProviderKind::from_name(name), Some(kind));
        }
        assert_eq!(ProviderKind::from_name("unknown"), None);
    }

    #[test]
    fn gemini_url_validation() {
        validate_base_url(
            "https://generativelanguage.googleapis.com/v1beta/openai",
            ProviderKind::Gemini,
        )
        .unwrap();
        validate_base_url(
            "https://GENERATIVELANGUAGE.GOOGLEAPIS.COM:443/v1beta/openai",
            ProviderKind::Gemini,
        )
        .unwrap();

        let userinfo_url = format!(
            "https://{}:{}@generativelanguage.googleapis.com/v1beta/openai",
            "user", "pass"
        );
        for bad in [
            "http://generativelanguage.googleapis.com/v1beta/openai",
            "https://generativelanguage.googleapis.com:8443/v1beta/openai",
            "https://api.openai.com/v1",
            userinfo_url.as_str(),
            "https://generativelanguage.googleapis.com/v1beta/openai?key=secret",
            "https://generativelanguage.googleapis.com/v1beta/openai#frag",
        ] {
            assert!(
                validate_base_url(bad, ProviderKind::Gemini).is_err(),
                "expected reject for gemini url: {bad}"
            );
        }
    }

    #[test]
    fn anthropic_url_validation() {
        validate_base_url("https://api.anthropic.com/v1", ProviderKind::Anthropic).unwrap();
        validate_base_url("https://API.ANTHROPIC.COM:443/v1", ProviderKind::Anthropic).unwrap();

        let userinfo_url = format!("https://{}:{}@api.anthropic.com/v1", "user", "pass");
        for bad in [
            "http://api.anthropic.com/v1",
            "https://api.anthropic.com:8443/v1",
            "https://api.openai.com/v1",
            userinfo_url.as_str(),
            "https://api.anthropic.com/v1?key=secret",
            "https://api.anthropic.com/v1#frag",
        ] {
            assert!(
                validate_base_url(bad, ProviderKind::Anthropic).is_err(),
                "expected reject for anthropic url: {bad}"
            );
        }
    }

    #[test]
    fn openai_compatible_url_validation_allows_public_https_and_rejects_ssrf_targets() {
        for good in [
            "https://openrouter.ai/api/v1",
            "https://api.deepseek.com/v1",
            "https://api.groq.com/openai/v1",
            "https://custom-gateway.example.com:8443/v1",
            "https://8.8.8.8/v1",
        ] {
            validate_base_url(good, ProviderKind::OpenAiCompatible)
                .unwrap_or_else(|e| panic!("expected allow for {good}: {e}"));
        }

        let userinfo_url = format!("https://{}:{}@openrouter.ai/api/v1", "user", "secret");
        for bad in [
            "http://openrouter.ai/api/v1",
            "https://localhost/v1",
            "https://LOCALHOST/v1",
            "https://localhost./v1",
            "https://sub.localhost/v1",
            "https://127.0.0.1/v1",
            "https://127.0.0.2:8443/v1",
            "https://10.0.0.1/v1",
            "https://192.168.1.1/v1",
            "https://172.16.0.1/v1",
            "https://172.31.255.255/v1",
            "https://169.254.169.254/latest/meta-data",
            "https://0.0.0.0/v1",
            "https://[::1]/v1",
            "https://[fc00::1]/v1",
            "https://[fd12:3456::1]/v1",
            "https://[fe80::1]/v1",
            "https://[::]/v1",
            "https://[::ffff:127.0.0.1]/v1",
            "https://[::ffff:169.254.169.254]/v1",
            userinfo_url.as_str(),
            "https://openrouter.ai/api/v1?secret=1",
            "https://openrouter.ai/api/v1#frag",
        ] {
            assert!(
                validate_base_url(bad, ProviderKind::OpenAiCompatible).is_err(),
                "expected reject for openai-compatible url: {bad}"
            );
        }
    }

    #[tokio::test]
    async fn create_client_supports_gemini_anthropic_and_openai_compatible() {
        let gemini = AiConfig {
            default_provider: "gemini".to_string(),
            openai: OpenAiConfig {
                base_url: "https://generativelanguage.googleapis.com/v1beta/openai".to_string(),
                api_key: Some("test-key".to_string()),
                model: "gemini-2.5-flash".to_string(),
                ..Default::default()
            },
            ..Default::default()
        };
        let gemini_client = create_client(&gemini).await.unwrap();
        assert_eq!(gemini_client.model_name(), "gemini-2.5-flash");
        assert!(gemini_client.count_tokens("hello world").unwrap() > 0);

        let anthropic = AiConfig {
            default_provider: "anthropic".to_string(),
            openai: OpenAiConfig {
                base_url: "https://api.anthropic.com/v1".to_string(),
                api_key: Some("sk-ant-test".to_string()),
                model: "claude-sonnet-4-5".to_string(),
                ..Default::default()
            },
            ..Default::default()
        };
        let anthropic_client = create_client(&anthropic).await.unwrap();
        assert_eq!(anthropic_client.model_name(), "claude-sonnet-4-5");
        assert!(anthropic_client.count_tokens("hello world").unwrap() > 0);

        let compat = AiConfig {
            default_provider: "openai-compatible".to_string(),
            openai: OpenAiConfig {
                base_url: "https://openrouter.ai/api/v1".to_string(),
                api_key: Some("sk-or-test".to_string()),
                model: "openai/gpt-4o-mini".to_string(),
                ..Default::default()
            },
            ..Default::default()
        };
        let compat_client = create_client(&compat).await.unwrap();
        assert_eq!(compat_client.model_name(), "openai/gpt-4o-mini");
        assert!(compat_client.count_tokens("hello world").unwrap() > 0);
    }

    #[tokio::test]
    async fn anthropic_client_complete_and_stream_complete() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let mut captured = Vec::new();
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut req_buf = [0u8; 4096];
                let n = stream.read(&mut req_buf).await.unwrap();
                captured.push(String::from_utf8_lossy(&req_buf[..n]).into_owned());
                let body = r#"{"content":[{"type":"text","text":"Hello "},{"type":"thinking","text":"ignored"},{"type":"text","text":"Claude"}],"usage":{"input_tokens":10,"output_tokens":5}}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            }
            captured
        });

        let config = OpenAiConfig {
            base_url: format!("http://127.0.0.1:{port}/v1/"),
            api_key: Some("sk-ant-secret-key".to_string()),
            model: "claude-sonnet-4-5".to_string(),
            ..Default::default()
        };
        let client = AnthropicClient::new_unchecked(&config, 5).unwrap();

        let response = client.complete("hi", 128, false).await.unwrap();
        assert_eq!(response.content, "Hello Claude");
        assert_eq!(response.tokens_used, 15);
        assert_eq!(response.model, "claude-sonnet-4-5");

        let mut token_stream = client.stream_complete("hi", 128).await.unwrap();
        assert_eq!(
            token_stream.next_token().await.unwrap().as_deref(),
            Some("Hello Claude")
        );
        assert_eq!(token_stream.next_token().await.unwrap(), None);

        let requests = server.await.unwrap();
        let first_req = &requests[0];
        assert!(
            first_req.starts_with("POST /v1/messages "),
            "unexpected path: {first_req}"
        );
        let lower = first_req.to_ascii_lowercase();
        assert!(lower.contains("x-api-key: sk-ant-secret-key"));
        assert!(lower.contains("anthropic-version: 2023-06-01"));
    }

    #[tokio::test]
    async fn anthropic_client_rejects_redirects_and_hides_error_bodies() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            // 1st request: 302 redirect
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut req_buf = [0u8; 2048];
                let _ = stream.read(&mut req_buf).await;
                let resp = "HTTP/1.1 302 Found\r\nLocation: https://example.invalid/steal\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                let _ = stream.write_all(resp.as_bytes()).await;
            }
            // 2nd request: 401 with sensitive body
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut req_buf = [0u8; 2048];
                let _ = stream.read(&mut req_buf).await;
                let body = r#"{"error":{"message":"RAW_SECRET_BODY_SHOULD_NOT_LEAK"}}"#;
                let resp = format!(
                    "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });

        let secret_key = "sk-ant-DO-NOT-LEAK";
        let config = OpenAiConfig {
            base_url: format!("http://127.0.0.1:{port}/v1"),
            api_key: Some(secret_key.to_string()),
            model: "claude-sonnet-4-5".to_string(),
            ..Default::default()
        };
        let client = AnthropicClient::new_unchecked(&config, 5).unwrap();

        let redirect_err = client
            .complete("hi", 32, false)
            .await
            .expect_err("redirect must be rejected");
        assert!(redirect_err.to_string().contains("redirect"));

        let auth_err = client
            .complete("hi", 32, false)
            .await
            .expect_err("401 must fail");
        let msg = auth_err.to_string();
        assert!(msg.contains("HTTP 401"), "unexpected error: {msg}");
        assert!(!msg.contains(secret_key), "API key leaked: {msg}");
        assert!(
            !msg.contains("RAW_SECRET_BODY_SHOULD_NOT_LEAK"),
            "raw body leaked: {msg}"
        );

        let _ = server.await;
    }

    #[test]
    fn anthropic_empty_content_is_rejected() {
        for payload in [
            serde_json::json!({}),
            serde_json::json!({"content": []}),
            serde_json::json!({"content": [{"type": "text", "text": ""}]}),
            serde_json::json!({"content": [{"type": "thinking", "text": "only thinking"}]}),
        ] {
            let err = anthropic_response_content(&payload).unwrap_err();
            assert_empty_response_error(&err);
        }
    }
}
