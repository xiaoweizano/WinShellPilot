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
