//! S2：流式返回增量（专项回归）：OpenAI 兼容 provider 分多次收到增量内容，
//! 最终拼接为完整回答。

use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use win_ps_core::ai::{
    AiError, ChatMessage, ChatOptions, ClaudeProvider, OpenAiProvider, Provider,
    RequestFailureKind,
};

/// 起一个本地 SSE 服务器：读完整请求（头+体），按段写出响应后关闭连接。
/// 返回 (base_url, 任务句柄 → (请求头文本, 请求体文本))。
async fn spawn_sse_server(
    responses: Vec<String>,
) -> (String, tokio::task::JoinHandle<(String, String)>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.expect("accept");
        serve_one(stream, &responses).await
    });
    (format!("http://{addr}"), handle)
}

async fn serve_one(mut stream: TcpStream, responses: &[String]) -> (String, String) {
    let mut buf = vec![0u8; 65536];
    let mut raw: Vec<u8> = Vec::new();
    let header_end = loop {
        let n = stream.read(&mut buf).await.expect("read headers");
        if n == 0 {
            panic!("连接在请求头读取完成前关闭");
        }
        raw.extend_from_slice(&buf[..n]);
        if let Some(pos) = find(&raw, b"\r\n\r\n") {
            break pos;
        }
    };
    let headers = String::from_utf8_lossy(&raw[..header_end]).to_string();
    let content_length = parse_content_length(&headers);
    let mut body = raw[header_end + 4..].to_vec();
    while body.len() < content_length {
        let n = stream.read(&mut buf).await.expect("read body");
        if n == 0 {
            break;
        }
        body.extend_from_slice(&buf[..n]);
    }

    let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n";
    stream.write_all(head.as_bytes()).await.unwrap();
    for r in responses {
        stream.write_all(r.as_bytes()).await.unwrap();
        stream.flush().await.unwrap();
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
    stream.shutdown().await.unwrap();
    (headers, String::from_utf8_lossy(&body).to_string())
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn parse_content_length(headers: &str) -> usize {
    for line in headers.lines() {
        let lower = line.trim().to_ascii_lowercase();
        if let Some(value) = lower.strip_prefix("content-length:") {
            return value.trim().parse().unwrap_or(0);
        }
    }
    0
}

/// OpenAI 兼容 SSE 响应：分多帧写出增量，以 `[DONE]` 结束。
fn openai_sse(chunks: &[&str]) -> Vec<String> {
    let mut frames =
        vec!["HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n".to_string()];
    frames.extend(chunks.iter().map(|c| {
        format!("data: {{\"choices\":[{{\"delta\":{{\"content\":\"{c}\"}}}}]}}\n\n")
    }));
    frames.push("data: [DONE]\n\n".to_string());
    frames
}

/// S2 THEN：分多次收到增量内容，最终拼接为完整回答；请求走 /chat/completions，
/// 带 Bearer key、stream:true 与模型名。
#[tokio::test]
async fn s2_openai_stream_returns_incremental_deltas() {
    let (base, server) = spawn_sse_server(openai_sse(&["你好", "，", "世界"])).await;
    let provider = OpenAiProvider::new(format!("{base}/v1"), "sk-test").expect("provider");
    let messages = vec![
        ChatMessage::system("你是 PowerShell 命令助手"),
        ChatMessage::user("打个招呼"),
    ];
    let options = ChatOptions {
        model: "deepseek-chat".into(),
        ..Default::default()
    };

    let mut deltas: Vec<String> = Vec::new();
    let full = provider
        .chat_stream(&messages, &options, &mut |d| deltas.push(d.to_string()))
        .await
        .expect("stream must succeed");

    let (headers, body) = server.await.unwrap();
    assert!(deltas.len() >= 3, "必须分多次收到增量：{deltas:?}");
    assert_eq!(deltas.concat(), "你好，世界");
    assert_eq!(full, "你好，世界", "拼接结果与增量一致");
    assert!(
        headers.to_ascii_lowercase().contains("authorization: bearer sk-test"),
        "必须带 Bearer key：{headers}"
    );
    assert!(body.contains("\"stream\":true"), "请求体：{body}");
    assert!(body.contains("deepseek-chat"), "请求体：{body}");
    assert!(headers.contains("/chat/completions"), "请求行：{headers}");
}

/// Claude Messages API SSE 响应：`content_block_delta` 增量 + `message_stop` 结束。
fn claude_sse(chunks: &[&str]) -> Vec<String> {
    let mut frames =
        vec!["HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n".to_string()];
    frames.extend(chunks.iter().map(|c| {
        format!(
            "event: content_block_delta\ndata: {{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{{\"type\":\"text_delta\",\"text\":\"{c}\"}}}}\n\n"
        )
    }));
    frames.push("event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n".to_string());
    frames
}

/// S2 THEN（Claude）：分多次收到增量内容，最终拼接为完整回答；请求走 /v1/messages，
/// 带 x-api-key 与 anthropic-version 头，system 消息放入 system 字段。
#[tokio::test]
async fn s2_claude_stream_returns_incremental_deltas() {
    let (base, server) = spawn_sse_server(claude_sse(&["你好", "，", "世界"])).await;
    let provider = ClaudeProvider::new(format!("{base}"), "sk-claude-test").expect("provider");
    let messages = vec![
        ChatMessage::system("你是 PowerShell 命令助手"),
        ChatMessage::user("打个招呼"),
    ];
    let options = ChatOptions {
        model: "claude-sonnet-4-20250514".into(),
        ..Default::default()
    };

    let mut deltas: Vec<String> = Vec::new();
    let full = provider
        .chat_stream(&messages, &options, &mut |d| deltas.push(d.to_string()))
        .await
        .expect("stream must succeed");

    let (headers, body) = server.await.unwrap();
    assert!(deltas.len() >= 3, "必须分多次收到增量：{deltas:?}");
    assert_eq!(deltas.concat(), "你好，世界");
    assert_eq!(full, "你好，世界", "拼接结果与增量一致");
    let lower = headers.to_ascii_lowercase();
    assert!(lower.contains("x-api-key: sk-claude-test"), "必须带 x-api-key：{headers}");
    assert!(lower.contains("anthropic-version: 2023-06-01"), "必须带版本头：{headers}");
    assert!(headers.contains("/v1/messages"), "请求行：{headers}");
    assert!(body.contains("\"stream\":true"), "请求体：{body}");
    assert!(body.contains("claude-sonnet-4-20250514"), "请求体：{body}");
    assert!(body.contains("\"system\":\"你是 PowerShell 命令助手\""), "system 字段：{body}");
    assert!(!body.contains("\"role\":\"system\""), "system 不得混入 messages：{body}");
    assert!(body.contains("\"max_tokens\":1024"), "Claude 必填 max_tokens：{body}");
}

/// S2 THEN（请求阶段整体超时）：服务端 TCP 可连、收下请求但不写响应头且保持连接，
/// provider 必须在 `request_timeout` 后按请求阶段超时失败（可重试、可回落），
/// 而不是永远挂起。
async fn assert_request_timeout<F>(provider: &F, model: &str)
where
    F: Provider,
{
    let messages = vec![ChatMessage::user("问一句")];
    let options = ChatOptions {
        model: model.into(),
        request_timeout: Duration::from_millis(300),
        ..Default::default()
    };

    let mut deltas: Vec<String> = Vec::new();
    let err = provider
        .chat_stream(&messages, &options, &mut |d| deltas.push(d.to_string()))
        .await
        .expect_err("服务端不回响应头时必须超时失败");
    assert!(
        matches!(
            &err,
            AiError::RequestFailed {
                kind: RequestFailureKind::Timeout,
                ..
            }
        ),
        "必须是请求阶段 Timeout：{err:?}"
    );
    assert!(deltas.is_empty(), "尚未产生任何内容：{deltas:?}");
    assert!(err.is_retryable(), "请求阶段超时必须可重试：{err:?}");
    assert!(err.fallback_eligible(), "请求阶段超时必须可回落：{err:?}");
}

/// 起一个只收不答的本地服务器：accept 后只读请求、不写响应，连接保持打开。
/// 返回 (base_url, 任务句柄)。
async fn spawn_silent_server() -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.expect("accept");
        let mut buf = vec![0u8; 8192];
        // 只读请求、不写响应；之后永远挂起，连接保持打开
        let _ = stream.read(&mut buf).await;
        std::future::pending::<()>().await;
    });
    (format!("http://{addr}"), handle)
}

#[tokio::test]
async fn s2_openai_request_timeout_when_server_never_sends_headers() {
    let (base, server) = spawn_silent_server().await;
    let provider = OpenAiProvider::new(format!("{base}/v1"), "sk-test").expect("provider");
    assert_request_timeout(&provider, "deepseek-chat").await;
    server.abort();
}

#[tokio::test]
async fn s2_claude_request_timeout_when_server_never_sends_headers() {
    let (base, server) = spawn_silent_server().await;
    let provider = ClaudeProvider::new(base, "sk-claude-test").expect("provider");
    assert_request_timeout(&provider, "claude-sonnet-4-20250514").await;
    server.abort();
}

/// 取一个空闲端口（目标站点只占位，不监听：HTTP 代理收到的是绝对 URI 请求）。
async fn free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    port
}

/// S3 THEN：配置本地代理后，请求经该代理发出（代理侧可见发往目标地址的
/// 请求记录）并成功返回。
#[tokio::test]
async fn s3_proxy_request_goes_through_configured_proxy() {
    // 代理服务器：记录收到的请求行，直接代答 OpenAI SSE 完整响应
    let (proxy_url, proxy_task) = spawn_sse_server(openai_sse(&["经", "代理"])).await;
    // 目标站点地址仅出现在绝对 URI 中，无需真实监听
    let origin_port = free_port().await;
    let origin_base = format!("http://127.0.0.1:{origin_port}/v1");

    let provider = OpenAiProvider::with_proxy(origin_base, "sk-test", Some(&proxy_url))
        .expect("provider");
    let messages = vec![ChatMessage::user("问一句")];
    let options = ChatOptions {
        model: "deepseek-chat".into(),
        ..Default::default()
    };

    let mut deltas: Vec<String> = Vec::new();
    let full = provider
        .chat_stream(&messages, &options, &mut |d| deltas.push(d.to_string()))
        .await
        .expect("request via proxy must succeed");

    let (headers, _body) = proxy_task.await.unwrap();
    assert!(deltas.len() >= 2, "必须分多次收到增量：{deltas:?}");
    assert_eq!(full, "经代理");
    let request_line = headers.lines().next().unwrap_or_default();
    assert!(
        request_line.starts_with(&format!(
            "POST http://127.0.0.1:{origin_port}/v1/chat/completions"
        )),
        "请求必须以绝对 URI 经代理发出：{request_line}"
    );
}
