//! 主程序入口：装配核心（shell 探测、历史库、AI 网关）与控制器（任务 1.2），
//! 把控制器状态桥接到 Slint 属性，进入事件循环。

use std::sync::Arc;

slint::include_modules!();

fn main() {
    let engine = match win_ps_core::CoreEngine::open_default() {
        Ok(engine) => engine,
        Err(e) => {
            eprintln!("启动失败：{e}");
            std::process::exit(1);
        }
    };
    let settings = win_ps_core::SettingsStore::open_default()
        .and_then(|store| store.load())
        .unwrap_or_default();
    let keystore = win_ps_core::ApiKeyStore::open_default().ok();
    let gateway = match keystore {
        Some(store) => win_ps_core::ai::gateway::AiGateway::from_settings(&settings, &store),
        None => Err(win_ps_core::CoreError::InvalidRequest("key 存储不可用".into())),
    };
    let gateway = match gateway {
        Ok(gateway) => gateway,
        Err(e) => {
            // key 存储不可用时按未配置处理（本地模式）
            eprintln!("AI 网关装配失败（将以本地模式运行）：{e}");
            win_ps_core::ai::gateway::AiGateway::from_config(
                &win_ps_core::ai::gateway::GatewayConfig {
                    provider_id: String::new(),
                    model: String::new(),
                    proxy: None,
                    api_key: None,
                },
            )
            .expect("空配置网关构造必成功")
        }
    };

    let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
    let config = win_ps_ui::ControllerConfig {
        engine: Arc::new(engine),
        gateway: Arc::new(gateway),
        runtime: runtime.handle().clone(),
    };
    let controller = Arc::new(win_ps_ui::Controller::new(config));
    controller.new_tab();

    let app = AppWindow::new().expect("主窗口创建失败");
    app.set_mode_hint("Enter 交给 AI".into());

    // 状态 → UI：监听控制器变更，投递回 UI 线程刷新属性
    let controller_for_listener = Arc::clone(&controller);
    let weak = app.as_weak();
    controller.add_listener(Arc::new(move || {
        let controller = Arc::clone(&controller_for_listener);
        let weak = weak.clone();
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(app) = weak.upgrade() {
                refresh(&app, &controller);
            }
        });
    }));

    // UI 事件 → 控制器
    {
        let controller = Arc::clone(&controller);
        app.on_toggle_mode(move || {
            let next = match controller.mode() {
                win_ps_ui::InputMode::Ai => win_ps_ui::InputMode::Command,
                win_ps_ui::InputMode::Command => win_ps_ui::InputMode::Ai,
            };
            controller.set_mode(next);
        });
    }
    {
        let controller = Arc::clone(&controller);
        let weak_input = app.as_weak();
        app.on_submit_input(move || {
            let Some(app) = weak_input.upgrade() else {
                return;
            };
            let text = app.get_input_text().to_string();
            // Enter 行为由模式决定（S10）：AI 模式生成卡片；命令模式经闸门执行。
            // （AI 生成流在任务 2.1 接入；此处先接线命令路径。）
            let _ = controller;
            let _ = text;
        });
    }

    refresh(&app, &controller);
    app.run().expect("Slint 事件循环异常退出");
    drop(runtime);
}

/// 控制器状态 → 窗口属性（UI 线程）。
fn refresh(app: &AppWindow, controller: &Arc<win_ps_ui::Controller>) {
    use slint::{ModelRc, SharedString, VecModel};
    let Some(tab) = controller.active_tab() else {
        return;
    };
    let cards: Vec<CardData> = tab
        .cards
        .iter()
        .map(|card| CardData {
            command: card.command.clone().into(),
            segments: Default::default(),
            risk_tags: Default::default(),
            status: card.status.label().into(),
        })
        .collect();
    app.set_cards(ModelRc::new(VecModel::from(cards)));
    app.set_output_lines(ModelRc::new(VecModel::from(
        tab.output_lines
            .iter()
            .map(|line| SharedString::from(line.clone()))
            .collect::<Vec<_>>(),
    )));
    app.set_output_phase(tab.output_phase.label().into());
    app.set_history_entries(ModelRc::new(VecModel::from(
        tab.history
            .iter()
            .map(|entry| HistoryData {
                command: entry.command.clone().into(),
                detail: entry.detail.clone().into(),
            })
            .collect::<Vec<_>>(),
    )));
    app.set_command_mode(matches!(controller.mode(), win_ps_ui::InputMode::Command));
    app.set_input_text(controller.input_text().into());
    let mode_hint = match controller.mode() {
        win_ps_ui::InputMode::Ai => "Enter 交给 AI",
        win_ps_ui::InputMode::Command => "Enter 经安全闸门执行",
    };
    app.set_mode_hint(mode_hint.into());
}
