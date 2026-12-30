use super::super::anthropic::anthropic_response_content;
use super::super::openai::{build_openai_request, openai_response_content};
use super::super::{AiClient, AnthropicClient, OpenAiClient, create_client};
use super::assert_empty_response_error;
use crate::CoreError;
use crate::config::{AiConfig, OpenAiConfig};

#[test]
fn openai_request_has_only_one_user_message() {
    // system role が無く、user message が 1 件だけであることを確認。
    let request = build_openai_request("# Title\n\n本文", "gpt-4o", 128, false).unwrap();
    assert_eq!(request.messages.len(), 1, "messages は user 1 件のみ");
    assert_eq!(
        request.messages[0].role, "user",
        "先頭は user message であるべき"
    );
    assert!(
        request.messages.iter().all(|m| m.role != "system"),
        "system role が残っている"
    );
}

#[test]
fn openai_request_user_content_equals_prompt() {
    // 渡された prompt がそのまま user message の content になることを確認。
    let prompt = "# 見出し\n\n- 項目\n\n本文テキスト";
    let request = build_openai_request(prompt, "gpt-4o", 256, true).unwrap();
    assert_eq!(request.messages[0].role, "user");
    assert_eq!(
        request.messages[0].content, prompt,
        "prompt が加工されずに渡されるべき"
    );
    assert!(request.stream);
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

#[tokio::test]
async fn openai_client_complete_and_stream_handles_bom_and_headers() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        let mut captured = Vec::new();
        for index in 0..2 {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut req_buf = [0u8; 4096];
            let n = stream.read(&mut req_buf).await.unwrap();
            captured.push(String::from_utf8_lossy(&req_buf[..n]).into_owned());
            let (content_type, body) = if index == 0 {
                (
                    "application/json",
                    r#"{"choices":[{"message":{"role":"assistant","content":"Hello"},"finish_reason":"stop"}],"usage":{"total_tokens":7}}"#.to_string(),
                )
            } else {
                (
                    "text/event-stream",
                    "\u{feff}data: {\"choices\":[{\"delta\":{\"content\":\"Hello\"},\"finish_reason\":null}]}\n\ndata: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n".to_string(),
                )
            };
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(resp.as_bytes()).await.unwrap();
        }
        captured
    });

    let config = OpenAiConfig {
        base_url: format!("http://127.0.0.1:{port}/v1/"),
        api_key: Some("sk-test-key".to_string()),
        model: "gpt-4o".to_string(),
        organization: Some("org-test".to_string()),
        extra_headers: std::collections::HashMap::from([(
            "X-Custom".to_string(),
            "custom-value".to_string(),
        )]),
    };
    let client = OpenAiClient::new_unchecked(&config, 5).unwrap();

    let response = client.complete("hi", 32, false).await.unwrap();
    assert_eq!(response.content, "Hello");
    assert_eq!(response.tokens_used, 7);

    let mut stream = client.stream_complete("hi", 32).await.unwrap();
    assert_eq!(stream.next_token().await.unwrap().as_deref(), Some("Hello"));
    assert_eq!(stream.next_token().await.unwrap(), None);

    let requests = server.await.unwrap();
    assert_eq!(requests.len(), 2);
    for request in &requests {
        assert!(request.starts_with("POST /v1/chat/completions "));
        let lower = request.to_ascii_lowercase();
        assert!(lower.contains("authorization: bearer sk-test-key"));
        assert!(lower.contains("openai-organization: org-test"));
        assert!(lower.contains("x-custom: custom-value"));
    }
    assert!(requests[0].contains("\"stream\":false"));
    assert!(requests[1].contains("\"stream\":true"));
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
        extra_headers: std::collections::HashMap::from([(name.to_string(), "value".to_string())]),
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

// ---- 空レスポンス失敗扱いのテスト（GOAL.md / R2-ER01） ----

/// 実際の HTTP 通信なしで OpenAI のレスポンスを組み立てる。
fn openai_mock_response(choices: serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "id": "chatcmpl-mock",
        "object": "chat.completion",
        "created": 0,
        "model": "gpt-4o-mock",
        "choices": choices,
    })
}

fn openai_choice(content: serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "index": 0,
        "message": { "role": "assistant", "content": content },
        "finish_reason": "stop",
    })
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
    let response = openai_mock_response(serde_json::json!([openai_choice(serde_json::json!(""))]));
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
fn build_openai_request_saturates_max_tokens_above_u32_max() {
    let huge = usize::MAX;
    let request = build_openai_request("hello", "gpt-4o-mini", huge, false).unwrap();
    assert_eq!(request.max_completion_tokens, Some(u32::MAX));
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
