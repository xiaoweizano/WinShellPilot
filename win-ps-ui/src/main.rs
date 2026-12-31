//! 主程序入口：装配核心（shell 探测、历史库、AI 网关）、控制器（任务 1.2）
//! 与 Slint 绑定层（win_ps_ui::app），进入事件循环。

use std::sync::Arc;

use slint::ComponentHandle;

fn main() {
    let engine = match win_ps_core::CoreEngine::open_default() {
        Ok(engine) => engine,
        Err(e) => {
            eprintln!("启动失败：{e}");
            std::process::exit(1);
        }
    };
    // 设置存储（非 key 设置 + 「已完成引导」标记）与 key 加密存储（DPAPI）
    let settings_store = match win_ps_core::SettingsStore::open_default() {
        Ok(store) => Arc::new(store),
        Err(e) => {
            eprintln!("启动失败：{e}");
            std::process::exit(1);
        }
    };
    let keystore = match win_ps_core::ApiKeyStore::open_default() {
        Ok(store) => Arc::new(store),
        Err(e) => {
            eprintln!("启动失败：{e}");
            std::process::exit(1);
        }
    };
    let settings = settings_store.load().unwrap_or_default();
    let gateway = match win_ps_core::ai::gateway::AiGateway::from_settings(&settings, &keystore) {
        Ok(gateway) => gateway,
        Err(e) => {
            // 网关装配失败时按未配置处理（本地模式）
            eprintln!("AI 网关装配失败（将以本地模式运行）：{e}");
            win_ps_core::ai::gateway::AiGateway::from_config(
                &win_ps_core::ai::gateway::GatewayConfig {
                    provider_id: String::new(),
                    model: String::new(),
                    proxy: None,
                    api_key: None,
                    base_url: None,
                },
            )
            .expect("空配置网关构造必成功")
        }
    };

    let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
    // 智能提示数据源（D1：签名库 + 外部工具 + 历史，毫秒级离线可用）
    let suggest_store = Arc::new(win_ps_core::HistoryStore::open_default().unwrap_or_else(|_| {
        win_ps_core::HistoryStore::open(&std::env::temp_dir().join("wsp-suggest-fallback.db"))
            .expect("提示历史库打开失败")
    }));
    let suggest_source: Arc<dyn win_ps_ui::SuggestSource> = Arc::new(win_ps_ui::CoreSuggestSource {
        history: suggest_store,
        shell_path: engine.shell_info().path.clone(),
    });
    let config = win_ps_ui::ControllerConfig {
        engine: Arc::new(engine),
        gateway: Arc::new(gateway),
        runtime: runtime.handle().clone(),
        suggest_source,
        settings_store,
        keystore,
        gateway_builder: Arc::new(win_ps_ui::CoreGatewayBuilder),
    };
    let controller = Arc::new(win_ps_ui::Controller::new(config));
    controller.new_tab();

    let app = win_ps_ui::app::build(Arc::clone(&controller)).expect("主窗口创建失败");
    app.run().expect("Slint 事件循环异常退出");
    drop(runtime);
}
