use super::{
    AiClient, AiResponse, EMPTY_AI_RESPONSE, ProviderKind, TokenStream, validate_base_url,
};
use crate::{CoreError, CoreResult, config::OllamaConfig};
use async_trait::async_trait;
use futures::StreamExt;
use std::collections::VecDeque;
use std::pin::Pin;
use std::time::Duration;
use tiktoken_rs::{CoreBPE, cl100k_base_singleton};

/// Ollama レスポンスから本文を取り出す。
///
/// `response` キー欠落・非文字列・空文字を固定文言で拒否する。
pub(super) fn ollama_response_content(result: &serde_json::Value) -> CoreResult<String> {
    let content = result["response"]
        .as_str()
        .ok_or_else(|| CoreError::ai_provider(EMPTY_AI_RESPONSE))?;
    if content.is_empty() {
        return Err(CoreError::ai_provider(EMPTY_AI_RESPONSE));
    }
    Ok(content.to_string())
}

/// Ollama の `/api/generate` リクエストを組み立てる。
///
/// `options` は固定値（num_predict / temperature / top_p）をベースに、
/// config.toml 由来の `config_options` を上書きマージする。ただし
/// `num_predict` / `model` / `stream` は予約キーとし、config 側からは上書きできない
/// （num_predict は呼び出し側の max_tokens、model / stream はトップレベル項目を優先）。
pub(super) fn build_ollama_request(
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
    pub(super) options: serde_json::Map<String, serde_json::Value>,
}

impl OllamaClient {
    pub async fn new(config: &OllamaConfig, timeout_secs: u64) -> CoreResult<Self> {
        validate_base_url(&config.base_url, ProviderKind::Ollama)?;
        Self::new_unchecked(config, timeout_secs)
    }

    pub(super) fn new_unchecked(config: &OllamaConfig, timeout_secs: u64) -> CoreResult<Self> {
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
pub(super) const MAX_OLLAMA_RESPONSE_BYTES: usize = 4 * 1024 * 1024;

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
pub(super) const MAX_PENDING_BYTES: usize = 1024 * 1024;

/// Ollama token stream
pub(super) struct OllamaTokenStream {
    pub(super) stream:
        Pin<Box<dyn futures::Stream<Item = Result<bytes::Bytes, reqwest::Error>> + Send>>,
    /// 未確定のバイト列（改行がまだ来ていない行、途中のマルチバイト文字を含む）。
    pub(super) pending: Vec<u8>,
    /// `done: true` を受信した、またはストリームが枯渇した。
    pub(super) done: bool,
    /// 解析済みでまだ返していないトークン（1 チャンク複数行の取りこぼし防止）。
    pub(super) responses: VecDeque<String>,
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
