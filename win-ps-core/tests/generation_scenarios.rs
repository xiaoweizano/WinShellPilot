//! S4：中文需求返回命令与逐段解释（专项回归）：prompt 约束结构化 JSON，
//! 解析失败重试一次，断流保留已收内容。

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use win_ps_core::ai::gateway::{AiGateway, GenerationOutcome};
use win_ps_core::ai::{AiError, BoxFuture, ChatMessage, ChatOptions, ChatRole, Provider};

/// 脚本化 mock provider：按脚本逐次返回（增量序列或错误），并记录每次收到的消息。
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

    fn call_count(&self) -> usize {
        self.calls.lock().unwrap().len()
    }

    fn last_messages(&self) -> Vec<ChatMessage> {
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

/// 合法的结构化输出（命令 + 逐段解释 + 风险标签）。
const GOOD_JSON: &str = r#"{"command":"netstat -ano | findstr :80","explanations":[{"part":"netstat -ano","explanation":"列出所有连接与监听端口及对应 PID"},{"part":"|","explanation":"把前一段输出传给后一段处理"},{"part":"findstr :80","explanation":"筛选包含 :80 的行，即 80 端口相关连接"}],"risk_tags":["安全"]}"#;

fn mock_gateway(script: Vec<Result<Vec<String>, AiError>>) -> (AiGateway, Arc<MockProvider>) {
    let mock = MockProvider::new(script);
    let gateway = AiGateway::from_provider(mock.clone(), "deepseek-chat");
    (gateway, mock)
}

/// S4 THEN：返回的命令可解决该需求，解释覆盖命令的每个组成部分，且附风险标签。
#[tokio::test]
async fn s4_generate_command_returns_command_segments_and_tags() {
    let (gateway, mock) = mock_gateway(vec![Ok(vec![GOOD_JSON.to_string()])]);

    let outcome = gateway
        .generate_command("查一下 80 端口被谁占用")
        .await
        .expect("generate must succeed");

    let GenerationOutcome::Ai(generated) = outcome else {
        panic!("应为 AI 结果：{outcome:?}")
    };
    assert_eq!(generated.command, "netstat -ano | findstr :80");
    // 解释覆盖命令的组成部分（netstat -ano、管道、findstr :80）
    let parts: Vec<&str> = generated.segments.iter().map(|s| s.part.as_str()).collect();
    assert!(parts.contains(&"netstat -ano"), "解释段：{parts:?}");
    assert!(parts.contains(&"|"), "解释段：{parts:?}");
    assert!(parts.contains(&"findstr :80"), "解释段：{parts:?}");
    assert!(generated.segments.iter().all(|s| !s.explanation.is_empty()));
    assert_eq!(generated.risk_tags, vec!["安全"], "必须附风险标签");

    // prompt 必须带上中文需求，且系统 prompt 约束 JSON 输出
    let messages = mock.last_messages();
    assert!(messages.len() >= 2);
    assert!(
        messages
            .iter()
            .any(|m| m.content.contains("查一下 80 端口被谁占用")),
        "用户需求须进入 prompt"
    );
    assert!(
        messages[0].content.contains("JSON") && messages[0].content.contains("逐段"),
        "系统 prompt 须约束结构化 JSON 与逐段解释：{}",
        messages[0].content
    );
}

/// S4 补充（design：解析失败重试一次）：第一次输出不可解析，重试后成功；
/// 重试请求带纠错指令与原输出。
#[tokio::test]
async fn s4_parse_failure_retries_once_with_correction() {
    let (gateway, mock) = mock_gateway(vec![
        Ok(vec!["这不是 JSON，抱歉。".to_string()]),
        Ok(vec![GOOD_JSON.to_string()]),
    ]);

    let outcome = gateway
        .generate_command("查端口占用")
        .await
        .expect("retry must succeed");

    assert!(matches!(outcome, GenerationOutcome::Ai(_)));
    assert_eq!(mock.call_count(), 2, "解析失败必须恰好重试一次");
    let retry_messages = mock.last_messages();
    assert!(
        retry_messages
            .iter()
            .any(|m| m.content.contains("无法解析")),
        "重试请求须带纠错指令"
    );
    assert!(
        retry_messages.iter().any(|m| m.content.contains("这不是 JSON")),
        "重试请求须带原输出上下文"
    );
}

/// S4 补充（S7 口径）：流式中断返回 Interrupted 并保留已收内容，不回落。
#[tokio::test]
async fn s4_stream_interruption_keeps_partial() {
    let (gateway, _mock) = mock_gateway(vec![Err(AiError::StreamInterrupted {
        partial: "netst".into(),
        message: "连接中断".into(),
    })]);

    let outcome = gateway
        .generate_command("查端口占用")
        .await
        .expect("断流映射为结果而非错误");

    match outcome {
        GenerationOutcome::Interrupted { partial } => assert_eq!(partial, "netst"),
        other => panic!("应为断流保留：{other:?}"),
    }
}

/// S4 补充（design：解析失败的明确错误反馈）：两次输出都不可解析 → Parse 错误。
#[tokio::test]
async fn s4_parse_failure_after_retry_returns_parse_error() {
    let (gateway, mock) = mock_gateway(vec![
        Ok(vec!["还是不对".to_string()]),
        Ok(vec!["依旧不是 JSON".to_string()]),
    ]);

    let err = gateway
        .generate_command("查端口占用")
        .await
        .expect_err("两次解析失败必须报 Parse 错误");

    assert!(matches!(err, AiError::Parse(_)), "实际：{err:?}");
    assert_eq!(mock.call_count(), 2, "只重试一次");
}

use win_ps_core::ai::gateway::{DiagnosisInput, DiagnosisOutcome};

/// 合法的诊断输出（原因提及报错关键信息 + 至少一条修复命令）。
const GOOD_DIAGNOSE_JSON: &str = r#"{"cause":"80 端口被 PID 为 4 的系统进程监听，普通方式无法直接结束","fix_commands":[{"command":"netstat -ano | findstr :80","explanation":"确认 PID 后再决定处理方式"}]}"#;

fn diagnose_input() -> DiagnosisInput {
    DiagnosisInput {
        command: "Get-NetTCPConnection -LocalPort 80".into(),
        exit_code: Some(1),
        error_text: "Get-NetTCPConnection : 没有找到与属性匹配的 MSFT_NetTCPConnection 对象。80 端口无匹配".into(),
    }
}

/// S5 THEN：返回失败原因分析（提及报错中的关键信息）与至少一条修复命令。
#[tokio::test]
async fn s5_diagnosis_returns_cause_and_fix_commands() {
    let (gateway, mock) = mock_gateway(vec![Ok(vec![GOOD_DIAGNOSE_JSON.to_string()])]);

    let outcome = gateway
        .diagnose_failure(&diagnose_input())
        .await
        .expect("diagnose must succeed");

    let DiagnosisOutcome::Ai(diagnosis) = outcome else {
        panic!("应为 AI 诊断结果：{outcome:?}")
    };
    // 原因提及报错中的关键信息（canned 原因含「80 端口」）
    let cause = diagnosis.cause.clone();
    assert!(cause.contains("80"), "原因须提及报错关键信息：{cause}");
    assert!(diagnosis.fix_commands.len() >= 1, "至少一条修复命令");
    assert!(diagnosis.fix_commands.iter().all(|f| !f.command.is_empty()));

    // 诊断 prompt 必须包含命令、退出码与报错全文
    let messages = mock.last_messages();
    let user = messages
        .iter()
        .find(|m| m.role == ChatRole::User && m.content.contains("执行失败的命令"))
        .expect("诊断 user prompt");
    assert!(user.content.contains("Get-NetTCPConnection -LocalPort 80"), "须含命令：{}", user.content);
    assert!(user.content.contains("退出码：1"), "须含退出码：{}", user.content);
    assert!(user.content.contains("没有找到与属性匹配"), "须含报错全文：{}", user.content);
}

/// S5 补充（design：解析失败重试一次）。
#[tokio::test]
async fn s5_diagnosis_parse_failure_retries_once() {
    let (gateway, mock) = mock_gateway(vec![
        Ok(vec!["我先分析一下，稍等".to_string()]),
        Ok(vec![GOOD_DIAGNOSE_JSON.to_string()]),
    ]);

    let outcome = gateway
        .diagnose_failure(&diagnose_input())
        .await
        .expect("retry must succeed");

    assert!(matches!(outcome, DiagnosisOutcome::Ai(_)));
    assert_eq!(mock.call_count(), 2, "解析失败必须恰好重试一次");
    let retry_messages = mock.last_messages();
    assert!(retry_messages.iter().any(|m| m.content.contains("无法解析")));
}

/// S5 补充：断流保留已收内容（DiagnosisOutcome::Interrupted）。
#[tokio::test]
async fn s5_diagnosis_stream_interruption_keeps_partial() {
    let (gateway, _mock) = mock_gateway(vec![Err(AiError::StreamInterrupted {
        partial: "原因分析：80 端口".into(),
        message: "连接中断".into(),
    })]);

    let outcome = gateway
        .diagnose_failure(&diagnose_input())
        .await
        .expect("断流映射为结果而非错误");

    match outcome {
        DiagnosisOutcome::Interrupted { partial } => {
            assert_eq!(partial, "原因分析：80 端口")
        }
        other => panic!("应为断流保留：{other:?}"),
    }
}
