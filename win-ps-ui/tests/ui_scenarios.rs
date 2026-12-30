//! ui-main 场景测试（S1–S11）：控制器桥接核心异步 API 与 UI 事件。
//!
//! 控制器是纯 Rust 状态机：测试直接驱动控制器回调（等价于用户操作），
//! 断言状态（卡片、输出区、确认弹窗、标签）——与 Slint 绑定层共享同一状态。

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::{make_controller, make_controller_with_suggest, wait_for};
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

/// S3 THEN：在「命令」模式下输入命令前缀，弹出含匹配命令、中文说明与
/// 参数提示的候选列表；选择后补全到输入框并收起弹层。
#[tokio::test]
async fn s3_suggestions_pop_up_and_complete() {
    use win_ps_ui::InputMode;

    let mock_source = common::MockSuggestSource::new(vec![
        win_ps_ui::SuggestionItem {
            text: "Get-Process".into(),
            description: "获取正在运行的进程列表".into(),
            detail: "-Name <System.String[]>".into(),
        },
        win_ps_ui::SuggestionItem {
            text: "Get-Pro -x".into(),
            description: "测试第二候选".into(),
            detail: String::new(),
        },
    ]);
    let (controller, _mock) = make_controller_with_suggest(vec![], mock_source.clone());

    controller.set_mode(InputMode::Command);
    controller.input_changed("Get-Proc");
    // 防抖（150ms）后弹出候选
    wait_for(Duration::from_secs(10), || {
        !controller.active_suggestions().is_empty()
    })
    .await;
    let suggestions = controller.active_suggestions();
    assert_eq!(suggestions[0].text, "Get-Process");
    assert!(!suggestions[0].description.is_empty(), "候选必须带中文说明");
    assert!(!suggestions[0].detail.is_empty(), "候选带参数提示");
    assert_eq!(controller.active_suggestion_index(), 0);

    // 键盘选择：向下移动一格
    controller.suggestion_move(1);
    assert_eq!(controller.active_suggestion_index(), 1);
    // 回环：再向上回到第一个
    controller.suggestion_move(-1);
    assert_eq!(controller.active_suggestion_index(), 0);

    // 采纳：补全到输入框并收起弹层
    controller.suggestion_commit();
    assert_eq!(controller.input_text(), "Get-Process", "选择后补全到输入框");
    assert!(
        controller.active_suggestions().is_empty(),
        "采纳后弹层应收起"
    );
}

/// S3 补充（防抖）：连续输入时只对最后一次输入发起查询（更早的查询作废）。
#[tokio::test]
async fn s3_suggestions_debounce_collapses_rapid_input() {
    use win_ps_ui::InputMode;

    let mock_source = common::MockSuggestSource::new(vec![win_ps_ui::SuggestionItem {
        text: "Get-Process".into(),
        description: "获取正在运行的进程列表".into(),
        detail: String::new(),
    }]);
    let (controller, _mock) = make_controller_with_suggest(vec![], mock_source.clone());

    controller.set_mode(InputMode::Command);
    // 连续两次输入（间隔远小于防抖窗口）：第一次查询应被作废
    controller.input_changed("Get-Proc");
    controller.input_changed("Get-Pro");
    wait_for(Duration::from_secs(10), || {
        !controller.active_suggestions().is_empty()
    })
    .await;
    assert_eq!(
        mock_source.last_prefix(),
        "Get-Pro",
        "防抖后应只对最后一次输入发起查询"
    );
}

/// S3 补充（生产数据源）：CoreSuggestSource 对命令名前缀返回真实签名候选
///（命令名 + 中文说明 + 参数提示，经 Get-Command/Get-Help 动态查询）。
#[tokio::test]
async fn s3_core_source_signature_candidates() {
    use win_ps_ui::{CoreSuggestSource, SuggestSource};

    let dir = common::temp_dir("suggest-core");
    let history = Arc::new(
        win_ps_core::HistoryStore::open(&dir.join("history.db")).expect("history store"),
    );
    let shell = win_ps_core::resolve_shell_from_env().expect("shell must resolve");
    let source = CoreSuggestSource {
        history,
        shell_path: shell.path,
    };

    let candidates = source.candidates("Get-Proc").await;
    let hit = candidates
        .iter()
        .find(|item| item.text == "Get-Process")
        .expect("Get-Proc 前缀应命中 Get-Process 签名候选");
    assert!(
        hit.description.contains("进程"),
        "签名候选须带中文说明（常用命令本地映射）：{hit:?}"
    );
    assert!(!hit.detail.is_empty(), "签名候选须带参数提示：{hit:?}");
}

/// AI 诊断 JSON 响应（与 core parse_ai_diagnosis 同形）。
const GOOD_DIAGNOSE_JSON: &str = r#"{"cause":"命令以退出码 7 结束，表示执行失败。","fix_commands":[{"command":"Write-Output 'fix applied'","explanation":"验证修复命令执行"}]}"#;

/// S4 THEN：命令执行失败后自动显示诊断卡片（失败原因 + 修复命令），
/// 修复命令以待确认卡片呈现、不自动执行，点击后同走闸门执行。
#[tokio::test]
async fn s4_failure_shows_diagnosis_with_fix_commands() {
    let (controller, _mock) = make_controller(vec![Ok(vec![GOOD_DIAGNOSE_JSON.to_string()])]);

    // exit 不在安全白名单（fail-safe 需确认），已确认执行以触发失败路径
    controller.execute_command("exit 7", CommandSource::User, true, None);
    wait_for(Duration::from_secs(30), || {
        controller
            .active_tab()
            .map(|t| t.diagnosis.is_some())
            .unwrap_or(false)
    })
    .await;

    let diagnosis = controller
        .active_tab()
        .unwrap()
        .diagnosis
        .clone()
        .expect("失败后应出现诊断");
    assert!(!diagnosis.cause.is_empty(), "AI 诊断应有中文原因：{diagnosis:?}");
    assert!(!diagnosis.unavailable);
    assert_eq!(diagnosis.fixes.len(), 1);
    assert_eq!(diagnosis.fixes[0].command, "Write-Output 'fix applied'");

    // 修复命令点击执行：不自动执行，点击后同走闸门（普通命令直接执行）
    controller.execute_fix(0);
    wait_for(Duration::from_secs(30), || {
        matches!(
            controller.active_tab().map(|t| t.output_phase.clone()),
            Some(OutputPhase::Succeeded)
        )
    })
    .await;
    assert!(
        controller
            .active_tab()
            .unwrap()
            .output_lines
            .iter()
            .any(|l| l.contains("fix applied")),
        "修复命令执行成功并显示输出"
    );
}

/// S4 补充（本地规则秒级优先）：权限类报错命中本地规则，不调用 AI。
#[tokio::test]
async fn s4_local_diagnosis_hits_without_ai() {
    let (controller, _mock) = make_controller(vec![]);

    controller.execute_command(
        "Write-Error '拒绝访问 x'; exit 7",
        CommandSource::User,
        true,
        None,
    );
    wait_for(Duration::from_secs(30), || {
        controller
            .active_tab()
            .map(|t| t.diagnosis.is_some())
            .unwrap_or(false)
    })
    .await;

    let diagnosis = controller
        .active_tab()
        .unwrap()
        .diagnosis
        .clone()
        .expect("本地规则应命中");
    assert!(
        diagnosis.cause.contains("权限"),
        "本地权限规则命中：{diagnosis:?}"
    );
    assert!(!diagnosis.unavailable);
    assert!(diagnosis.fixes.is_empty(), "本地权限诊断无修复命令");
}

/// S11 THEN：AI 诊断不可用（请求失败）时显示「AI 诊断不可用」提示，
/// 不出现空白诊断卡片。
#[tokio::test]
async fn s11_unavailable_diagnosis_shows_hint() {
    let (controller, _mock) = make_controller(vec![Err(AiError::RequestFailed {
        kind: RequestFailureKind::Auth,
        message: "认证失败".into(),
    })]);

    // exit 不在安全白名单（fail-safe 需确认），已确认执行以触发失败路径
    controller.execute_command("exit 7", CommandSource::User, true, None);
    wait_for(Duration::from_secs(30), || {
        controller
            .active_tab()
            .map(|t| t.diagnosis.is_some())
            .unwrap_or(false)
    })
    .await;

    let diagnosis = controller
        .active_tab()
        .unwrap()
        .diagnosis
        .clone()
        .expect("不可用也应显示提示（不空卡片）");
    assert!(
        diagnosis.unavailable,
        "AI 不可用应标记 unavailable：{diagnosis:?}"
    );
    assert!(diagnosis.cause.contains("AI 诊断不可用"));
    assert!(diagnosis.fixes.is_empty(), "不可用时无修复命令");
}

/// S5 THEN：AI 生成中断时保留已收内容（断流卡片）；点重试移除旧卡片、
/// 用原始需求重新生成（不重复录入）。
#[tokio::test]
async fn s5_interruption_keeps_partial_and_retry_regenerates() {
    let (controller, _mock) = make_controller(vec![
        Err(AiError::StreamInterrupted {
            partial: "netstat -ano | find".into(),
            message: "流式生成中断".into(),
        }),
        Ok(vec![GOOD_JSON.to_string()]),
    ]);

    controller.submit_ai_request("查一下 80 端口被谁占用");
    wait_for(Duration::from_secs(10), || {
        controller
            .active_tab()
            .map(|t| t.cards.iter().any(|c| c.status == CardStatus::Interrupted))
            .unwrap_or(false)
    })
    .await;

    let card = controller
        .active_tab()
        .unwrap()
        .cards
        .iter()
        .find(|c| c.status == CardStatus::Interrupted)
        .cloned()
        .expect("断流应出现中断卡片");
    assert_eq!(card.partial, "netstat -ano | find", "已收内容应保留");
    assert!(card.command.is_empty());

    // 重试：旧断流卡片移除，原始需求重新生成成功
    controller.retry_generation();
    wait_for(Duration::from_secs(10), || {
        controller.active_tab().map(|t| {
            t.cards.iter().any(|c| c.status == CardStatus::Ready)
                && t.cards.iter().all(|c| c.status != CardStatus::Interrupted)
        }).unwrap_or(false)
    })
    .await;
    let cards = controller.active_tab().unwrap().cards.clone();
    assert_eq!(
        cards.len(),
        1,
        "旧断流卡片应被移除（不重复录入）：{cards:?}"
    );
    assert_eq!(cards[0].command, "netstat -ano | findstr :80");
    assert!(cards[0].partial.is_empty());
}

/// S6 THEN：多标签会话相互独立——各自的工作目录与输出区、历史互不干扰。
#[tokio::test]
async fn s6_tabs_have_independent_sessions() {
    let (controller, _mock, _history) = common::make_controller_with_history(vec![]);

    // 标签 0 切到 C:\Windows（Set-Location 不在安全白名单，fail-safe 需确认；
    // 模拟已确认执行）
    controller.select_tab(0);
    controller.execute_command("Set-Location 'C:\\Windows'", CommandSource::User, true, None);
    wait_for(Duration::from_secs(30), || {
        controller
            .tab(0)
            .map(|t| t.cwd_label.contains("Windows"))
            .unwrap_or(false)
    })
    .await;

    // 新建标签 1（自动激活）并切到 C:\：工作目录独立
    controller.new_tab();
    assert_eq!(controller.tab_count(), 2);
    controller.execute_command("Set-Location 'C:\\'", CommandSource::User, true, None);
    wait_for(Duration::from_secs(30), || {
        controller
            .tab(1)
            .map(|t| t.cwd_label == "C:\\")
            .unwrap_or(false)
    })
    .await;

    // 各自状态独立：标签 0 仍在 Windows、标签 1 在 C:\，会话 id 不同
    let tab0 = controller.tab(0).unwrap();
    let tab1 = controller.tab(1).unwrap();
    assert!(
        tab0.cwd_label.contains("Windows"),
        "标签 0 工作目录应独立保持：{}",
        tab0.cwd_label
    );
    assert_eq!(tab1.cwd_label, "C:\\");
    assert_ne!(tab0.session_id, tab1.session_id, "每标签独立核心会话");
}

/// S7 THEN：关闭执行中标签需确认（不立即移除）；确认后中止执行、
/// 移除标签，历史以已中止记录；取消关闭则标签保留。
#[tokio::test]
async fn s7_close_executing_tab_requires_confirmation_and_aborts() {
    use win_ps_core::history::ExecutionStatus;

    let (controller, _mock, history) = common::make_controller_with_history(vec![]);

    // 标签 0 执行长任务（Start-Sleep 不在白名单，模拟已确认）
    controller.execute_command("Start-Sleep -Seconds 30", CommandSource::User, true, None);
    wait_for(Duration::from_secs(30), || {
        controller
            .tab(0)
            .map(|t| t.executing)
            .unwrap_or(false)
    })
    .await;

    // 关闭执行中标签：进入待确认，标签不移除
    controller.close_tab(0);
    assert_eq!(controller.pending_close_tab(), Some(0), "应弹出关闭确认");
    assert_eq!(controller.tab_count(), 1, "确认前标签不移除");

    // 取消关闭：标签保留，待确认清空
    controller.confirm_close_tab(false);
    assert_eq!(controller.pending_close_tab(), None);
    assert_eq!(controller.tab_count(), 1);

    // 再关闭并确认：中止任务、移除标签（补新标签保持至少一个）
    controller.close_tab(0);
    assert_eq!(controller.pending_close_tab(), Some(0));
    controller.confirm_close_tab(true);
    assert_eq!(controller.pending_close_tab(), None);
    assert_eq!(controller.tab_count(), 1, "移除后补一个新标签");

    // 历史：被中止的任务以已中止状态记录（核心执行器写入，异步完成）
    wait_for(Duration::from_secs(30), || {
        history
            .recent(None, 50)
            .map(|entries| {
                entries
                    .iter()
                    .any(|e| e.status == ExecutionStatus::Aborted && e.command.contains("Start-Sleep"))
            })
            .unwrap_or(false)
    })
    .await;
}

/// S10 THEN：模式切换决定 Enter 行为——「AI 需求」模式回车进入 AI 生成命令
/// 卡片；切到「命令」模式回车同一输入经安全闸门直接执行。
#[tokio::test]
async fn s10_enter_behavior_depends_on_mode() {
    let (controller, _mock) = make_controller(vec![Ok(vec![GOOD_JSON.to_string()])]);

    // 「AI 需求」模式（默认）：中文需求回车 → AI 生成命令卡片
    assert_eq!(controller.mode(), win_ps_ui::InputMode::Ai);
    controller.set_input_text("查一下 80 端口被谁占用");
    controller.submit_input();
    wait_for(Duration::from_secs(10), || {
        controller
            .active_tab()
            .map(|t| !t.cards.is_empty())
            .unwrap_or(false)
    })
    .await;
    assert_eq!(
        controller.active_tab().unwrap().cards[0].command,
        "netstat -ano | findstr :80",
        "AI 模式回车应生成卡片"
    );
    assert_eq!(controller.input_text(), "", "提交后输入框应清空");

    // 切到「命令」模式：同一输入（写条安全命令）回车 → 经闸门直接执行
    controller.set_mode(win_ps_ui::InputMode::Command);
    controller.set_input_text("Write-Output '命令模式直接执行'");
    controller.submit_input();
    wait_for(Duration::from_secs(30), || {
        matches!(
            controller.active_tab().map(|t| t.output_phase.clone()),
            Some(OutputPhase::Succeeded)
        )
    })
    .await;
    let tab = controller.active_tab().unwrap();
    assert!(
        tab.output_lines.iter().any(|line| line.contains("命令模式直接执行")),
        "命令模式回车应经闸门执行：{:?}",
        tab.output_lines
    );
}

/// S9 THEN：命令模式下普通命令直接执行；未收录的需确认命令与危险命令都
/// 弹出二次确认（后果文案为闸门分级模板），确认后才执行、取消不执行。
#[tokio::test]
async fn s9_command_mode_gates_by_risk_level() {
    let (controller, _mock) = make_controller(vec![]);
    controller.set_mode(win_ps_ui::InputMode::Command);

    // 普通命令（安全分级）：直接执行并显示输出
    controller.set_input_text("Write-Output '安全命令直行'");
    controller.submit_input();
    wait_for(Duration::from_secs(30), || {
        matches!(
            controller.active_tab().map(|t| t.output_phase.clone()),
            Some(OutputPhase::Succeeded)
        )
    })
    .await;
    assert!(
        controller
            .active_tab()
            .unwrap()
            .output_lines
            .iter()
            .any(|line| line.contains("安全命令直行")),
        "普通命令直接执行"
    );

    // 未收录命令（fail-safe 需确认）：二次确认；取消不执行、不写历史
    controller.set_input_text("totally-unrecognized-cmd-xyz");
    controller.submit_input();
    wait_for(Duration::from_secs(10), || {
        controller
            .active_tab()
            .map(|t| t.pending_execution.is_some())
            .unwrap_or(false)
    })
    .await;
    assert_eq!(
        controller.active_tab().unwrap().output_phase,
        OutputPhase::Succeeded,
        "需确认命令未经确认时不应改变输出区（仍在上一条状态）"
    );
    let pending = controller
        .active_tab()
        .unwrap()
        .pending_execution
        .clone()
        .expect("需确认命令应进入待确认");
    assert_eq!(pending.level, win_ps_core::classify::RiskLevel::NeedsConfirmation);
    assert!(
        pending.consequence.contains("请确认后执行"),
        "后果文案应为闸门需确认模板：{}",
        pending.consequence
    );
    controller.cancel_execute();
    assert!(
        controller
            .active_tab()
            .unwrap()
            .history
            .iter()
            .all(|entry| !entry.command.contains("totally-unrecognized")),
        "取消后不执行、不写历史"
    );

    // 危险命令：二次确认（危险模板）；确认后执行并写入历史
    controller.set_input_text("Remove-Item C:\\__wsp_no_such_dir__ -Recurse -Force");
    controller.submit_input();
    wait_for(Duration::from_secs(10), || {
        controller
            .active_tab()
            .map(|t| t.pending_execution.is_some())
            .unwrap_or(false)
    })
    .await;
    let pending = controller
        .active_tab()
        .unwrap()
        .pending_execution
        .clone()
        .expect("危险命令应进入待确认");
    assert_eq!(pending.level, win_ps_core::classify::RiskLevel::Dangerous);
    assert!(
        pending.consequence.contains("务必确认"),
        "后果文案应为闸门危险模板：{}",
        pending.consequence
    );
    controller.confirm_execute();
    wait_for(Duration::from_secs(30), || {
        controller
            .active_tab()
            .map(|t| {
                t.history
                    .iter()
                    .any(|entry| entry.command.contains("Remove-Item"))
            })
            .unwrap_or(false)
    })
    .await;
    assert!(
        controller.active_tab().unwrap().pending_execution.is_none(),
        "确认后待确认状态应清除"
    );
}

/// S2 THEN（卡片路径）：在命令卡片上点击「执行」→ 输出区随执行实时出现
/// 输出内容，完成后显示退出状态，卡片状态同步流转。
#[tokio::test]
async fn s2_card_execute_streams_output_and_updates_card() {
    let (controller, _mock) = make_controller(vec![Ok(vec![GOOD_JSON.to_string()])]);

    // 先生成一张卡片（AI 需求模式）
    controller.submit_ai_request("查一下 80 端口被谁占用");
    wait_for(Duration::from_secs(10), || {
        controller
            .active_tab()
            .map(|t| !t.cards.is_empty())
            .unwrap_or(false)
    })
    .await;
    let card_id = controller.active_tab().unwrap().cards[0].id;

    // 点击执行
    controller.execute_card(card_id);
    wait_for(Duration::from_secs(30), || {
        matches!(
            controller.active_tab().map(|t| t.output_phase.clone()),
            Some(OutputPhase::Succeeded)
        )
    })
    .await;
    let tab = controller.active_tab().unwrap();
    assert_eq!(
        tab.output_phase.label(),
        "命令完成",
        "完成后显示退出状态"
    );
    assert_eq!(tab.cards[0].status, CardStatus::Succeeded);
}

/// S2 补充（表格化）：完成后结构化输出（Format-Table 文本）转为表格渲染行，
/// 解析失败的部分退回等宽文本。
#[tokio::test]
async fn s2_output_table_rendering_after_finish() {
    let (controller, _mock) = make_controller(vec![]);

    controller.execute_command(
        "Write-Output 'Name      Id'; Write-Output '--------  --'; Write-Output 'notepad   123'; Write-Output '附言文本'",
        CommandSource::User,
        true,
        None,
    );
    wait_for(Duration::from_secs(30), || {
        matches!(
            controller.active_tab().map(|t| t.output_phase.clone()),
            Some(OutputPhase::Succeeded)
        )
    })
    .await;

    let tab = controller.active_tab().unwrap();
    assert_eq!(tab.output_rows.len(), 2, "表格块 + 附言文本行：{:?}", tab.output_rows);
    match &tab.output_rows[0] {
        win_ps_ui::OutputRow::Table(table) => {
            assert_eq!(table.headers, vec!["Name", "Id"]);
            assert_eq!(table.rows, vec![vec!["notepad", "123"]]);
        }
        other => panic!("首块应为表格：{other:?}"),
    }
    match &tab.output_rows[1] {
        win_ps_ui::OutputRow::Text(text) => assert_eq!(text, "附言文本"),
        other => panic!("末行应为文本：{other:?}"),
    }
}

/// S8 THEN：执行中在输出区点击「停止」→ 输出停止更新并显示「已中止」标注，
/// 历史以已中止状态记录。
#[tokio::test]
async fn s8_stop_aborts_running_command() {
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
