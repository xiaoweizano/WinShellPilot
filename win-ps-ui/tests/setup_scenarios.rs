//! ui-setup 场景测试（S1–S4）：首次启动引导、AI 配置与连通测试、本地模式
//! 提示与配置入口、清空历史二次确认。
//!
//! 控制器是纯 Rust 状态机（与生产绑定层共享同一状态）；界面接线用 Slint
//! 无头测试后端驱动真实主窗口（`win_ps_ui::app::build`）。

mod common;

use common::{build_app, click_id, make_setup_controller};
use slint::Model;
use win_ps_core::settings::SettingsStore;
use win_ps_ui::OnboardingStep;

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
            "AppWindow::onboarding-key-input"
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
    click_id(&app, "AppWindow::onboarding-finish-button");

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
            "AppWindow::settings-key-input"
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
    click_id(&app, "AppWindow::save-settings-button");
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
