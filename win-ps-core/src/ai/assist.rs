//! AI 产出接入安全闸门（S6，design）：AI 生成的命令（含诊断修复命令）与
//! 手输命令适用同一套安全闸门规则（分级与确认要求与来源无关，gate 已保证）；
//! 统一经本入口提交，强制 `CommandSource::Ai` 来源标记与显式确认参数——
//! 未经确认的「需确认」及以上分级进入待确认状态，绝不静默执行。

use crate::error::Result;
use crate::gate::{CoreEngine, ExecutionRequest, SubmitOutcome};
use crate::history::CommandSource;

/// 提交一条 AI 产出的命令（含诊断修复命令）到执行内核。
///
/// 闸门规则与手输完全一致（safety-gate 分级来源无关要求）；来源统一标记为
/// AI 仅作历史记录。`confirmed = false` 时「需确认」及以上分级返回
/// 待确认结果（`SubmitOutcome::ConfirmationRequired`），命令未执行、
/// 历史无记录（S6）；`confirmed = true` 表示用户已在确认弹窗确认。
pub async fn submit_ai_command(
    engine: &CoreEngine,
    session_id: &str,
    command: &str,
    confirmed: bool,
) -> Result<SubmitOutcome> {
    engine
        .submit(&ExecutionRequest {
            session_id: session_id.to_string(),
            command: command.to_string(),
            source: CommandSource::Ai,
            confirmed,
        })
        .await
}
