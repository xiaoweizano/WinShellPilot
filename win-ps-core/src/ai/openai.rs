//! OpenAI 兼容 provider（design 决定 B1）：一个实现覆盖 DeepSeek/Kimi/通义/
//! 官方 GPT。
//!
//! 端点 `POST {base_url}/chat/completions`（`Authorization: Bearer`），
//! `stream: true`，增量取 `choices[0].delta.content`，以 `data: [DONE]` 结束。

use crate::ai::provider::{
    interruption_or_request_failure, read_sse_data_frames, request_failure_from_status,
    AiError, BoxFuture, ChatMessage, ChatOptions, CONNECT_TIMEOUT, FrameFlow, Provider,
    RequestFailureKind,
};

/// OpenAI 兼容 provider。`base_url` 不含尾斜杠（如 `https://api.deepseek.com/v1`）。
#[derive(Debug, Clone)]
pub struct OpenAiProvider {
    base_url: String,
    api_key: String,
    client: reqwest::Client,
}

impl OpenAiProvider {
    /// 构造：默认不带代理（代理支持见 `with_proxy`，S3）。
    pub fn new(base_url: impl Into<String>, api_key: impl Into<String>) -> Result<Self, AiError> {
        Self::with_proxy(base_url, api_key, None)
    }

    /// 构造并附带 HTTP 代理（S3：配置后请求经代理发出）。
    pub fn with_proxy(
        base_url: impl Into<String>,
        api_key: impl Into<String>,
        proxy: Option<&str>,
    ) -> Result<Self, AiError> {
        let client = build_http_client(proxy)?;
        Ok(Self {
            base_url: base_url.into(),
            api_key: api_key.into(),
            client,
        })
    }
}

/// 构建共享的 HTTP 客户端（provider 共用：连接超时下限 + 可选代理）。
pub(crate) fn build_http_client(proxy: Option<&str>) -> Result<reqwest::Client, AiError> {
    let mut builder = reqwest::Client::builder().connect_timeout(CONNECT_TIMEOUT);
    if let Some(proxy) = proxy {
        if !proxy.trim().is_empty() {
            let proxy = reqwest::Proxy::all(proxy.trim())
                .map_err(|e| AiError::RequestFailed {
                    kind: RequestFailureKind::InvalidConfig,
                    message: format!("代理地址无效：{e}"),
                })?;
            builder = builder.proxy(proxy);
        }
    }
    builder.build().map_err(|e| AiError::RequestFailed {
        kind: RequestFailureKind::InvalidConfig,
        message: format!("HTTP 客户端构建失败：{e}"),
    })
}

impl Provider for OpenAiProvider {
    fn name(&self) -> &'static str {
        "openai-compatible"
    }

    fn chat_stream<'a>(
        &'a self,
        messages: &'a [ChatMessage],
        options: &'a ChatOptions,
        on_delta: &'a mut (dyn FnMut(&str) + Send),
    ) -> BoxFuture<'a, Result<String, AiError>> {
        Box::pin(async move {
            if options.model.trim().is_empty() {
                return Err(AiError::RequestFailed {
                    kind: RequestFailureKind::InvalidConfig,
                    message: "模型名为空".into(),
                });
            }
            let url = format!("{}/chat/completions", self.base_url.trim_end_matches('/'));
            let body = serde_json::json!({
                "model": options.model,
                "stream": true,
                "temperature": options.temperature,
                "max_tokens": options.max_tokens,
                "messages": messages
                    .iter()
                    .map(|m| serde_json::json!({"role": m.role.as_str(), "content": m.content}))
                    .collect::<Vec<_>>(),
            });
            // 请求阶段整体超时（发出请求到收到响应头）：服务端 TCP 可连但不回响应头时兜底
            let sent = tokio::time::timeout(
                options.request_timeout,
                self.client
                    .post(&url)
                    .bearer_auth(&self.api_key)
                    .json(&body)
                    .send(),
            )
            .await;
            let resp = match sent {
                Err(_elapsed) => {
                    return Err(AiError::RequestFailed {
                        kind: RequestFailureKind::Timeout,
                        message: format!(
                            "AI 请求超时：{:?} 内未收到响应头",
                            options.request_timeout
                        ),
                    });
                }
                Ok(Ok(r)) => r,
                Ok(Err(e)) if e.is_timeout() => {
                    return Err(AiError::RequestFailed {
                        kind: RequestFailureKind::Timeout,
                        message: format!("AI 请求超时：{e}"),
                    });
                }
                Ok(Err(e)) => {
                    return Err(AiError::RequestFailed {
                        kind: RequestFailureKind::Network,
                        message: format!("AI 请求失败：{e}"),
                    });
                }
            };
            let status = resp.status();
            if !status.is_success() {
                let text = resp.text().await.unwrap_or_default();
                return Err(request_failure_from_status(status, text));
            }
            let mut partial = String::new();
            let end = read_sse_data_frames(resp, options.idle_timeout, |payload| {
                if payload == "[DONE]" {
                    return FrameFlow::Stop;
                }
                let Ok(v) = serde_json::from_str::<serde_json::Value>(payload) else {
                    return FrameFlow::Continue;
                };
                if let Some(text) = v
                    .pointer("/choices/0/delta/content")
                    .and_then(|c| c.as_str())
                {
                    if !text.is_empty() {
                        on_delta(text);
                        partial.push_str(text);
                    }
                }
                FrameFlow::Continue
            })
            .await;
            match end {
                Ok(_) => Ok(std::mem::take(&mut partial)),
                Err((message, timed_out)) => Err(interruption_or_request_failure(
                    std::mem::take(&mut partial),
                    message,
                    timed_out,
                )),
            }
        })
    }
}
