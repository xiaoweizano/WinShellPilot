//! S7：AI 不可用时中文需求返回速查库结果（基础回归）。

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use win_ps_core::ai::gateway::{AiGateway, GenerationOutcome};
use win_ps_core::ai::{AiError, BoxFuture, ChatMessage, ChatOptions, Provider, RequestFailureKind};
use win_ps_core::cheatsheet::{search, LOCAL_MODE_LABEL};
use win_ps_core::keystore::ApiKeyStore;
use win_ps_core::settings::AppSettings;

/// 脚本化 mock provider：按脚本逐次返回。
struct MockProvider {
    script: Mutex<VecDeque<Result<Vec<String>, AiError>>>,
    calls: Mutex<Vec<Vec<ChatMessage>>>,
}

impl MockProvider {
    fn new(script: Vec<Result<Vec<String>, AiError>>) -> Arc<Self> {
        Arc::new(Self {
            script: Mutex::new(script.into()),
            calls: Mutex::new(Vec::new()),
        })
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
        _on_delta: &'a mut (dyn FnMut(&str) + Send),
    ) -> BoxFuture<'a, Result<String, AiError>> {
        self.calls.lock().unwrap().push(messages.to_vec());
        let item = self.script.lock().unwrap().pop_front();
        Box::pin(async move {
            match item {
                Some(Ok(deltas)) => Ok(deltas.concat()),
                Some(Err(e)) => Err(e),
                None => panic!("mock 脚本耗尽"),
            }
        })
    }
}

fn temp_dir(tag: &str) -> PathBuf {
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

/// S7 THEN：AI 请求阶段失败（断网等尚未产生内容即失败）时，中文需求自动
/// 回落本地速查库，返回对应命令与中文解释，且结果为本地模式。
#[tokio::test]
async fn s7_falls_back_to_cheatsheet_on_request_phase_failure() {
    let cases = [
        // 断网
        AiError::RequestFailed {
            kind: RequestFailureKind::Network,
            message: "connection refused".into(),
        },
        // key 认证失败
        AiError::RequestFailed {
            kind: RequestFailureKind::Auth,
            message: "HTTP 401：invalid api key".into(),
        },
        // AI 返回 5xx
        AiError::RequestFailed {
            kind: RequestFailureKind::Server,
            message: "HTTP 502：bad gateway".into(),
        },
        // 配额不足
        AiError::RequestFailed {
            kind: RequestFailureKind::Quota,
            message: "HTTP 429：insufficient quota".into(),
        },
    ];
    for error in cases {
        // 可重试错误（网络/5xx）会被网关自动重试：脚本给足「1 + max_retries」条，
        // 重试耗尽后仍失败才回落 —— 与生产路径一致
        let attempts = if error.is_retryable() { 3 } else { 1 };
        let script: Vec<Result<Vec<String>, AiError>> =
            (0..attempts).map(|_| Err(error.clone())).collect();
        let mock = MockProvider::new(script);
        let gateway = AiGateway::from_provider(mock, "deepseek-chat");

        let outcome = gateway
            .generate_command("查一下 80 端口被谁占用")
            .await
            .expect("回落路径必须返回结果而非错误");

        let GenerationOutcome::Local(local) = outcome else {
            panic!("请求阶段失败必须回落本地模式：{outcome:?}")
        };
        assert_eq!(local.query, "查一下 80 端口被谁占用");
        assert!(
            local
                .entries
                .iter()
                .any(|e| e.command.contains("netstat")),
            "「查端口占用」必须命中速查库条目"
        );
        let entry = local
            .entries
            .iter()
            .find(|e| e.command.contains("netstat"))
            .unwrap();
        assert!(!entry.explanation.is_empty(), "解释必须非空");
    }
}

/// S7 补充：未配置 key/provider（网关未装配 provider）同样回落本地速查库。
#[tokio::test]
async fn s7_unconfigured_gateway_falls_back_to_local_mode() {
    let dir = temp_dir("s7-unconfigured");
    let keystore = ApiKeyStore::open(dir.join("ai.key.bin"));
    let gateway = AiGateway::from_settings(&AppSettings::default(), &keystore).expect("gateway");
    assert!(!gateway.is_configured(), "默认设置不应有可用 provider");

    let outcome = gateway
        .generate_command("查一下 80 端口被谁占用")
        .await
        .expect("回落路径必须返回结果而非错误");

    let GenerationOutcome::Local(local) = outcome else {
        panic!("未配置 AI 必须回落本地模式：{outcome:?}")
    };
    assert!(local.entries.iter().any(|e| e.command.contains("netstat")));
}

/// S7 补充：本地模式标注常量与检索行为（关键词命中、解释非空）。
#[test]
fn s7_cheatsheet_search_and_local_mode_label() {
    assert_eq!(LOCAL_MODE_LABEL, "本地模式");

    let hits = search("查一下 80 端口被谁占用");
    assert!(hits.iter().any(|m| m.entry.command.contains("netstat")));
    assert!(hits.iter().all(|m| !m.entry.explanation.is_empty()));
}

/// S7 补充：速查库已收录但报错属于断流口径时不回落（保留已收内容）。
#[tokio::test]
async fn s7_stream_interruption_does_not_fall_back() {
    let mock = MockProvider::new(vec![Err(AiError::StreamInterrupted {
        partial: "netst".into(),
        message: "连接中断".into(),
    })]);
    let gateway = AiGateway::from_provider(mock, "deepseek-chat");

    let outcome = gateway
        .generate_command("查一下 80 端口被谁占用")
        .await
        .expect("断流必须映射为结果");

    match outcome {
        GenerationOutcome::Interrupted { partial } => assert_eq!(partial, "netst"),
        GenerationOutcome::Local(_) => panic!("断流不得回落速查库"),
        other => panic!("意外结果：{other:?}"),
    }
}
