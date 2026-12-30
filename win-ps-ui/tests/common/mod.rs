//! 集成测试共享夹具：脚本化 mock provider（与 core 测试同形）、临时目录、
//! 控制器装配、状态轮询等待。

#![allow(dead_code)] // 各测试只用到本模块项的子集

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use win_ps_core::ai::gateway::AiGateway;
use win_ps_core::ai::{AiError, BoxFuture, ChatMessage, ChatOptions, Provider};
use win_ps_core::shell::ShellExecutable;
use win_ps_ui::{Controller, ControllerConfig};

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

/// 装配测试控制器：真执行内核（临时历史库）+ mock AI 网关；已建一个标签。
pub fn make_controller(
    script: Vec<Result<Vec<String>, AiError>>,
) -> (Arc<Controller>, Arc<MockProvider>) {
    let dir = temp_dir("controller");
    let history = Arc::new(
        win_ps_core::HistoryStore::open(&dir.join("history.db")).expect("history store"),
    );
    let engine = Arc::new(win_ps_core::CoreEngine::new(cached_shell(), history));
    let (gateway, mock) = mock_gateway(script);
    let controller = Arc::new(Controller::new(ControllerConfig {
        engine,
        gateway: Arc::new(gateway),
        runtime: tokio::runtime::Handle::current(),
    }));
    controller.new_tab();
    (controller, mock)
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
