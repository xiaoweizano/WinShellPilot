//! 会话：内核唯一维护的执行上下文（design 决定 C1 与「状态归属」）。

use std::collections::HashMap;
use std::path::PathBuf;

use crate::shell::ShellExecutable;

/// 会话内保持的状态：工作目录与环境变量增量。
/// 命令执行后捕获变化量，下一条命令注入；`None`/空表示沿用进程默认。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionState {
    /// 最近一次切换后的工作目录；`None` 表示尚未切换，沿用进程默认。
    pub cwd: Option<PathBuf>,
    /// 环境变量增量（相对父进程环境的差异），下条命令注入。
    pub env_delta: HashMap<String, String>,
}

/// 一个标签页会话：独立的工作目录、环境变量增量与执行中任务。
#[derive(Debug, Clone)]
pub struct Session {
    pub id: String,
    pub shell: ShellExecutable,
    pub state: SessionState,
}

impl Session {
    pub fn new(id: impl Into<String>, shell: ShellExecutable) -> Self {
        Self {
            id: id.into(),
            shell,
            state: SessionState::default(),
        }
    }
}
