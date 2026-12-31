//! 内核错误类型。

use std::fmt;

#[derive(Debug)]
pub enum CoreError {
    /// PATH 与系统默认位置都找不到可用的 PowerShell。
    NoShellFound,
    /// 找到了候选可执行文件但启动验证失败（例如 PATH 里的 pwsh.exe 已损坏）。
    ShellNotVerified(String),
    Io(std::io::Error),
    Sql(rusqlite::Error),
    /// 「需确认」及以上分级未经确认：命令未执行，等待用户确认后重新提交。
    ConfirmationRequired {
        level: crate::classify::RiskLevel,
        /// 固定中文后果模板（供确认弹窗直接展示）。
        consequence: String,
    },
    /// 调用方传入的请求不合法（空命令、非法内部探测名等）。
    InvalidRequest(String),
    /// 执行管线错误（非命令本身的失败退出）。
    Execution(String),
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CoreError::NoShellFound => write!(f, "未找到可用的 PowerShell（pwsh 7 与 Windows PowerShell 5.1 均不可用）"),
            CoreError::ShellNotVerified(path) => {
                write!(f, "候选 PowerShell 启动验证失败：{path}")
            }
            CoreError::Io(e) => write!(f, "IO 错误：{e}"),
            CoreError::Sql(e) => write!(f, "SQLite 错误：{e}"),
            CoreError::ConfirmationRequired { level, .. } => {
                write!(f, "该命令分级为「{}」，需要用户确认后才执行", level.as_str())
            }
            CoreError::InvalidRequest(msg) => write!(f, "非法请求：{msg}"),
            CoreError::Execution(msg) => write!(f, "执行错误：{msg}"),
        }
    }
}

impl std::error::Error for CoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            CoreError::Io(e) => Some(e),
            CoreError::Sql(e) => Some(e),
            _ => None,
        }
    }
}

impl From<std::io::Error> for CoreError {
    fn from(e: std::io::Error) -> Self {
        CoreError::Io(e)
    }
}

impl From<rusqlite::Error> for CoreError {
    fn from(e: rusqlite::Error) -> Self {
        CoreError::Sql(e)
    }
}

impl From<serde_json::Error> for CoreError {
    fn from(e: serde_json::Error) -> Self {
        CoreError::Execution(format!("JSON 序列化错误：{e}"))
    }
}

pub type Result<T> = std::result::Result<T, CoreError>;
