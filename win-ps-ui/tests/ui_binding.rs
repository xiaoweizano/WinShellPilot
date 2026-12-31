//! 界面接线测试：用 Slint 无头测试后端驱动真实主窗口（win_ps_ui::app::build），
//! 覆盖控制器层测试碰不到的绑定层与 .slint 交互逻辑（按钮点击、初始焦点、
//! 快捷键、方向键、Enter 分支、卡片执行按钮参数）。
//!
//! 无事件循环模式下 `slint::invoke_from_event_loop` 不可用，状态刷新由测试显式
//! 调 `win_ps_ui::app::refresh(&app, &controller)` 模拟（与生产监听同一个 refresh）。

mod common;

use i_slint_backend_testing::ElementHandle;
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::ComponentHandle;
use win_ps_ui::app::AppWindow;
use win_ps_ui::{Controller, InputMode};

/// 点击指定元素 id 的控件（元素 id 形如 `AppWindow::mode-command-button`）。
fn click(app: &AppWindow, element_id: &str) {
    let element = ElementHandle::find_by_element_id(app, element_id)
        .next()
        .unwrap_or_else(|| panic!("找不到界面元素 {element_id}"));
    element.mock_single_click(PointerEventButton::Left);
}

/// 发送一次按键（按下 + 松开）。
fn press_key(app: &AppWindow, text: impl Into<slint::SharedString>) {
    let text = text.into();
    app.window().dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    app.window().dispatch_event(WindowEvent::KeyReleased { text });
}

/// 发送 Ctrl+<key> 组合键。
fn press_ctrl(app: &AppWindow, key: &str) {
    let control: slint::SharedString = Key::Control.into();
    app.window().dispatch_event(WindowEvent::KeyPressed { text: control.clone() });
    press_key(app, key);
    app.window().dispatch_event(WindowEvent::KeyReleased { text: control });
}

/// 新建窗口（初始焦点应在输入框）并返回。
fn build(controller: &std::sync::Arc<Controller>) -> AppWindow {
    i_slint_backend_testing::init_no_event_loop();
    win_ps_ui::app::build(controller.clone()).expect("主窗口创建失败")
}

/// P1-1：模式切换按钮——默认 AI 模式点「命令」切到命令模式，命令模式点
/// 「AI 需求」切回 AI 模式（点击的是当前未选中的那个按钮）。
#[tokio::test]
async fn ui_mode_buttons_switch_mode() {
    let (controller, _mock) = common::make_controller(vec![]);
    let app = build(&controller);
    assert_eq!(controller.mode(), InputMode::Ai, "默认 AI 需求模式");

    // 默认 AI 模式：点「命令」按钮 → 切到命令模式
    click(&app, "AppWindow::mode-command-button");
    assert_eq!(controller.mode(), InputMode::Command, "点「命令」按钮应切到命令模式");
    win_ps_ui::app::refresh(&app, &controller);
    assert!(app.get_command_mode(), "刷新后界面处于命令模式");

    // 命令模式：点「AI 需求」按钮 → 切回 AI 模式
    click(&app, "AppWindow::mode-ai-button");
    assert_eq!(controller.mode(), InputMode::Ai, "点「AI 需求」按钮应切回 AI 模式");
    win_ps_ui::app::refresh(&app, &controller);
    assert!(!app.get_command_mode(), "刷新后界面处于 AI 模式");
}

/// P1-2：启动后初始焦点在输入框（直接打字进输入框）；输入框持有焦点时
/// Ctrl+M 切模式。
#[tokio::test]
async fn ui_input_has_initial_focus_and_ctrl_m_toggles_mode() {
    let (controller, _mock) = common::make_controller(vec![]);
    let app = build(&controller);

    // 启动后直接打字：应进入输入框（初始焦点不在别的 FocusScope 上）
    press_key(&app, "a");
    assert_eq!(controller.input_text(), "a", "启动后直接打字应进入输入框");

    // 输入框持有焦点时 Ctrl+M 切模式
    assert_eq!(controller.mode(), InputMode::Ai);
    press_ctrl(&app, "m");
    assert_eq!(controller.mode(), InputMode::Command, "输入框聚焦时 Ctrl+M 应切模式");
    press_ctrl(&app, "m");
    assert_eq!(controller.mode(), InputMode::Ai, "再按 Ctrl+M 切回 AI 模式");

    // 切模式不应把快捷键字符敲进输入框
    assert_eq!(controller.input_text(), "a", "Ctrl+M 不应修改输入框文本");
}

/// P1-3：命令模式候选弹出后，方向键移动选中高亮（controller 的
/// suggestion_index 随 ↓/↑ 移动），且不把方向键当文本输入。
#[tokio::test]
async fn ui_arrow_keys_move_suggestion_selection() {
    use win_ps_ui::SuggestionItem;

    let mock_source = common::MockSuggestSource::new(vec![
        SuggestionItem {
            text: "Get-Process".into(),
            description: "获取正在运行的进程列表".into(),
            detail: "-Name <System.String[]>".into(),
        },
        SuggestionItem {
            text: "Get-PSDrive".into(),
            description: "获取驱动器列表".into(),
            detail: String::new(),
        },
    ]);
    let (controller, _mock) = common::make_controller_with_suggest(vec![], mock_source);
    let app = build(&controller);

    controller.set_mode(InputMode::Command);
    controller.input_changed("Get-Pro");
    common::wait_suggestions(&controller).await;
    win_ps_ui::app::refresh(&app, &controller);
    assert!(app.get_suggestions_visible(), "候选弹出层应可见");
    assert_eq!(app.get_suggestion_index(), 0, "初始选中第一个候选");

    // ↓：高亮移到第二个候选
    press_key(&app, Key::DownArrow);
    assert_eq!(controller.active_suggestion_index(), 1, "↓ 应选中第二个候选");
    win_ps_ui::app::refresh(&app, &controller);
    assert_eq!(app.get_suggestion_index(), 1, "界面高亮跟随选中下标");

    // ↑：回到第一个候选（循环）
    press_key(&app, Key::UpArrow);
    assert_eq!(controller.active_suggestion_index(), 0, "↑ 应回到第一个候选");

    // 方向键不应被当成文本输入
    assert_eq!(controller.input_text(), "Get-Pro", "方向键不应修改输入框文本");
}

/// P1-4：命令模式下候选弹层可见时在输入框按 Enter——同一次回车按选中候选
/// 补全到输入框后经闸门执行（保留已输入参数），而不是把输入框整段换成
/// 候选文本后停下来等第二次回车。
#[tokio::test]
async fn ui_enter_with_suggestions_completes_and_executes() {
    use win_ps_ui::{OutputPhase, SuggestionItem};

    let mock_source = common::MockSuggestSource::new(vec![SuggestionItem {
        text: "Write-Output".into(),
        description: "输出文本到控制台".into(),
        detail: "-InputObject <Object>".into(),
    }]);
    let (controller, _mock) = common::make_controller_with_suggest(vec![], mock_source);
    let app = build(&controller);

    controller.set_mode(InputMode::Command);
    // 输入命令名（不完整）+ 参数：弹层可见并选中候选 Write-Output
    controller.input_changed("Write-Out '界面参数保留'");
    common::wait_suggestions(&controller).await;
    win_ps_ui::app::refresh(&app, &controller);
    assert!(app.get_suggestions_visible(), "候选弹出层应可见");

    // 输入框里按 Enter：一次回车完成「补全 + 执行」
    press_key(&app, Key::Return);
    common::wait_phase(&controller, |p| matches!(p, OutputPhase::Succeeded)).await;
    let tab = controller.active_tab().unwrap();
    assert!(
        tab.output_lines
            .iter()
            .any(|line| line.contains("界面参数保留")),
        "回车应补全命令名并保留参数执行：{:?}",
        tab.output_lines
    );
    assert!(
        controller.active_suggestions().is_empty(),
        "回车执行后候选弹层收起"
    );
    assert_eq!(controller.input_text(), "", "提交后输入框清空");
}

/// P1-8：卡片「执行」按钮按卡片 id（控制器全局自增）回传，不是列表下标。
///
/// 注：Slint 无头测试后端里卡片列表（ListView）的视口只有 50px 高，卡片里的
/// 「执行」按钮被裁剪、不在元素树中，无法用点击驱动；这里在绑定层断言界面模型
/// 带的是卡片 id（第二标签首张卡片 id 1、列表下标 0），并以模型里的 id 走绑定
/// 层回调触发执行（等价于 .slint 里 `execute-card(card.id)` 的回传值）。
#[tokio::test]
async fn ui_card_execute_button_passes_card_id() {
    use slint::Model;
    use win_ps_ui::{CardStatus, OutputPhase};

    let (controller, _mock) = common::make_controller(vec![
        Ok(vec![common::GOOD_JSON.to_string()]),
        Ok(vec![common::GOOD_JSON.to_string()]),
    ]);
    let app = build(&controller);

    // 标签 A 生成一张卡片（id 0）
    controller.submit_ai_request("查一下 80 端口被谁占用");
    common::wait_cards(&controller).await;
    assert_eq!(controller.tab(0).unwrap().cards[0].id, 0);

    // 新建标签 B 并生成一张卡片（id 1，在 B 的卡片列表里下标是 0）
    controller.new_tab();
    controller.submit_ai_request("查一下 80 端口被谁占用");
    common::wait_cards(&controller).await;
    let tab_b = controller.active_tab().unwrap();
    assert_eq!(tab_b.cards[0].id, 1, "第二标签的首张卡片 id 为 1（列表下标 0）");
    win_ps_ui::app::refresh(&app, &controller);

    // 界面模型里的卡片带卡片 id（不是列表下标）
    let rendered = app.get_cards().row_data(0).expect("标签 B 有一张卡片");
    assert_eq!(rendered.id, 1, "界面模型里的卡片 id 是全局卡片 id（列表下标是 0）");

    // 按界面模型里的 id 回传执行：执行的是标签 B 的卡片（旧的按下标 0 回传会找不到卡片）
    app.invoke_execute_card(rendered.id);
    common::wait_phase(&controller, |p| matches!(p, OutputPhase::Succeeded)).await;
    let tab_b = controller.active_tab().unwrap();
    assert_eq!(tab_b.cards[0].status, CardStatus::Succeeded, "B 的卡片应被执行");
    assert_eq!(
        controller.tab(0).unwrap().cards[0].status,
        CardStatus::Ready,
        "标签 A 的卡片不受影响"
    );
}

/// P1-9：命令完成后输出区只渲染一份——完成后结构化输出解析成表格化渲染行
/// （output-rows），原始输出行（output-lines）不再重复渲染同一份内容。
#[tokio::test]
async fn ui_finished_output_is_rendered_once() {
    use slint::Model;
    use win_ps_core::history::CommandSource;
    use win_ps_ui::OutputPhase;

    let (controller, _mock) = common::make_controller(vec![]);
    let app = build(&controller);
    controller.execute_command(
        "Write-Output 'Name      Id'; Write-Output '--------  --'; Write-Output 'notepad   123'; Write-Output '附言文本'",
        CommandSource::User,
        true,
        None,
    );
    common::wait_phase(&controller, |p| matches!(p, OutputPhase::Succeeded)).await;
    win_ps_ui::app::refresh(&app, &controller);

    // 两个模型都在（表格化渲染行 + 原始输出行），由界面决定只渲染一份
    assert!(app.get_output_rows().row_count() > 0, "完成后应有表格化渲染行");
    assert!(app.get_output_lines().row_count() > 0, "原始输出行仍保留（诊断/测试用）");

    // 界面文本里「附言文本」只出现一次（旧实现两段循环都渲染，会出现两遍）
    let texts: Vec<_> = ElementHandle::find_by_element_type_name(&app, "Text").collect();
    let rendered_count = texts
        .iter()
        .filter(|h| h.accessible_label().is_some_and(|label| label == "附言文本"))
        .count();
    assert_eq!(
        rendered_count, 1,
        "完成后输出区只渲染一份（不重复渲染原始输出行）"
    );
}

/// P1-10：诊断流式中断不是「AI 诊断不可用」——界面显示中断标题（不是不可用
/// 提示），保留已收内容，并提供「重试」入口；点重试后重新走诊断得到完整诊断。
#[tokio::test]
async fn ui_interrupted_diagnosis_shows_retry_entry() {
    use win_ps_core::ai::AiError;
    use win_ps_core::history::CommandSource;
    use win_ps_ui::app::DiagnosisKind;

    let (controller, _mock) = common::make_controller(vec![
        Err(AiError::StreamInterrupted {
            partial: "命令以退出码 7 结束，可能是".into(),
            message: "诊断流式中断".into(),
        }),
        Ok(vec![common::GOOD_DIAGNOSE_JSON.to_string()]),
    ]);
    let app = build(&controller);
    controller.execute_command("exit 7", CommandSource::User, true, None);
    let diagnosis = common::wait_diagnosis(&controller).await;
    assert!(diagnosis.interrupted);
    win_ps_ui::app::refresh(&app, &controller);

    // 界面诊断种类是「流式中断」，不是「AI 诊断不可用」
    assert_eq!(
        app.get_diagnosis_kind(),
        DiagnosisKind::Interrupted,
        "诊断流式中断不应呈现为 AI 诊断不可用"
    );
    assert!(
        app.get_diagnosis_suggestion().contains("命令以退出码 7 结束，可能是"),
        "应保留已收的部分内容：{:?}",
        app.get_diagnosis_suggestion()
    );

    // 中断时诊断区有「重试」入口（元素在界面树里可见）
    let retry = ElementHandle::find_by_element_id(&app, "AppWindow::diagnosis-retry-button")
        .next()
        .expect("诊断流式中断应有「重试」入口");
    assert!(
        retry.accessible_label().is_some_and(|label| label == "重试"),
        "重试入口应是「重试」按钮"
    );
    retry.mock_single_click(PointerEventButton::Left);

    // 重试后得到完整诊断：不再是中断，界面显示正常诊断（重试入口收起）
    common::wait_for(std::time::Duration::from_secs(30), || {
        controller
            .active_tab()
            .and_then(|t| t.diagnosis)
            .map(|d| !d.interrupted)
            .unwrap_or(false)
    })
    .await;
    win_ps_ui::app::refresh(&app, &controller);
    assert_eq!(app.get_diagnosis_kind(), DiagnosisKind::Normal);
    assert!(
        ElementHandle::find_by_element_id(&app, "AppWindow::diagnosis-retry-button")
            .next()
            .is_none(),
        "重试成功后重试入口应收起"
    );
}

/// P3：S11 诊断区「AI 诊断不可用（可在设置中检查 API 配置）」旁有可点击的
/// 「去设置」入口，点它进入设置页；其他诊断类型不显示该入口。
#[tokio::test]
async fn ui_unavailable_diagnosis_has_settings_entry() {
    use win_ps_core::ai::{AiError, RequestFailureKind};
    use win_ps_core::history::CommandSource;
    use win_ps_ui::app::DiagnosisKind;

    let (controller, _mock) = common::make_controller(vec![Err(AiError::RequestFailed {
        kind: RequestFailureKind::Auth,
        message: "认证失败".into(),
    })]);
    let app = build(&controller);
    controller.execute_command("exit 7", CommandSource::User, true, None);
    let diagnosis = common::wait_diagnosis(&controller).await;
    assert!(diagnosis.unavailable);
    win_ps_ui::app::refresh(&app, &controller);
    assert_eq!(
        app.get_diagnosis_kind(),
        DiagnosisKind::Unavailable,
        "诊断应呈现为 AI 诊断不可用"
    );

    // AI 诊断不可用：诊断区有可点击的「去设置」入口
    let entry = ElementHandle::find_by_element_id(&app, "AppWindow::diagnosis-settings-button")
        .next()
        .expect("AI 诊断不可用时应有「去设置」入口");
    assert_eq!(entry.accessible_label().as_deref(), Some("去设置"));
    entry.mock_single_click(PointerEventButton::Left);
    win_ps_ui::app::refresh(&app, &controller);
    assert!(controller.settings_view().visible, "点「去设置」应进入设置页");
    assert!(app.get_settings_visible(), "设置页可见");
}

/// P3：本地模式提示（未配置 key）：用未配置文案（默认没配 key 时的说明）。
///（无事件循环测试后端每线程只能初始化一次，所以与回落用例拆成两个测试。）
#[tokio::test]
async fn ui_local_mode_hint_for_unconfigured() {
    use win_ps_ui::setup::LOCAL_MODE_HINT;

    let fx = common::make_setup_controller(vec![], true);
    let controller = &fx.controller;
    let app = build(controller);
    win_ps_ui::app::refresh(&app, controller);
    assert!(controller.local_mode(), "未配置 key → 本地模式");
    assert_eq!(controller.local_mode_hint(), LOCAL_MODE_HINT);
    assert_eq!(app.get_local_mode_hint(), LOCAL_MODE_HINT);
}

/// P3：本地模式提示（已配置 key 但请求失败回落）：用回落文案（不再说
/// 「去设置里配置后即可启用 AI」）。
#[tokio::test]
async fn ui_local_mode_hint_for_fallback() {
    use win_ps_core::ai::{AiError, RequestFailureKind};
    use win_ps_ui::setup::LOCAL_FALLBACK_HINT;

    let (controller, _mock) = common::make_controller(vec![Err(AiError::RequestFailed {
        kind: RequestFailureKind::Auth,
        message: "认证失败".into(),
    })]);
    let app = build(&controller);
    controller.submit_ai_request("查一下端口占用");
    common::wait_for(std::time::Duration::from_secs(10), || controller.local_mode()).await;
    assert_eq!(
        controller.local_mode_hint(),
        LOCAL_FALLBACK_HINT,
        "已配置但回落 → 回落文案"
    );
    win_ps_ui::app::refresh(&app, &controller);
    assert_eq!(app.get_local_mode_hint(), LOCAL_FALLBACK_HINT);
}
