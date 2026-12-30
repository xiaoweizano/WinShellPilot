//! win-ps-core：增强壳的执行内核。
//!
//! 职责（proposal）：按会话执行 PowerShell 命令（实时输出流、退出码、可中止）、
//! 会话状态保持、版本选择（pwsh 7 优先回退 5.1）与编码适配（UTF-8 强制 +
//! GBK 兜底）、安全闸门（风险分级 + 高危二次确认，AI 与手输同规则）、
//! 命令历史持久化（SQLite）。会话状态只归内核，AI 层与 UI 只读查询。

pub mod ai;
pub mod cheatsheet;
pub mod classify;
pub mod diagnose;
pub mod encoding;
pub mod error;
pub mod executor;
pub mod gate;
pub mod history;
pub mod internal;
pub mod keystore;
pub mod paths;
pub mod probe;
pub mod session;
pub mod settings;
pub mod shell;
pub mod suggest;

pub use ai::{
    with_request_retry, AiError, ChatMessage, ChatOptions, ChatRole, OpenAiProvider, Provider,
    RequestFailureKind, SharedProvider,
};
pub use cheatsheet::{CheatEntry, CheatMatch, LOCAL_MODE_LABEL};
pub use classify::{classify, Classification, RiskLevel};
pub use diagnose::{route_diagnosis, LocalDiagnosis, RoutedDiagnosis};
pub use encoding::{decode_output, UTF8_FORCE_PREFIX};
pub use error::{CoreError, Result};
pub use executor::{
    spawn_execution, Aborter, ExecutionHandle, ExecutionMeta, ExecutionResult, ExecEvent,
    SpawnSpec, StreamKind,
};
pub use gate::{CoreEngine, ExecutionRequest, StartedExecution, SubmitOutcome};
pub use history::{
    CommandSource, ExecutionStatus, HistoryEntry, HistoryStore, NewHistoryEntry,
};
pub use internal::{is_command_name, run_signature_probe};
pub use keystore::{ApiKeyStore, StoredKey};
pub use probe::{apply_to_state, new_capture, ProbeCapture, SharedCapture};
pub use session::{Session, SessionState};
pub use settings::{AppSettings, SettingsStore};
pub use suggest::{
    external_tool_candidates, history_candidates, query_signature, SignatureInfo,
    SignatureParameter, Suggestion, SuggestionSource,
};
pub use shell::{resolve_shell, resolve_shell_from_env, path_dirs, ShellEdition, ShellExecutable};
