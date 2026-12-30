//! ui-main 场景测试（S1–S11）：控制器桥接核心异步 API 与 UI 事件。
//!
//! 控制器是纯 Rust 状态机：测试直接驱动控制器回调（等价于用户操作），
//! 断言状态（卡片、输出区、确认弹窗、标签）——与 Slint 绑定层共享同一状态。

mod common;

use std::time::Duration;

use common::{make_controller, wait_for};
use win_ps_core::ai::{AiError, RequestFailureKind};
use win_ps_core::history::CommandSource;
use win_ps_ui::{CardStatus, OutputPhase};

/// 合法的结构化生成输出（与 core 测试同形）。
const GOOD_JSON: &str = r#"{"command":"netstat -ano | findstr :80","explanations":[{"part":"netstat -ano","explanation":"列出所有连接与监听端口及对应 PID"},{"part":"|","explanation":"把前一段输出传给后一段处理"},{"part":"findstr :80","explanation":"筛选包含 :80 的行，即 80 端口相关连接"}],"risk_tags":["安全"]}"#;

/// S1 THEN：在「AI 需求」模式下输入中文需求并回车（AI 可用），界面出现
/// 命令卡片，包含命令、分段的中文解释和风险标签。
#[tokio::test]
async fn s1_ai_generation_shows_command_card() {
    let (controller, _mock) = make_controller(vec![Ok(vec![GOOD_JSON.to_string()])]);

    controller.submit_ai_request("查一下 80 端口被谁占用");
    wait_for(Duration::from_secs(10), || {
        controller
            .active_tab()
            .map(|t| !t.cards.is_empty())
            .unwrap_or(false)
    })
    .await;

    let tab = controller.active_tab().unwrap();
    assert!(!tab.generating, "卡片出现后生成指示应收起");
    let card = &tab.cards[0];
    assert_eq!(card.command, "netstat -ano | findstr :80");
    assert_eq!(card.status, CardStatus::Ready);
    assert!(!card.local_mode);
    // 分段解释覆盖命令组成部分
    let parts: Vec<&str> = card.segments.iter().map(|s| s.part.as_str()).collect();
    assert!(parts.contains(&"netstat -ano"), "解释段：{parts:?}");
    assert!(parts.contains(&"findstr :80"), "解释段：{parts:?}");
    assert!(
        card.segments.iter().all(|s| !s.explanation.is_empty()),
        "每段解释非空"
    );
    assert_eq!(card.risk_tags, vec!["安全".to_string()], "必须附风险标签");
}

/// S1 补充（proposal 降级路径）：AI 请求阶段失败 → 回落本地速查库，
/// 卡片标注「本地模式」，仍包含命令与解释。
#[tokio::test]
async fn s1_local_fallback_card_is_labeled_local_mode() {
    let (controller, _mock) = make_controller(vec![Err(AiError::RequestFailed {
        kind: RequestFailureKind::Auth,
        message: "认证失败".into(),
    })]);

    controller.submit_ai_request("查一下端口占用");
    wait_for(Duration::from_secs(10), || {
        controller
            .active_tab()
            .map(|t| !t.cards.is_empty())
            .unwrap_or(false)
    })
    .await;

    let card = &controller.active_tab().unwrap().cards[0];
    assert!(card.local_mode, "回落卡片必须标注本地模式");
    assert_eq!(card.command, "netstat -ano | findstr :80", "速查库查端口条目");
    assert!(!card.segments.is_empty(), "附中文解释");
    assert!(!card.risk_tags.is_empty(), "附本地分级标签");
    assert_eq!(card.status, CardStatus::Ready);
}

/// S2 THEN：点击执行后输出区随执行实时出现输出内容，完成后显示退出状态。
/// （桥接路径：execute_command → submit_streaming → 事件泵 → 输出行 + 完成状态）
#[tokio::test]
async fn s2_execution_streams_output_and_finishes() {
    let (controller, _mock) = make_controller(vec![]);

    controller.execute_command("Write-Output '界面输出hello'", CommandSource::User, true, None);
    wait_for(Duration::from_secs(30), || {
        matches!(
            controller.active_tab().map(|t| t.output_phase),
            Some(OutputPhase::Succeeded)
        )
    })
    .await;

    let tab = controller.active_tab().unwrap();
    assert!(
        tab.output_lines.iter().any(|line| line.contains("界面输出hello")),
        "输出区应随执行出现输出内容：{:?}",
        tab.output_lines
    );
    assert_eq!(tab.output_phase.label(), "命令完成", "完成后显示退出状态");
    assert!(!tab.executing, "执行结束后不应再处于执行中");
    assert!(
        tab.history.iter().any(|entry| entry.command.contains("界面输出hello")),
        "完成的命令应进入本标签历史：{:?}",
        tab.history
    );
}

/// S2 补充：失败命令完成后显示失败退出状态（退出码）。
#[tokio::test]
async fn s2_execution_failure_shows_exit_status() {
    let (controller, _mock) = make_controller(vec![]);

    controller.execute_command(
        "Write-Output 'before-fail'; exit 5",
        CommandSource::User,
        true,
        None,
    );
    wait_for(Duration::from_secs(30), || {
        matches!(
            controller.active_tab().map(|t| t.output_phase),
            Some(OutputPhase::Failed(Some(5)))
        )
    })
    .await;
    assert_eq!(
        controller.active_tab().unwrap().output_phase.label(),
        "命令失败（退出码 5）"
    );
}

/// S8 机制桥接：停止执行中的命令 → 输出阶段转「已中止」。
/// （完整场景测试在 2.2 输出区停止入口处）
#[tokio::test]
async fn bridge_stop_aborts_running_execution() {
    let (controller, _mock) = make_controller(vec![]);

    controller.execute_command(
        "Write-Output 'started'; Start-Sleep -Seconds 60",
        CommandSource::User,
        true,
        None,
    );
    wait_for(Duration::from_secs(30), | |
    {
        let tab = controller.active_tab().unwrap();
        tab.output_lines.iter().any(|line| line.contains("started"))
    })
    .await;
    assert!(controller.active_tab().unwrap().executing);

    controller.stop_execution();
    wait_for(Duration::from_secs(15), || {
        matches!(
            controller.active_tab().map(|t| t.output_phase),
            Some(OutputPhase::Aborted)
        )
    })
    .await;
    let tab = controller.active_tab().unwrap();
    assert_eq!(tab.output_phase.label(), "已中止");
    assert!(
        !tab.output_lines.iter().any(|line| line.contains("after-sleep-never")),
        "停止后不应再有后续输出：{:?}",
        tab.output_lines
    );
    assert!(
        tab.history
            .iter()
            .any(|entry| entry.command.contains("Start-Sleep") && entry.detail.contains("已中止")),
        "被中止的命令应以已中止状态进入历史：{:?}",
        tab.history
    );
}

/// 桥接：闸门「需确认」分级进入待确认状态——未经确认不执行、不写历史；
/// 取消后卡片回「待执行」；确认后才执行。
#[tokio::test]
async fn bridge_confirmation_gates_execution() {
    let (controller, _mock) = make_controller(vec![]);

    // 未收录命令按 fail-safe 分级为「需确认」：未确认不执行
    controller.execute_command("totally-unrecognized-cmd-xyz", CommandSource::User, false, None);
    wait_for(Duration::from_secs(10), || {
        controller
            .active_tab()
            .map(|t| t.pending_execution.is_some())
            .unwrap_or(false)
    })
    .await;
    let tab = controller.active_tab().unwrap();
    let pending = tab.pending_execution.clone().unwrap();
    assert!(
        pending.consequence.contains("请确认后执行"),
        "后果文案应来自闸门分级模板：{}",
        pending.consequence
    );
    assert!(
        tab.history
            .iter()
            .all(|entry| !entry.command.contains("totally-unrecognized-cmd-xyz")),
        "未经确认的命令不写历史"
    );

    // 取消：待确认清除，不执行
    controller.cancel_execute();
    assert!(
        controller
            .active_tab()
            .map(|t| t.pending_execution.is_none())
            .unwrap_or(false)
    );

    // 确认后执行：用显式退出码的命令验证执行确实发生（unknown 命令报错后
    // 探测段成功收尾，退出码不可靠；exit N 稳定为 N）
    controller.execute_command("exit 7", CommandSource::User, false, None);
    wait_for(Duration::from_secs(10), || {
        controller
            .active_tab()
            .map(|t| t.pending_execution.is_some())
            .unwrap_or(false)
    })
    .await;
    controller.confirm_execute();
    wait_for(Duration::from_secs(30), || {
        matches!(
            controller.active_tab().map(|t| t.output_phase.clone()),
            Some(OutputPhase::Failed(Some(7)))
        )
    })
    .await;
    assert!(
        controller
            .active_tab()
            .unwrap()
            .history
            .iter()
            .any(|entry| entry.command.contains("exit 7")),
        "确认后的命令应已执行并写入历史"
    );
}
