//! S11：本地规则命中时不调用 AI（专项回归）；本地规则未命中才回落 AI。
//! （3.2 的 S8 拼写建议测试也在本文件。）

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use win_ps_core::ai::gateway::{AiGateway, DiagnosisInput};
use win_ps_core::ai::{AiError, BoxFuture, ChatMessage, ChatOptions, Provider, RequestFailureKind};
use win_ps_core::diagnose::{route_diagnosis, RoutedDiagnosis};

/// 脚本化 mock provider：按脚本逐次返回，并记录每次调用（数量用于断言 AI 是否被发起）。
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
                None => panic!("mock 脚本耗尽（AI 不应被调用）"),
            }
        })
    }
}

fn mock_gateway(script: Vec<Result<Vec<String>, AiError>>) -> (AiGateway, Arc<MockProvider>) {
    let mock = MockProvider::new(script);
    let gateway = AiGateway::from_provider(mock.clone(), "deepseek-chat");
    (gateway, mock)
}

/// 合法的诊断输出（未命中本地规则的回落用）。
const GOOD_DIAGNOSE_JSON: &str = r#"{"cause":"命令执行时内存不足，常见于递归目录过大","fix_commands":[{"command":"Get-ChildItem -Path C:\\ -Depth 1","explanation":"限制遍历深度，减少内存占用"}]}"#;

/// S11 THEN（其一）：本地规则可命中（命令拼写错）的失败命令由本地规则直接
/// 返回建议，且不发起任何 AI 请求。
#[tokio::test]
async fn s11_local_rule_hit_returns_directly_without_ai_call() {
    // 空脚本：一旦回落 AI，mock 会 panic —— 以此证明「不调用 AI」
    let (gateway, mock) = mock_gateway(vec![]);

    let input = DiagnosisInput {
        command: "Get-Proces -Name explorer".into(),
        exit_code: Some(1),
        error_text: "Get-Proces : 无法将\u{201c}Get-Proces\u{201d}项识别为 cmdlet、函数、操作脚本文件或可运行程序的名称。".into(),
    };

    let routed = route_diagnosis(&gateway, &input).await;
    match routed {
        RoutedDiagnosis::Local(local) => {
            assert_eq!(local.rule, "rule:spelling");
            assert_eq!(local.similar_command.as_deref(), Some("Get-Process"));
        }
        other => panic!("本地规则应命中：{other:?}"),
    }
    assert_eq!(mock.call_count(), 0, "本地命中不得发起 AI 请求");
}

/// S11 THEN（其二）：规则接不住的失败命令不触发本地结果，回落 AI 诊断返回。
#[tokio::test]
async fn s11_rule_miss_falls_back_to_ai() {
    let (gateway, mock) = mock_gateway(vec![Ok(vec![GOOD_DIAGNOSE_JSON.to_string()])]);

    // 报错不匹配任何本地规则（非拼写、非权限、非编码、非路径）
    let input = DiagnosisInput {
        command: "Get-ChildItem -Recurse C:\\".into(),
        exit_code: Some(137),
        error_text: "OutOfMemoryException: 没有足够的内存继续执行命令。".into(),
    };

    let routed = route_diagnosis(&gateway, &input).await;
    let RoutedDiagnosis::Ai(diagnosis) = routed else {
        panic!("未命中应回落 AI：{routed:?}")
    };
    assert!(!diagnosis.cause.is_empty());
    assert!(diagnosis.fix_commands.len() >= 1);
    assert!(mock.call_count() >= 1, "未命中必须回落 AI");
}

/// S11 补充：AI 兜底也失败（请求阶段失败，如未配 key）→ Unavailable 提示，不出空卡片。
#[tokio::test]
async fn s11_ai_unavailable_yields_unavailable_outcome() {
    // 空脚本 + 规则不命中的输入；AI 不可用（脚本耗尽前先注入请求阶段失败）
    let (gateway, mock) = mock_gateway(vec![Err(AiError::RequestFailed {
        kind: RequestFailureKind::NotConfigured,
        message: "未配置 AI provider 或 API key".into(),
    })]);

    let input = DiagnosisInput {
        command: "Get-ChildItem -Recurse C:\\".into(),
        exit_code: Some(137),
        error_text: "OutOfMemoryException: 没有足够的内存继续执行命令。".into(),
    };

    let routed = route_diagnosis(&gateway, &input).await;
    let RoutedDiagnosis::Unavailable { reason } = routed else {
        panic!("AI 兜底失败应为 Unavailable：{routed:?}")
    };
    assert!(!reason.is_empty());
    assert_eq!(mock.call_count(), 1, "仅尝试一次 AI（NotConfigured 不可重试）");
}

use win_ps_core::diagnose::local_diagnose;

/// S8 THEN：提交拼错的命令名及其「命令不存在」报错请求诊断，
/// 本地诊断返回相似的正确命令建议（Get-Proces → Get-Process）。
#[test]
fn s8_spelling_error_gets_similar_command_suggestion() {
    let input = DiagnosisInput {
        command: "Get-Proces -Name explorer".into(),
        exit_code: Some(1),
        error_text: "Get-Proces : 无法将\u{201c}Get-Proces\u{201d}项识别为 cmdlet、函数、操作脚本文件或可运行程序的名称。".into(),
    };
    let d = local_diagnose(&input).expect("本地拼写规则应命中");
    assert_eq!(d.similar_command.as_deref(), Some("Get-Process"), "实际：{d:?}");
    assert!(d.summary.contains("Get-Proces"), "原因须提及拼错的命令：{}", d.summary);
    assert!(!d.suggestion.is_empty());
}

/// S8 补充：四类规则（拼写、权限、编码、路径）离线可用，无需联网。
#[test]
fn s8_local_rules_cover_permission_encoding_path() {
    let cases = [
        ("Stop-Service : 无法停止服务，因为拒绝访问。", "rule:permission"),
        ("输出是乱码：锟斤拷", "rule:encoding"),
        ("Get-Content : 找不到路径\u{201c}C:\\x\\a.txt\u{201d}，因为该路径不存在。", "rule:path"),
    ];
    for (error_text, expected_rule) in cases {
        let input = DiagnosisInput {
            command: "测试命令".into(),
            exit_code: Some(1),
            error_text: error_text.to_string(),
        };
        let d = local_diagnose(&input).unwrap_or_else(|| panic!("规则应命中：{error_text}"));
        assert_eq!(d.rule, expected_rule, "文本：{error_text}");
    }
}
