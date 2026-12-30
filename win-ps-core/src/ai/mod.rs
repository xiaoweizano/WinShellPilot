//! AI 网关（proposal）：provider 抽象（OpenAI 兼容 + Claude）、流式输出、
//! 超时与重试、代理配置。
//!
//! 差异收敛在 provider 内；超时与重试语义见 `provider` 模块文档。

pub mod claude;
pub mod openai;
pub mod provider;

pub use claude::ClaudeProvider;
pub use openai::OpenAiProvider;
pub use provider::{
    with_request_retry, AiError, BoxFuture, ChatMessage, ChatOptions, ChatRole, Provider,
    RequestFailureKind, SharedProvider,
};
