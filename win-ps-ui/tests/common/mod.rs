//! 集成测试共享夹具：脚本化 mock provider（与 core 测试同形）、临时目录、
//! 控制器装配、状态轮询等待。

#![allow(dead_code)] // 各测试只用到本模块项的子集

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use win_ps_core::ai::gateway::{provider_preset, AiGateway, GatewayConfig};
use win_ps_core::ai::{AiError, BoxFuture, ChatMessage, ChatOptions, Provider};
use win_ps_core::keystore::ApiKeyStore;
use win_ps_core::settings::{AppSettings, SettingsStore};
use win_ps_core::shell::ShellExecutable;
use win_ps_core::CoreEngine;
use win_ps_ui::suggest::{SuggestSource, SuggestionItem};
use win_ps_ui::{
    Card, Controller, ControllerConfig, DiagnosisView, GatewayBuilder, OutputPhase, PendingExec,
    TabState,
};

/// 合法的结构化生成输出（与 core 测试同形）。
pub const GOOD_JSON: &str = r#"{"command":"netstat -ano | findstr :80","explanations":[{"part":"netstat -ano","explanation":"列出所有连接与监听端口及对应 PID"},{"part":"|","explanation":"把前一段输出传给后一段处理"},{"part":"findstr :80","explanation":"筛选包含 :80 的行，即 80 端口相关连接"}],"risk_tags":["安全"]}"#;

/// AI 诊断 JSON 响应（与 core parse_ai_diagnosis 同形）。
pub const GOOD_DIAGNOSE_JSON: &str = r#"{"cause":"命令以退出码 7 结束，表示执行失败。","fix_commands":[{"command":"Write-Output 'fix applied'","explanation":"验证修复命令执行"}]}"#;

/// 脚本化 mock provider：按脚本逐次返回（增量序列或错误），并记录每次收到的
/// 消息；成功响应把增量逐段交给 `on_delta`（与真实 provider 流式行为一致）。
pub struct MockProvider {
    script: Mutex<VecDeque<Result<Vec<String>, AiError>>>,
    calls: Mutex<Vec<Vec<ChatMessage>>>,
}

impl MockProvider {
    pub fn new(script: Vec<Result<Vec<String>, AiError>>) -> Arc<Self> {
        Arc::new(Self {
            script: Mutex::new(script.into()),
            calls: Mutex::new(Vec::new()),
        })
    }

    pub fn call_count(&self) -> usize {
        self.calls.lock().unwrap().len()
    }

    pub fn last_messages(&self) -> Vec<ChatMessage> {
        self.calls
            .lock()
            .unwrap()
            .last()
            .cloned()
            .unwrap_or_default()
    }
}

impl Provider for MockProvider {
    fn name(&self) -> &'static str {
        "mock"
    }

    fn chat_stream<'a>(
        &'a self,
        messages: &'a [ChatMessage],
        _options: &'a ChatOptions,
        on_delta: &'a mut (dyn FnMut(&str) + Send),
    ) -> BoxFuture<'a, Result<String, AiError>> {
        self.calls.lock().unwrap().push(messages.to_vec());
        let item = self.script.lock().unwrap().pop_front();
        Box::pin(async move {
            match item {
                Some(Ok(deltas)) => {
                    for d in &deltas {
                        on_delta(d);
                    }
                    Ok(deltas.concat())
                }
                Some(Err(e)) => Err(e),
                None => panic!("mock 脚本耗尽"),
            }
        })
    }
}

/// 用脚本化 mock provider 装配网关。
pub fn mock_gateway(script: Vec<Result<Vec<String>, AiError>>) -> (AiGateway, Arc<MockProvider>) {
    let mock = MockProvider::new(script);
    let gateway = AiGateway::from_provider(mock.clone(), "mock-model");
    (gateway, mock)
}

/// 测试用网关装配器：把核心网关装配换回 mock provider。
///
/// - `always_configured = true`：ui-main 旧夹具口径（未配设置也当 AI 可用，
///   不改变旧行为）；
/// - `always_configured = false`：按真实口径判定——已保存的 provider + keystore
///   里同 provider 的 key 才算已配置（保存设置后即时生效的断言用）。
/// 连通测试（`from_form`）按表单值：填了 key 且 provider 是内置预设才算可测。
pub struct MockGatewayBuilder {
    mock: Arc<MockProvider>,
    always_configured: bool,
}

impl GatewayBuilder for MockGatewayBuilder {
    fn from_saved(&self, settings: &AppSettings, keystore: &ApiKeyStore) -> Result<AiGateway, win_ps_core::CoreError> {
        let configured = self.always_configured || saved_configured(settings, keystore);
        Ok(gateway_for(&self.mock, configured))
    }

    fn from_form(&self, config: &GatewayConfig) -> Result<AiGateway, win_ps_core::CoreError> {
        let has_key = config.api_key.as_deref().map(|k| !k.is_empty()).unwrap_or(false);
        let known = provider_preset(&config.provider_id).is_some();
        Ok(gateway_for(&self.mock, has_key && known))
    }
}

/// 已保存设置是否构成「AI 已配置」（与核心 `GatewayConfig::resolve` 同口径）。
fn saved_configured(settings: &AppSettings, keystore: &ApiKeyStore) -> bool {
    let Some(provider) = settings
        .provider
        .as_deref()
        .filter(|p| provider_preset(p).is_some())
    else {
        return false;
    };
    keystore
        .load()
        .ok()
        .flatten()
        .map(|k| k.provider == provider)
        .unwrap_or(false)
}

fn gateway_for(mock: &Arc<MockProvider>, configured: bool) -> AiGateway {
    if configured {
        AiGateway::from_provider(mock.clone(), "mock-model")
    } else {
        AiGateway::from_config(&GatewayConfig {
            provider_id: String::new(),
            model: String::new(),
            proxy: None,
            api_key: None,
        })
        .expect("空配置网关构造必成功")
    }
}

/// 进程内唯一的临时目录（tag + pid + 纳秒时间戳），已创建。
pub fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "win-ps-ui-{}-{}-{}",
        tag,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// shell 探测缓存（多测试复用，避免逐个测试重复启动验证）。
fn cached_shell() -> ShellExecutable {
    static SHELL: OnceLock<ShellExecutable> = OnceLock::new();
    SHELL
        .get_or_init(|| win_ps_core::resolve_shell_from_env().expect("shell must resolve in test env"))
        .clone()
}

/// 可注入提示源：记录调用前缀（防抖断言用），按脚本/固定候选返回。
pub struct MockSuggestSource {
    pub candidates: Vec<SuggestionItem>,
    pub calls: Mutex<Vec<String>>,
}

impl MockSuggestSource {
    pub fn new(candidates: Vec<SuggestionItem>) -> Arc<Self> {
        Arc::new(Self {
            candidates,
            calls: Mutex::new(Vec::new()),
        })
    }

    pub fn last_prefix(&self) -> String {
        self.calls.lock().unwrap().last().cloned().unwrap_or_default()
    }
}

impl SuggestSource for MockSuggestSource {
    fn candidates(&self, prefix: &str) -> BoxFuture<'_, Vec<SuggestionItem>> {
        self.calls.lock().unwrap().push(prefix.to_string());
        let candidates = self.candidates.clone();
        Box::pin(async move { candidates })
    }
}

/// 装配测试控制器：真执行内核（临时历史库）+ mock AI 网关 + mock 提示源；
/// 已建一个标签。
pub fn make_controller(
    script: Vec<Result<Vec<String>, AiError>>,
) -> (Arc<Controller>, Arc<MockProvider>) {
    make_controller_with_suggest(script, MockSuggestSource::new(vec![]))
}

/// 装配测试控制器并额外返回历史库（S7 断言全局历史 aborted 记录用）。
pub fn make_controller_with_history(
    script: Vec<Result<Vec<String>, AiError>>,
) -> (Arc<Controller>, Arc<MockProvider>, Arc<win_ps_core::history::HistoryStore>) {
    make_controller_full(script, MockSuggestSource::new(vec![]))
}

/// 装配测试控制器并注入指定提示源。
pub fn make_controller_with_suggest(
    script: Vec<Result<Vec<String>, AiError>>,
    suggest_source: Arc<MockSuggestSource>,
) -> (Arc<Controller>, Arc<MockProvider>) {
    let (controller, mock, _history) = make_controller_full(script, suggest_source);
    (controller, mock)
}

/// 统一装配：真执行内核（临时历史库）+ mock AI 网关 + 指定提示源；已建一个标签。
///
/// ui-main 旧夹具：AI 网关总是可用（mock），设置存储标记已引导（不弹引导）。
fn make_controller_full(
    script: Vec<Result<Vec<String>, AiError>>,
    suggest_source: Arc<MockSuggestSource>,
) -> (Arc<Controller>, Arc<MockProvider>, Arc<win_ps_core::history::HistoryStore>) {
    let dir = temp_dir("controller");
    let history = Arc::new(
        win_ps_core::HistoryStore::open(&dir.join("history.db")).expect("history store"),
    );
    let engine = Arc::new(CoreEngine::new(cached_shell(), Arc::clone(&history)));
    let mock = MockProvider::new(script);
    let gateway = AiGateway::from_provider(mock.clone(), "mock-model");
    let settings_store = Arc::new(SettingsStore::open(dir.join("settings.json")));
    // ui-main 旧夹具：已完成引导（引导流程由 ui-setup 场景测试驱动）
    settings_store
        .save(&AppSettings {
            onboarded: true,
            ..Default::default()
        })
        .expect("save settings");
    let keystore = Arc::new(ApiKeyStore::open(dir.join("ai.key.bin")));
    let builder = Arc::new(MockGatewayBuilder {
        mock: mock.clone(),
        always_configured: true,
    });
    let controller = Arc::new(Controller::new(ControllerConfig {
        engine,
        gateway: Arc::new(gateway),
        runtime: tokio::runtime::Handle::current(),
        suggest_source,
        settings_store,
        keystore,
        gateway_builder: builder,
    }));
    controller.new_tab();
    (controller, mock, history)
}

/// ui-setup 场景夹具：临时设置与 key 存储（同一目录）+ 真实口径的 mock 网关
/// （按设置/key 存储判定已配置）+ 临时历史库。
pub struct SetupFixture {
    pub controller: Arc<Controller>,
    pub mock: Arc<MockProvider>,
    pub dir: PathBuf,
    pub settings_path: PathBuf,
    pub key_path: PathBuf,
    pub history: Arc<win_ps_core::history::HistoryStore>,
}

impl SetupFixture {
    /// 用同一设置/key/历史存储重新装配控制器（模拟再次启动应用）。
    pub fn reopen(&self, script: Vec<Result<Vec<String>, AiError>>) -> SetupFixture {
        make_setup_controller_at(&self.dir, script, false)
    }
}

/// 装配 ui-setup 场景控制器：`onboarded = false` 模拟首次启动（未写完成标记）。
pub fn make_setup_controller(
    script: Vec<Result<Vec<String>, AiError>>,
    onboarded: bool,
) -> SetupFixture {
    let dir = temp_dir("setup");
    let settings_store = SettingsStore::open(dir.join("settings.json"));
    if onboarded {
        settings_store
            .save(&AppSettings {
                onboarded: true,
                ..Default::default()
            })
            .expect("save settings");
    }
    make_setup_controller_at(&dir, script, false)
}

fn make_setup_controller_at(
    dir: &std::path::Path,
    script: Vec<Result<Vec<String>, AiError>>,
    _onboarded: bool,
) -> SetupFixture {
    let settings_path = dir.join("settings.json");
    let key_path = dir.join("ai.key.bin");
    let history = Arc::new(
        win_ps_core::HistoryStore::open(&dir.join("history.db")).expect("history store"),
    );
    let engine = Arc::new(CoreEngine::new(cached_shell(), Arc::clone(&history)));
    let mock = MockProvider::new(script);
    let builder = Arc::new(MockGatewayBuilder {
        mock: mock.clone(),
        always_configured: false,
    });
    let settings_store = Arc::new(SettingsStore::open(&settings_path));
    let keystore = Arc::new(ApiKeyStore::open(&key_path));
    let settings = settings_store.load().unwrap_or_default();
    let gateway = builder
        .from_saved(&settings, &keystore)
        .expect("initial gateway");
    let controller = Arc::new(Controller::new(ControllerConfig {
        engine,
        gateway: Arc::new(gateway),
        runtime: tokio::runtime::Handle::current(),
        suggest_source: MockSuggestSource::new(vec![]),
        settings_store,
        keystore,
        gateway_builder: builder,
    }));
    controller.new_tab();
    SetupFixture {
        controller,
        mock,
        dir: dir.to_path_buf(),
        settings_path,
        key_path,
        history,
    }
}

/// 用 Slint 无头测试后端建主窗口（与 ui_binding 同一后端；无事件循环模式，
/// 状态刷新由测试显式调 `win_ps_ui::app::refresh`）。
pub fn build_app(controller: &Arc<Controller>) -> win_ps_ui::app::AppWindow {
    i_slint_backend_testing::init_no_event_loop();
    win_ps_ui::app::build(controller.clone()).expect("主窗口创建失败")
}

/// 点击指定元素 id 的控件（元素 id 形如 `AppWindow::onboarding-skip-button`）。
pub fn click_id(app: &win_ps_ui::app::AppWindow, element_id: &str) {
    let element = i_slint_backend_testing::ElementHandle::find_by_element_id(app, element_id)
        .next()
        .unwrap_or_else(|| panic!("找不到界面元素 {element_id}"));
    element.mock_single_click(slint::platform::PointerEventButton::Left);
}

/// 轮询等待谓词成立（超时 panic）。
pub async fn wait_for(timeout: Duration, mut pred: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if pred() {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "等待状态超时（30s）"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// 轮询等待活动标签的输出阶段满足谓词（超时 panic）；返回满足时的标签快照。
pub async fn wait_phase(
    controller: &Controller,
    want: impl Fn(&OutputPhase) -> bool,
) -> TabState {
    let mut last = controller.active_tab();
    wait_for(Duration::from_secs(30), || {
        last = controller.active_tab();
        last.as_ref().map(|t| want(&t.output_phase)).unwrap_or(false)
    })
    .await;
    last.expect("活动标签存在")
}

/// 轮询等待活动标签出现命令卡片（AI 生成完成）；返回当前卡片列表。
pub async fn wait_cards(controller: &Controller) -> Vec<Card> {
    let mut cards = Vec::new();
    wait_for(Duration::from_secs(10), || {
        cards = controller
            .active_tab()
            .map(|t| t.cards)
            .unwrap_or_default();
        !cards.is_empty()
    })
    .await;
    cards
}

/// 轮询等待活动标签出现失败诊断（S4/S11）。
pub async fn wait_diagnosis(controller: &Controller) -> DiagnosisView {
    let mut diagnosis = None;
    wait_for(Duration::from_secs(30), || {
        diagnosis = controller.active_tab().and_then(|t| t.diagnosis);
        diagnosis.is_some()
    })
    .await;
    diagnosis.expect("失败后应出现诊断")
}

/// 轮询等待活动标签出现待确认执行（二次确认弹窗数据，S9）。
pub async fn wait_pending(controller: &Controller) -> PendingExec {
    let mut pending = None;
    wait_for(Duration::from_secs(10), || {
        pending = controller.active_tab().and_then(|t| t.pending_execution);
        pending.is_some()
    })
    .await;
    pending.expect("应进入待确认")
}

/// 轮询等待活动标签的智能提示候选弹出（S3）。
pub async fn wait_suggestions(controller: &Controller) -> Vec<SuggestionItem> {
    let mut items = Vec::new();
    wait_for(Duration::from_secs(10), || {
        items = controller.active_suggestions();
        !items.is_empty()
    })
    .await;
    items
}
