//! 内部调用旁路（spec「命令历史」）：执行内核的内部调用（签名查询探测）
//! 不写入历史、不进确认流程，只写签名缓存。
//!
//! API 形状保证旁路语义：本模块的函数独立于用户命令提交/确认路径
//! （gate，任务 2.2），不接受也不需要确认；且不触碰历史表。

use std::collections::HashMap;
use std::path::PathBuf;

use crate::error::{CoreError, Result};
use crate::executor::{spawn_execution, SpawnSpec};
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
    let spec = SpawnSpec {
        shell_path,
        command,
        cwd: None,
        env_delta: HashMap::new(),
        probe: None,
    };
    let handle = spawn_execution(spec).await?;
    let result = handle.collect().await;
    if result.aborted {
        return Err(CoreError::Execution("签名探测被中止".into()));
    }
    if result.exit_code != Some(0) {
        return Err(CoreError::Execution(format!(
            "签名探测失败（exit {:?}）：{}",
            result.exit_code,
            result.stderr.trim()
        )));
    }
    store.signature_upsert(name, result.stdout.trim())?;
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
