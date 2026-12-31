//! 命令尾部状态探测：捕获工作目录与环境变量的变化量（design 决定）。
//!
//! 每条命令执行后，在同一次执行内查询当前目录与环境变量并更新会话状态，
//! 下条命令注入；无法感知的形式（如命令内部启动子进程改目录）不在捕获范围。
//! 探测输出走 sentinel 行（`__WPCWD__` / `__WPENV__`），由 executor 在输出流中
//! 滤除，不进入用户可见输出。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use crate::error::{CoreError, Result};
use crate::session::SessionState;

/// 探测行的 sentinel 前缀。
pub const CWD_SENTINEL: &str = "__WPCWD__";
pub const ENV_SENTINEL: &str = "__WPENV__";

/// 一次执行的探测结果（sentinel 行捕获值）。
#[derive(Debug, Clone, Default)]
pub struct ProbeCapture {
    pub cwd: Option<String>,
    /// 环境变量全量 dump 的 JSON（`Get-ChildItem Env: | ConvertTo-Json -Compress`）。
    pub env_json: Option<String>,
}

/// 跨任务共享的捕获容器（executor reader 写入，执行完成后读取）。
pub type SharedCapture = Arc<Mutex<ProbeCapture>>;

pub fn new_capture() -> SharedCapture {
    Arc::new(Mutex::new(ProbeCapture::default()))
}

/// 把探测段拼到用户命令之后（同一进程内执行，保证捕获的是该命令留下的状态）。
pub fn append_probe(command: &str) -> String {
    let mut full = command.trim_end().to_string();
    // 用户命令以 `;` 结尾时再补一个分号是合法空语句
    full.push_str("; Write-Output ('");
    full.push_str(CWD_SENTINEL);
    full.push_str("' + (Get-Location).Path); Write-Output ('");
    full.push_str(ENV_SENTINEL);
    full.push_str("' + (Get-ChildItem Env: | Select-Object Key, Value | ConvertTo-Json -Compress))");
    full
}

/// 判断一行是否探测输出：是则写入 capture 并返回 true（调用方不再下发该行）。
pub fn try_capture_line(line: &str, capture: &SharedCapture) -> bool {
    if let Some(rest) = line.strip_prefix(CWD_SENTINEL) {
        capture.lock().expect("probe capture lock").cwd = Some(rest.to_string());
        true
    } else if let Some(rest) = line.strip_prefix(ENV_SENTINEL) {
        capture.lock().expect("probe capture lock").env_json = Some(rest.to_string());
        true
    } else {
        false
    }
}

/// 探测结果更新会话状态（与父进程环境基线 diff，只保留变化量）。
///
/// probe 缺失（命令提前退出、抛错、被中止）时调用方不应调用本函数，
/// 会话状态保持不变（design：被中止的命令不捕获状态变化）。
pub fn apply_to_state(
    state: &mut SessionState,
    capture: &ProbeCapture,
    baseline: &HashMap<String, String>,
) -> Result<()> {
    let Some(env_json) = &capture.env_json else {
        return Err(CoreError::InvalidRequest(
            "探测输出缺失（env dump 未捕获），会话状态保持不变".into(),
        ));
    };
    let entries: Vec<EnvEntry> = serde_json::from_str(env_json)
        .map_err(|e| CoreError::InvalidRequest(format!("探测 env dump 解析失败：{e}")))?;

    let mut delta = HashMap::new();
    for entry in entries {
        if baseline.get(&entry.key).map(String::as_str) != Some(entry.value.as_str()) {
            delta.insert(entry.key, entry.value);
        }
    }
    state.env_delta = delta;
    if let Some(cwd) = &capture.cwd {
        state.cwd = Some(PathBuf::from(cwd));
    }
    Ok(())
}

#[derive(Debug, serde::Deserialize)]
struct EnvEntry {
    #[serde(rename = "Key")]
    key: String,
    #[serde(rename = "Value")]
    value: String,
}
