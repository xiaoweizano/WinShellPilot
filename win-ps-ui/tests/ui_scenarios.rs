//! ui-main 场景测试（S1–S11）：控制器桥接核心异步 API 与 UI 事件。
//!
//! 控制器是纯 Rust 状态机：测试直接驱动控制器回调（等价于用户操作），
//! 断言状态（卡片、输出区、确认弹窗、标签）——与 Slint 绑定层共享同一状态。

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::{
    make_controller, make_controller_with_suggest, wait_cards, wait_diagnosis, wait_for,
    wait_pending, wait_phase, wait_suggestions, GOOD_DIAGNOSE_JSON, GOOD_JSON,
};
use win_ps_core::ai::{AiError, RequestFailureKind};
use win_ps_core::history::CommandSource;
use win_ps_ui::{CardStatus, OutputPhase};

/// S1 THEN：在「AI 需求」模式下输入中文需求并回车（AI 可用），界面出现
/// 命令卡片，包含命令、分段的中文解释和风险标签。
#[tokio::test]
async fn s1_ai_generation_shows_command_card() {
    let (controller, _mock) = make_controller(vec![Ok(vec![GOOD_JSON.to_string()])]);

    controller.submit_ai_request("查一下 80 端口被谁占用");
    wait_cards(&controller).await;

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
    wait_cards(&controller).await;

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
    wait_phase(&controller, |p| matches!(p, OutputPhase::Succeeded)).await;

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
    wait_phase(&controller, |p| matches!(p, OutputPhase::Failed(Some(5)))).await;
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
    let suggestions = wait_suggestions(&controller).await;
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
    wait_suggestions(&controller).await;
    assert_eq!(
        mock_source.last_prefix(),
        "Get-Pro",
        "防抖后应只对最后一次输入发起查询"
    );
}

/// S3 补充（生产数据源）：CoreSuggestSource 对命令名前缀返回真实签名候选
///（命令名 + 中文说明 + 参数提示，经 Get-Command/Get-Help 动态查询）。
///
/// 签名候选只读缓存（毫秒级，不启动 PowerShell）；缓存无命中时后台启动一次
/// 探测，因此测试循环重调 candidates 等探测写回缓存（每 200ms，最多约 30 秒）。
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

    // 首次查询不等待探测（毫秒级返回）；探测写回缓存后重查才出现签名候选
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    let hit = loop {
        let candidates = source.candidates("Get-Proc").await;
        if let Some(found) = candidates.into_iter().find(|item| item.text == "Get-Process") {
            break Some(found);
        }
        if tokio::time::Instant::now() >= deadline {
            break None;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    .expect("Get-Proc 前缀应命中 Get-Process 签名候选（后台探测后从缓存补齐）");
    assert!(
        hit.description.contains("进程"),
        "签名候选须带中文说明（常用命令本地映射）：{hit:?}"
    );
    assert!(!hit.detail.is_empty(), "签名候选须带参数提示：{hit:?}");
}

/// S4 THEN：命令执行失败后自动显示诊断卡片（失败原因 + 修复命令），
/// 修复命令以待确认卡片呈现、不自动执行，点击后同走闸门执行。
#[tokio::test]
async fn s4_failure_shows_diagnosis_with_fix_commands() {
    let (controller, _mock) = make_controller(vec![Ok(vec![GOOD_DIAGNOSE_JSON.to_string()])]);

    // exit 不在安全白名单（fail-safe 需确认），已确认执行以触发失败路径
    controller.execute_command("exit 7", CommandSource::User, true, None);
    let diagnosis = wait_diagnosis(&controller).await;
    assert!(!diagnosis.cause.is_empty(), "AI 诊断应有中文原因：{diagnosis:?}");
    assert!(!diagnosis.unavailable);
    assert_eq!(diagnosis.fixes.len(), 1);
    assert_eq!(diagnosis.fixes[0].command, "Write-Output 'fix applied'");

    // 修复命令点击执行：不自动执行，点击后同走闸门（普通命令直接执行）
    controller.execute_fix(0);
    wait_phase(&controller, |p| matches!(p, OutputPhase::Succeeded)).await;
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
    let diagnosis = wait_diagnosis(&controller).await;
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
    let diagnosis = wait_diagnosis(&controller).await;
    assert!(
        diagnosis.unavailable,
        "AI 不可用应标记 unavailable：{diagnosis:?}"
    );
    assert!(diagnosis.cause.contains("AI 诊断不可用"));
    assert!(diagnosis.fixes.is_empty(), "不可用时无修复命令");
}

/// S11 补充（P1-10）：诊断流式中断不是「AI 诊断不可用」——保留已收内容并
/// 提供重试入口（同命令卡片断流口径）；重试按上次诊断输入重走诊断路由。
#[tokio::test]
async fn s11_interrupted_diagnosis_keeps_partial_and_retry() {
    let (controller, _mock) = make_controller(vec![
        Err(AiError::StreamInterrupted {
            partial: "命令以退出码 7 结束，可能是".into(),
            message: "诊断流式中断".into(),
        }),
        Ok(vec![GOOD_DIAGNOSE_JSON.to_string()]),
    ]);

    // exit 不在安全白名单（fail-safe 需确认），已确认执行以触发失败路径
    controller.execute_command("exit 7", CommandSource::User, true, None);
    let diagnosis = wait_diagnosis(&controller).await;
    assert!(
        !diagnosis.unavailable,
        "流式中断不是「AI 诊断不可用」：{diagnosis:?}"
    );
    assert!(diagnosis.interrupted, "流式中断应标记 interrupted：{diagnosis:?}");
    assert!(
        diagnosis.suggestion.contains("命令以退出码 7 结束，可能是"),
        "应保留已收到的部分内容：{}",
        diagnosis.suggestion
    );
    assert!(diagnosis.cause.contains("中断"), "原因文案应说明中断：{}", diagnosis.cause);

    // 重试：按上次诊断输入重走诊断路由，得到完整诊断与修复命令
    controller.retry_diagnosis();
    wait_for(Duration::from_secs(30), || {
        controller
            .active_tab()
            .and_then(|t| t.diagnosis)
            .map(|d| !d.interrupted)
            .unwrap_or(false)
    })
    .await;
    let diagnosis = controller.active_tab().unwrap().diagnosis.unwrap();
    assert!(!diagnosis.unavailable, "重试成功后不再是不可用：{diagnosis:?}");
    assert!(
        !diagnosis.fixes.is_empty(),
        "重试成功后应出修复命令：{diagnosis:?}"
    );
    assert_eq!(diagnosis.fixes[0].command, "Write-Output 'fix applied'");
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

/// S6/S7 补充（P1-5）：AI 生成途中切到别的标签——生成的卡片落在发起请求的
/// 标签（不落到切过去的标签），原标签的生成指示也正常收起。
#[tokio::test]
async fn s6_ai_generation_lands_in_originating_tab() {
    let (controller, _mock) = make_controller(vec![Ok(vec![GOOD_JSON.to_string()])]);

    // 标签 A 发起中文需求，立刻新建标签 B（切换活动标签）
    controller.submit_ai_request("查一下 80 端口被谁占用");
    controller.new_tab();
    assert_eq!(controller.active_index(), 1, "新建标签后活动标签是 B");

    // 等生成任务完成：卡片落在标签 A，B 不受影响
    wait_for(Duration::from_secs(10), || {
        controller
            .tab(0)
            .map(|t| !t.generating && !t.cards.is_empty())
            .unwrap_or(false)
    })
    .await;
    let tab_a = controller.tab(0).unwrap();
    assert_eq!(tab_a.cards.len(), 1, "卡片应落在发起请求的标签 A");
    assert_eq!(tab_a.cards[0].command, "netstat -ano | findstr :80");
    let tab_b = controller.tab(1).unwrap();
    assert!(tab_b.cards.is_empty(), "切过去的标签 B 不应出现卡片");
    assert!(!tab_b.generating, "标签 B 不应显示生成中");
}

/// S6/S7 补充（P1-5）：提示候选的防抖回调写回发起输入的标签，不写到当时
/// 活动的其他标签。
#[tokio::test]
async fn s6_suggestion_response_lands_in_originating_tab() {
    use win_ps_ui::InputMode;

    let mock_source = common::MockSuggestSource::new(vec![win_ps_ui::SuggestionItem {
        text: "Get-Process".into(),
        description: "获取正在运行的进程列表".into(),
        detail: String::new(),
    }]);
    let (controller, _mock) = make_controller_with_suggest(vec![], mock_source);
    controller.set_mode(InputMode::Command);

    // 标签 A 输入前缀（防抖查询未返回）后立刻切到新标签 B
    controller.input_changed("Get-Proc");
    controller.new_tab();

    // 等防抖查询写回：候选应写到发起的标签 A，不写到切过去的标签 B
    wait_for(Duration::from_secs(10), || {
        controller
            .tab(0)
            .map(|t| !t.suggestions.is_empty())
            .unwrap_or(false)
    })
    .await;
    let tab_b = controller.tab(1).unwrap();
    assert!(tab_b.suggestions.is_empty(), "候选不应写到切过去的标签 B");
    assert_eq!(controller.tab(0).unwrap().suggestions[0].text, "Get-Process");
}

/// S7 补充（P1-6）：关闭活动标签之前的标签时，活动标签保持在原来的那个
/// 标签上（不是滑到别的标签）。
#[tokio::test]
async fn s7_closing_tab_before_active_keeps_active_tab() {
    let (controller, _mock) = make_controller(vec![]);
    controller.new_tab();
    controller.new_tab();
    assert_eq!(controller.tab_count(), 3);
    controller.select_tab(1);
    let active_session = controller.tab(1).unwrap().session_id;

    // 关闭活动标签之前的标签 0
    controller.close_tab(0);
    assert_eq!(controller.tab_count(), 2);
    assert_eq!(controller.active_index(), 0, "活动标签下标随关闭前移一位");
    assert_eq!(
        controller.active_tab().unwrap().session_id,
        active_session,
        "仍停留在原活动标签（不是滑到下一个标签）"
    );
}

/// S7 补充（P1-7①）：执行中的标签不是活动标签时，关闭排在它前面的空闲标签
/// 不影响它的输出写入与完成状态（输出继续出现、阶段正常完成、executing 清掉）。
#[tokio::test]
async fn s7_closing_earlier_tab_keeps_running_command_output() {
    let (controller, _mock) = make_controller(vec![]);
    controller.new_tab(); // 标签 B（index 1）
    controller.execute_command(
        "Write-Output 'before-sleep'; Start-Sleep -Milliseconds 800; Write-Output 'after-sleep'",
        CommandSource::User,
        true,
        None,
    );
    wait_for(Duration::from_secs(30), || {
        controller
            .tab(1)
            .map(|t| t.output_lines.iter().any(|l| l.contains("before-sleep")))
            .unwrap_or(false)
    })
    .await;

    // 关闭前面的空闲标签 A：B 成为 index 0，但执行中的输出仍应写给 B
    controller.close_tab(0);
    assert_eq!(controller.active_index(), 0);
    wait_phase(&controller, |p| matches!(p, OutputPhase::Succeeded)).await;
    let tab = controller.active_tab().unwrap();
    assert!(
        tab.output_lines.iter().any(|line| line.contains("after-sleep")),
        "关闭前面的标签后输出不应丢失：{:?}",
        tab.output_lines
    );
    assert!(!tab.executing, "完成后 executing 应清掉");
}

/// S7 补充（P1-7②）：确认关闭执行中的标签后补出的新标签，不会被被中止
/// 进程的收尾事件写成「已中止」。
#[tokio::test]
async fn s7_closed_executing_tab_abort_does_not_touch_replacement_tab() {
    use win_ps_core::history::ExecutionStatus;

    let (controller, _mock, history) = common::make_controller_with_history(vec![]);
    controller.execute_command(
        "Write-Output 'started'; Start-Sleep -Seconds 60",
        CommandSource::User,
        true,
        None,
    );
    wait_for(Duration::from_secs(30), || {
        controller
            .tab(0)
            .map(|t| t.output_lines.iter().any(|l| l.contains("started")))
            .unwrap_or(false)
    })
    .await;

    // 确认关闭执行中的唯一标签：中止并移除，补出新标签
    controller.close_tab(0);
    assert_eq!(controller.pending_close_tab(), Some(0));
    controller.confirm_close_tab(true);
    assert_eq!(controller.tab_count(), 1, "移除后补一个新标签");
    let replacement_session = controller.active_tab().unwrap().session_id;

    // 等被中止进程退出、历史以已中止记录（收尾事件随后送达）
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
    tokio::time::sleep(Duration::from_millis(300)).await;

    let tab = controller.active_tab().unwrap();
    assert_eq!(tab.session_id, replacement_session);
    assert_eq!(
        tab.output_phase,
        OutputPhase::Idle,
        "被中止标签的收尾事件不应写到补出的新标签"
    );
    assert!(!tab.executing);
}

/// S7 补充（P1-12）：确认弹窗期间（蒙层不拦截点击）又关掉了待确认标签之前
/// 的标签：确认时仍删对标签并中止它（按稳定标签 id，不按下标）。
#[tokio::test]
async fn s7_confirm_close_targets_pending_tab_after_other_tab_closed() {
    use win_ps_core::history::ExecutionStatus;

    let (controller, _mock, history) = common::make_controller_with_history(vec![]);
    controller.new_tab(); // 标签 B（index 1）
    controller.new_tab(); // 标签 C（index 2）
    controller.select_tab(1); // 活动标签 B
    let b_session = controller.tab(1).unwrap().session_id;

    // B 执行长任务；点 B 的 × → 进入待确认（不立即移除）
    controller.execute_command(
        "Write-Output 'started'; Start-Sleep -Seconds 60",
        CommandSource::User,
        true,
        None,
    );
    wait_for(Duration::from_secs(30), || {
        controller
            .tab(1)
            .map(|t| t.output_lines.iter().any(|l| l.contains("started")))
            .unwrap_or(false)
    })
    .await;
    controller.close_tab(1);
    assert_eq!(controller.pending_close_tab(), Some(1), "应弹出关闭确认");

    // 确认弹窗期间关掉 B 之前的空闲标签 A：待确认仍指向原标签 B（现 index 0）
    controller.close_tab(0);
    assert_eq!(controller.tab_count(), 2);
    assert_eq!(
        controller.pending_close_tab(),
        Some(0),
        "待确认关闭仍指向原标签 B（下标随关闭前移）"
    );

    // 点「中止并关闭」：删掉 B 并中止 B 的执行，C 保留不受影响
    controller.confirm_close_tab(true);
    assert_eq!(controller.tab_count(), 1, "应删掉待确认的标签 B，只剩 C");
    let rest = controller.active_tab().unwrap();
    assert_ne!(rest.session_id, b_session, "删掉的是 B，不是 C");
    assert!(!rest.executing, "C 不应处于执行中");
    assert_eq!(rest.output_phase, OutputPhase::Idle);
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
    wait_cards(&controller).await;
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
    wait_phase(&controller, |p| matches!(p, OutputPhase::Succeeded)).await;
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
    wait_phase(&controller, |p| matches!(p, OutputPhase::Succeeded)).await;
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
    let pending = wait_pending(&controller).await;
    assert_eq!(
        controller.active_tab().unwrap().output_phase,
        OutputPhase::Succeeded,
        "需确认命令未经确认时不应改变输出区（仍在上一条状态）"
    );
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
    let pending = wait_pending(&controller).await;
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

/// S9 补充（P1-4）：命令模式下候选弹层可见时回车——按选中候选补全到输入框后
/// 同一次回车就经闸门执行；已输入的参数保留（不把输入框整段替换成候选命令名，
/// 也不要求再按一次 Enter）。
#[tokio::test]
async fn s9_command_mode_enter_with_suggestions_completes_and_executes() {
    use win_ps_ui::InputMode;

    let mock_source = common::MockSuggestSource::new(vec![
        win_ps_ui::SuggestionItem {
            text: "Write-Output".into(),
            description: "输出文本到控制台".into(),
            detail: "-InputObject <Object>".into(),
        },
        win_ps_ui::SuggestionItem {
            text: "Write-Host".into(),
            description: "写入主机输出".into(),
            detail: String::new(),
        },
    ]);
    let (controller, _mock) = make_controller_with_suggest(vec![], mock_source);
    controller.set_mode(InputMode::Command);

    // 带参数输入：选中候选为命令名 Write-Output；回车应保留参数并一次执行成功
    controller.input_changed("Write-Output '参数保留'");
    wait_suggestions(&controller).await;
    controller.submit_input();
    wait_phase(&controller, |p| matches!(p, OutputPhase::Succeeded)).await;
    let tab = controller.active_tab().unwrap();
    assert!(
        tab.output_lines.iter().any(|line| line.contains("参数保留")),
        "参数应保留并执行成功：{:?}",
        tab.output_lines
    );
    assert!(
        controller.active_suggestions().is_empty(),
        "回车执行后候选弹层应收起"
    );
    assert_eq!(controller.input_text(), "", "提交后输入框清空");

    // 不完整前缀：回车按候选补全为 Write-Output（无参数）后执行一次成功
    controller.input_changed("Write-Out");
    wait_suggestions(&controller).await;
    controller.submit_input();
    wait_phase(&controller, |p| matches!(p, OutputPhase::Succeeded)).await;
    assert!(
        controller.active_suggestions().is_empty(),
        "补全执行后候选弹层应收起"
    );
}

/// S2 THEN（卡片路径）：在命令卡片上点击「执行」→ 输出区随执行实时出现
/// 输出内容，完成后显示退出状态，卡片状态同步流转。
#[tokio::test]
async fn s2_card_execute_streams_output_and_updates_card() {
    let (controller, _mock) = make_controller(vec![Ok(vec![GOOD_JSON.to_string()])]);

    // 先生成一张卡片（AI 需求模式）
    controller.submit_ai_request("查一下 80 端口被谁占用");
    wait_cards(&controller).await;
    let card_id = controller.active_tab().unwrap().cards[0].id;

    // 点击执行
    controller.execute_card(card_id);
    wait_phase(&controller, |p| matches!(p, OutputPhase::Succeeded)).await;
    let tab = controller.active_tab().unwrap();
    assert_eq!(
        tab.output_phase.label(),
        "命令完成",
        "完成后显示退出状态"
    );
    assert_eq!(tab.cards[0].status, CardStatus::Succeeded);
}

/// S2 补充（P1-8）：卡片「执行」按卡片 id（全局自增）定位卡片，不是列表下标——
/// 第二标签的首张卡片（id 1、列表下标 0）回传卡片 id 也能执行。
#[tokio::test]
async fn s2_card_execute_uses_card_id_not_list_index() {
    let (controller, _mock) = make_controller(vec![
        Ok(vec![GOOD_JSON.to_string()]),
        Ok(vec![GOOD_JSON.to_string()]),
    ]);

    // 标签 A 生成一张卡片（id 0）
    controller.submit_ai_request("查一下 80 端口被谁占用");
    wait_cards(&controller).await;
    assert_eq!(controller.tab(0).unwrap().cards[0].id, 0);

    // 新建标签 B 并生成一张卡片：全局 id 1，在 B 的卡片列表里下标是 0
    controller.new_tab();
    controller.submit_ai_request("查一下 80 端口被谁占用");
    let cards = wait_cards(&controller).await;
    assert_eq!(cards[0].id, 1, "第二标签的首张卡片 id 为 1（列表下标是 0）");

    // 按卡片 id 执行：执行的是标签 B 的卡片；标签 A 的卡片不受影响
    controller.execute_card(cards[0].id);
    wait_phase(&controller, |p| matches!(p, OutputPhase::Succeeded)).await;
    let tab = controller.active_tab().unwrap();
    assert_eq!(tab.cards[0].status, CardStatus::Succeeded);
    assert_eq!(
        controller.tab(0).unwrap().cards[0].status,
        CardStatus::Ready,
        "标签 A 的卡片不受影响"
    );
}

/// S5 补充（P1-8）：断流重试移除旧卡片后，新卡片的卡片 id 与列表下标错位
/// （id 1、下标 0）：按卡片 id 执行仍能找到并执行该卡片。
#[tokio::test]
async fn s5_retry_card_execute_uses_card_id() {
    let (controller, _mock) = make_controller(vec![
        Err(AiError::StreamInterrupted {
            partial: "已收到部分内容".into(),
            message: "流中断".into(),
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
    controller.retry_generation();
    wait_for(Duration::from_secs(10), || {
        controller
            .active_tab()
            .map(|t| t.cards.iter().any(|c| c.status == CardStatus::Ready))
            .unwrap_or(false)
    })
    .await;
    let tab = controller.active_tab().unwrap();
    assert_eq!(tab.cards.len(), 1, "断流卡片已被移除，只剩新卡片");
    let card = tab.cards[0].clone();
    assert_eq!(card.id, 1, "新卡片 id 与列表下标错位（id 1、下标 0）");

    controller.execute_card(card.id);
    wait_phase(&controller, |p| matches!(p, OutputPhase::Succeeded)).await;
    let tab = controller.active_tab().unwrap();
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
    wait_phase(&controller, |p| matches!(p, OutputPhase::Succeeded)).await;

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
    wait_phase(&controller, |p| matches!(p, OutputPhase::Aborted)).await;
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
    let pending = wait_pending(&controller).await;
    let tab = controller.active_tab().unwrap();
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
    wait_pending(&controller).await;
    controller.confirm_execute();
    wait_phase(&controller, |p| matches!(p, OutputPhase::Failed(Some(7)))).await;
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

/// P2（失败分支界面反馈）：未配置 key 且速查库未命中 → 不建卡片，但给出
/// 用户可见提示（控制器 notice 与界面属性一致，不是静默返回）。
///（需求文本不含任何速查库关键词。）
#[tokio::test]
async fn s1_local_miss_sets_notice_without_card() {
    let fx = common::make_setup_controller(vec![], true);
    let controller = &fx.controller;
    assert!(controller.local_mode(), "未配置 key → 本地模式");

    controller.submit_ai_request("请帮我写一首诗");
    wait_for(Duration::from_secs(10), || {
        controller.active_tab().and_then(|t| t.notice).is_some()
    })
    .await;
    let tab = controller.active_tab().unwrap();
    assert!(tab.cards.is_empty(), "速查库未命中不应建卡片：{:?}", tab.cards);
    assert!(!tab.generating, "提示出现后生成指示应收起");
    let notice = tab.notice.clone().unwrap();
    assert!(
        notice.contains("未找到匹配的本地速查条目"),
        "提示文案应说明速查库未命中：{notice}"
    );

    // 绑定层：提示文本同步到窗口属性
    let app = common::build_app(controller);
    win_ps_ui::app::refresh(&app, controller);
    assert_eq!(app.get_notice(), notice, "界面应展示同一条提示文本");
}

/// P2（失败分支界面反馈）：AI 结构化解析两次失败 → 无卡片，但有可见提示；
/// 新一轮请求开始时清掉旧提示。
#[tokio::test]
async fn s1_parse_failure_sets_notice_and_next_request_clears_it() {
    let (controller, _mock) = make_controller(vec![
        Ok(vec!["这不是 JSON".to_string()]),
        Ok(vec!["这也不是 JSON".to_string()]),
        Ok(vec![GOOD_JSON.to_string()]),
    ]);

    controller.submit_ai_request("查一下 80 端口被谁占用");
    wait_for(Duration::from_secs(10), || {
        controller.active_tab().and_then(|t| t.notice).is_some()
    })
    .await;
    let tab = controller.active_tab().unwrap();
    assert!(tab.cards.is_empty(), "解析失败不应建卡片");
    let notice = tab.notice.clone().unwrap();
    assert!(
        notice.contains("AI 回复无法解析（已重试一次）"),
        "提示文案应说明解析失败：{notice}"
    );

    // 新一轮请求：旧提示清掉，成功后得到卡片
    controller.submit_ai_request("查一下 80 端口被谁占用");
    wait_for(Duration::from_secs(10), || {
        controller
            .active_tab()
            .map(|t| !t.cards.is_empty() && t.notice.is_none())
            .unwrap_or(false)
    })
    .await;
    let tab = controller.active_tab().unwrap();
    assert_eq!(tab.cards.len(), 1, "成功后得到命令卡片");
    assert_eq!(tab.cards[0].command, "netstat -ano | findstr :80");
}

/// P2（失败分支界面反馈）：执行入口错误（空命令）也给出可见提示，不静默。
#[tokio::test]
async fn s2_execute_entry_error_sets_notice() {
    let (controller, _mock) = make_controller(vec![]);

    controller.execute_command("   ", CommandSource::User, true, None);
    wait_for(Duration::from_secs(10), || {
        controller.active_tab().and_then(|t| t.notice).is_some()
    })
    .await;
    let tab = controller.active_tab().unwrap();
    let notice = tab.notice.clone().unwrap();
    assert!(notice.starts_with("执行失败："), "提示文案：{notice}");
    assert!(tab.cards.is_empty());
    assert_eq!(tab.output_phase, OutputPhase::Idle, "入口错误不改变输出区状态");
}


/// P2（proposal：「key 无效仍在使用 AI 时：卡片区域给出「key 无效，去设置」
/// 的明确提示」）：mock 返回认证失败（401/403）→ 回落本地卡片的同时在卡片
/// 区域给出「key 无效，去设置」提示，并附可点击的「去设置」入口。
#[tokio::test]
async fn s1_auth_failure_sets_key_invalid_notice_with_settings_entry() {
    let (controller, _mock) = make_controller(vec![Err(AiError::RequestFailed {
        kind: RequestFailureKind::Auth,
        message: "HTTP 401".into(),
    })]);

    controller.submit_ai_request("查一下端口占用");
    wait_cards(&controller).await;

    let tab = controller.active_tab().unwrap();
    assert!(tab.cards[0].local_mode, "仍回落本地模式卡片");
    let notice = tab.notice.clone().expect("key 无效应在卡片区域给出明确提示");
    assert!(notice.contains("key 无效"), "提示应含「key 无效」：{notice}");
    assert!(notice.contains("去设置"), "提示应指向设置：{notice}");
    assert_eq!(
        notice,
        win_ps_ui::setup::AUTH_INVALID_NOTICE,
        "提示文案来自文案常量"
    );

    // 绑定层：提示文本同步到窗口属性，并露出可点击的「去设置」入口
    let app = common::build_app(&controller);
    win_ps_ui::app::refresh(&app, &controller);
    assert_eq!(app.get_notice(), notice, "界面应展示同一条提示文本");
    assert!(app.get_notice_settings_visible(), "key 无效提示附「去设置」入口");
    let entry = i_slint_backend_testing::ElementHandle::find_by_element_id(
        &app,
        "AppWindow::notice-settings-button",
    )
    .next()
    .expect("应有「去设置」入口");
    assert_eq!(entry.accessible_label().as_deref(), Some("去设置"));
    entry.mock_single_click(slint::platform::PointerEventButton::Left);
    assert!(
        controller.settings_view().visible,
        "点提示里的「去设置」应进入设置页"
    );
}
