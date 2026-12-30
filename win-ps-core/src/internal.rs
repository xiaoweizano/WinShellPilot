//! 内部调用旁路（spec「命令历史」）：执行内核的内部调用（签名查询探测）
//! 不写入历史、不进确认流程，只写签名缓存。
//!
//! API 形状保证旁路语义：本模块的函数独立于用户命令提交/确认路径
//! （gate，任务 2.2），不接受也不需要确认；且不触碰历史表。

use std::collections::HashMap;
use std::path::PathBuf;

use crate::error::{CoreError, Result};
use crate::executor::{spawn_execution, ExecutionHandle, ExecutionResult, SpawnSpec};
use crate::history::HistoryStore;

/// 校验探测命令名：只允许命令名合法字符，禁通配符与引号（防注入与探测爆炸）。
fn validate_command_name(name: &str) -> Result<()> {
    if name.is_empty() {
        return Err(CoreError::InvalidRequest("探测命令名为空".into()));
    }
    for ch in name.chars() {
        let ok = ch.is_ascii_alphanumeric() || matches!(ch, '-' | '.' | '_' | ':' | '\\');
        if !ok {
            return Err(CoreError::InvalidRequest(format!(
                "探测命令名含非法字符：{ch:?}"
            )));
        }
    }
    Ok(())
}

/// 内部执行一次签名查询探测（Get-Command）。
///
/// 不写入历史、不需要确认（内部调用旁路，spec）；探测成功后更新签名缓存，
/// 返回探测输出文本（完整签名解析归本地知识层/core-ai）。
pub async fn run_signature_probe(
    shell_path: PathBuf,
    name: &str,
    store: &HistoryStore,
) -> Result<String> {
    validate_command_name(name)?;
    let command = format!("Get-Command -Name '{name}' -ErrorAction Stop | Out-String -Width 200");
    let handle = spawn_probe_command(shell_path, &command).await?;
    let result = handle.collect().await;
    let out = finish_probe(result, name)?;
    store.signature_upsert(name, out.trim())?;
    Ok(out)
}

/// 内部执行一次命令签名查询探测（Get-Command + Get-Help，结构化 JSON 输出，
/// 供智能命令提示的签名库，S9）。
///
/// 不写入历史、不需要确认（内部调用旁路，spec）；探测成功后把 JSON 原文
/// 更新进签名缓存，返回原始 JSON 文本（解析归本地知识层 suggest）。
pub async fn run_command_signature_probe(
    shell_path: PathBuf,
    name: &str,
    store: &HistoryStore,
) -> Result<String> {
    validate_command_name(name)?;
    let command = format!(
        "$ErrorActionPreference='Stop'; \
         $c = Get-Command -Name '{name}'; \
         $h = Get-Help -Name '{name}' -ErrorAction SilentlyContinue; \
         $params = @(); \
         if ($c.Parameters) {{ $params = @($c.Parameters.GetEnumerator() | Sort-Object Key | ForEach-Object {{ [pscustomobject]@{{ name = [string]$_.Key; type = [string]$_.Value.ParameterType; required = [bool]$_.Value.IsMandatory }} }}); }}; \
         [pscustomobject]@{{ name = [string]$c.Name; kind = [string]$c.CommandType; module = [string]$c.ModuleName; synopsis = if ($h -and $h.Synopsis) {{ [string]$h.Synopsis }} else {{ '' }}; parameters = $params }} | ConvertTo-Json -Depth 3 -Compress",
        name = name
    );
    let handle = spawn_probe_command(shell_path, &command).await?;
    let result = handle.collect().await;
    let out = finish_probe(result, name)?;
    store.signature_upsert(name, out.trim())?;
    Ok(out)
}

/// 内部探测的统一 spawn（与用户命令执行同一管线，含编码适配）。
async fn spawn_probe_command(shell_path: PathBuf, command: &str) -> Result<ExecutionHandle> {
    let spec = SpawnSpec {
        shell_path,
        command: command.to_string(),
        cwd: None,
        env_delta: HashMap::new(),
        probe: None,
    };
    spawn_execution(spec).await
}

/// 探测收尾：中止/非零退出 → 错误；成功 → 返回 stdout。
fn finish_probe(result: ExecutionResult, name: &str) -> Result<String> {
    if result.aborted {
        return Err(CoreError::Execution(format!("签名探测「{name}」被中止")));
    }
    if result.exit_code != Some(0) {
        return Err(CoreError::Execution(format!(
            "签名探测「{name}」失败（exit {:?}）：{}",
            result.exit_code,
            result.stderr.trim()
        )));
    }
    Ok(result.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_command_names() {
        assert!(validate_command_name("Get-ChildItem").is_ok());
        assert!(validate_command_name("Microsoft.PowerShell.Management\\Get-ChildItem").is_ok());
        assert!(validate_command_name("").is_err());
        assert!(validate_command_name("Get-Ch*ld").is_err());
        assert!(validate_command_name("a'; Remove-Item -Recurse 'b").is_err());
        assert!(validate_command_name("cmd$(calc)").is_err());
    }
}
