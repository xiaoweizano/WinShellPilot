//! Slint 绑定层：把控制器状态映射到主窗口属性，把 UI 回调转发给控制器。
//!
//! 放在库内（而非 main.rs）以便集成测试直接驱动真实窗口（Slint 测试后端），
//! 覆盖界面接线与绑定层行为；main.rs 只负责核心/控制器的装配。

use std::sync::Arc;

use crate::controller::{risk_label, CardStatus, Controller, DiagnosisView, InputMode};
use crate::setup::OnboardingStep;

slint::include_modules!();

/// 装配主窗口：绑定控制器状态监听与全部 UI 回调，并同步一次初始状态。
pub fn build(controller: Arc<Controller>) -> Result<AppWindow, slint::PlatformError> {
    let app = AppWindow::new()?;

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
            controller.toggle_mode();
        });
    }
    {
        let controller = Arc::clone(&controller);
        app.on_select_mode(move |mode| {
            controller.set_mode(match mode {
                ModeKind::Ai => InputMode::Ai,
                ModeKind::Command => InputMode::Command,
            });
        });
    }
    {
        let controller = Arc::clone(&controller);
        app.on_suggestion_move(move |delta| {
            controller.suggestion_move(delta as isize);
        });
    }
    {
        let controller = Arc::clone(&controller);
        app.on_submit_input(move || {
            controller.submit_input();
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
        app.on_retry_diagnosis(move || {
            controller.retry_diagnosis();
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
            // Slint 的 int 是有符号 32 位；卡片 id 非负且在实际规模内不越界
            if let Ok(card_id) = u64::try_from(card_id) {
                controller.execute_card(card_id);
            }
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
    // 首次启动引导与 AI 配置表单（ui-setup：S1）
    {
        let controller = Arc::clone(&controller);
        app.on_onboarding_configure(move || {
            controller.onboarding_configure();
        });
    }
    {
        let controller = Arc::clone(&controller);
        app.on_onboarding_skip(move || {
            controller.onboarding_skip();
        });
    }
    {
        let controller = Arc::clone(&controller);
        app.on_onboarding_finish(move || {
            controller.onboarding_finish();
        });
    }
    {
        let controller = Arc::clone(&controller);
        app.on_settings_select_provider(move |id| {
            controller.settings_select_provider(&id);
        });
    }
    {
        let controller = Arc::clone(&controller);
        app.on_settings_key_edited(move |text| {
            controller.settings_key_changed(&text);
        });
    }
    {
        let controller = Arc::clone(&controller);
        app.on_settings_model_edited(move |text| {
            controller.settings_model_changed(&text);
        });
    }
    {
        let controller = Arc::clone(&controller);
        app.on_settings_proxy_edited(move |text| {
            controller.settings_proxy_changed(&text);
        });
    }
    {
        let controller = Arc::clone(&controller);
        app.on_settings_base_url_edited(move |text| {
            controller.settings_base_url_changed(&text);
        });
    }
    // 设置页（ui-setup：S2–S4）
    {
        let controller = Arc::clone(&controller);
        app.on_open_settings(move || {
            controller.open_settings();
        });
    }
    {
        let controller = Arc::clone(&controller);
        app.on_close_settings(move || {
            controller.close_settings();
        });
    }
    {
        let controller = Arc::clone(&controller);
        app.on_settings_save(move || {
            controller.settings_save();
        });
    }
    {
        let controller = Arc::clone(&controller);
        app.on_settings_test_connection(move || {
            controller.settings_test_connection();
        });
    }
    {
        let controller = Arc::clone(&controller);
        app.on_request_clear_history(move || {
            controller.request_clear_history();
        });
    }
    {
        let controller = Arc::clone(&controller);
        app.on_confirm_clear_history(move |confirm| {
            controller.confirm_clear_history(confirm);
        });
    }

    refresh(&app, &controller);
    Ok(app)
}

/// 引导与 AI 配置表单 → 窗口属性（ui-setup：S1）。
fn refresh_setup(app: &AppWindow, controller: &Arc<Controller>) {
    use slint::{ModelRc, VecModel};
    let onboarding = controller.onboarding();
    app.set_onboarding_visible(onboarding.visible);
    app.set_onboarding_step(match onboarding.step {
        OnboardingStep::Welcome => OnboardingStepKind::Welcome,
        OnboardingStep::Configure => OnboardingStepKind::Configure,
    });
    app.set_product_tagline(crate::setup::PRODUCT_TAGLINE.into());
    app.set_onboarding_skip_hint(crate::setup::ONBOARDING_SKIP_HINT.into());
    let options = crate::setup::provider_options();
    app.set_providers(ModelRc::new(VecModel::from(
        options
            .iter()
            .map(|p| ProviderOptionData {
                id: p.id.clone().into(),
                label: p.label.clone().into(),
            })
            .collect::<Vec<_>>(),
    )));
    let view = controller.settings_view();
    let form = &view.form;
    let selected_label = options
        .iter()
        .find(|p| p.id == form.provider)
        .map(|p| p.label.clone())
        .unwrap_or_default();
    app.set_selected_provider(form.provider.clone().into());
    app.set_selected_provider_label(selected_label.into());
    app.set_key_input(form.key_input.clone().into());
    app.set_model_input(form.model.clone().into());
    app.set_proxy_input(form.proxy.clone().into());
    app.set_base_url_input(form.base_url.clone().into());
    app.set_key_status(view.key_status.label().into());
    app.set_settings_feedback(view.feedback.clone().into());
    app.set_settings_visible(view.visible);
    // 连通测试结果（S2）：摘要（通过/失败类别）+ 指引与详情
    app.set_connection_summary(view.connection.summary().into());
    app.set_connection_detail(view.connection.detail().into());
    app.set_connection_passed(view.connection.passed());
    // 主界面本地模式标注与配置入口（S3）
    app.set_local_mode_visible(controller.local_mode());
    // 提示文案按状态区分：未配置/不可用 vs 已配置但请求失败回落（P3）
    app.set_local_mode_hint(controller.local_mode_hint().into());
    // 清空历史二次确认框（S4）
    app.set_clear_history_confirm_visible(view.clear_confirm);
    app.set_clear_history_confirm_title(crate::setup::CLEAR_HISTORY_CONFIRM_TITLE.into());
    app.set_clear_history_confirm_text(crate::setup::CLEAR_HISTORY_CONFIRM_TEXT.into());
}

/// 控制器状态 → 窗口属性（UI 线程）。
pub fn refresh(app: &AppWindow, controller: &Arc<Controller>) {
    use slint::{ModelRc, SharedString, VecModel};
    use crate::table::OutputRow;
    // 引导与配置表单不依赖标签页，先同步
    refresh_setup(app, controller);
    let Some(tab) = controller.active_tab() else {
        return;
    };
    let cards: Vec<CardData> = tab
        .cards
        .iter()
        .map(|card| CardData {
            id: i32::try_from(card.id).unwrap_or(i32::MAX),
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
            status: card_status_kind(card.status),
            status_label: card.status.label().into(),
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
                    kind: OutputRowKind::Text,
                    text: text.clone().into(),
                    headers: ModelRc::default(),
                    rows: ModelRc::default(),
                },
                OutputRow::Table(table) => OutputRowData {
                    kind: OutputRowKind::Table,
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
            app.set_confirm_risk_label(risk_label(pending.level).into());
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
            app.set_diagnosis_kind(diagnosis_kind(diagnosis));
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
            app.set_diagnosis_kind(DiagnosisKind::Normal);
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
    app.set_command_mode(matches!(controller.mode(), InputMode::Command));
    app.set_input_text(controller.input_text().into());
    app.set_generating_hint(if tab.generating { "AI 生成中…".into() } else { String::new().into() });
    // 界面提示（AI 生成未命中/解析失败、执行失败等可见反馈；空串不显示）
    app.set_notice(tab.notice.clone().unwrap_or_default().into());
    // key 无效回落提示附可点击的「去设置」入口（proposal：key 无效，去设置）
    app.set_notice_settings_visible(
        tab.notice.as_deref() == Some(crate::setup::AUTH_INVALID_NOTICE),
    );
    // 智能提示弹层（命令模式且候选非空时可见）
    let suggestions = controller.active_suggestions();
    app.set_suggestions_visible(
        matches!(controller.mode(), InputMode::Command) && !suggestions.is_empty(),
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
        InputMode::Ai => "Enter 交给 AI",
        InputMode::Command => "Enter 经安全闸门执行",
    };
    app.set_mode_hint(mode_hint.into());
    // 本地模式标注引用核心常量（不在界面写死字面量）
    app.set_local_mode_label(win_ps_core::LOCAL_MODE_LABEL.into());
}

/// 卡片执行状态 → Slint 导出枚举（界面行为按枚举判断，不靠中文文案对齐）。
fn card_status_kind(status: CardStatus) -> CardStatusKind {
    match status {
        CardStatus::Ready => CardStatusKind::Ready,
        CardStatus::AwaitingConfirmation => CardStatusKind::AwaitingConfirmation,
        CardStatus::Executing => CardStatusKind::Executing,
        CardStatus::Succeeded => CardStatusKind::Succeeded,
        CardStatus::Failed => CardStatusKind::Failed,
        CardStatus::Aborted => CardStatusKind::Aborted,
        CardStatus::Interrupted => CardStatusKind::Interrupted,
    }
}

/// 诊断视图 → Slint 导出枚举（界面按枚举决定标题与重试入口，不靠文案对齐）。
fn diagnosis_kind(view: &DiagnosisView) -> DiagnosisKind {
    if view.unavailable {
        DiagnosisKind::Unavailable
    } else if view.interrupted {
        DiagnosisKind::Interrupted
    } else {
        DiagnosisKind::Normal
    }
}
