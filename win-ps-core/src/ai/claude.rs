//! Claude provider（design 决定 B1）：Anthropic Messages API 单独实现。
//!
//! 端点 `POST {base_url}/v1/messages`（`x-api-key` + `anthropic-version`），
//! `stream: true`，增量取 `content_block_delta` 的 `delta.text`，以
//! `message_stop` 事件结束；system 消息按 API 约定单独放入 `system` 字段。

use crate::ai::openai::build_http_client;
use crate::ai::provider::{
    interruption_or_request_failure, read_sse_data_frames, request_failure_from_status, AiError,
    BoxFuture, ChatMessage, ChatOptions, ChatRole, FrameFlow, Provider, RequestFailureKind,
    SseEnd,
};

/// Claude API 默认站点（可换官方兼容代理站）。
pub const DEFAULT_BASE_URL: &str = "https://api.anthropic.com";

/// Anthropic API 版本头。
const ANTHROPIC_VERSION: &str = "2023-06-01";

/// Claude provider。`base_url` 不含尾斜杠（默认 `DEFAULT_BASE_URL`）。
#[derive(Debug, Clone)]
pub struct ClaudeProvider {
    base_url: String,
    api_key: String,
    client: reqwest::Client,
}

impl ClaudeProvider {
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

impl Provider for ClaudeProvider {
    fn name(&self) -> &'static str {
        "claude"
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
            // system 消息按 Claude API 约定单独放入 `system` 字段
            let mut system = String::new();
            let chat: Vec<serde_json::Value> = messages
                .iter()
                .filter(|m| {
                    if m.role == ChatRole::System {
                        if !system.is_empty() {
                            system.push('\n');
                        }
                        system.push_str(&m.content);
                        false
                    } else {
                        true
                    }
                })
                .map(|m| serde_json::json!({"role": m.role.as_str(), "content": m.content}))
                .collect();
            let mut body = serde_json::json!({
                "model": options.model,
                "stream": true,
                // Claude API 必填 max_tokens，未指定时给保守默认值
                "max_tokens": options.max_tokens.unwrap_or(1024),
                "messages": chat,
            });
            if !system.is_empty() {
                body["system"] = serde_json::Value::String(system);
            }

            let url = format!("{}/v1/messages", self.base_url.trim_end_matches('/'));
            // 请求阶段整体超时（发出请求到收到响应头）：服务端 TCP 可连但不回响应头时兜底
            let sent = tokio::time::timeout(
                options.request_timeout,
                self.client
                    .post(&url)
                    .header("x-api-key", &self.api_key)
                    .header("anthropic-version", ANTHROPIC_VERSION)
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
            let mut saw_stop = false;
            let mut stream_error: Option<String> = None;
            let end = read_sse_data_frames(resp, options.idle_timeout, |payload| {
                let Ok(v) = serde_json::from_str::<serde_json::Value>(payload) else {
                    return FrameFlow::Continue;
                };
                match v.get("type").and_then(|t| t.as_str()) {
                    Some("content_block_delta") => {
                        if let Some(text) = v.pointer("/delta/text").and_then(|t| t.as_str()) {
                            if !text.is_empty() {
                                on_delta(text);
                                partial.push_str(text);
                            }
                        }
                        FrameFlow::Continue
                    }
                    Some("message_stop") => {
                        saw_stop = true;
                        FrameFlow::Stop
                    }
                    Some("error") => {
                        stream_error = Some(
                            v.pointer("/error/message")
                                .and_then(|m| m.as_str())
                                .unwrap_or("未知错误")
                                .to_string(),
                        );
                        FrameFlow::Stop
                    }
                    _ => FrameFlow::Continue,
                }
            })
            .await;
            match end {
                Ok(SseEnd::Done) if saw_stop && stream_error.is_none() => {
                    Ok(std::mem::take(&mut partial))
                }
                Ok(_) => {
                    // 服务端 error 事件或无结束帧即断开：已收内容按断流保留（S7 口径）
                    if let Some(err) = stream_error {
                        Err(if partial.is_empty() {
                            AiError::RequestFailed {
                                kind: RequestFailureKind::Server,
                                message: err,
                            }
                        } else {
                            AiError::StreamInterrupted {
                                partial: std::mem::take(&mut partial),
                                message: err,
                            }
                        })
                    } else {
                        Err(interruption_or_request_failure(
                            std::mem::take(&mut partial),
                            "流式响应未收到结束帧即关闭".into(),
                            false,
                        ))
                    }
                }
                Err((message, timed_out)) => Err(interruption_or_request_failure(
                    std::mem::take(&mut partial),
                    message,
                    timed_out,
                )),
            }
        })
    }
}
