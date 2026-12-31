//! 集成测试共享夹具（tests/common）：脚本化 mock provider、mock 网关装配、
//! 临时目录、系统 PowerShell 5.1 路径。统一维护，避免随 provider 场景增长继续分叉。

#![allow(dead_code)] // 各测试 crate 只用到本模块项的子集

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use win_ps_core::ai::gateway::AiGateway;
use win_ps_core::ai::{AiError, BoxFuture, ChatMessage, ChatOptions, Provider};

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

/// 用脚本化 mock provider 装配网关：返回网关与 mock（供断言调用次数与消息）。
pub fn mock_gateway(script: Vec<Result<Vec<String>, AiError>>) -> (AiGateway, Arc<MockProvider>) {
    let mock = MockProvider::new(script);
    let gateway = AiGateway::from_provider(mock.clone(), "deepseek-chat");
    (gateway, mock)
}

/// 进程内唯一的临时目录（tag + pid + 纳秒时间戳），已创建。
pub fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "win-ps-core-{}-{}-{}",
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

/// 系统自带的 Windows PowerShell 5.1 可执行文件（测试用；复用内核定位逻辑，
/// 测试不再各自拼 System32 路径）。缺失直接 panic。
pub fn system_powershell() -> PathBuf {
    win_ps_core::shell::system_powershell().expect("system powershell.exe missing")
}
