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
            let _ = &app;
            // 候选可见时 Enter 先采纳补全（proposal：先补全到输入框再回车）
            if !controller.active_suggestions().is_empty()
                && matches!(controller.mode(), win_ps_ui::InputMode::Command)
            {
                controller.suggestion_commit();
            } else {
                controller.submit_input();
            }
        });
    }
    {
        let controller = Arc::clone(&controller);
        app.on_input_edited(move |text| {
            controller.input_changed(&text);
        });
    }
    {
        let controller = Arc::clone(&controller);
        app.on_suggestion_select(move |index| {
            controller.suggestion_select(index as usize);
        });
    }
    {
        let controller = Arc::clone(&controller);
        app.on_execute_fix(move |index| {
            controller.execute_fix(index as usize);
        });
    }
    {
        let controller = Arc::clone(&controller);
        app.on_retry_generation(move || {
            controller.retry_generation();
        });
    }
    {
        let controller = Arc::clone(&controller);
        app.on_select_tab(move |index| {
            controller.select_tab(index as usize);
        });
    }
    {
        let controller = Arc::clone(&controller);
        app.on_new_tab(move || {
            controller.new_tab();
        });
    }
    {
        let controller = Arc::clone(&controller);
        app.on_close_tab(move |index| {
            controller.close_tab(index as usize);
        });
    }
    {
        let controller = Arc::clone(&controller);
        app.on_confirm_close(move |close| {
            controller.confirm_close_tab(close);
        });
    }
    {
        let controller = Arc::clone(&controller);
        app.on_execute_card(move |card_id| {
            controller.execute_card(card_id as u64);
        });
    }
    {
        let controller = Arc::clone(&controller);
        app.on_stop_execution(move || {
            controller.stop_execution();
        });
    }
    {
        let controller = Arc::clone(&controller);
        app.on_confirm_execute(move || {
            controller.confirm_execute();
        });
    }
    {
        let controller = Arc::clone(&controller);
        app.on_cancel_execute(move || {
            controller.cancel_execute();
        });
    }

    refresh(&app, &controller);
    app.run().expect("Slint 事件循环异常退出");
    drop(runtime);
}

/// 控制器状态 → 窗口属性（UI 线程）。
fn refresh(app: &AppWindow, controller: &Arc<win_ps_ui::Controller>) {
    use slint::{ModelRc, SharedString, VecModel};
    use win_ps_ui::OutputRow;
    let Some(tab) = controller.active_tab() else {
        return;
    };
    let cards: Vec<CardData> = tab
        .cards
        .iter()
        .map(|card| CardData {
            command: card.command.clone().into(),
            segments: ModelRc::new(VecModel::from(
                card
                    .segments
                    .iter()
                    .map(|seg| SegmentData {
                        part: seg.part.clone().into(),
                        explanation: seg.explanation.clone().into(),
                    })
                    .collect::<Vec<_>>(),
            )),
            risk_tags: ModelRc::new(VecModel::from(
                card
                    .risk_tags
                    .iter()
                    .map(|tag| SharedString::from(tag.clone()))
                    .collect::<Vec<_>>(),
            )),
            status: card.status.label().into(),
            local_mode: card.local_mode,
            partial: card.partial.clone().into(),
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
    app.set_executing(tab.executing);
    app.set_output_rows(ModelRc::new(VecModel::from(
        tab.output_rows
            .iter()
            .map(|row| match row {
                OutputRow::Text(text) => OutputRowData {
                    kind: "text".into(),
                    text: text.clone().into(),
                    headers: ModelRc::default(),
                    rows: ModelRc::default(),
                },
                OutputRow::Table(table) => OutputRowData {
                    kind: "table".into(),
                    text: "".into(),
                    headers: ModelRc::new(VecModel::from(
                        table
                            .headers
                            .iter()
                            .map(|h| SharedString::from(h.clone()))
                            .collect::<Vec<_>>(),
                    )),
                    rows: ModelRc::new(VecModel::from(
                        table
                            .rows
                            .iter()
                            .map(|cells| TableRowData {
                                cells: ModelRc::new(VecModel::from(
                                    cells
                                        .iter()
                                        .map(|c| SharedString::from(c.clone()))
                                        .collect::<Vec<_>>(),
                                )),
                            })
                            .collect::<Vec<_>>(),
                    )),
                },
            })
            .collect::<Vec<_>>(),
    )));
    // 二次确认弹窗数据（consequence 为闸门分级固定中文模板）
    match &tab.pending_execution {
        Some(pending) => {
            app.set_confirm_visible(true);
            app.set_confirm_consequence(pending.consequence.clone().into());
            app.set_confirm_risk_label(risk_label_cn(pending.level).into());
        }
        None => {
            app.set_confirm_visible(false);
            app.set_confirm_consequence("".into());
            app.set_confirm_risk_label("".into());
        }
    }
    // 失败诊断视图（S4/S11：不可用时不空卡片，显示提示与原因）
    match &tab.diagnosis {
        Some(diagnosis) => {
            app.set_diagnosis_visible(true);
            app.set_diagnosis_cause(diagnosis.cause.clone().into());
            app.set_diagnosis_suggestion(diagnosis.suggestion.clone().into());
            app.set_diagnosis_unavailable(diagnosis.unavailable);
            app.set_diagnosis_fixes(ModelRc::new(VecModel::from(
                diagnosis
                    .fixes
                    .iter()
                    .map(|fix| FixData {
                        command: fix.command.clone().into(),
                        explanation: fix.explanation.clone().into(),
                    })
                    .collect::<Vec<_>>(),
            )));
        }
        None => {
            app.set_diagnosis_visible(false);
            app.set_diagnosis_cause("".into());
            app.set_diagnosis_suggestion("".into());
            app.set_diagnosis_unavailable(false);
            app.set_diagnosis_fixes(ModelRc::default());
        }
    }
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
    app.set_generating_hint(if tab.generating { "AI 生成中…".into() } else { String::new().into() });
    // 智能提示弹层（命令模式且候选非空时可见）
    let suggestions = controller.active_suggestions();
    app.set_suggestions_visible(
        matches!(controller.mode(), win_ps_ui::InputMode::Command) && !suggestions.is_empty(),
    );
    app.set_suggestions(ModelRc::new(VecModel::from(
        suggestions
            .iter()
            .map(|item| SuggestionItemData {
                text: item.text.clone().into(),
                description: item.description.clone().into(),
                detail: item.detail.clone().into(),
            })
            .collect::<Vec<_>>(),
    )));
    app.set_suggestion_index(controller.active_suggestion_index() as i32);
    // 标签栏与关闭确认（S6/S7）
    let active_index = controller.active_index();
    let tab_count = controller.tab_count();
    app.set_tabs(ModelRc::new(VecModel::from(
        (0..tab_count)
            .map(|i| {
                let tab = controller.tab(i).unwrap_or_else(|| controller.active_tab().unwrap());
                TabData {
                    title: tab.title.clone().into(),
                    index: i as i32,
                    active: i == active_index,
                }
            })
            .collect::<Vec<_>>(),
    )));
    app.set_pending_close_tab_index(
        controller
            .pending_close_tab()
            .map(|i| i as i32)
            .unwrap_or(-1),
    );
    let mode_hint = match controller.mode() {
        win_ps_ui::InputMode::Ai => "Enter 交给 AI",
        win_ps_ui::InputMode::Command => "Enter 经安全闸门执行",
    };
    app.set_mode_hint(mode_hint.into());
}

/// 闸门风险分级 → 中文标签（确认弹窗展示用）。
fn risk_label_cn(level: &str) -> &'static str {
    match level {
        "dangerous" => "危险",
        "needs-confirmation" => "需确认",
        _ => "安全",
    }
}
