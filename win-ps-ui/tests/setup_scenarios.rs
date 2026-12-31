//! ui-setup 场景测试（S1–S4）：首次启动引导、AI 配置与连通测试、本地模式
//! 提示与配置入口、清空历史二次确认。
//!
//! 控制器是纯 Rust 状态机（与生产绑定层共享同一状态）；界面接线用 Slint
//! 无头测试后端驱动真实主窗口（`win_ps_ui::app::build`）。

mod common;

use common::{build_app, click_id, make_setup_controller};
use slint::Model;
use win_ps_core::settings::SettingsStore;
use win_ps_ui::{ConnectionTest, Controller, OnboardingStep, OutputPhase};

/// S1：首次启动展示引导遮罩（产品一句话说明、「配置 AI」与「先不配置，
/// 直接使用」两个入口）；选「先不配置，直接使用」→ 进入主界面且状态为本地
/// 模式；完成标记落盘，再次启动不再出现引导。
#[tokio::test]
async fn s1_onboarding_skip_enters_local_mode() {
    let fx = make_setup_controller(vec![], false);
    let controller = &fx.controller;
    let app = build_app(controller);

    // 首次启动：引导遮罩可见，产品说明与两个入口可达
    let onboarding = controller.onboarding();
    assert!(onboarding.visible, "首次启动应显示引导遮罩");
    assert_eq!(onboarding.step, OnboardingStep::Welcome);
    win_ps_ui::app::refresh(&app, controller);
    assert!(app.get_onboarding_visible(), "引导遮罩可见");
    assert_eq!(
        app.get_product_tagline(),
        win_ps_ui::setup::PRODUCT_TAGLINE,
        "应露出产品一句话说明"
    );
    let configure =
        i_slint_backend_testing::ElementHandle::find_by_element_id(
            &app,
            "AppWindow::onboarding-configure-button",
        )
        .next()
        .expect("应有「配置 AI」入口");
    assert_eq!(configure.accessible_label().as_deref(), Some("配置 AI"));
    // 引导跳过说明来自文案常量（绑定层绑定，不在 Slint 里硬编码）
    assert_eq!(
        app.get_onboarding_skip_hint(),
        win_ps_ui::setup::ONBOARDING_SKIP_HINT
    );
    let skip_hint = i_slint_backend_testing::ElementHandle::find_by_element_id(
        &app,
        "AppWindow::onboarding-skip-hint",
    )
    .next()
    .expect("应有引导跳过说明");
    assert_eq!(
        skip_hint.accessible_label().as_deref(),
        Some(win_ps_ui::setup::ONBOARDING_SKIP_HINT)
    );
    let skip = i_slint_backend_testing::ElementHandle::find_by_element_id(
        &app,
        "AppWindow::onboarding-skip-button",
    )
    .next()
    .expect("应有「先不配置，直接使用」入口");
    assert_eq!(
        skip.accessible_label().as_deref(),
        Some("先不配置，直接使用")
    );

    // 点「先不配置，直接使用」→ 进入主界面且状态为本地模式
    click_id(&app, "AppWindow::onboarding-skip-button");
    assert!(
        !controller.onboarding().visible,
        "跳过引导后遮罩收起进入主界面"
    );
    assert!(controller.local_mode(), "未配置 key → 状态为本地模式");
    win_ps_ui::app::refresh(&app, controller);
    assert!(!app.get_onboarding_visible(), "界面引导遮罩已收起");

    // 「已完成引导」标记写入设置存储（与设置同存储）
    let settings = SettingsStore::open(&fx.settings_path)
        .load()
        .expect("读设置");
    assert!(settings.onboarded, "跳过应写「已完成引导」标记");

    // 再次启动：不再出现引导；状态仍是本地模式
    let fx2 = fx.reopen(vec![]);
    assert!(
        !fx2.controller.onboarding().visible,
        "再次启动不再出现引导"
    );
    assert!(fx2.controller.local_mode(), "再次启动仍是本地模式");
}

/// 引导「配置 AI」入口：进入配置步骤（provider 预设、key 掩码输入、可选
/// 模型名与代理地址）；填好 key 保存并进入 → 写完成标记、不再出现引导。
#[tokio::test]
async fn onboarding_configure_step_saves_and_enters() {
    let fx = make_setup_controller(vec![], false);
    let controller = &fx.controller;
    let app = build_app(controller);

    // 点「配置 AI」→ 进入配置步骤，露出 provider 预设与 key 输入框
    click_id(&app, "AppWindow::onboarding-configure-button");
    win_ps_ui::app::refresh(&app, controller);
    assert_eq!(controller.onboarding().step, OnboardingStep::Configure);
    assert!(
        i_slint_backend_testing::ElementHandle::find_by_element_id(
            &app,
            "AiConfigPanel::key-input"
        )
        .next()
        .is_some(),
        "配置步骤应露出 key 输入框"
    );
    let providers = app.get_providers();
    let labels: Vec<String> = (0..providers.row_count())
        .filter_map(|i| providers.row_data(i).map(|p| p.label.to_string()))
        .collect();
    assert!(labels.iter().any(|l| l == "DeepSeek"), "provider 预设：{labels:?}");
    assert!(labels.iter().any(|l| l == "Claude"), "provider 预设：{labels:?}");

    // 选择 provider、填入 key（经控制器表单输入），点「保存并进入」
    controller.settings_select_provider("deepseek");
    controller.settings_key_changed("sk-onboarding-key");
    win_ps_ui::app::refresh(&app, controller);
    assert_eq!(app.get_selected_provider(), "deepseek");
    click_id(&app, "AiConfigPanel::primary-button");

    assert!(!controller.onboarding().visible, "保存并进入后不再显示引导");
    let settings = SettingsStore::open(&fx.settings_path).load().unwrap();
    assert_eq!(settings.provider.as_deref(), Some("deepseek"));
    assert!(settings.onboarded, "已写完成标记");
    // key 加密保存（文件不含明文），且网关已按新配置生效（本地模式标注消失）
    let raw = std::fs::read(&fx.key_path).expect("key 文件");
    assert!(
        !raw.windows(b"sk-onboarding-key".len()).any(|w| w == b"sk-onboarding-key"),
        "key 文件不得含明文"
    );
    assert!(!controller.local_mode(), "配置了 provider 与 key → AI 可用");
}

/// S2（设置页 AI 配置表单与加密保存）：主界面「设置」入口始终可达，点击进入
/// 设置页；选 provider、填模型名与代理、填 key 保存 → 设置文件写入非 key 设置，
/// key 经 DPAPI 加密保存（文件不含明文），输入框清空、设置页只显示脱敏状态
/// 「已配置」；保存后网关即时重建，主界面 AI 功能可用（生成 AI 卡片而不是
/// 回落本地模式）。
#[tokio::test]
async fn s2_settings_form_saves_provider_model_proxy_and_encrypts_key() {
    let fx = make_setup_controller(vec![Ok(vec![common::GOOD_JSON.to_string()])], true);
    let controller = &fx.controller;
    let app = build_app(controller);

    // 主界面「设置」入口：点击进入设置页（全屏状态）
    click_id(&app, "AppWindow::settings-entry-button");
    win_ps_ui::app::refresh(&app, controller);
    assert!(controller.settings_view().visible, "点设置入口应打开设置页");
    assert!(app.get_settings_visible(), "设置页可见");
    assert!(
        i_slint_backend_testing::ElementHandle::find_by_element_id(
            &app,
            "AiConfigPanel::key-input"
        )
        .next()
        .is_some(),
        "设置页应露出 key 输入框"
    );

    // 选 provider（Claude）、填模型名、代理与 key（经界面回调接线）
    app.invoke_settings_select_provider("claude".into());
    app.invoke_settings_model_edited("claude-test-model".into());
    app.invoke_settings_proxy_edited("http://127.0.0.1:7890".into());
    app.invoke_settings_key_edited("sk-settings-secret-key".into());
    win_ps_ui::app::refresh(&app, controller);
    assert_eq!(app.get_selected_provider(), "claude", "选中的 provider 写回界面");
    assert_eq!(app.get_selected_provider_label(), "Claude", "显示选中服务商名");
    assert_eq!(app.get_key_status(), "未配置", "保存前尚未配置 key");

    // 点「保存」：非 key 设置写设置文件，key 加密保存
    click_id(&app, "AiConfigPanel::primary-button");
    win_ps_ui::app::refresh(&app, controller);
    let settings = SettingsStore::open(&fx.settings_path).load().unwrap();
    assert_eq!(settings.provider.as_deref(), Some("claude"));
    assert_eq!(settings.model.as_deref(), Some("claude-test-model"));
    assert_eq!(settings.proxy.as_deref(), Some("http://127.0.0.1:7890"));
    // key 经 DPAPI 加密保存：文件不含明文，可读回同 provider 的 key
    let raw = std::fs::read(&fx.key_path).expect("key 文件");
    assert!(
        !raw.windows("sk-settings-secret-key".len())
            .any(|w| w == b"sk-settings-secret-key"),
        "key 文件不得含明文"
    );
    let stored = win_ps_core::ApiKeyStore::open(&fx.key_path)
        .load()
        .unwrap()
        .expect("应能读回加密保存的 key");
    assert_eq!(stored.provider, "claude");
    assert_eq!(stored.key, "sk-settings-secret-key");

    // 保存后：key 输入框清空（界面不保留副本），设置页只显示脱敏状态「已配置」
    assert_eq!(app.get_key_input(), "", "保存后 key 输入框应清空");
    assert_eq!(app.get_key_status(), "已配置", "设置页只显示脱敏状态");
    assert_eq!(app.get_settings_feedback(), "已保存");
    let texts: Vec<String> = i_slint_backend_testing::ElementHandle::find_by_element_type_name(
        &app,
        "Text",
    )
    .filter_map(|h| h.accessible_label())
    .map(|l| l.to_string())
    .collect();
    assert!(
        !texts.iter().any(|t| t.contains("sk-settings-secret-key")),
        "设置页任何文本都不得展示 key 明文：{texts:?}"
    );

    // 保存后即时生效：主界面 AI 可用（本地模式标注收起）
    assert!(!controller.local_mode(), "配置了 provider 与 key → AI 可用");
    click_id(&app, "AppWindow::close-settings-button");
    win_ps_ui::app::refresh(&app, controller);
    assert!(!app.get_settings_visible(), "返回主界面后设置页收起");
    controller.submit_ai_request("查一下 80 端口被谁占用");
    let cards = common::wait_cards(controller).await;
    assert!(
        !cards[0].local_mode,
        "保存后 AI 功能可用：生成 AI 卡片而不是回落本地模式"
    );
}

/// 等待连通测试得出结果（不是 Idle/Testing）；返回最终结果。
async fn wait_connection(controller: &Controller) -> ConnectionTest {
    let mut state = ConnectionTest::Idle;
    common::wait_for(std::time::Duration::from_secs(10), || {
        state = controller.settings_view().connection;
        !matches!(&state, ConnectionTest::Idle | ConnectionTest::Testing)
    })
    .await;
    state
}

/// S2：在设置页选择 provider、填入有效 key 并点「测试连接」→ 显示「✓ 测试通过」；
/// 保存后主界面 AI 功能可用（生成 AI 卡片而不是回落本地模式），key 在设置页
/// 只显示脱敏状态「已配置」。
#[tokio::test]
async fn s2_settings_test_connection_passes_then_save_enables_ai() {
    let fx = make_setup_controller(
        vec![
            Ok(vec!["pong".to_string()]),
            Ok(vec![common::GOOD_JSON.to_string()]),
        ],
        true,
    );
    let controller = &fx.controller;
    let app = build_app(controller);

    // 进入设置页，选 provider、填入有效 key
    click_id(&app, "AppWindow::settings-entry-button");
    win_ps_ui::app::refresh(&app, controller);
    app.invoke_settings_select_provider("deepseek".into());
    app.invoke_settings_key_edited("sk-valid-key".into());
    win_ps_ui::app::refresh(&app, controller);
    assert_eq!(app.get_selected_provider(), "deepseek");

    // 点「测试连接」→ 显示测试通过（✓）
    click_id(&app, "AiConfigPanel::test-connection-button");
    let state = wait_connection(controller).await;
    assert_eq!(state, ConnectionTest::Passed, "有效 key → 测试通过");
    win_ps_ui::app::refresh(&app, controller);
    assert!(
        app.get_connection_summary().contains("测试通过"),
        "界面显示测试通过：{:?}",
        app.get_connection_summary()
    );
    assert!(app.get_connection_summary().contains('✓'), "测试通过显示 ✓");
    assert!(app.get_connection_passed(), "通过配色状态");
    let summary_label = i_slint_backend_testing::ElementHandle::find_by_element_id(
        &app,
        "AiConfigPanel::connection-summary-label",
    )
    .next()
    .expect("应有连通测试结果文本");
    assert_eq!(
        summary_label.accessible_label().as_deref(),
        Some("✓ 测试通过")
    );
    assert_eq!(fx.mock.call_count(), 1, "测试连接调核心最小对话请求一次");

    // 保存：key 经核心加密保存，设置页只显示脱敏状态
    click_id(&app, "AiConfigPanel::primary-button");
    win_ps_ui::app::refresh(&app, controller);
    assert_eq!(app.get_key_input(), "", "保存后 key 输入框清空");
    assert_eq!(app.get_key_status(), "已配置", "只显示脱敏状态");
    assert!(!controller.local_mode(), "保存后主界面 AI 功能可用");

    // 返回主界面：AI 生成走 AI 卡片（不回落本地模式）
    click_id(&app, "AppWindow::close-settings-button");
    win_ps_ui::app::refresh(&app, controller);
    controller.submit_ai_request("查一下 80 端口被谁占用");
    let cards = common::wait_cards(controller).await;
    assert!(!cards[0].local_mode, "保存后主界面 AI 功能可用");
}

/// S2（失败分支）：连通测试失败时显示失败原因（key 无效 / 代理不通 /
/// 网络不通）与对应指引，指引含实际请求地址便于自查；表单改动后旧结果作废；
/// 测试失败不阻塞保存。
#[tokio::test]
async fn s2_connection_failure_shows_reason_and_guidance() {
    use win_ps_core::{AiError, RequestFailureKind};
    let failure = |kind| {
        Err::<Vec<String>, AiError>(AiError::RequestFailed {
            kind,
            message: "HTTP 401".into(),
        })
    };
    let fx = make_setup_controller(
        vec![
            failure(RequestFailureKind::Auth),
            failure(RequestFailureKind::Network),
            failure(RequestFailureKind::Network),
        ],
        true,
    );
    let controller = &fx.controller;
    let app = build_app(controller);
    controller.open_settings();
    controller.settings_select_provider("deepseek");
    controller.settings_key_changed("sk-invalid-key");
    win_ps_ui::app::refresh(&app, controller);

    // 认证失败 → key 无效 + 指引（带实际请求地址）
    click_id(&app, "AiConfigPanel::test-connection-button");
    let state = wait_connection(controller).await;
    match &state {
        ConnectionTest::Failed { kind, .. } => assert_eq!(kind.label(), "key 无效"),
        other => panic!("认证失败应映射为 key 无效，实际：{other:?}"),
    }
    win_ps_ui::app::refresh(&app, controller);
    assert_eq!(app.get_connection_summary(), "测试失败：key 无效");
    assert!(!app.get_connection_passed());
    let detail = app.get_connection_detail();
    assert!(detail.contains("请检查 API key"), "key 无效指引：{detail}");
    assert!(
        detail.contains("请求地址：https://api.deepseek.com/v1"),
        "指引带实际请求地址：{detail}"
    );

    // 表单改动：旧测试结果作废（回到 Idle）
    app.invoke_settings_proxy_edited("http://127.0.0.1:7890".into());
    win_ps_ui::app::refresh(&app, controller);
    assert_eq!(
        controller.settings_view().connection,
        ConnectionTest::Idle,
        "改表单后旧结果作废"
    );
    assert_eq!(app.get_connection_detail(), "");

    // 填了代理但网络失败 → 代理不通
    click_id(&app, "AiConfigPanel::test-connection-button");
    let state = wait_connection(controller).await;
    match &state {
        ConnectionTest::Failed { kind, .. } => assert_eq!(kind.label(), "代理不通"),
        other => panic!("填了代理的网络失败应为代理不通，实际：{other:?}"),
    }
    win_ps_ui::app::refresh(&app, controller);
    assert!(app.get_connection_summary().contains("代理不通"));
    let detail = app.get_connection_detail();
    assert!(detail.contains("请检查代理地址"), "代理不通指引：{detail}");

    // 清空代理（直连）后的网络失败 → 网络不通
    app.invoke_settings_proxy_edited("".into());
    click_id(&app, "AiConfigPanel::test-connection-button");
    let state = wait_connection(controller).await;
    match &state {
        ConnectionTest::Failed { kind, .. } => assert_eq!(kind.label(), "网络不通"),
        other => panic!("直连网络失败应为网络不通，实际：{other:?}"),
    }
    win_ps_ui::app::refresh(&app, controller);
    assert!(app.get_connection_summary().contains("网络不通"));
    let detail = app.get_connection_detail();
    assert!(detail.contains("请检查网络连接"), "网络不通指引：{detail}");

    // 测试失败不阻塞保存
    click_id(&app, "AiConfigPanel::primary-button");
    win_ps_ui::app::refresh(&app, controller);
    assert_eq!(app.get_settings_feedback(), "已保存", "测试失败不阻塞保存");
    let settings = SettingsStore::open(&fx.settings_path).load().unwrap();
    assert_eq!(settings.provider.as_deref(), Some("deepseek"));
}

/// S2（保存失败分支）：保存设置时先按候选配置装配网关，装配失败（如代理地址
/// 非法）时什么都不落盘：设置文件与 key 存储保持原样、key 状态未变、网关未
/// 替换（不会报「保存失败」却已写入）；改对后再保存成功并即时生效。
#[tokio::test]
async fn s2_settings_save_failure_persists_nothing_and_retry_succeeds() {
    let (controller, settings_path, key_path) =
        common::make_setup_controller_with_core_builder(true);
    let app = build_app(&controller);
    controller.open_settings();
    controller.settings_select_provider("deepseek");
    controller.settings_key_changed("sk-save-fail-key");
    controller.settings_proxy_changed("http://127.0.0.1:99999");
    win_ps_ui::app::refresh(&app, &controller);
    assert_eq!(app.get_key_status(), "未配置", "保存前 key 尚未配置");

    // 点「保存」：网关装配失败（代理地址非法）
    click_id(&app, "AiConfigPanel::primary-button");
    win_ps_ui::app::refresh(&app, &controller);
    let feedback = app.get_settings_feedback();
    assert!(
        feedback.starts_with("保存失败：AI 网关装配失败："),
        "反馈应为保存失败与装配失败原因：{feedback}"
    );
    // 什么都没落盘：设置文件仍只有「已完成引导」标记，key 文件不存在
    let settings = SettingsStore::open(&settings_path).load().unwrap();
    assert_eq!(settings.provider, None, "装配失败不得写入 provider");
    assert_eq!(settings.model, None, "装配失败不得写入模型名");
    assert_eq!(settings.proxy, None, "装配失败不得写入代理地址");
    assert!(settings.onboarded, "已有引导标记保持不变");
    assert!(!key_path.exists(), "装配失败不得写入 key 文件");
    // 界面状态：key 状态未变、网关未替换（仍是本地模式）；未落盘的输入保留供改后重试
    assert_eq!(app.get_key_status(), "未配置");
    assert_eq!(
        app.get_key_input(),
        "sk-save-fail-key",
        "未落盘的输入保留供改后重试"
    );
    assert!(controller.local_mode(), "网关未替换，仍是本地模式");

    // 改对代理地址后再保存：落盘成功并即时生效
    app.invoke_settings_proxy_edited("".into());
    click_id(&app, "AiConfigPanel::primary-button");
    win_ps_ui::app::refresh(&app, &controller);
    assert_eq!(app.get_settings_feedback(), "已保存");
    let settings = SettingsStore::open(&settings_path).load().unwrap();
    assert_eq!(settings.provider.as_deref(), Some("deepseek"));
    assert_eq!(settings.proxy, None);
    let stored = win_ps_core::ApiKeyStore::open(&key_path)
        .load()
        .unwrap()
        .expect("key 已加密保存");
    assert_eq!(stored.provider, "deepseek");
    assert_eq!(stored.key, "sk-save-fail-key");
    assert_eq!(app.get_key_input(), "", "保存成功后 key 输入框清空");
    assert_eq!(app.get_key_status(), "已配置");
    assert!(!controller.local_mode(), "保存成功后即时生效");
}

/// S2（引导配置页保存失败分支）：引导配置页点「保存并进入」时若网关装配失败
/// （如代理地址非法），「已完成引导」标记不得落盘、设置与 key 不写入、引导页
/// 保持可见并显示保存失败；改对后再次点「保存并进入」成功进入主界面。
#[tokio::test]
async fn s2_onboarding_finish_failure_keeps_onboarding_visible_and_nothing_persisted() {
    let (controller, settings_path, key_path) =
        common::make_setup_controller_with_core_builder(false);
    let app = build_app(&controller);
    assert!(controller.onboarding().visible, "首次启动显示引导");

    // 进入配置步骤，填 provider、key 与非法代理地址
    controller.onboarding_configure();
    controller.settings_select_provider("deepseek");
    controller.settings_key_changed("sk-onboard-fail-key");
    controller.settings_proxy_changed("http://127.0.0.1:99999");
    win_ps_ui::app::refresh(&app, &controller);
    assert_eq!(controller.onboarding().step, OnboardingStep::Configure);

    // 点「保存并进入」：网关装配失败
    click_id(&app, "AiConfigPanel::primary-button");
    win_ps_ui::app::refresh(&app, &controller);
    assert!(controller.onboarding().visible, "保存失败仍停在引导页");
    assert_eq!(controller.onboarding().step, OnboardingStep::Configure);
    let feedback = app.get_settings_feedback();
    assert!(
        feedback.starts_with("保存失败：AI 网关装配失败："),
        "引导页显示保存失败：{feedback}"
    );
    // 什么都没落盘：onboarded 未写（设置文件未创建），key 文件未创建
    assert!(!settings_path.exists(), "装配失败不得写设置文件（含引导标记）");
    assert!(!key_path.exists(), "装配失败不得写 key 文件");
    assert_eq!(
        controller.settings_view().form.key_input,
        "sk-onboard-fail-key",
        "未落盘的输入保留供改后重试"
    );
    assert!(controller.local_mode(), "网关未替换，仍是本地模式");

    // 改对代理后再次点「保存并进入」：写完成标记、加密保存 key、进入主界面
    controller.settings_proxy_changed("");
    click_id(&app, "AiConfigPanel::primary-button");
    win_ps_ui::app::refresh(&app, &controller);
    assert!(!controller.onboarding().visible, "保存成功进入主界面");
    let settings = SettingsStore::open(&settings_path).load().unwrap();
    assert!(settings.onboarded, "已写完成标记");
    assert_eq!(settings.provider.as_deref(), Some("deepseek"));
    let stored = win_ps_core::ApiKeyStore::open(&key_path)
        .load()
        .unwrap()
        .expect("key 已加密保存");
    assert_eq!(stored.key, "sk-onboard-fail-key");
    assert_eq!(
        controller.settings_view().form.key_input,
        "",
        "保存后输入框清空"
    );
    assert_eq!(app.get_settings_feedback(), "", "成功后清掉引导页失败反馈");
    assert!(!controller.local_mode(), "配置成功 → AI 可用");
}

/// 失败类别映射（design：key 无效 / 网络不通 / 代理不通）与各类错误的指引。
#[test]
fn connection_failure_maps_error_kinds_to_guidance() {
    use win_ps_core::{AiError, RequestFailureKind};
    use win_ps_ui::setup::connection_failure;
    use win_ps_ui::ConnectionFailureKind;
    let failed = |kind| AiError::RequestFailed {
        kind,
        message: "x".into(),
    };
    assert_eq!(
        connection_failure(&failed(RequestFailureKind::Auth), false),
        ConnectionFailureKind::KeyInvalid
    );
    assert_eq!(ConnectionFailureKind::KeyInvalid.label(), "key 无效");
    assert_eq!(
        connection_failure(&failed(RequestFailureKind::Network), false),
        ConnectionFailureKind::Network
    );
    assert_eq!(ConnectionFailureKind::Network.label(), "网络不通");
    assert_eq!(
        connection_failure(&failed(RequestFailureKind::Network), true),
        ConnectionFailureKind::Proxy
    );
    assert_eq!(
        connection_failure(&failed(RequestFailureKind::Timeout), true),
        ConnectionFailureKind::Proxy
    );
    assert_eq!(ConnectionFailureKind::Proxy.label(), "代理不通");
    assert_eq!(
        connection_failure(&failed(RequestFailureKind::Quota), false),
        ConnectionFailureKind::Quota
    );
    assert_eq!(
        connection_failure(&failed(RequestFailureKind::Server), false),
        ConnectionFailureKind::Server
    );
    assert_eq!(
        connection_failure(&failed(RequestFailureKind::InvalidConfig), false),
        ConnectionFailureKind::InvalidConfig
    );
    assert_eq!(
        connection_failure(&failed(RequestFailureKind::NotConfigured), false),
        ConnectionFailureKind::NotConfigured
    );
    assert_eq!(
        connection_failure(
            &AiError::StreamInterrupted {
                partial: "a".into(),
                message: "x".into()
            },
            false
        ),
        ConnectionFailureKind::Interrupted
    );
    assert_eq!(
        connection_failure(&AiError::Parse("x".into()), false),
        ConnectionFailureKind::Response
    );
    for kind in [
        ConnectionFailureKind::KeyInvalid,
        ConnectionFailureKind::NotConfigured,
        ConnectionFailureKind::Network,
        ConnectionFailureKind::Proxy,
        ConnectionFailureKind::Quota,
        ConnectionFailureKind::Server,
        ConnectionFailureKind::InvalidConfig,
        ConnectionFailureKind::Interrupted,
        ConnectionFailureKind::Response,
    ] {
        assert!(!kind.guidance().is_empty(), "{kind:?} 应有指引");
    }
}

/// S3：未配置 key 时进入主界面 → 界面出现「本地模式」标注与可点击的配置
/// 入口；点配置入口进入设置页；配置并保存 key 后返回主界面，本地模式标注
/// 消失（配置入口联动）。
#[tokio::test]
async fn s3_local_mode_banner_and_config_entry_open_settings() {
    let fx = make_setup_controller(vec![], true);
    let controller = &fx.controller;
    let app = build_app(controller);
    win_ps_ui::app::refresh(&app, controller);

    // 未配置 key：主界面出现「本地模式」标注
    assert!(controller.local_mode(), "未配置 key → 本地模式");
    assert!(app.get_local_mode_visible(), "主界面应显示本地模式标注");
    let texts: Vec<String> =
        i_slint_backend_testing::ElementHandle::find_by_element_type_name(&app, "Text")
            .filter_map(|h| h.accessible_label())
            .map(|l| l.to_string())
            .collect();
    assert!(
        texts.iter().any(|t| t == win_ps_core::LOCAL_MODE_LABEL),
        "界面出现「本地模式」标注：{texts:?}"
    );

    // 可点击的配置入口：点它进入设置页
    let entry = i_slint_backend_testing::ElementHandle::find_by_element_id(
        &app,
        "AppWindow::local-mode-settings-button",
    )
    .next()
    .expect("应有可点击的配置入口");
    assert_eq!(entry.accessible_label().as_deref(), Some("去设置"));
    entry.mock_single_click(slint::platform::PointerEventButton::Left);
    win_ps_ui::app::refresh(&app, controller);
    assert!(controller.settings_view().visible, "点配置入口应进入设置页");
    assert!(app.get_settings_visible(), "设置页可见");

    // 配置并保存 key → 返回主界面：AI 可用，本地模式标注消失
    controller.settings_select_provider("deepseek");
    controller.settings_key_changed("sk-configured-key");
    controller.settings_save();
    controller.close_settings();
    win_ps_ui::app::refresh(&app, controller);
    assert!(!controller.local_mode(), "配置 key 后不再是本地模式");
    assert!(!app.get_local_mode_visible(), "返回主界面后本地模式标注消失");
}

/// S4：设置页「清空历史」二次确认——确认框写明只清命令历史、不可恢复；
/// 确认后全部标签会话都查不到原记录并给出反馈；取消时不发生任何删除。
#[tokio::test]
async fn s4_clear_history_requires_confirmation_and_clears_all_tabs() {
    use std::time::Duration;
    use win_ps_core::history::CommandSource;

    let fx = make_setup_controller(vec![], true);
    let controller = &fx.controller;
    let app = build_app(controller);

    // 两个标签会话各执行一条命令（历史库有多个会话的记录）
    controller.execute_command("Write-Output '历史一'", CommandSource::User, true, None);
    common::wait_phase(controller, |p| matches!(p, OutputPhase::Succeeded)).await;
    let session_a = controller.tab(0).unwrap().session_id.clone();
    controller.new_tab();
    controller.execute_command("Write-Output '历史二'", CommandSource::User, true, None);
    common::wait_phase(controller, |p| matches!(p, OutputPhase::Succeeded)).await;
    let session_b = controller.tab(1).unwrap().session_id.clone();
    assert_ne!(session_a, session_b, "两个标签会话独立");
    common::wait_for(Duration::from_secs(10), || {
        fx.history.recent(None, 50).map(|v| v.len() >= 2).unwrap_or(false)
    })
    .await;
    assert_eq!(fx.history.recent(None, 50).unwrap().len(), 2, "历史库有两个会话的记录");

    // 进入设置页，点「清空历史」→ 弹二次确认框（写明只清命令历史、不可恢复）
    controller.open_settings();
    win_ps_ui::app::refresh(&app, controller);
    click_id(&app, "AppWindow::clear-history-button");
    win_ps_ui::app::refresh(&app, controller);
    assert!(app.get_clear_history_confirm_visible(), "点清空历史应先弹确认框");
    assert_eq!(
        app.get_clear_history_confirm_title(),
        win_ps_ui::setup::CLEAR_HISTORY_CONFIRM_TITLE
    );
    let confirm_text = app.get_clear_history_confirm_text();
    assert!(
        confirm_text.contains("只清空命令历史"),
        "确认框写明只清命令历史：{confirm_text}"
    );
    assert!(
        confirm_text.contains("不可恢复"),
        "确认框写明不可恢复：{confirm_text}"
    );
    assert_eq!(
        fx.history.recent(None, 50).unwrap().len(),
        2,
        "确认前不发生任何删除"
    );

    // 取消：不发生任何删除
    click_id(&app, "AppWindow::clear-history-cancel-button");
    win_ps_ui::app::refresh(&app, controller);
    assert!(!app.get_clear_history_confirm_visible(), "取消后确认框关闭");
    assert_eq!(
        fx.history.recent(None, 50).unwrap().len(),
        2,
        "取消时不发生任何删除"
    );
    assert_eq!(fx.history.recent(Some(&session_a), 50).unwrap().len(), 1);
    assert_eq!(fx.history.recent(Some(&session_b), 50).unwrap().len(), 1);
    assert_eq!(
        app.get_settings_feedback(),
        win_ps_ui::setup::CLEAR_HISTORY_CANCELLED_FEEDBACK
    );

    // 再次点「清空历史」→ 点「确认」：全部标签会话都查不到原记录，并反馈结果
    click_id(&app, "AppWindow::clear-history-button");
    win_ps_ui::app::refresh(&app, controller);
    click_id(&app, "AppWindow::clear-history-confirm-button");
    win_ps_ui::app::refresh(&app, controller);
    assert!(!app.get_clear_history_confirm_visible(), "确认后确认框关闭");
    assert!(
        fx.history.recent(None, 50).unwrap().is_empty(),
        "全部会话范围都查不到原记录"
    );
    assert!(
        fx.history.recent(Some(&session_a), 50).unwrap().is_empty(),
        "标签 A 会话查不到原记录"
    );
    assert!(
        fx.history.recent(Some(&session_b), 50).unwrap().is_empty(),
        "标签 B 会话查不到原记录"
    );
    assert!(controller.tab(0).unwrap().history.is_empty(), "标签 A 历史侧栏清空");
    assert!(controller.tab(1).unwrap().history.is_empty(), "标签 B 历史侧栏清空");
    assert_eq!(
        app.get_settings_feedback(),
        win_ps_ui::setup::CLEAR_HISTORY_DONE_FEEDBACK
    );
}

/// 安全 P2（规范 docs/knowledge/architecture.md:7：key 不在界面层长期驻留或
/// 缓存）：在设置页输入 key 后不保存、点「返回主界面」→ 控制器表单与窗口属性
/// 都不再持有 key 明文（不落盘、不展示）。
#[tokio::test]
async fn settings_close_without_save_clears_key_input() {
    let fx = make_setup_controller(vec![], true);
    let controller = &fx.controller;
    let app = build_app(controller);

    // 打开设置页、输入 key（未保存）
    controller.open_settings();
    app.invoke_settings_key_edited("sk-unsaved-secret-key".into());
    win_ps_ui::app::refresh(&app, controller);
    assert_eq!(
        controller.settings_view().form.key_input,
        "sk-unsaved-secret-key",
        "输入中（待保存）的 key 在表单里"
    );
    assert_eq!(app.get_key_input(), "sk-unsaved-secret-key");

    // 不保存直接「返回主界面」：界面层不得再持有 key 明文
    click_id(&app, "AppWindow::close-settings-button");
    assert!(!controller.settings_view().visible, "返回主界面后设置页收起");
    assert_eq!(
        controller.settings_view().form.key_input,
        "",
        "关闭设置页后界面层不得保留 key 明文"
    );
    win_ps_ui::app::refresh(&app, controller);
    assert_eq!(app.get_key_input(), "", "窗口 key 输入属性也清空");
    assert!(!fx.key_path.exists(), "未保存不得写 key 文件");
}

/// 安全 P2：引导配置页输入 key 后点「先不配置，直接使用」→ 表单里的 key 明文
/// 清空（跳过引导也要把未保存的 key 从界面层清掉）。
#[tokio::test]
async fn onboarding_skip_clears_unsaved_key_input() {
    let fx = make_setup_controller(vec![], false);
    let controller = &fx.controller;
    let app = build_app(controller);

    click_id(&app, "AppWindow::onboarding-configure-button");
    win_ps_ui::app::refresh(&app, controller);
    controller.settings_key_changed("sk-onboarding-unsaved");
    win_ps_ui::app::refresh(&app, controller);
    assert_eq!(
        controller.settings_view().form.key_input,
        "sk-onboarding-unsaved"
    );

    controller.onboarding_skip();
    assert!(!controller.onboarding().visible, "跳过引导进入主界面");
    assert_eq!(
        controller.settings_view().form.key_input,
        "",
        "跳过引导后界面层不得保留 key 明文"
    );
    win_ps_ui::app::refresh(&app, controller);
    assert_eq!(app.get_key_input(), "", "窗口 key 输入属性也清空");
    assert!(!fx.key_path.exists(), "跳过引导不保存 key");
}

/// S2（design 决定的 provider 预设列表含「OpenAI 兼容（自定义 base URL）」）：
/// 预设可选、填自定义 base URL 与模型名后保存 → 设置文件读回 base_url；重新
/// 打开设置页回显 base URL；空串存 None（该预设没填 base URL 视为未配置）。
#[tokio::test]
async fn s2_openai_compatible_custom_base_url_saves_and_reads_back() {
    let fx = make_setup_controller(vec![], true);
    let controller = &fx.controller;
    let app = build_app(controller);
    win_ps_ui::app::refresh(&app, controller);

    // provider 预设列表含「OpenAI 兼容（自定义 base URL）」
    let providers = app.get_providers();
    let labels: Vec<String> = (0..providers.row_count())
        .filter_map(|i| providers.row_data(i).map(|p| p.label.to_string()))
        .collect();
    assert!(
        labels.iter().any(|l| l == "OpenAI 兼容（自定义 base URL）"),
        "provider 预设应含 OpenAI 兼容自定义：{labels:?}"
    );

    // 进入设置页，选「OpenAI 兼容（自定义 base URL）」，填 base URL、模型名与 key
    click_id(&app, "AppWindow::settings-entry-button");
    win_ps_ui::app::refresh(&app, controller);
    app.invoke_settings_select_provider("openai-compatible".into());
    app.invoke_settings_base_url_edited("https://my-proxy.example.com/v1".into());
    app.invoke_settings_model_edited("my-model".into());
    app.invoke_settings_key_edited("sk-custom-compatible-key".into());
    win_ps_ui::app::refresh(&app, controller);
    assert_eq!(
        app.get_base_url_input(),
        "https://my-proxy.example.com/v1",
        "Base URL 输入写回界面属性"
    );
    assert_eq!(app.get_selected_provider_label(), "OpenAI 兼容（自定义 base URL）");
    assert_eq!(app.get_key_status(), "未配置", "保存前尚未配置 key");

    // 点「保存」：base URL 写入设置文件，key 加密保存，界面不保留副本
    click_id(&app, "AiConfigPanel::primary-button");
    win_ps_ui::app::refresh(&app, controller);
    let settings = SettingsStore::open(&fx.settings_path).load().unwrap();
    assert_eq!(settings.provider.as_deref(), Some("openai-compatible"));
    assert_eq!(settings.model.as_deref(), Some("my-model"));
    assert_eq!(
        settings.base_url.as_deref(),
        Some("https://my-proxy.example.com/v1"),
        "自定义 base URL 写入设置文件"
    );
    assert_eq!(app.get_key_input(), "", "保存后 key 输入框清空");
    assert_eq!(
        app.get_key_status(),
        "已配置",
        "预设存在 + key 非空 + base URL 非空 → 已配置"
    );
    assert!(!controller.local_mode(), "保存后即时生效：AI 可用");

    // 重新打开设置页：回显已保存的 base URL
    controller.open_settings();
    assert_eq!(
        controller.settings_view().form.base_url,
        "https://my-proxy.example.com/v1",
        "重新打开设置页回显已保存的 base URL"
    );

    // 清空 base URL 再保存：空串存 None；自定义预设没填 base URL → 视为未配置
    controller.settings_base_url_changed("   ");
    controller.settings_save();
    let settings = SettingsStore::open(&fx.settings_path).load().unwrap();
    assert_eq!(settings.base_url, None, "空串存 None");
    assert_eq!(
        controller.settings_view().key_status,
        win_ps_ui::KeyStatus::NotConfigured,
        "自定义预设没填 base URL → 未配置"
    );
    assert!(controller.local_mode(), "没填 base URL → 本地模式");
}
