use super::{
    AiClient, AiResponse, EMPTY_AI_RESPONSE, ProviderKind, TokenStream, validate_base_url,
};
use crate::{CoreError, CoreResult, config::OpenAiConfig};
use async_trait::async_trait;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use std::collections::VecDeque;
use std::time::Duration;
use tiktoken_rs::{CoreBPE, bpe_for_model, cl100k_base_singleton};

/// 非ストリーミング OpenAI 応答の最大バイト数（4 MiB）。
const MAX_OPENAI_RESPONSE_BYTES: usize = 4 * 1024 * 1024;

/// SSE バッファの上限（4 MiB）。改行のない巨大入力を fail-closed で拒否する。
const MAX_OPENAI_SSE_BUFFER_BYTES: usize = 4 * 1024 * 1024;

/// OpenAI レスポンスから本文を取り出す。
///
/// `choices` が空、`message.content` が None、本文が空文字のいずれも固定文言で拒否する。
pub(super) fn openai_response_content(response: &serde_json::Value) -> CoreResult<String> {
    let content = response
        .get("choices")
        .and_then(|choices| choices.get(0))
        .and_then(|choice| choice.get("message"))
        .and_then(|message| message.get("content"))
        .and_then(|content| content.as_str())
        .ok_or_else(|| CoreError::ai_provider(EMPTY_AI_RESPONSE))?;
    if content.is_empty() {
        return Err(CoreError::ai_provider(EMPTY_AI_RESPONSE));
    }
    Ok(content.to_string())
}

/// OpenAI-compatible client
pub struct OpenAiClient {
    client: reqwest::Client,
    endpoint: String,
    headers: HeaderMap,
    model: String,
    tokenizer: &'static CoreBPE,
}

#[derive(Debug, serde::Serialize)]
pub(super) struct OpenAiChatMessage {
    pub role: &'static str,
    pub content: String,
}

#[derive(Debug, serde::Serialize)]
pub(super) struct OpenAiChatRequest {
    pub model: String,
    pub messages: Vec<OpenAiChatMessage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_completion_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f32>,
    pub stream: bool,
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
) -> CoreResult<OpenAiChatRequest> {
    Ok(OpenAiChatRequest {
        model: model.to_string(),
        messages: vec![OpenAiChatMessage {
            role: "user",
            content: prompt.to_string(),
        }],
        max_completion_tokens: Some(u32::try_from(max_tokens).unwrap_or(u32::MAX)),
        temperature: Some(0.3),
        top_p: Some(0.9),
        stream,
    })
}

/// `extra_headers` の検証失敗時に返す固定文言。
///
/// ヘッダ名・値を一切含めないことで、機微値がエラー文言や Debug へ漏れることを防ぐ（ADR-0102）。
const INVALID_EXTRA_HEADER: &str = "OpenAI extra header is invalid";

/// 予約ヘッダを拒否した際の固定文言（キー・値を含めない）。
const RESERVED_EXTRA_HEADER: &str = "OpenAI extra header is reserved";

/// `authorization` / `openai-organization` / `openai-project` / `openai-beta` を
/// config から差し込むと認証情報を上書きできるため、大文字小文字を問わず拒否する（ADR-0221）。
fn is_reserved_extra_header(name: &HeaderName) -> bool {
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
        let mut headers = HeaderMap::new();
        let authorization = HeaderValue::from_str(&format!(
            "Bearer {}",
            config.api_key.as_deref().unwrap_or("")
        ))
        .map_err(|_| CoreError::ai_provider("OpenAI API key is invalid"))?;
        headers.insert(reqwest::header::AUTHORIZATION, authorization);

        if let Some(organization) = config.organization.as_deref().filter(|org| !org.is_empty()) {
            let value = HeaderValue::from_str(organization)
                .map_err(|_| CoreError::ai_provider("OpenAI organization is invalid"))?;
            headers.insert(HeaderName::from_static("openai-organization"), value);
        }

        // config.toml の extra_headers を全リクエストへ付与する（ADR-0102）。
        // HashMap の反復順に依存しないようキーでソートし、順序を決定的にする。
        // 認証情報を上書きし得る予約ヘッダは拒否し、それ以外の検証失敗も含め
        // 固定文言で fail-closed として値を漏らさない（ADR-0221）。
        let mut extra_headers: Vec<_> = config.extra_headers.iter().collect();
        extra_headers.sort_by(|a, b| a.0.cmp(b.0));
        for (name, value) in extra_headers {
            let header_name = HeaderName::from_bytes(name.as_bytes())
                .map_err(|_| CoreError::ai_provider(INVALID_EXTRA_HEADER))?;
            if is_reserved_extra_header(&header_name) {
                return Err(CoreError::ai_provider(RESERVED_EXTRA_HEADER));
            }
            let header_value = HeaderValue::from_str(value)
                .map_err(|_| CoreError::ai_provider(INVALID_EXTRA_HEADER))?;
            headers.insert(header_name, header_value);
        }

        // validate_base_url をリダイレクトで迂回されないようリダイレクトを無効化し、
        // AiConfig.timeout_secs を確実に適用する。
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(timeout_secs))
            .build()
            .map_err(|_| CoreError::ai_provider("Failed to initialize OpenAI HTTP client"))?;

        let endpoint = format!("{}/chat/completions", config.base_url.trim_end_matches('/'));
        let tokenizer = bpe_for_model(&config.model).unwrap_or_else(|_| cl100k_base_singleton());

        Ok(Self {
            client,
            endpoint,
            headers,
            model: config.model.clone(),
            tokenizer,
        })
    }

    async fn send_chat_request(
        &self,
        request: &OpenAiChatRequest,
    ) -> CoreResult<reqwest::Response> {
        let response = self
            .client
            .post(&self.endpoint)
            .headers(self.headers.clone())
            .json(request)
            .send()
            .await
            .map_err(|_| CoreError::ai_provider("OpenAI request failed"))?;

        if response.status().is_redirection() {
            return Err(CoreError::ai_provider(
                "OpenAI endpoint returned a redirect, which is not allowed",
            ));
        }
        if !response.status().is_success() {
            return Err(CoreError::ai_provider(format!(
                "OpenAI API returned HTTP {}",
                response.status().as_u16()
            )));
        }
        Ok(response)
    }
}

/// OpenAI 応答本文を上限つきで読み取り JSON としてパースする。
async fn read_openai_json_bounded(
    mut response: reqwest::Response,
    max_bytes: usize,
) -> CoreResult<serde_json::Value> {
    if response
        .content_length()
        .is_some_and(|len| len > max_bytes as u64)
    {
        return Err(CoreError::ai_provider("OpenAI response exceeds size limit"));
    }
    let mut buf = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| CoreError::ai_provider("Failed to read OpenAI response"))?
    {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err(CoreError::ai_provider("OpenAI response exceeds size limit"));
        }
        buf.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&buf)
        .map_err(|_| CoreError::ai_provider("OpenAI returned invalid JSON response"))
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
        let response = self.send_chat_request(&request).await?;
        let result = read_openai_json_bounded(response, MAX_OPENAI_RESPONSE_BYTES).await?;

        let content = openai_response_content(&result)?;
        let tokens_used = result
            .get("usage")
            .and_then(|usage| usage.get("total_tokens"))
            .and_then(|total| total.as_u64())
            .map(|total| usize::try_from(total).unwrap_or(usize::MAX))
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
        let response = self.send_chat_request(&request).await?;
        Ok(Box::new(OpenAiTokenStream::new(response)))
    }

    fn count_tokens(&self, text: &str) -> CoreResult<usize> {
        Ok(self.tokenizer.encode_with_special_tokens(text).len())
    }

    fn model_name(&self) -> &str {
        &self.model
    }
}

#[derive(Debug)]
enum OpenAiStreamEvent {
    Token(String),
    Done,
    Invalid,
}

/// OpenAI の Server-Sent Events を安全に解析する。
///
/// 先頭の UTF-8 BOM (`EF BB BF`) は 3 バイトすべてを境界チェックなしで除外する
/// （RUSTSEC-2026-0733 の char boundary panic を避ける）。
struct OpenAiSseParser {
    buffer: Vec<u8>,
    event_data: Vec<u8>,
    bom_checked: bool,
    overflowed: bool,
}

impl OpenAiSseParser {
    fn new() -> Self {
        Self {
            buffer: Vec::new(),
            event_data: Vec::new(),
            bom_checked: false,
            overflowed: false,
        }
    }

    fn push_bytes(&mut self, bytes: &[u8]) {
        self.buffer.extend_from_slice(bytes);
    }

    fn drain_events(&mut self, eof: bool) -> Vec<OpenAiStreamEvent> {
        let mut events = Vec::new();
        if self.overflowed {
            events.push(OpenAiStreamEvent::Invalid);
            return events;
        }
        if !self.bom_checked {
            if self.buffer.len() < 3 && !eof {
                return events;
            }
            if self.buffer.starts_with(&[0xEF, 0xBB, 0xBF]) {
                self.buffer.drain(..3);
            }
            self.bom_checked = true;
        }

        let mut consumed = 0usize;
        while let Some(relative) = self.buffer[consumed..]
            .iter()
            .position(|byte| *byte == b'\n')
        {
            let line_end = consumed + relative;
            let line = self.buffer[consumed..line_end].to_vec();
            consumed = line_end + 1;
            self.process_line(&line, &mut events);
            if self.event_data.len() > MAX_OPENAI_SSE_BUFFER_BYTES {
                self.overflowed = true;
                break;
            }
        }
        if consumed > 0 {
            self.buffer.drain(..consumed);
        }
        if self.buffer.len() > MAX_OPENAI_SSE_BUFFER_BYTES {
            self.overflowed = true;
        }
        if self.overflowed {
            self.buffer.clear();
            self.event_data.clear();
            events.push(OpenAiStreamEvent::Invalid);
            return events;
        }

        if eof {
            if !self.buffer.is_empty() {
                let line = std::mem::take(&mut self.buffer);
                self.process_line(&line, &mut events);
            }
            if !self.event_data.is_empty() {
                self.dispatch_event(&mut events);
            }
        }
        events
    }

    fn process_line(&mut self, line: &[u8], events: &mut Vec<OpenAiStreamEvent>) {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.is_empty() {
            self.dispatch_event(events);
            return;
        }
        if let Some(payload) = line.strip_prefix(b"data:") {
            let payload = payload.strip_prefix(b" ").unwrap_or(payload);
            if !self.event_data.is_empty() {
                self.event_data.push(b'\n');
            }
            self.event_data.extend_from_slice(payload);
        }
    }

    fn dispatch_event(&mut self, events: &mut Vec<OpenAiStreamEvent>) {
        if self.event_data.is_empty() {
            return;
        }
        let data = std::mem::take(&mut self.event_data);
        if data == b"[DONE]" {
            events.push(OpenAiStreamEvent::Done);
            return;
        }
        let Ok(value) = serde_json::from_slice::<serde_json::Value>(&data) else {
            events.push(OpenAiStreamEvent::Invalid);
            return;
        };
        let Some(choice) = value.get("choices").and_then(|choices| choices.get(0)) else {
            return;
        };
        if let Some(content) = choice
            .get("delta")
            .and_then(|delta| delta.get("content"))
            .and_then(|content| content.as_str())
        {
            events.push(OpenAiStreamEvent::Token(content.to_string()));
        }
        if matches!(
            choice.get("finish_reason"),
            Some(finish_reason) if !finish_reason.is_null()
        ) {
            events.push(OpenAiStreamEvent::Done);
        }
    }
}

/// OpenAI token stream
struct OpenAiTokenStream {
    response: reqwest::Response,
    parser: OpenAiSseParser,
    pending: VecDeque<OpenAiStreamEvent>,
    eof: bool,
    finished: bool,
}

impl OpenAiTokenStream {
    fn new(response: reqwest::Response) -> Self {
        Self {
            response,
            parser: OpenAiSseParser::new(),
            pending: VecDeque::new(),
            eof: false,
            finished: false,
        }
    }
}

impl std::fmt::Debug for OpenAiTokenStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenAiTokenStream").finish()
    }
}

#[async_trait]
impl TokenStream for OpenAiTokenStream {
    async fn next_token(&mut self) -> CoreResult<Option<String>> {
        loop {
            if let Some(event) = self.pending.pop_front() {
                match event {
                    OpenAiStreamEvent::Token(token) => return Ok(Some(token)),
                    OpenAiStreamEvent::Done => {
                        self.finished = true;
                        return Ok(None);
                    }
                    OpenAiStreamEvent::Invalid => {
                        return Err(CoreError::ai_provider(
                            "OpenAI returned invalid stream event",
                        ));
                    }
                }
            }
            if self.finished || self.eof {
                self.finished = true;
                return Ok(None);
            }
            match self.response.chunk().await {
                Ok(Some(chunk)) => {
                    self.parser.push_bytes(&chunk);
                    self.pending.extend(self.parser.drain_events(false));
                }
                Ok(None) => {
                    self.eof = true;
                    self.pending.extend(self.parser.drain_events(true));
                }
                Err(_) => {
                    return Err(CoreError::ai_provider("OpenAI stream response failed"));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{OpenAiSseParser, OpenAiStreamEvent};

    fn token_events(parser: &mut OpenAiSseParser, chunk: &[u8], eof: bool) -> Vec<String> {
        parser.push_bytes(chunk);
        parser
            .drain_events(eof)
            .into_iter()
            .filter_map(|event| match event {
                OpenAiStreamEvent::Token(token) => Some(token),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn sse_parser_removes_utf8_bom_without_panicking() {
        let payload = b"\xEF\xBB\xBFdata: {\"choices\":[{\"delta\":{\"content\":\"hello\"},\"finish_reason\":null}]}\n\ndata: [DONE]\n\n";
        let mut parser = OpenAiSseParser::new();
        let mut tokens = Vec::new();
        let mut events = Vec::new();
        for (index, byte) in payload.iter().enumerate() {
            parser.push_bytes(&[*byte]);
            events.extend(parser.drain_events(index + 1 == payload.len()));
        }
        for event in events {
            if let OpenAiStreamEvent::Token(token) = event {
                tokens.push(token);
            }
        }
        assert_eq!(tokens, vec!["hello".to_string()]);
    }

    #[test]
    fn sse_parser_handles_crlf_and_multiline_data() {
        let mut parser = OpenAiSseParser::new();
        let events = {
            parser.push_bytes(
                b"data: {\"choices\":[{\"delta\":\r\ndata: {\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\r\n\r\n",
            );
            parser.drain_events(true)
        };
        let tokens: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                OpenAiStreamEvent::Token(token) => Some(token.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(tokens, vec!["ok"]);
    }

    #[test]
    fn sse_parser_reports_invalid_json() {
        let mut parser = OpenAiSseParser::new();
        parser.push_bytes(b"data: not-json\n\n");
        let events = parser.drain_events(false);
        assert!(matches!(events.as_slice(), [OpenAiStreamEvent::Invalid]));
    }

    #[test]
    fn sse_parser_keeps_tokens_without_bom() {
        let mut parser = OpenAiSseParser::new();
        let tokens = token_events(
            &mut parser,
            b"data: {\"choices\":[{\"delta\":{\"content\":\"a\"},\"finish_reason\":null}]}\n\n",
            false,
        );
        assert_eq!(tokens, vec!["a".to_string()]);
    }
}
