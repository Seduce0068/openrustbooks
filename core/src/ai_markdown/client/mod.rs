//! AI Provider abstraction and implementations.

mod anthropic;
mod ollama;
mod openai;
#[cfg(test)]
mod tests;

pub use anthropic::AnthropicClient;
pub use ollama::OllamaClient;
pub use openai::OpenAiClient;

use crate::{CoreError, CoreResult, config::AiConfig};
use async_trait::async_trait;
use std::sync::Arc;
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
