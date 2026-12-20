use super::super::ollama::{
    MAX_OLLAMA_RESPONSE_BYTES, MAX_PENDING_BYTES, OllamaTokenStream, build_ollama_request,
    ollama_response_content,
};
use super::super::{AiClient, OllamaClient, TokenStream, create_client};
use super::assert_empty_response_error;
use crate::config::{AiConfig, OllamaConfig};
use std::collections::VecDeque;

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
