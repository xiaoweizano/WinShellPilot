//! Rust 控制器（任务 1.2）：tokio 桥接核心异步 API 与 UI 事件。
//!
//! 控制器是纯 Rust 状态机（不持有 Slint 类型，可独立自动化测试）：
//! - 状态：标签页（命令卡片、输出区、历史）、输入模式、待确认执行；
//! - 异步：AI 生成与命令执行在 tokio 任务中运行，完成后经 apply_* 落状态
//!   并在锁外通知监听者；生产绑定层把监听接到 `slint::invoke_from_event_loop`。
//!
//! 安全闸门不变量（product 跨变更不变量）：任何命令（AI 生成或用户输入）
//! 都不静默自动执行；「需确认」及以上分级必须二次确认后才执行。

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};

use crate::setup::{
    connection_failure, default_provider_id, is_known_provider, AiConfigForm, ConnectionFailureKind,
    ConnectionTest, KeyStatus, OnboardingState, OnboardingStep, SettingsView, AUTH_INVALID_NOTICE,
    CLEAR_HISTORY_CANCELLED_FEEDBACK, CLEAR_HISTORY_DONE_FEEDBACK, LOCAL_FALLBACK_HINT,
    LOCAL_MODE_HINT,
};
use crate::suggest::{SuggestionItem, SuggestSource};
use crate::table::{parse_rows, OutputRow};
use win_ps_core::ai::gateway::{AiGateway, DiagnosisInput, GatewayConfig, GenerationOutcome};
use win_ps_core::ai::{AiError, RequestFailureKind};
use win_ps_core::classify::RiskLevel;
use win_ps_core::diagnose::{route_diagnosis, RoutedDiagnosis};
use win_ps_core::executor::{Aborter, ExecEvent, ExecutionMeta, StreamKind};
use win_ps_core::gate::{CoreEngine, ExecutionRequest};
use win_ps_core::history::{CommandSource, ExecutionStatus, HistoryEntry};
use win_ps_core::keystore::ApiKeyStore;
use win_ps_core::settings::{AppSettings, SettingsStore};
use win_ps_core::CoreError;

/// 输入模式：Enter 行为由模式决定（S10）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputMode {
    Ai,
    Command,
}

/// 命令卡片的执行状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardStatus {
    /// 待执行。
    Ready,
    /// 二次确认中（需确认及以上分级，未经确认不执行）。
    AwaitingConfirmation,
    Executing,
    Succeeded,
    Failed,
    Aborted,
    /// AI 生成中断：卡片保留已收内容（partial），走重试入口（S5）。
    Interrupted,
}

impl CardStatus {
    pub fn label(self) -> &'static str {
        match self {
            CardStatus::Ready => "待执行",
            CardStatus::AwaitingConfirmation => "待确认",
            CardStatus::Executing => "执行中…",
            CardStatus::Succeeded => "执行完成",
            CardStatus::Failed => "执行失败",
            CardStatus::Aborted => "已中止",
            CardStatus::Interrupted => "生成中断",
        }
    }
}

/// 一段解释：命令组成部分 → 中文说明。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardSegment {
    pub part: String,
    pub explanation: String,
}

/// 一张命令卡片。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub id: u64,
    pub command: String,
    /// 逐段中文解释（管道每段、每个参数）。
    pub segments: Vec<CardSegment>,
    /// 风险标签（AI 卡片为模型标签，仅展示参考；本地模式卡片为本地分级）。
    pub risk_tags: Vec<String>,
    pub status: CardStatus,
    /// 本地模式卡片（AI 请求阶段失败回落速查库，标注「本地模式」）。
    pub local_mode: bool,
    /// AI 断流保留的已收内容（Interrupted 状态，S5）。
    pub partial: String,
    /// 修复命令卡片（诊断产出）：须确认才执行，不自动执行（S4）。
    pub is_fix: bool,
}

/// 输出区阶段。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutputPhase {
    Idle,
    Streaming,
    Succeeded,
    /// 执行失败（含退出码；被中止时为 `None`）。
    Failed(Option<i32>),
    Aborted,
}

impl OutputPhase {
    pub fn label(&self) -> String {
        match self {
            OutputPhase::Idle => "就绪".into(),
            OutputPhase::Streaming => "执行中…".into(),
            OutputPhase::Succeeded => "命令完成".into(),
            OutputPhase::Failed(Some(code)) => format!("命令失败（退出码 {code}）"),
            OutputPhase::Failed(None) => "命令失败".into(),
            OutputPhase::Aborted => "已中止".into(),
        }
    }
}

/// 一条历史侧栏条目。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryItem {
    pub command: String,
    pub detail: String,
}

impl HistoryItem {
    fn from_entry(entry: &HistoryEntry) -> Self {
        let status_text = match entry.status {
            ExecutionStatus::Completed => match entry.exit_code {
                Some(0) | None => "完成".to_string(),
                Some(code) => format!("失败（退出码 {code}）"),
            },
            ExecutionStatus::Aborted => "已中止".to_string(),
        };
        let source_text = match entry.source {
            CommandSource::User => "手输",
            CommandSource::Ai => "AI",
        };
        Self {
            command: entry.command.clone(),
            detail: format!("{source_text} · {status_text}"),
        }
    }
}

/// 待确认的执行（二次确认弹窗数据；consequence 为闸门分级固定中文模板）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingExec {
    pub command: String,
    pub source: CommandSource,
    pub card_id: Option<u64>,
    /// 风险分级（闸门分级；中文标签由 `risk_label` 统一映射）。
    pub level: RiskLevel,
    /// 固定中文后果模板文案（不使用模型文案）。
    pub consequence: String,
}

/// 一条修复命令建议（待确认卡片：不自动执行，点击后同走闸门，S4）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixSuggestion {
    pub command: String,
    pub explanation: String,
}

/// 失败诊断视图（S4/S11）：本地规则秒级优先；AI 兑底失败显示
/// 「AI 诊断不可用」提示（不出空卡片）；流式中断保留已收内容并走重试入口（P1-10）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagnosisView {
    /// 中文原因（不可用时为提示语）。
    pub cause: String,
    /// 中文建议/补充说明（不可用时为不可用原因，可空）。
    pub suggestion: String,
    /// AI 诊断不可用标记（显示「AI 诊断不可用」与设置入口提示）。
    pub unavailable: bool,
    /// AI 诊断流式中断标记（保留已收内容，显示「重试」入口；不是不可用，P1-10）。
    pub interrupted: bool,
    /// 修复命令建议（待确认卡片）。
    pub fixes: Vec<FixSuggestion>,
}

/// 一个标签页的 UI 状态。
#[derive(Debug, Clone)]
pub struct TabState {
    /// 稳定标签 id（进程内自增，不随其他标签的关闭而变）：异步任务与
    /// 关闭确认都按它定位标签，不用会变动的列表下标。
    pub id: u64,
    pub session_id: String,
    pub title: String,
    /// 当前工作目录展示（会话状态只读查询）。
    pub cwd_label: String,
    pub cards: Vec<Card>,
    pub output_command: String,
    pub output_lines: Vec<String>,
    /// 完成后的渲染行（表格化解析结果；流式期间与 lines 一致为文本）。
    pub output_rows: Vec<OutputRow>,
    pub output_phase: OutputPhase,
    pub history: Vec<HistoryItem>,
    /// AI 生成中（流式进度指示）。
    pub generating: bool,
    /// 最近一次 AI 生成请求原文（重试入口复用，S5）。
    pub last_ai_request: Option<String>,
    /// 有执行中任务（关闭标签确认的依据，S7）。
    pub executing: bool,
    pub pending_execution: Option<PendingExec>,
    /// 智能提示候选（命令模式输入防抖后填充，S3）。
    pub suggestions: Vec<SuggestionItem>,
    /// 当前选中的候选下标（键盘/点击选择）。
    pub suggestion_index: usize,
    /// 界面提示（AI 生成未命中/解析失败、执行入口失败等可见反馈；
    /// 新一轮请求开始时清掉）。
    pub notice: Option<String>,
    /// 失败诊断（S4/S11：执行失败后填充；新执行开始时清空）。
    pub diagnosis: Option<DiagnosisView>,
    /// 最近一次失败诊断的输入（命令、退出码、报错文本）：诊断流式中断后的
    /// 「重试」入口复用它重走诊断路由（P1-10）。
    pub last_diagnosis_input: Option<DiagnosisInput>,
}

impl TabState {
    /// 按卡片 id 取卡片（只读；卡片 id 全局自增，不是列表下标）。
    pub fn card(&self, card_id: u64) -> Option<&Card> {
        self.cards.iter().find(|c| c.id == card_id)
    }

    /// 按卡片 id 取卡片（可写）：取消/开始执行/完成/待确认四处状态流转共用。
    pub fn card_mut(&mut self, card_id: u64) -> Option<&mut Card> {
        self.cards.iter_mut().find(|c| c.id == card_id)
    }
}

/// 提示防抖间隔（输入停顿后经此间隔才查询候选，毫秒级且离线可用）。
const SUGGEST_DEBOUNCE_MS: u64 = 150;

/// 签名库后台探测在途时的重查间隔（先展示毫秒级候选，探测完成后补齐签名候选）。
const SUGGEST_PROBE_RETRY_MS: u64 = 600;
/// 后台探测在途时的最多重查次数（约 4.8 秒；探测完成或输入已变即提前结束）。
const SUGGEST_PROBE_RETRIES: usize = 8;

/// 速查库未命中反馈（本地模式无卡片可展示，不静默返回）。
const LOCAL_NOT_FOUND_NOTICE: &str =
    "未找到匹配的本地速查条目：请配置 AI 后重试，或在设置里检查 AI 配置";
/// AI 结构化解析两次失败反馈（不建卡片，不静默返回）。
const PARSE_FAILED_NOTICE: &str = "AI 回复无法解析（已重试一次）：请稍后重试";

/// AI 网关装配入口（ui-setup）：保存设置后即时重建网关（S2：修改保存后即时
/// 生效），连通测试按表单值装配网关。
///
/// 生产实现（`CoreGatewayBuilder`）直接调核心 `AiGateway::from_settings` /
/// `from_config`；测试可注入 mock provider（与 `SuggestSource` 同一注入方式）。
pub trait GatewayBuilder: Send + Sync {
    /// 按已保存的设置与 key 存储装配网关（保存设置后即时生效）。
    fn from_saved(
        &self,
        settings: &AppSettings,
        keystore: &ApiKeyStore,
    ) -> Result<AiGateway, CoreError>;
    /// 按表单值装配网关（连通测试用，不落盘）。
    fn from_form(&self, config: &win_ps_core::ai::GatewayConfig) -> Result<AiGateway, CoreError>;
}

/// 生产网关装配：设置 + DPAPI 加密 key（key 由核心装配，不经界面层）。
pub struct CoreGatewayBuilder;

impl GatewayBuilder for CoreGatewayBuilder {
    fn from_saved(
        &self,
        settings: &AppSettings,
        keystore: &ApiKeyStore,
    ) -> Result<AiGateway, CoreError> {
        AiGateway::from_settings(settings, keystore)
    }

    fn from_form(
        &self,
        config: &win_ps_core::ai::GatewayConfig,
    ) -> Result<AiGateway, CoreError> {
        AiGateway::from_config(config)
    }
}

/// 控制器装配配置。
pub struct ControllerConfig {
    pub engine: Arc<CoreEngine>,
    pub gateway: Arc<AiGateway>,
    pub runtime: tokio::runtime::Handle,
    /// 智能提示数据源（生产用 CoreSuggestSource，测试可注入 mock）。
    pub suggest_source: Arc<dyn SuggestSource>,
    /// 设置存储（非 key 设置与「已完成引导」标记统一存储）。
    pub settings_store: Arc<SettingsStore>,
    /// AI key 加密存储（DPAPI；界面不保存 key 副本）。
    pub keystore: Arc<ApiKeyStore>,
    /// 保存设置/连通测试时的网关装配（生产用核心网关）。
    pub gateway_builder: Arc<dyn GatewayBuilder>,
}

/// Rust 控制器：状态归它，UI 只读快照与回调。
pub struct Controller {
    inner: Arc<Mutex<Inner>>,
    engine: Arc<CoreEngine>,
    /// 当前 AI 网关：保存设置后整体替换（S2 修改保存后即时生效）。
    gateway: Arc<RwLock<Arc<AiGateway>>>,
    gateway_builder: Arc<dyn GatewayBuilder>,
    settings_store: Arc<SettingsStore>,
    keystore: Arc<ApiKeyStore>,
    suggest_source: Arc<dyn SuggestSource>,
    runtime: tokio::runtime::Handle,
}

struct Inner {
    tabs: Vec<TabState>,
    active: usize,
    mode: InputMode,
    input_text: String,
    next_card_id: u64,
    /// 下一个标签的稳定 id（自增，永不复用）。
    next_tab_id: u64,
    /// 每个标签的执行中止句柄 + 代次，以稳定标签 id 为键（停止入口与关闭标签
    /// 中止任务，S7/S8；代次防止旧执行收尾时误删新执行的句柄）。
    executors: HashMap<u64, (u64, Aborter)>,
    executor_seq: u64,
    /// 提示查询请求代号（防抖取消旧查询用）。
    suggest_seq: u64,
    /// 待确认关闭的标签 id（S7：关闭执行中标签需确认；按稳定 id 存，
    /// 确认时不会因其他标签被关而删错标签）。
    pending_close: Option<u64>,
    /// 首次启动引导可见（未写「已完成引导」标记，S1）。
    onboarding_visible: bool,
    /// 引导步骤（欢迎 / 配置）。
    onboarding_step: OnboardingStep,
    /// 设置页可见（主界面配置入口打开，S3）。
    settings_visible: bool,
    /// 连通测试结果（设置页/引导配置页「测试连接」，S2）。
    connection_test: ConnectionTest,
    /// 连通测试请求代号（表单变化/重新测试时作废旧结果）。
    connection_seq: u64,
    /// 清空历史二次确认框可见（S4：点「清空历史」后弹确认，确认后才清）。
    clear_history_confirm: bool,
    /// AI 配置表单（引导配置步骤与设置页共用）。
    form: AiConfigForm,
    /// 已保存 key 的脱敏状态（当前表单 provider）。
    key_status: KeyStatus,
    /// 最近一次 AI 请求阶段失败回落本地（主界面本地模式标注，S3）。
    ai_fallback: bool,
    /// 设置/引导反馈文本（保存结果等）。
    settings_feedback: String,
    listeners: Vec<Arc<dyn Fn() + Send + Sync>>,
}

impl Inner {
    /// 稳定标签 id → 当前列表下标（标签顺序会随关闭变化，id 不变）。
    fn tab_index_of(&self, tab_id: u64) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == tab_id)
    }

    /// 按稳定标签 id 取标签（可写）。
    fn tab_mut(&mut self, tab_id: u64) -> Option<&mut TabState> {
        self.tabs.iter_mut().find(|t| t.id == tab_id)
    }

    /// 当前活动标签的稳定 id。
    fn active_tab_id(&self) -> Option<u64> {
        self.tabs.get(self.active).map(|t| t.id)
    }
}

/// 锁内改状态，锁外通知（监听者可安全回读快照）。
fn apply<F: FnOnce(&mut Inner)>(inner: &Arc<Mutex<Inner>>, f: F) {
    let listeners = {
        let mut g = inner.lock().expect("controller lock");
        f(&mut g);
        g.listeners.clone()
    };
    for l in listeners {
        l();
    }
}

/// 提示候选写回发起输入的标签（按稳定标签 id，不按会变动的 active 下标）。
///
/// `keep_index` 为真时保留当前选中下标（夹回候选范围），否则重置为 0。
fn write_suggestions(
    inner: &Arc<Mutex<Inner>>,
    tab_id: Option<u64>,
    items: Vec<SuggestionItem>,
    keep_index: bool,
) {
    apply(inner, |g| {
        let Some(tab) = tab_id.and_then(|id| g.tab_mut(id)) else {
            return;
        };
        tab.suggestions = items;
        if keep_index {
            tab.suggestion_index = tab
                .suggestion_index
                .min(tab.suggestions.len().saturating_sub(1));
        } else {
            tab.suggestion_index = 0;
        }
    });
}

/// 表单初始值：已保存的 provider / 模型名 / 代理 / 自定义 base URL；key 输入框
/// 不预填（界面不保留 key 副本，已保存的 key 只经核心加密存储读取）。
fn form_from_settings(settings: &AppSettings) -> AiConfigForm {
    AiConfigForm {
        provider: settings
            .provider
            .clone()
            .filter(|p| !p.trim().is_empty())
            .unwrap_or_else(default_provider_id),
        key_input: String::new(),
        model: settings.model.clone().unwrap_or_default(),
        proxy: settings.proxy.clone().unwrap_or_default(),
        base_url: settings.base_url.clone().unwrap_or_default(),
    }
}

/// 已保存 key 的脱敏状态：按核心同一判定（provider 是内置预设、存有该 provider
/// 的非空 key、且生效 base URL 非空才算已配置，与网关装配同口径）。
fn key_status_of(keystore: &ApiKeyStore, provider: &str, base_url: Option<&str>) -> KeyStatus {
    let settings = AppSettings {
        provider: Some(provider.to_string()),
        base_url: base_url
            .map(str::trim)
            .filter(|b| !b.is_empty())
            .map(str::to_string),
        ..Default::default()
    };
    if GatewayConfig::resolve(&settings, keystore).is_configured() {
        KeyStatus::Configured
    } else {
        KeyStatus::NotConfigured
    }
}

/// 连通测试装配/调用失败（装配失败按「配置无效」呈现）。
enum FormTestError {
    /// 按表单值装配网关失败（如代理地址非法）。
    Build(String),
    /// 核心最小对话请求失败。
    Ai(AiError),
}

/// 作废旧连通测试结果（表单改变、重新打开设置页或重新测试时）。
fn reset_connection_test(g: &mut Inner) {
    g.connection_seq += 1;
    g.connection_test = ConnectionTest::Idle;
}

impl Controller {
    /// 构造（不建标签；生产入口随后调 `new_tab`）。
    ///
    /// 引导可见性取自设置存储的「已完成引导」标记：首次启动（无标记）显示
    /// 全屏引导遮罩，跳过或完成后不再出现（S1）。
    pub fn new(config: ControllerConfig) -> Self {
        let settings = config.settings_store.load().unwrap_or_default();
        let form = form_from_settings(&settings);
        let key_status = key_status_of(
            &config.keystore,
            &form.provider,
            Some(form.base_url.as_str()),
        );
        Self {
            inner: Arc::new(Mutex::new(Inner {
                tabs: Vec::new(),
                active: 0,
                mode: InputMode::Ai,
                input_text: String::new(),
                next_card_id: 0,
                next_tab_id: 0,
                executors: HashMap::new(),
                executor_seq: 0,
                suggest_seq: 0,
                pending_close: None,
                onboarding_visible: !settings.onboarded,
                onboarding_step: OnboardingStep::Welcome,
                settings_visible: false,
                connection_test: ConnectionTest::Idle,
                connection_seq: 0,
                clear_history_confirm: false,
                form,
                key_status,
                ai_fallback: false,
                settings_feedback: String::new(),
                listeners: Vec::new(),
            })),
            engine: config.engine,
            gateway: Arc::new(RwLock::new(config.gateway)),
            gateway_builder: config.gateway_builder,
            settings_store: config.settings_store,
            keystore: config.keystore,
            suggest_source: config.suggest_source,
            runtime: config.runtime,
        }
    }

    /// 当前 AI 网关（保存设置后整体替换，S2）。
    fn gateway(&self) -> Arc<AiGateway> {
        self.gateway.read().expect("gateway lock").clone()
    }

    /// 注册状态变更监听（在锁外调用；生产绑定层转发到 UI 线程刷新）。
    pub fn add_listener(&self, f: Arc<dyn Fn() + Send + Sync>) {
        self.inner.lock().expect("controller lock").listeners.push(f);
    }

    // ---------- 快照查询（绑定层与测试用） ----------

    pub fn mode(&self) -> InputMode {
        self.inner.lock().expect("controller lock").mode
    }

    pub fn set_mode(&self, mode: InputMode) {
        apply(&self.inner, |g| g.mode = mode);
    }

    /// 切换输入模式（Ctrl+M 快捷键；AI 需求 ↔ 命令）。
    pub fn toggle_mode(&self) {
        let next = match self.mode() {
            InputMode::Ai => InputMode::Command,
            InputMode::Command => InputMode::Ai,
        };
        self.set_mode(next);
    }

    pub fn input_text(&self) -> String {
        self.inner.lock().expect("controller lock").input_text.clone()
    }

    pub fn set_input_text(&self, text: impl Into<String>) {
        apply(&self.inner, |g| g.input_text = text.into());
    }

    // ---------- 首次启动引导与 AI 配置表单（ui-setup：S1） ----------

    /// 引导状态快照：首次启动（未写「已完成引导」标记）显示全屏引导遮罩。
    pub fn onboarding(&self) -> OnboardingState {
        let g = self.inner.lock().expect("controller lock");
        OnboardingState {
            visible: g.onboarding_visible,
            step: g.onboarding_step,
        }
    }

    /// 引导「配置 AI」：进入配置步骤（provider、key、模型名、代理、测试连接）。
    pub fn onboarding_configure(&self) {
        apply(&self.inner, |g| {
            if g.onboarding_visible {
                g.onboarding_step = OnboardingStep::Configure;
            }
        });
    }

    /// 引导「先不配置，直接使用」：写「已完成引导」标记并进入主界面（本地模式，S1）。
    /// 标记与设置同存储（核心 `AppSettings.onboarded`），再次启动不再出现引导。
    /// 同时清空表单里可能已输入的 key（明文 key 不驻留界面层）。
    pub fn onboarding_skip(&self) {
        let mut settings = self.settings_store.load().unwrap_or_default();
        settings.onboarded = true;
        let _ = self.settings_store.save(&settings);
        apply(&self.inner, |g| {
            g.onboarding_visible = false;
            g.onboarding_step = OnboardingStep::Welcome;
            g.settings_feedback.clear();
            // 跳过引导：未保存的 key 明文不得留在界面层
            g.form.key_input.clear();
            reset_connection_test(g);
        });
    }

    /// 引导配置页「保存并进入」：保存表单（key 加密保存、其余写设置文件）并写
    /// 「已完成引导」标记（测试不通过也不阻塞保存，proposal 关键分支）。
    /// 成功时 `save_form` 已收起引导，这里只把失败反馈给界面。
    pub fn onboarding_finish(&self) {
        if let Err(e) = self.save_form(true) {
            apply(&self.inner, |g| g.settings_feedback = format!("保存失败：{e}"));
        }
    }

    // ---------- 设置页（ui-setup：S2） ----------

    /// 主界面配置入口 → 打开设置页（入口始终可达，S3）。
    ///
    /// 打开时回显已保存的 provider / 模型名 / 代理（key 输入框不预填，已保存的
    /// key 只显示脱敏状态，界面不保留副本）。
    pub fn open_settings(&self) {
        let settings = self.settings_store.load().unwrap_or_default();
        let form = form_from_settings(&settings);
        let key_status = key_status_of(
            &self.keystore,
            &form.provider,
            Some(form.base_url.as_str()),
        );
        apply(&self.inner, |g| {
            g.settings_visible = true;
            g.form = form;
            g.key_status = key_status;
            g.settings_feedback.clear();
            reset_connection_test(g);
            g.clear_history_confirm = false;
        });
    }

    /// 设置页「返回主界面」：关闭设置页。
    ///
    /// 不保存时也要把表单里尚未保存的 key 明文清掉（规范：key 不在界面层
    /// 长期驻留或缓存），并作废旧连通测试结果。
    pub fn close_settings(&self) {
        apply(&self.inner, |g| {
            g.settings_visible = false;
            g.clear_history_confirm = false;
            g.form.key_input.clear();
            reset_connection_test(g);
        });
    }

    /// 设置页快照（绑定层与测试用）。
    pub fn settings_view(&self) -> SettingsView {
        let g = self.inner.lock().expect("controller lock");
        SettingsView {
            visible: g.settings_visible,
            form: g.form.clone(),
            key_status: g.key_status,
            feedback: g.settings_feedback.clone(),
            connection: g.connection_test.clone(),
            clear_confirm: g.clear_history_confirm,
        }
    }

    /// 保存设置（S2）：provider、模型名、代理写设置文件（明文 JSON）；key 输入
    /// 非空时经核心 DPAPI 加密保存（明文不落盘），随后立即清空输入框；
    /// 保存后即时重建 AI 网关（修改保存后即时生效）。
    pub fn settings_save(&self) {
        match self.save_form(false) {
            Ok(()) => apply(&self.inner, |g| g.settings_feedback = "已保存".into()),
            Err(e) => apply(&self.inner, |g| g.settings_feedback = format!("保存失败：{e}")),
        }
    }

    /// 选择 provider 预设（只改表单，点保存才落盘）。
    pub fn settings_select_provider(&self, provider_id: &str) {
        if !is_known_provider(provider_id) {
            return;
        }
        let base_url = self.inner.lock().expect("controller lock").form.base_url.clone();
        let key_status = key_status_of(&self.keystore, provider_id, Some(base_url.as_str()));
        apply(&self.inner, |g| {
            g.form.provider = provider_id.to_string();
            g.key_status = key_status;
            reset_connection_test(g);
        });
    }

    /// key 输入框内容变化（掩码输入；保存后立即清空，界面不保留副本）。
    pub fn settings_key_changed(&self, text: &str) {
        apply(&self.inner, |g| {
            g.form.key_input = text.to_string();
            reset_connection_test(g);
        });
    }

    /// 模型名变化（空 = 用 provider 预设默认模型）。
    pub fn settings_model_changed(&self, text: &str) {
        apply(&self.inner, |g| {
            g.form.model = text.to_string();
            reset_connection_test(g);
        });
    }

    /// 代理地址变化（空 = 直连）。
    pub fn settings_proxy_changed(&self, text: &str) {
        apply(&self.inner, |g| {
            g.form.proxy = text.to_string();
            reset_connection_test(g);
        });
    }

    /// 自定义 base URL 变化（空 = 用预设自带 base URL；仅「OpenAI 兼容
    /// （自定义 base URL）」预设需要填）。
    pub fn settings_base_url_changed(&self, text: &str) {
        apply(&self.inner, |g| {
            g.form.base_url = text.to_string();
            reset_connection_test(g);
        });
    }

    /// 设置页/引导配置页「测试连接」（S2）：按表单当前值（不写入设置与 key 存储）
    /// 装配网关，调核心最小对话请求；通过显示「✓ 测试通过」，失败按错误类别
    /// 显示指引（key 无效 / 网络不通 / 代理不通）并附实际请求地址便于自查。
    /// 测试结果不阻塞保存。
    pub fn settings_test_connection(&self) {
        let form = self.inner.lock().expect("controller lock").form.clone();
        let config = self.form_gateway_config(&form);
        let has_proxy = config.proxy.is_some();
        let seq = {
            let mut g = self.inner.lock().expect("controller lock");
            g.connection_seq += 1;
            g.connection_test = ConnectionTest::Testing;
            g.connection_seq
        };
        let inner = Arc::clone(&self.inner);
        let builder = Arc::clone(&self.gateway_builder);
        self.runtime.spawn(async move {
            let outcome = match builder.from_form(&config) {
                Ok(gateway) => gateway.test_connection().await.map_err(FormTestError::Ai),
                Err(e) => Err(FormTestError::Build(e.to_string())),
            };
            let next = match outcome {
                Ok(()) => ConnectionTest::Passed,
                Err(FormTestError::Build(msg)) => {
                    let kind = ConnectionFailureKind::InvalidConfig;
                    ConnectionTest::Failed {
                        kind,
                        guidance: kind.guidance().to_string(),
                        detail: msg,
                    }
                }
                Err(FormTestError::Ai(e)) => {
                    let kind = connection_failure(&e, has_proxy);
                    // 失败信息带生效的实际请求地址（自定义 base URL 也按实际值展示）
                    let address = config.resolved_base_url().unwrap_or_default();
                    let detail = if address.is_empty() {
                        e.to_string()
                    } else {
                        // 失败信息带实际请求地址，便于用户自查 base URL / provider
                        format!("{e}；请求地址：{address}")
                    };
                    ConnectionTest::Failed {
                        kind,
                        guidance: kind.guidance().to_string(),
                        detail,
                    }
                }
            };
            apply(&inner, |g| {
                // 期间表单已改或重新测试：旧结果作废
                if g.connection_seq == seq {
                    g.connection_test = next;
                }
            });
        });
    }

    /// 表单 → 连通测试用网关配置（不落盘）：模型名留空用预设默认；key 输入
    /// 非空用输入值（不保存），否则用该 provider 已保存的 key（重新打开设置
    /// 页后不必重填就能重测）。
    fn form_gateway_config(&self, form: &AiConfigForm) -> GatewayConfig {
        let settings = AppSettings {
            provider: Some(form.provider.trim().to_string()),
            model: (!form.model.trim().is_empty()).then(|| form.model.trim().to_string()),
            proxy: (!form.proxy.trim().is_empty()).then(|| form.proxy.trim().to_string()),
            base_url: (!form.base_url.trim().is_empty()).then(|| form.base_url.trim().to_string()),
            onboarded: false,
        };
        let mut config = GatewayConfig::resolve(&settings, &self.keystore);
        if !form.key_input.is_empty() {
            config.api_key = Some(form.key_input.clone());
        }
        config
    }

    /// 主界面本地模式标注（S3）：未配置可用 key，或最近一次 AI 请求阶段失败
    /// 回落本地（未配 key、断网、认证失败、配额不足、超时、服务端错误）。
    pub fn local_mode(&self) -> bool {
        let configured = self.gateway().is_configured();
        let fallback = self.inner.lock().expect("controller lock").ai_fallback;
        !configured || fallback
    }

    /// 主界面本地模式提示文案（P3）：已配置 key 但请求失败回落时用回落文案，
    /// 否则用未配置/不可用提示；避免对已配置用户说「去设置里配置后即可启用 AI」。
    pub fn local_mode_hint(&self) -> &'static str {
        let configured = self.gateway().is_configured();
        let fallback = self.inner.lock().expect("controller lock").ai_fallback;
        if configured && fallback {
            LOCAL_FALLBACK_HINT
        } else {
            LOCAL_MODE_HINT
        }
    }

    // ---------- 清空历史（ui-setup：S4） ----------

    /// 设置页「清空历史」：不立即删除，先弹二次确认框（写明只清命令历史、
    /// 不可恢复）。
    pub fn request_clear_history(&self) {
        apply(&self.inner, |g| {
            g.clear_history_confirm = true;
            g.settings_feedback.clear();
        });
    }

    /// 清空历史二次确认（S4）：确认后在全部标签会话范围内清空命令历史并反馈；
    /// 取消时不发生任何删除。
    pub fn confirm_clear_history(&self, confirm: bool) {
        let pending = {
            let mut g = self.inner.lock().expect("controller lock");
            std::mem::take(&mut g.clear_history_confirm)
        };
        if !pending {
            return;
        }
        if !confirm {
            apply(&self.inner, |g| {
                g.settings_feedback = CLEAR_HISTORY_CANCELLED_FEEDBACK.into();
            });
            return;
        }
        match self.engine.clear_history() {
            Ok(()) => apply(&self.inner, |g| {
                g.settings_feedback = CLEAR_HISTORY_DONE_FEEDBACK.into();
                // 历史库已全量清空：各标签历史侧栏同步清空（含非活动标签会话）
                for tab in g.tabs.iter_mut() {
                    tab.history.clear();
                }
            }),
            Err(e) => apply(&self.inner, |g| {
                g.settings_feedback = format!("清空失败：{e}");
            }),
        }
    }

    /// 保存表单（S2）：非 key 设置写设置文件（明文 JSON），key 输入非空时经
    /// DPAPI 加密保存；保存后按新设置重建网关（修改保存后即时生效）；
    /// key 输入框立即清空（输入后立即交核心加密保存，界面不保存副本）；
    /// `mark_onboarded` 为真时同时写「已完成引导」标记并收起引导（引导配置页）。
    ///
    /// 先按候选配置（候选设置 + 表单里新填的 key）装配网关验证，装配失败时
    /// 什么都不落盘（设置文件、key 存储与引导标记保持原样，界面报「保存失败：…」
    /// 供用户改完再存），不会出现报失败但已写入的半保存状态。
    fn save_form(&self, mark_onboarded: bool) -> std::result::Result<(), String> {
        let form = self.inner.lock().expect("controller lock").form.clone();
        let previous = self.settings_store.load().unwrap_or_default();
        let mut settings = previous.clone();
        settings.provider = (!form.provider.trim().is_empty()).then(|| form.provider.trim().to_string());
        settings.model = (!form.model.trim().is_empty()).then(|| form.model.trim().to_string());
        settings.proxy = (!form.proxy.trim().is_empty()).then(|| form.proxy.trim().to_string());
        // 自定义 base URL：空串存 None（用预设自带 base URL）
        settings.base_url = (!form.base_url.trim().is_empty()).then(|| form.base_url.trim().to_string());
        if mark_onboarded {
            settings.onboarded = true;
        }
        // 候选网关配置：候选设置 + 表单里新填的 key（还没落盘）
        let mut config = GatewayConfig::resolve(&settings, &self.keystore);
        if !form.key_input.is_empty() {
            config.api_key = Some(form.key_input.clone());
        }
        // 先装配验证（不落盘）：如代理地址非法会在这里失败
        let gateway = self
            .gateway_builder
            .from_form(&config)
            .map_err(|e| format!("AI 网关装配失败：{e}"))?;
        // 装配成功后才落盘：先写设置，再写 key；key 写入失败时回滚设置文件
        self.settings_store
            .save(&settings)
            .map_err(|e| format!("设置保存失败：{e}"))?;
        if !form.key_input.is_empty() {
            if let Err(e) = self.keystore.save(&config.provider_id, &form.key_input) {
                let _ = self.settings_store.save(&previous);
                return Err(format!("key 加密保存失败：{e}"));
            }
        }
        let configured = gateway.is_configured();
        *self.gateway.write().expect("gateway lock") = Arc::new(gateway);
        let key_status = key_status_of(
            &self.keystore,
            &config.provider_id,
            settings.base_url.as_deref(),
        );
        apply(&self.inner, |g| {
            g.form.key_input.clear();
            g.key_status = key_status;
            if mark_onboarded {
                g.onboarding_visible = false;
                g.onboarding_step = OnboardingStep::Welcome;
                g.settings_feedback.clear();
            }
            if configured {
                // 配置已更新且可用：清掉“回落本地”的降级标注（S3）
                g.ai_fallback = false;
            }
        });
        Ok(())
    }

    // ---------- 智能提示（任务 3.1，S3） ----------

    /// 输入变化（命令模式下防抖查询提示候选；AI 模式收起弹层）。
    pub fn input_changed(&self, text: &str) {
        self.set_input_text(text);
        if self.mode() != InputMode::Command || text.trim().is_empty() {
            apply(&self.inner, |g| {
                if let Some(tab) = g.tabs.get_mut(g.active) {
                    tab.suggestions.clear();
                    tab.suggestion_index = 0;
                }
            });
            return;
        }
        let prefix = text.trim().to_string();
        let (generation, tab_id) = {
            let mut g = self.inner.lock().expect("controller lock");
            g.suggest_seq += 1;
            (g.suggest_seq, g.active_tab_id())
        };
        let source = Arc::clone(&self.suggest_source);
        let inner = Arc::clone(&self.inner);
        self.runtime.spawn(async move {
            // 防抖：停顿超过 SUGGEST_DEBOUNCE_MS 且无更新输入才查询
            tokio::time::sleep(std::time::Duration::from_millis(SUGGEST_DEBOUNCE_MS)).await;
            if inner.lock().expect("controller lock").suggest_seq != generation {
                return; // 已有更新的输入，本次作废
            }
            let items = source.candidates(&prefix).await;
            if inner.lock().expect("controller lock").suggest_seq != generation {
                return;
            }
            write_suggestions(&inner, tab_id, items, false);
            // 签名库缓存无命中时后台已启动探测（毫秒级候选不等待 PowerShell）：
            // 定时重查写入候选，直到探测结束（probe_pending 为假）或输入已变
            for _ in 0..SUGGEST_PROBE_RETRIES {
                if !source.probe_pending() {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(SUGGEST_PROBE_RETRY_MS)).await;
                if inner.lock().expect("controller lock").suggest_seq != generation {
                    return;
                }
                let items = source.candidates(&prefix).await;
                if inner.lock().expect("controller lock").suggest_seq != generation {
                    return;
                }
                write_suggestions(&inner, tab_id, items, true);
            }
        });
    }

    /// 键盘/点击选择候选（上下移动；循环）。
    pub fn suggestion_move(&self, delta: isize) {
        apply(&self.inner, |g| {
            let Some(tab) = g.tabs.get_mut(g.active) else {
                return;
            };
            let count = tab.suggestions.len();
            if count == 0 {
                return;
            }
            let current = tab.suggestion_index as isize;
            let next = (current + delta).rem_euclid(count as isize);
            tab.suggestion_index = next as usize;
        });
    }

    /// 采纳选中候选：补全到输入框并收起弹层（先补全再回车，S3）。
    /// 补全只动命令名，已输入的参数保留（见 `completed_text`）。
    pub fn suggestion_commit(&self) {
        let selected = self.take_selected_suggestion();
        if let Some(text) = selected {
            let current = self.input_text();
            self.set_input_text(completed_text(&current, &text));
        }
    }

    /// 取出当前选中的候选文本并收起弹层（无候选时 None）。
    fn take_selected_suggestion(&self) -> Option<String> {
        let mut g = self.inner.lock().expect("controller lock");
        let active = g.active;
        let tab = g.tabs.get_mut(active)?;
        if tab.suggestions.is_empty() {
            return None;
        }
        let index = tab.suggestion_index.min(tab.suggestions.len() - 1);
        let text = tab.suggestions[index].text.clone();
        tab.suggestions.clear();
        tab.suggestion_index = 0;
        Some(text)
    }

    /// 点击指定候选（等价采纳该候选）。
    pub fn suggestion_select(&self, index: usize) {
        apply(&self.inner, |g| {
            if let Some(tab) = g.tabs.get_mut(g.active) {
                tab.suggestion_index = index;
            }
        });
        self.suggestion_commit();
    }

    /// 当前标签的提示候选快照（绑定层与测试用）。
    /// 注意：std Mutex 不可重入，锁内用局部 active 访问，不得嵌套调 active_index()。
    pub fn active_suggestions(&self) -> Vec<SuggestionItem> {
        let g = self.inner.lock().expect("controller lock");
        g.tabs
            .get(g.active)
            .map(|t| t.suggestions.clone())
            .unwrap_or_default()
    }

    /// 当前选中的候选下标。
    pub fn active_suggestion_index(&self) -> usize {
        let g = self.inner.lock().expect("controller lock");
        g.tabs.get(g.active).map(|t| t.suggestion_index).unwrap_or(0)
    }

    pub fn active_index(&self) -> usize {
        self.inner.lock().expect("controller lock").active
    }

    pub fn tab_count(&self) -> usize {
        self.inner.lock().expect("controller lock").tabs.len()
    }

    pub fn active_tab(&self) -> Option<TabState> {
        let g = self.inner.lock().expect("controller lock");
        g.tabs.get(g.active).cloned()
    }

    pub fn tab(&self, index: usize) -> Option<TabState> {
        self.inner.lock().expect("controller lock").tabs.get(index).cloned()
    }

    // ---------- 标签基础（多标签生命周期在 4.1 完善） ----------

    /// 新建标签页并激活：创建核心会话。
    pub fn new_tab(&self) {
        let session_id = self.engine.create_session();
        apply(&self.inner, |g| {
            let index = g.tabs.len() + 1;
            let tab_id = g.next_tab_id;
            g.next_tab_id += 1;
            g.tabs.push(TabState {
                id: tab_id,
                session_id,
                title: format!("标签 {index}"),
                cwd_label: "默认目录".into(),
                cards: Vec::new(),
                output_command: String::new(),
                output_lines: Vec::new(),
                output_rows: Vec::new(),
                output_phase: OutputPhase::Idle,
                history: Vec::new(),
                generating: false,
                last_ai_request: None,
                executing: false,
                pending_execution: None,
                suggestions: Vec::new(),
                suggestion_index: 0,
                notice: None,
                diagnosis: None,
                last_diagnosis_input: None,
            });
            g.active = g.tabs.len() - 1;
            // 切到新标签：之前挂起的关闭确认请求不再有效
            g.pending_close = None;
        });
    }

    /// 切换激活标签（切走时取消挂起的关闭确认请求）。
    pub fn select_tab(&self, index: usize) {
        apply(&self.inner, |g| {
            if index < g.tabs.len() {
                if g.active != index {
                    g.pending_close = None;
                }
                g.active = index;
            }
        });
    }

    /// 待确认关闭的标签下标（S7：关闭执行中标签需确认；由稳定 id 换算为
    /// 当前列表下标，供界面定位确认弹窗对应的标签）。
    pub fn pending_close_tab(&self) -> Option<usize> {
        let g = self.inner.lock().expect("controller lock");
        g.pending_close.and_then(|tab_id| g.tab_index_of(tab_id))
    }

    /// 关闭标签（S7）：有执行中任务时进入待确认（不立即移除）；
    /// 否则直接移除。只剩一个标签时移除后补一个新的保持至少一个。
    pub fn close_tab(&self, index: usize) {
        let tab_id = {
            let g = self.inner.lock().expect("controller lock");
            match g.tabs.get(index) {
                Some(tab) if tab.executing => tab.id,
                Some(tab) => {
                    let tab_id = tab.id;
                    drop(g);
                    self.remove_tab(tab_id);
                    return;
                }
                None => return,
            }
        };
        apply(&self.inner, |g| {
            g.pending_close = Some(tab_id);
        });
    }

    /// 关闭确认（S7）：close=true 中止该标签执行中任务并移除标签；
    /// close=false 取消关闭。执行中止的历史由核心执行器以已中止写入。
    /// 挂起的标签按稳定 id 记录：期间其他标签被关不影响本次确认的目标。
    pub fn confirm_close_tab(&self, close: bool) {
        let tab_id = {
            let mut g = self.inner.lock().expect("controller lock");
            g.pending_close.take()
        };
        if !close {
            return;
        }
        let Some(tab_id) = tab_id else {
            return;
        };
        // 中止该标签的执行任务（若仍在跑；abort 异步完成，历史由核心写入）
        let aborter = {
            let mut g = self.inner.lock().expect("controller lock");
            g.executors.remove(&tab_id).map(|(_, a)| a)
        };
        if let Some(aborter) = aborter {
            self.runtime.spawn(async move {
                aborter.abort().await;
            });
        }
        self.remove_tab(tab_id);
    }

    /// 移除标签（按稳定标签 id）：调整活动索引与执行句柄；标签全部关闭时
    /// 补一个新标签。
    ///
    /// 活动索引修正：关闭活动标签之前的标签时 active 减 1（保持原活动标签）；
    /// 关闭活动标签本身或之后的标签时 active 不动（越界则夹回末尾）。
    fn remove_tab(&self, tab_id: u64) {
        apply(&self.inner, |g| {
            let Some(index) = g.tab_index_of(tab_id) else {
                return;
            };
            g.tabs.remove(index);
            g.executors.remove(&tab_id);
            if g.pending_close == Some(tab_id) {
                g.pending_close = None;
            }
            if index < g.active {
                g.active -= 1;
            } else if g.active >= g.tabs.len() {
                g.active = g.tabs.len().saturating_sub(1);
            }
        });
        if self.tab_count() == 0 {
            self.new_tab();
        }
    }

    // ---------- AI 生成流（任务 2.1，S1） ----------

    /// 提交一条中文需求给 AI 生成命令卡片（「AI 需求」模式回车，S1/S10）。
    ///
    /// - AI 结构化生成成功 → 新命令卡片（命令、逐段解释、风险标签，待执行）；
    /// - AI 请求阶段失败（未配 key、断网等）→ 回落本地速查库，卡片标注
    ///   「本地模式」（proposal 降级路径）；
    /// - 流式中断 → 卡片保留已收内容（partial），状态「生成中断」（S5，
    ///   重试入口在任务 3.3 接入）。
    pub fn submit_ai_request(&self, request: &str) {
        let request_text = request.trim().to_string();
        if request_text.is_empty() {
            return;
        }
        // 发起时的标签：卡片落回这个标签（期间切标签也不会写错）
        let tab_id = match self.inner.lock().expect("controller lock").active_tab_id() {
            Some(id) => id,
            None => return,
        };
        let gateway = self.gateway();
        let inner = Arc::clone(&self.inner);
        self.runtime.spawn(async move {
            // 生成中：流式进度指示（任务 2.1「流式生成状态」）
            apply(&inner, |g| {
                if let Some(tab) = g.tab_mut(tab_id) {
                    tab.generating = true;
                    // 新一轮请求开始：清掉上一条界面提示
                    tab.notice = None;
                    tab.last_ai_request = Some(request_text.clone());
                }
            });
            let outcome = gateway.generate_command(&request_text).await;
            // 降级回落标注：AI 成功可用 → 清掉；请求阶段失败回落本地 → 标注（S3）
            let fallback_flag = match &outcome {
                Ok(GenerationOutcome::Ai(_)) => Some(false),
                Ok(GenerationOutcome::Local(_)) => Some(true),
                _ => None,
            };
            apply(&inner, |g| {
                if let Some(flag) = fallback_flag {
                    g.ai_fallback = flag;
                }
                let id = g.next_card_id;
                g.next_card_id += 1;
                let Some(tab) = g.tab_mut(tab_id) else {
                    // 标签已关闭：生成结果丢弃（不会落到别的标签）
                    return;
                };
                tab.generating = false;
                let card = match outcome {
                    Ok(GenerationOutcome::Ai(generated)) => Card {
                        id,
                        command: generated.command,
                        segments: generated
                            .segments
                            .into_iter()
                            .map(|s| CardSegment {
                                part: s.part,
                                explanation: s.explanation,
                            })
                            .collect(),
                        risk_tags: generated.risk_tags,
                        status: CardStatus::Ready,
                        local_mode: false,
                        partial: String::new(),
                        is_fix: false,
                    },
                    Ok(GenerationOutcome::Local(local)) => {
                        // proposal：key 无效仍在使用 AI 时，卡片区域给出「key 无效，
                        // 去设置」的明确提示（认证失败回落本地）；其它失败类别沿用
                        // 本地模式标注与速查库命中/未命中口径。
                        let auth_failed = local.failure_kind == RequestFailureKind::Auth;
                        if auth_failed {
                            tab.notice = Some(AUTH_INVALID_NOTICE.to_string());
                        }
                        let Some(entry) = local.entries.first() else {
                            // 速查库未命中：不建卡片，给界面可见提示（生成指示已收起）
                            if !auth_failed {
                                tab.notice = Some(LOCAL_NOT_FOUND_NOTICE.to_string());
                            }
                            return;
                        };
                        let classification = win_ps_core::classify(entry.command);
                        Card {
                            id,
                            command: entry.command.to_string(),
                            segments: vec![CardSegment {
                                part: entry.command.to_string(),
                                explanation: entry.explanation.to_string(),
                            }],
                            risk_tags: vec![risk_label(classification.level).to_string()],
                            status: CardStatus::Ready,
                            local_mode: true,
                            partial: String::new(),
                            is_fix: false,
                        }
                    }
                    Ok(GenerationOutcome::Interrupted { partial }) => Card {
                        id,
                        command: String::new(),
                        segments: Vec::new(),
                        risk_tags: Vec::new(),
                        status: CardStatus::Interrupted,
                        local_mode: false,
                        partial,
                        is_fix: false,
                    },
                    // 结构化解析两次失败（罕见）：无卡片，给界面可见提示（生成指示收起）
                    Err(_) => {
                        tab.notice = Some(PARSE_FAILED_NOTICE.to_string());
                        return;
                    }
                };
                tab.cards.push(card);
            });
        });
    }

    /// 重试 AI 生成（S5）：移除断流卡片（已收内容仅在旧卡片），用原始
    /// 需求重新发起生成；不新增重复录入。
    pub fn retry_generation(&self) {
        let request = {
            let mut g = self.inner.lock().expect("controller lock");
            let active = g.active;
            let tab = match g.tabs.get_mut(active) {
                Some(t) => t,
                None => return,
            };
            // 移除断流卡片（重试后旧内容不再展示，避免重复录入）
            tab.cards
                .retain(|card| card.status != CardStatus::Interrupted);
            tab.last_ai_request.clone()
        };
        if let Some(request) = request {
            self.submit_ai_request(&request);
        }
    }

    // ---------- 输入提交（Enter 行为由模式决定，S10） ----------

    /// 输入区回车提交：AI 模式交给 AI 生成命令卡片；命令模式先按选中候选
    /// 补全到输入框（保留已输入参数）再回车经安全闸门执行（S3/S9/S10）。
    /// 提交后清空输入框。
    pub fn submit_input(&self) {
        let text = self.input_text();
        let trimmed = text.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        match self.mode() {
            InputMode::Ai => self.submit_ai_request(&trimmed),
            InputMode::Command => {
                // 采纳候选与回车是同一次动作：补全后立即执行（不把整段输入换成
                // 候选文本后停下来等第二次回车，参数也不丢），弹层收起。
                let command = self.complete_selected_suggestion(&trimmed);
                self.execute_command(&command, CommandSource::User, false, None);
            }
        }
        self.set_input_text("");
    }

    /// 命令模式回车时采纳选中候选：取当前候选与已输入文本合成补全后的命令；
    /// 无候选时返回原输入。
    fn complete_selected_suggestion(&self, typed: &str) -> String {
        match self.take_selected_suggestion() {
            Some(text) => completed_text(typed, &text),
            None => typed.to_string(),
        }
    }

    // ---------- 执行管道（tokio 桥接核心，S2） ----------

    /// 提交一条命令执行（AI 卡片与命令模式共用，同走安全闸门）。
    ///
    /// `confirmed=false` 时「需确认」及以上分级进入待确认状态（不执行、
    /// 不写历史）；`confirmed=true` 表示用户已在确认弹窗确认。
    pub fn execute_command(
        &self,
        command: &str,
        source: CommandSource,
        confirmed: bool,
        card_id: Option<u64>,
    ) {
        let (session_id, tab_id) = {
            let g = self.inner.lock().expect("controller lock");
            match g.tabs.get(g.active) {
                Some(tab) => (tab.session_id.clone(), tab.id),
                None => return,
            }
        };
        let inner = Arc::clone(&self.inner);
        let engine = Arc::clone(&self.engine);
        let gateway = self.gateway();
        let req = ExecutionRequest {
            session_id,
            command: command.to_string(),
            source,
            confirmed,
        };
        let command_text = command.to_string();
        self.runtime.spawn(async move {
            match engine.submit_streaming(&req).await {
                Ok(started) => {
                    let aborter = started.execution;
                    let generation = {
                        let mut g = inner.lock().expect("controller lock");
                        g.executor_seq += 1;
                        let generation = g.executor_seq;
                        g.executors.insert(tab_id, (generation, aborter.clone()));
                        generation
                    };
                    begin_streaming(&inner, tab_id, &command_text, card_id);
                    let mut events = started.events;
                    let mut meta: Option<ExecutionMeta> = None;
                    while let Some(event) = events.recv().await {
                        match event {
                            ExecEvent::Output { stream, line } => {
                                push_output(&inner, tab_id, stream, line);
                            }
                            ExecEvent::Finished(m) => {
                                meta = Some(m);
                                break;
                            }
                        }
                    }
                    clear_aborter(&inner, tab_id, generation);
                    if let Some(meta) = meta {
                        finish_streaming(&engine, &inner, tab_id, card_id, &meta);
                        // S4/S11：失败（非中止）自动诊断——本地规则优先，AI 兑底；
                        // 不可用时显示提示，不出空卡片。
                        if !meta.aborted && meta.exit_code != Some(0) {
                            spawn_diagnosis(
                                &gateway,
                                &inner,
                                tab_id,
                                &command_text,
                                meta.exit_code,
                            );
                        }
                    }
                }
                Err(CoreError::ConfirmationRequired { level, consequence }) => {
                    require_confirmation(
                        &inner,
                        tab_id,
                        command_text,
                        source,
                        card_id,
                        level,
                        consequence,
                    );
                }
                Err(e) => {
                    // 入口错误（空命令 / 未知会话等）：不改变输出区状态，
                    // 但要给用户可见反馈（不静默失败）。
                    apply(&inner, |g| {
                        if let Some(tab) = g.tab_mut(tab_id) {
                            tab.notice = Some(format!("执行失败：{e}"));
                        }
                    });
                }
            }
        });
    }

    /// 确认待确认的执行（二次确认弹窗「仍要执行」，S2/S9）。
    pub fn confirm_execute(&self) {
        let pending = {
            let mut g = self.inner.lock().expect("controller lock");
            let active = g.active;
            g.tabs.get_mut(active).and_then(|t| t.pending_execution.take())
        };
        if let Some(pending) = pending {
            self.execute_command(&pending.command, pending.source, true, pending.card_id);
        }
    }

    /// 取消待确认的执行（不执行、不写历史；卡片回「待执行」，S9）。
    pub fn cancel_execute(&self) {
        apply(&self.inner, |g| {
            if let Some(tab) = g.tabs.get_mut(g.active) {
                if let Some(pending) = tab.pending_execution.take() {
                    if let Some(card_id) = pending.card_id {
                        if let Some(card) = tab.card_mut(card_id) {
                            card.status = CardStatus::Ready;
                        }
                    }
                }
            }
        });
    }

    /// 停止执行中的命令（输出区停止入口，S8）。
    pub fn stop_execution(&self) {
        let aborter = {
            let mut g = self.inner.lock().expect("controller lock");
            let tab_id = g.active_tab_id();
            tab_id
                .and_then(|id| g.executors.remove(&id))
                .map(|(_, a)| a)
        };
        if let Some(aborter) = aborter {
            self.runtime.spawn(async move {
                aborter.abort().await;
            });
        }
    }

    /// 卡片「执行」按钮（S2）：以 AI 来源提交（来源仅作记录，闸门同规则）。
    pub fn execute_card(&self, card_id: u64) {
        let command = {
            let g = self.inner.lock().expect("controller lock");
            let tab = match g.tabs.get(g.active) {
                Some(t) => t,
                None => return,
            };
            match tab.card(card_id) {
                Some(card)
                    if matches!(
                        card.status,
                        CardStatus::Ready
                            | CardStatus::Failed
                            | CardStatus::Aborted
                            | CardStatus::AwaitingConfirmation
                    ) =>
                {
                    card.command.clone()
                }
                _ => return,
            }
        };
        self.execute_command(&command, CommandSource::Ai, false, Some(card_id));
    }

    /// 执行诊断给出的修复命令（S4）：待确认卡片呈现、不自动执行，点击后
    /// 同走安全闸门（需确认及以上二次确认）。
    pub fn execute_fix(&self, index: usize) {
        let command = {
            let g = self.inner.lock().expect("controller lock");
            let active = g.active;
            g.tabs
                .get(active)
                .and_then(|t| t.diagnosis.as_ref())
                .and_then(|d| d.fixes.get(index))
                .map(|f| f.command.clone())
        };
        if let Some(command) = command {
            self.execute_command(&command, CommandSource::Ai, false, None);
        }
    }

    /// 重试失败诊断（P1-10）：诊断流式中断保留已收内容与重试入口，重试按
    /// 上次诊断输入（命令、退出码、报错文本）重新走诊断路由（本地优先，
    /// AI 兑底），完成后替换当前诊断视图。
    pub fn retry_diagnosis(&self) {
        let (tab_id, input) = {
            let g = self.inner.lock().expect("controller lock");
            match g.tabs.get(g.active) {
                Some(tab) => (tab.id, tab.last_diagnosis_input.clone()),
                None => return,
            }
        };
        let Some(input) = input else {
            return;
        };
        let gateway = self.gateway();
        let inner = Arc::clone(&self.inner);
        self.runtime.spawn(async move {
            diagnose(gateway, inner, tab_id, input).await;
        });
    }
}

// ---------- 状态落定（在 tokio 任务中调用；apply 保证锁外通知） ----------

fn begin_streaming(inner: &Arc<Mutex<Inner>>, tab_id: u64, command: &str, card_id: Option<u64>) {
    apply(inner, |g| {
        let Some(tab) = g.tab_mut(tab_id) else {
            return;
        };
        tab.pending_execution = None;
        tab.diagnosis = None; // 新执行开始，清掉上一次的失败诊断
        tab.last_diagnosis_input = None;
        tab.notice = None; // 新执行开始，清掉上一条界面提示
        tab.output_command = command.to_string();
        tab.output_lines.clear();
        tab.output_rows.clear();
        tab.output_phase = OutputPhase::Streaming;
        tab.executing = true;
        if let Some(card_id) = card_id {
            if let Some(card) = tab.card_mut(card_id) {
                card.status = CardStatus::Executing;
            }
        }
    });
}

fn push_output(inner: &Arc<Mutex<Inner>>, tab_id: u64, stream: StreamKind, line: String) {
    apply(inner, |g| {
        let Some(tab) = g.tab_mut(tab_id) else {
            return;
        };
        // stderr 行加前缀区分（合并展示；诊断取报错文本时按前缀聚合）
        match stream {
            StreamKind::Stderr => tab.output_lines.push(format!("[stderr] {line}")),
            StreamKind::Stdout => tab.output_lines.push(line),
        }
    });
}

fn finish_streaming(
    engine: &Arc<CoreEngine>,
    inner: &Arc<Mutex<Inner>>,
    tab_id: u64,
    card_id: Option<u64>,
    meta: &ExecutionMeta,
) {
    apply(inner, |g| {
        let Some(tab) = g.tab_mut(tab_id) else {
            // 标签已关闭（含确认关闭中止中的标签）：完成事件不再写任何标签
            return;
        };
        tab.executing = false;
        tab.output_phase = if meta.aborted {
            OutputPhase::Aborted
        } else {
            match meta.exit_code {
                Some(0) => OutputPhase::Succeeded,
                other => OutputPhase::Failed(other),
            }
        };
        if let Some(card_id) = card_id {
            if let Some(card) = tab.card_mut(card_id) {
                card.status = if meta.aborted {
                    CardStatus::Aborted
                } else {
                    match meta.exit_code {
                        Some(0) => CardStatus::Succeeded,
                        _ => CardStatus::Failed,
                    }
                };
            }
        }
        // 完成后表格化渲染（结构化输出转表格，解析失败退回等宽文本）
        tab.output_rows = parse_rows(&tab.output_lines);
        // 完成后刷新历史侧栏与工作目录展示（会话状态只读查询）
        refresh_history_locked(engine, tab);
        refresh_cwd_locked(engine, tab);
    });
}

/// 发起失败诊断（S4/S11）：读输出区报错文本（stderr 行）→ route_diagnosis
///（本地规则优先，AI 兑底）→ 写入标签诊断视图；不可用时显示提示不出空卡片。
fn spawn_diagnosis(
    gateway: &Arc<AiGateway>,
    inner: &Arc<Mutex<Inner>>,
    tab_id: u64,
    command: &str,
    exit_code: Option<i32>,
) {
    let (input, gateway) = {
        let g = inner.lock().expect("controller lock");
        let error_text = g
            .tabs
            .iter()
            .find(|t| t.id == tab_id)
            .map(|t| {
                t.output_lines
                    .iter()
                    .filter(|l| l.starts_with("[stderr] "))
                    .map(|l| l.trim_start_matches("[stderr] ").to_string())
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        (
            DiagnosisInput {
                command: command.to_string(),
                exit_code,
                error_text,
            },
            Arc::clone(gateway),
        )
    };
    // 记下本次诊断输入：诊断流式中断的「重试」入口复用它重走诊断路由（P1-10）
    if let Some(tab) = inner.lock().expect("controller lock").tab_mut(tab_id) {
        tab.last_diagnosis_input = Some(input.clone());
    }
    let inner = Arc::clone(inner);
    tokio::spawn(async move {
        diagnose(gateway, inner, tab_id, input).await;
    });
}

/// 跑一次诊断路由并写入标签诊断视图（本地规则优先，AI 兑底；不可用时显示
/// 提示不出空卡片；流式中断保留已收内容并标记 interrupted 走重试入口，P1-10）。
async fn diagnose(
    gateway: Arc<AiGateway>,
    inner: Arc<Mutex<Inner>>,
    tab_id: u64,
    input: DiagnosisInput,
) {
    let (view, ai_fallback) = match route_diagnosis(&gateway, &input).await {
        RoutedDiagnosis::Local(local) => (
            DiagnosisView {
            cause: local.summary,
            suggestion: match &local.similar_command {
                Some(sim) => format!("{} 建议改用：{}", local.suggestion, sim),
                None => local.suggestion.clone(),
            },
            unavailable: false,
            interrupted: false,
            fixes: local
                .similar_command
                .map(|sim| {
                    vec![FixSuggestion {
                        command: sim,
                        explanation: "修正后的命令".into(),
                    }]
                })
                .unwrap_or_default(),
        },
            None,
        ),
        // AI 诊断兜底成功：AI 可用，清掉降级回落标注（S3）
        RoutedDiagnosis::Ai(ai) => (
            DiagnosisView {
            cause: ai.cause,
            suggestion: String::new(),
            unavailable: false,
            interrupted: false,
            fixes: ai
                .fix_commands
                .into_iter()
                .map(|f| FixSuggestion {
                    command: f.command,
                    explanation: f.explanation,
                })
                .collect(),
        },
            Some(false),
        ),
        // 诊断场景的 AI 兜底失败同样标注本地模式（proposal：降级状态提示）
        RoutedDiagnosis::Unavailable { reason } => (
            DiagnosisView {
            cause: "AI 诊断不可用".into(),
            suggestion: reason,
            unavailable: true,
            interrupted: false,
            fixes: Vec::new(),
        },
            Some(true),
        ),
        // 流式中断不是「AI 诊断不可用」（P1-10）：保留已收内容，走重试入口
        //（同命令卡片断流口径），不显示不可用提示
        RoutedDiagnosis::Interrupted { partial } => (
            DiagnosisView {
            cause: "AI 诊断流式中断".into(),
            suggestion: if partial.is_empty() {
                "已中断，可重试。".into()
            } else {
                format!("已收到部分内容：{partial}")
            },
            unavailable: false,
            interrupted: true,
            fixes: Vec::new(),
        },
            None,
        ),
    };
    apply(&inner, |g| {
        if let Some(flag) = ai_fallback {
            g.ai_fallback = flag;
        }
        if let Some(tab) = g.tab_mut(tab_id) {
            tab.diagnosis = Some(view);
        }
    });
}

fn require_confirmation(
    inner: &Arc<Mutex<Inner>>,
    tab_id: u64,
    command: String,
    source: CommandSource,
    card_id: Option<u64>,
    level: RiskLevel,
    consequence: String,
) {
    apply(inner, |g| {
        let Some(tab) = g.tab_mut(tab_id) else {
            return;
        };
        tab.pending_execution = Some(PendingExec {
            command: command.clone(),
            source,
            card_id,
            level,
            consequence,
        });
        if let Some(card_id) = card_id {
            if let Some(card) = tab.card_mut(card_id) {
                card.status = CardStatus::AwaitingConfirmation;
            }
        }
    });
}

fn clear_aborter(inner: &Arc<Mutex<Inner>>, tab_id: u64, generation: u64) {
    let mut g = inner.lock().expect("controller lock");
    // 仅当代次匹配才移除（stop 已移除或新执行已覆盖时跳过）
    if g.executors.get(&tab_id).map(|(gen, _)| *gen) == Some(generation) {
        g.executors.remove(&tab_id);
    }
}

fn refresh_history_locked(engine: &CoreEngine, tab: &mut TabState) {
    if let Ok(entries) = engine.recent_history(Some(&tab.session_id), 50) {
        tab.history = entries.iter().map(HistoryItem::from_entry).collect();
    }
}

fn refresh_cwd_locked(engine: &CoreEngine, tab: &mut TabState) {
    if let Ok(state) = engine.session_state(&tab.session_id) {
        tab.cwd_label = match state.cwd {
            Some(cwd) => cwd.display().to_string(),
            None => "默认目录".into(),
        };
    }
}

/// 风险分级 → 中文风险标签（本地模式卡片与确认弹窗展示共用同一映射）。
pub fn risk_label(level: RiskLevel) -> &'static str {
    match level {
        RiskLevel::Safe => "安全",
        RiskLevel::NeedsConfirmation => "需确认",
        RiskLevel::Dangerous => "危险",
    }
}

/// 候选补全：把已输入文本与选中的候选合成补全后的输入文本。
///
/// - 候选是已输入内容的延伸（`Get-Proc` → `Get-Process`、`git st` → `git status`）：
///   整段采纳候选；
/// - 已输入参数（输入含多个 token）：只把命令名（首个 token）补全为候选的命令名，
///   已输入参数原样保留（`Get-ChildItem C:\Windows` 不动、`Get-Chi C:\Windows` →
///   `Get-ChildItem C:\Windows`）；候选自带参数且输入参数是其前缀时一并补全；
/// - 候选与输入不同前缀：原样保留输入（不覆盖用户已写的内容）。
fn completed_text(typed: &str, candidate: &str) -> String {
    let typed = typed.trim();
    let candidate = candidate.trim();
    if typed.is_empty() || candidate.is_empty() {
        return candidate.to_string();
    }
    let lower_typed = typed.to_lowercase();
    let lower_candidate = candidate.to_lowercase();
    if lower_candidate.starts_with(&lower_typed) {
        return candidate.to_string();
    }
    let (typed_head, typed_rest) = split_head(typed);
    let (cand_head, cand_rest) = split_head(candidate);
    let cand_head_lower = cand_head.to_lowercase();
    if typed_rest.is_empty() {
        // 输入只有命令名：候选命令名以输入为首缀时采纳候选整段
        if cand_head_lower.starts_with(&typed_head.to_lowercase()) {
            return candidate.to_string();
        }
        return typed.to_string();
    }
    // 输入带参数：命令名以输入命令名为前缀时只替换命令名，参数保留
    if cand_head_lower.starts_with(&typed_head.to_lowercase()) {
        let rest = if !cand_rest.is_empty()
            && cand_rest
                .to_lowercase()
                .starts_with(&typed_rest.to_lowercase())
        {
            cand_rest
        } else {
            typed_rest
        };
        return format!("{cand_head} {rest}");
    }
    typed.to_string()
}

/// 拆出首个空白分隔的 token（命令名）与其余参数文本。
fn split_head(text: &str) -> (&str, &str) {
    match text.split_once(char::is_whitespace) {
        Some((head, rest)) => (head, rest.trim_start()),
        None => (text, ""),
    }
}
