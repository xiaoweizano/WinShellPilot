//! AI provider 抽象（design 决定 B1）。
//!
//! - trait `Provider`：统一流式对话入口 `chat_stream(messages, options, on_delta)`；
//! - OpenAI 兼容实现（`openai.rs`）覆盖 DeepSeek/Kimi/通义/官方 GPT，Claude 单独实现；
//! - 差异收敛在 provider 内；超时在请求与流式两层控制，请求阶段自动重试
//!   由网关层经 `with_request_retry` 统一处理（design：超时与重试在网关层）。
//!
//! 失败语义（design 降级路径）：
//! - `AiError::RequestFailed`：尚未产生任何内容即失败（未配 key、断网、认证失败、
//!   配额不足、请求阶段的超时与服务端错误）→ 可回落本地速查库（S7）；
//! - `AiError::StreamInterrupted`：流式生成中途断开 → 不回落，保留已收内容走重试入口。

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

/// 一条对话消息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatMessage {
    pub role: ChatRole,
    pub content: String,
}

impl ChatMessage {
    pub fn system(content: impl Into<String>) -> Self {
        Self {
            role: ChatRole::System,
            content: content.into(),
        }
    }

    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: ChatRole::User,
            content: content.into(),
        }
    }

    pub fn assistant(content: impl Into<String>) -> Self {
        Self {
            role: ChatRole::Assistant,
            content: content.into(),
        }
    }
}

/// 对话角色。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatRole {
    System,
    User,
    Assistant,
}

impl ChatRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::User => "user",
            Self::Assistant => "assistant",
        }
    }
}

/// 一次流式对话的参数。
#[derive(Debug, Clone)]
pub struct ChatOptions {
    pub model: String,
    pub temperature: Option<f64>,
    pub max_tokens: Option<u32>,
    /// 请求阶段超时——发出请求到收到响应头的最长等待。
    ///
    /// 服务端 TCP 可连但不回响应头时（挂起不应答），超过该等待即按请求阶段超时
    /// 失败（可重试、可回落）。
    pub request_timeout: Duration,
    /// 流式空闲超时：相邻数据块之间的最长等待；超时按断流/请求失败处理。
    pub idle_timeout: Duration,
}

impl Default for ChatOptions {
    fn default() -> Self {
        Self {
            model: String::new(),
            temperature: None,
            max_tokens: None,
            request_timeout: Duration::from_secs(60),
            idle_timeout: Duration::from_secs(60),
        }
    }
}

/// TCP 连接超时（provider 构建客户端时统一设置；请求阶段）。
pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// 请求阶段失败细类（S7 回落与重试判断的依据）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestFailureKind {
    /// 未配置 API key。
    NotConfigured,
    /// provider 配置无效（未知 provider、空模型名等）。
    InvalidConfig,
    /// 连接失败/断网。
    Network,
    /// 请求阶段超时。
    Timeout,
    /// 认证失败（401/403）。
    Auth,
    /// 配额不足（429）。
    Quota,
    /// 服务端错误（5xx 与其他非 2xx）。
    Server,
}

/// AI 调用失败分类。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AiError {
    /// 尚未产生任何内容即失败（S7：可回落本地速查库）。
    RequestFailed {
        kind: RequestFailureKind,
        message: String,
    },
    /// 流式生成中途断开：`partial` 为已收到的内容（不回落，走重试入口）。
    StreamInterrupted {
        partial: String,
        message: String,
    },
    /// 模型输出无法解析为要求的结构化结果（约束重试一次后仍失败）。
    Parse(String),
}

impl AiError {
    /// 是否为请求阶段失败（尚未产生任何内容）。
    pub fn is_request_phase(&self) -> bool {
        matches!(self, AiError::RequestFailed { .. })
    }

    /// 是否可自动重试（仅网络、请求阶段超时与服务端错误；认证/配额/配置错误重试无意义）。
    pub fn is_retryable(&self) -> bool {
        matches!(
            self,
            AiError::RequestFailed {
                kind: RequestFailureKind::Network
                    | RequestFailureKind::Timeout
                    | RequestFailureKind::Server,
                ..
            }
        )
    }

    /// 请求阶段失败 → S7 回落本地速查库；断流与解析失败不在此列。
    pub fn fallback_eligible(&self) -> bool {
        self.is_request_phase()
    }
}

impl fmt::Display for AiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AiError::RequestFailed { kind, message } => {
                let label = match kind {
                    RequestFailureKind::NotConfigured => "未配置",
                    RequestFailureKind::InvalidConfig => "配置无效",
                    RequestFailureKind::Network => "网络错误",
                    RequestFailureKind::Timeout => "请求超时",
                    RequestFailureKind::Auth => "认证失败",
                    RequestFailureKind::Quota => "配额不足",
                    RequestFailureKind::Server => "服务端错误",
                };
                write!(f, "AI 请求失败（{label}）：{message}")
            }
            AiError::StreamInterrupted { message, .. } => {
                write!(f, "AI 流式响应中断：{message}")
            }
            AiError::Parse(msg) => write!(f, "AI 输出解析失败：{msg}"),
        }
    }
}

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// AI provider 抽象（design：`chat_stream(messages, options)`）。
///
/// 单次尝试语义：请求阶段失败返回 `AiError::RequestFailed`；流式生成中途断开
/// 返回 `AiError::StreamInterrupted`（已产生的增量已通过 `on_delta` 交给调用方，
/// 错误内 `partial` 为拼接结果）。自动重试不在 provider 内做（网关层统一处理）。
pub trait Provider: Send + Sync {
    fn name(&self) -> &'static str;

    /// 发起一次流式对话：成功返回拼接后的完整文本，增量逐段交给 `on_delta`。
    fn chat_stream<'a>(
        &'a self,
        messages: &'a [ChatMessage],
        options: &'a ChatOptions,
        on_delta: &'a mut (dyn FnMut(&str) + Send),
    ) -> BoxFuture<'a, Result<String, AiError>>;
}

/// 可克隆共享的 provider 句柄。
pub type SharedProvider = Arc<dyn Provider>;

/// 请求阶段自动重试（design：超时与重试在网关层统一处理）。
///
/// 仅对 `AiError::is_retryable` 的失败重试，最多 `max_retries` 次
/// （线性退避 500ms×次数）；断流与不可重试失败原样返回。
pub async fn with_request_retry<T, F, Fut>(max_retries: u32, mut attempt: F) -> Result<T, AiError>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, AiError>>,
{
    let mut done = 0u32;
    loop {
        match attempt().await {
            Ok(v) => return Ok(v),
            Err(e) if e.is_retryable() && done < max_retries => {
                done += 1;
                tokio::time::sleep(Duration::from_millis(500 * done as u64)).await;
            }
            Err(e) => return Err(e),
        }
    }
}

/// SSE 流式读取的结束方式。
pub(crate) enum SseEnd {
    /// 收到显式结束帧（OpenAI `[DONE]` / Claude `message_stop`）。
    Done,
    /// 服务端关闭连接（无显式结束帧）。
    Closed,
}

/// `on_frame` 的返回值：继续读流 / 停止（已读到结束帧或错误帧）。
pub(crate) enum FrameFlow {
    Continue,
    Stop,
}

/// 逐帧读取 SSE `data:` 负载：每收到一帧完整 `data:` 行调用一次 `on_frame`。
///
/// 空闲超时或读错误 → `Err((错误消息, 是否空闲超时))`。
pub(crate) async fn read_sse_data_frames<F>(
    mut resp: reqwest::Response,
    idle_timeout: Duration,
    mut on_frame: F,
) -> std::result::Result<SseEnd, (String, bool)>
where
    F: FnMut(&str) -> FrameFlow,
{
    let mut buf: Vec<u8> = Vec::new();
    let mut consumed = 0usize;
    loop {
        // 处理缓冲中已完整的行
        while let Some(rel) = buf[consumed..].iter().position(|&b| b == b'\n') {
            let line_end = consumed + rel;
            let line = String::from_utf8_lossy(&buf[consumed..line_end]).to_string();
            consumed = line_end + 1;
            if let Some(payload) = line.trim_end_matches('\r').strip_prefix("data:") {
                match on_frame(payload.trim_start()) {
                    FrameFlow::Continue => {}
                    FrameFlow::Stop => return Ok(SseEnd::Done),
                }
            }
        }
        if consumed > 0 {
            buf.drain(..consumed);
            consumed = 0;
        }
        match tokio::time::timeout(idle_timeout, resp.chunk()).await {
            Ok(Ok(Some(chunk))) => buf.extend_from_slice(&chunk),
            Ok(Ok(None)) => {
                // 连接结束：处理可能无结尾换行的残余帧
                if !buf.is_empty() {
                    let line = String::from_utf8_lossy(&buf).to_string();
                    if let Some(payload) = line
                        .trim_end_matches(['\r', '\n'])
                        .strip_prefix("data:")
                    {
                        if let FrameFlow::Stop = on_frame(payload.trim_start()) {
                            return Ok(SseEnd::Done);
                        }
                    }
                }
                return Ok(SseEnd::Closed);
            }
            Ok(Err(e)) => return Err((format!("流式响应读取失败：{e}"), e.is_timeout())),
            Err(_) => return Err(("流式响应空闲超时".to_string(), true)),
        }
    }
}

/// 断流归并：已产出内容 → `StreamInterrupted`（不回落，S7 口径）；
/// 空内容 → 请求阶段失败（可回落）。
pub(crate) fn interruption_or_request_failure(
    partial: String,
    message: String,
    timed_out: bool,
) -> AiError {
    if partial.is_empty() {
        AiError::RequestFailed {
            kind: if timed_out {
                RequestFailureKind::Timeout
            } else {
                RequestFailureKind::Network
            },
            message,
        }
    } else {
        AiError::StreamInterrupted { partial, message }
    }
}

/// 非 2xx 状态码 → 请求阶段失败（认证/配额/服务端细分）。
pub(crate) fn request_failure_from_status(status: reqwest::StatusCode, body: String) -> AiError {
    let kind = match status.as_u16() {
        401 | 403 => RequestFailureKind::Auth,
        429 => RequestFailureKind::Quota,
        _ => RequestFailureKind::Server,
    };
    let mut snippet = body.trim().to_string();
    if snippet.chars().count() > 300 {
        snippet = snippet.chars().take(300).collect();
    }
    AiError::RequestFailed {
        kind,
        message: format!("AI 服务返回 HTTP {}：{snippet}", status.as_u16()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn network_error() -> AiError {
        AiError::RequestFailed {
            kind: RequestFailureKind::Network,
            message: "x".into(),
        }
    }

    #[tokio::test]
    async fn retries_retryable_request_failures() {
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let c2 = Arc::clone(&calls);
        let result: Result<usize, AiError> = with_request_retry(2, move || {
            let n = c2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            async move {
                if n < 2 {
                    Err(network_error())
                } else {
                    Ok(n)
                }
            }
        })
        .await;
        assert_eq!(result.unwrap(), 2);
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn does_not_retry_non_retryable_errors() {
        for err in [
            AiError::RequestFailed {
                kind: RequestFailureKind::Auth,
                message: "x".into(),
            },
            AiError::RequestFailed {
                kind: RequestFailureKind::Quota,
                message: "x".into(),
            },
            AiError::StreamInterrupted {
                partial: "部分内容".into(),
                message: "断流".into(),
            },
            AiError::Parse("坏 JSON".into()),
        ] {
            let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let c2 = Arc::clone(&calls);
            let e = err.clone();
            let result: Result<(), AiError> = with_request_retry(3, move || {
                c2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let e = e.clone();
                async move { Err(e) }
            })
            .await;
            assert!(result.is_err());
            assert_eq!(
                calls.load(std::sync::atomic::Ordering::SeqCst),
                1,
                "{err:?} 不应重试"
            );
        }
    }

    #[tokio::test]
    async fn exhausts_retries_then_returns_last_error() {
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let c2 = Arc::clone(&calls);
        let result: Result<(), AiError> = with_request_retry(2, move || {
            c2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            async { Err(network_error()) }
        })
        .await;
        assert!(result.is_err());
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 3);
    }

    #[test]
    fn fallback_and_retry_eligibility() {
        // S7 口径：请求阶段失败可回落；断流与解析失败不可
        assert!(network_error().fallback_eligible());
        assert!(!AiError::StreamInterrupted {
            partial: "a".into(),
            message: "x".into()
        }
        .fallback_eligible());
        assert!(!AiError::Parse("x".into()).fallback_eligible());
        // 认证失败可回落但不可重试
        let auth = AiError::RequestFailed {
            kind: RequestFailureKind::Auth,
            message: "x".into(),
        };
        assert!(auth.fallback_eligible());
        assert!(!auth.is_retryable());
    }
}
