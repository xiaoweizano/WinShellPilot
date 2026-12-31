//! AI 网关（design 决定 B1）：provider 装配（预设模板 + 设置 + key）、
//! prompt 编排、结构化解析、请求阶段重试（design：超时与重试在网关层统一处理）。
//!
//! 生成（S4）：中文需求 → 命令 + 逐段中文解释 + 风险标签（约束模型返回
//! 结构化 JSON，解析失败重试一次；模型风险标签仅作展示参考，最终以本地
//! 安全闸门分级为准）。断流不回落，保留已收内容走重试入口（S7 口径）。

use std::sync::Arc;

use serde_json::Value;

use crate::ai::claude::ClaudeProvider;
use crate::ai::openai::OpenAiProvider;
use crate::ai::provider::{
    with_request_retry, AiError, ChatMessage, ChatOptions, RequestFailureKind, SharedProvider,
};
use crate::cheatsheet::{search as cheat_search, CheatEntry};
use crate::error::{CoreError, Result};
use crate::keystore::ApiKeyStore;
use crate::settings::AppSettings;

/// provider 类型（design：OpenAI 兼容一个实现覆盖多家，Claude 单独实现）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderKind {
    OpenAiCompatible,
    Claude,
}

/// provider 预设模板（product：默认支持接入国内可用的 AI 服务，预设参数模板；
/// key 由用户自配）。
#[derive(Debug, Clone)]
pub struct ProviderPreset {
    pub id: &'static str,
    pub label: &'static str,
    pub kind: ProviderKind,
    pub base_url: &'static str,
    pub default_model: &'static str,
}

/// 内置 provider 预设（OpenAI 兼容覆盖 DeepSeek/Kimi/通义/官方 GPT，另提供
/// 自定义 base URL 的「OpenAI 兼容」预设；Claude 单列）。
pub static PROVIDER_PRESETS: &[ProviderPreset] = &[
    ProviderPreset {
        id: "deepseek",
        label: "DeepSeek",
        kind: ProviderKind::OpenAiCompatible,
        base_url: "https://api.deepseek.com/v1",
        default_model: "deepseek-chat",
    },
    ProviderPreset {
        id: "kimi",
        label: "Kimi（月之暗面）",
        kind: ProviderKind::OpenAiCompatible,
        base_url: "https://api.moonshot.cn/v1",
        default_model: "moonshot-v1-8k",
    },
    ProviderPreset {
        id: "qwen",
        label: "通义千问",
        kind: ProviderKind::OpenAiCompatible,
        base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1",
        default_model: "qwen-plus",
    },
    ProviderPreset {
        id: "openai",
        label: "OpenAI GPT",
        kind: ProviderKind::OpenAiCompatible,
        base_url: "https://api.openai.com/v1",
        default_model: "gpt-4o-mini",
    },
    // design 决定的「OpenAI 兼容（自定义 base URL）」预设：base URL 与模型名
    // 由用户自填（预设里为空，网关按配置里的 base_url 装配；未填视为未配置）
    ProviderPreset {
        id: "openai-compatible",
        label: "OpenAI 兼容（自定义 base URL）",
        kind: ProviderKind::OpenAiCompatible,
        base_url: "",
        default_model: "",
    },
    ProviderPreset {
        id: "claude",
        label: "Claude",
        kind: ProviderKind::Claude,
        base_url: crate::ai::claude::DEFAULT_BASE_URL,
        default_model: "claude-sonnet-4-20250514",
    },
];

/// 按 id 查预设模板。
pub fn provider_preset(id: &str) -> Option<&'static ProviderPreset> {
    PROVIDER_PRESETS.iter().find(|p| p.id == id)
}

/// 网关装配配置。
#[derive(Debug, Clone)]
pub struct GatewayConfig {
    pub provider_id: String,
    pub model: String,
    pub proxy: Option<String>,
    pub api_key: Option<String>,
    /// 自定义 base URL（仅「OpenAI 兼容（自定义 base URL）」等需要自填地址的
    /// 预设用；`None`/空 = 用预设自带 base URL）。
    pub base_url: Option<String>,
}

impl GatewayConfig {
    /// 从设置与 key 存储装配：模型名未设置时取预设默认模型；
    /// key 存储里属于当前 provider 的 key 才生效（key 不进界面层，
    /// 输入后立即交核心加密保存）。
    pub fn resolve(settings: &AppSettings, keystore: &ApiKeyStore) -> Self {
        let provider_id = settings.provider.clone().unwrap_or_default();
        let preset = provider_preset(&provider_id);
        let model = settings
            .model
            .clone()
            .or_else(|| preset.map(|p| p.default_model.to_string()))
            .unwrap_or_default();
        let stored = keystore.load().ok().flatten();
        let api_key = stored
            .filter(|k| k.provider == provider_id)
            .map(|k| k.key);
        Self {
            provider_id,
            model,
            proxy: settings.proxy.clone().filter(|p| !p.trim().is_empty()),
            api_key,
            base_url: settings
                .base_url
                .clone()
                .filter(|b| !b.trim().is_empty()),
        }
    }

    /// 生效的 base URL：配置里填了（trim 后非空）用它，否则用预设自带的
    /// base URL（OpenAI 兼容与 Claude 都适用）。最终为空 = 未配置（如
    /// 「OpenAI 兼容（自定义 base URL）」预设没填地址）。
    pub fn resolved_base_url(&self) -> Option<String> {
        let custom = self
            .base_url
            .as_deref()
            .map(str::trim)
            .filter(|b| !b.is_empty())
            .map(str::to_string);
        custom.or_else(|| {
            provider_preset(&self.provider_id)
                .map(|p| p.base_url)
                .filter(|b| !b.trim().is_empty())
                .map(str::to_string)
        })
    }

    /// 是否构成「AI 已配置」：provider 是内置预设、key 非空且生效 base URL
    /// 非空（与 `AiGateway::from_config` 装配 provider 的条件同源；界面层与
    /// 测试共用这一判定，不各自重写）。
    pub fn is_configured(&self) -> bool {
        provider_preset(&self.provider_id).is_some()
            && self.api_key.as_deref().is_some_and(|k| !k.is_empty())
            && self.resolved_base_url().is_some()
    }
}

/// AI 网关：prompt 编排 + 请求阶段重试 + 结构化解析。
pub struct AiGateway {
    provider: Option<SharedProvider>,
    model: String,
    max_retries: u32,
}

impl AiGateway {
    /// 用装配配置构造（生产入口；key 缺失、未知 provider 或生效 base URL
    /// 为空时 provider 为 `None`，所有 AI 调用按请求阶段失败处理，可走本地
    /// 回落）。
    pub fn from_config(config: &GatewayConfig) -> Result<Self> {
        let provider: Option<SharedProvider> = match provider_preset(&config.provider_id) {
            None => None,
            // 生效 base URL：配置里填了用填的，否则用预设；为空则视为未配置
            Some(preset) => match (config.api_key.as_deref(), config.resolved_base_url()) {
                (Some(key), Some(base_url)) if !key.is_empty() => {
                    let proxy = config.proxy.as_deref();
                    let provider: SharedProvider = match preset.kind {
                        ProviderKind::OpenAiCompatible => Arc::new(
                            OpenAiProvider::with_proxy(base_url.as_str(), key, proxy)
                                .map_err(ai_error_to_core)?,
                        ),
                        ProviderKind::Claude => Arc::new(
                            ClaudeProvider::with_proxy(base_url.as_str(), key, proxy)
                                .map_err(ai_error_to_core)?,
                        ),
                    };
                    Some(provider)
                }
                _ => None,
            },
        };
        Ok(Self {
            provider,
            model: config.model.clone(),
            max_retries: 2,
        })
    }

    /// 从设置与 key 存储构造（生产入口）。
    pub fn from_settings(settings: &AppSettings, keystore: &ApiKeyStore) -> Result<Self> {
        Self::from_config(&GatewayConfig::resolve(settings, keystore))
    }

    /// 用现成 provider 构造（测试与自定义 provider 入口）。
    pub fn from_provider(provider: SharedProvider, model: impl Into<String>) -> Self {
        Self {
            provider: Some(provider),
            model: model.into(),
            max_retries: 2,
        }
    }

    /// 是否已配置可用 provider。
    pub fn is_configured(&self) -> bool {
        self.provider.is_some()
    }

    /// 连通测试（设置页/引导「测试连接」，ui-setup S2）：发一条最小对话请求
    /// 验证当前配置（provider、key、模型名、代理）可用。
    ///
    /// 不重试（尽快给出结果）；成功返回 `Ok(())`，失败原样返回 `AiError`
    /// （由界面按错误类别映射指引）。请求本身不进对话上下文、不解析结构化输出。
    pub async fn test_connection(&self) -> std::result::Result<(), AiError> {
        let provider = self.provider.as_ref().ok_or_else(Self::not_configured)?;
        let messages = [ChatMessage::user("ping")];
        let options = ChatOptions {
            model: self.model.clone(),
            max_tokens: Some(1),
            ..Default::default()
        };
        let mut sink = |_: &str| {};
        provider
            .chat_stream(&messages, &options, &mut sink)
            .await
            .map(|_| ())
    }

    fn not_configured() -> AiError {
        AiError::RequestFailed {
            kind: RequestFailureKind::NotConfigured,
            message: "未配置 AI provider 或 API key".into(),
        }
    }

    fn options(&self) -> ChatOptions {
        ChatOptions {
            model: self.model.clone(),
            ..Default::default()
        }
    }

    /// 单次流式调用（不含重试）：增量交给 `on_delta`，返回拼接后的完整文本。
    async fn chat(
        &self,
        messages: &[ChatMessage],
        on_delta: &mut (dyn FnMut(&str) + Send),
    ) -> std::result::Result<String, AiError> {
        let provider = self.provider.as_ref().ok_or_else(Self::not_configured)?;
        let options = self.options();
        provider.chat_stream(messages, &options, on_delta).await
    }

    /// 流式调用 + 请求阶段自动重试（网关统一，design）。
    async fn chat_with_retry(&self, messages: &[ChatMessage]) -> std::result::Result<String, AiError> {
        with_request_retry(self.max_retries, || async {
            let mut sink = |_: &str| {};
            self.chat(messages, &mut sink).await
        })
        .await
    }

    /// 「请求阶段重试 + 断流映射 + 结构化解析失败重试一次」的共享骨架
    /// （design：解析失败重试一次；generate 与 diagnose 两个 prompt 场景
    /// 同一设计要求的落地，参数化 parse 与 outcome 映射后共用）。
    ///
    /// - 断流（`StreamInterrupted`）→ `on_interrupted(partial)` 作为结果返回；
    /// - 其他请求阶段失败先问 `fallback`：返回 `Some(outcome)` 则作为结果
    ///   （生成路径用它回落速查库），否则原样返回错误；
    /// - 解析失败：附原输出与纠错要求重试一次，仍失败包装
    ///   `AiError::Parse（已重试一次）`。
    async fn structured_chat<T, O>(
        &self,
        messages: &mut Vec<ChatMessage>,
        parse: impl Fn(&str) -> std::result::Result<T, String>,
        retry_prompt: &str,
        fallback: impl Fn(&AiError) -> Option<O>,
        on_interrupted: impl Fn(String) -> O,
        on_ai: impl Fn(T) -> O,
    ) -> std::result::Result<O, AiError> {
        let text = match self.chat_with_retry(messages).await {
            Ok(t) => t,
            Err(AiError::StreamInterrupted { partial, .. }) => {
                return Ok(on_interrupted(partial));
            }
            Err(e) => match fallback(&e) {
                Some(outcome) => return Ok(outcome),
                None => return Err(e),
            },
        };
        match parse(&text) {
            Ok(parsed) => return Ok(on_ai(parsed)),
            Err(first_error) => {
                // 解析失败重试一次：附原输出与纠错要求（design）
                messages.push(ChatMessage::assistant(text));
                messages.push(ChatMessage::user(format!(
                    "{}\n解析错误：{first_error}",
                    retry_prompt
                )));
            }
        }
        let text = match self.chat_with_retry(messages).await {
            Ok(t) => t,
            Err(AiError::StreamInterrupted { partial, .. }) => {
                return Ok(on_interrupted(partial));
            }
            Err(e) => return Err(e),
        };
        parse(&text)
            .map(on_ai)
            .map_err(|e| AiError::Parse(format!("结构化解析失败（已重试一次）：{e}")))
    }

    /// 中文需求 → 命令 + 逐段解释 + 风险标签（S4）。
    ///
    /// - 请求阶段失败自动重试（网络/超时/5xx）；断流返回
    ///   `GenerationOutcome::Interrupted` 保留已收内容（不回落）；
    /// - 结构化解析失败重试一次（design），仍失败返回 `AiError::Parse`。
    pub async fn generate_command(
        &self,
        request: &str,
    ) -> std::result::Result<GenerationOutcome, AiError> {
        let mut messages = vec![
            ChatMessage::system(command_system_prompt()),
            ChatMessage::user(command_user_prompt(request)),
        ];
        self.structured_chat(
            &mut messages,
            parse_generated_command,
            parse_retry_prompt(),
            // AI 不可用（未配 key、断网、认证失败、配额不足、请求阶段的
            // 超时与服务端错误）→ 自动回落本地速查库，标注本地模式（S7）；
            // 带上失败类别：界面据此给出「key 无效，去设置」等明确提示
            |e| match e {
                AiError::RequestFailed { kind, .. } => Some(GenerationOutcome::Local(LocalGeneration {
                    query: request.to_string(),
                    entries: cheat_search(request).into_iter().map(|m| m.entry).collect(),
                    failure_kind: *kind,
                })),
                _ => None,
            },
            |partial| GenerationOutcome::Interrupted { partial },
            GenerationOutcome::Ai,
        )
        .await
    }

    /// 错误诊断：命令 + 退出码 + 报错全文 → 原因分析 + 修复命令（S5）。
    ///
    /// 重试口径与 `generate_command` 一致；请求阶段失败（含未配 key）原样
    /// 返回 `AiError::RequestFailed`，由诊断路由（2.4）决定「AI 诊断不可用」
    /// 提示或降级路径；断流返回 `DiagnosisOutcome::Interrupted` 保留已收内容。
    pub async fn diagnose_failure(
        &self,
        input: &DiagnosisInput,
    ) -> std::result::Result<DiagnosisOutcome, AiError> {
        let mut messages = vec![
            ChatMessage::system(diagnose_system_prompt()),
            ChatMessage::user(diagnose_user_prompt(input)),
        ];
        self.structured_chat(
            &mut messages,
            parse_ai_diagnosis,
            diagnose_retry_prompt(),
            // 诊断无回落：请求阶段失败原样返回，路由层（2.4）决定降级路径
            |_| None,
            |partial| DiagnosisOutcome::Interrupted { partial },
            DiagnosisOutcome::Ai,
        )
        .await
    }
}

fn ai_error_to_core(e: AiError) -> CoreError {
    CoreError::Execution(e.to_string())
}

/// 需求→命令的一次生成结果。
#[derive(Debug, Clone, PartialEq)]
pub enum GenerationOutcome {
    /// AI 结构化生成成功。
    Ai(GeneratedCommand),
    /// AI 不可用（请求阶段失败）→ 本地速查库结果，标注本地模式（S7）。
    Local(LocalGeneration),
    /// 流式中断：保留已收内容，走重试入口（不回落，S7 口径）。
    Interrupted { partial: String },
}

/// 本地模式生成结果：速查库检索命中（离线兜底）。
#[derive(Debug, Clone, PartialEq)]
pub struct LocalGeneration {
    /// 原始中文需求。
    pub query: String,
    /// 命中的速查库条目（命中关键词更长者在前；可能为空 = 库中无匹配）。
    pub entries: Vec<&'static CheatEntry>,
    /// 触发本地回落的请求阶段失败类别（界面据此给明确提示：认证失败 →
    /// 「key 无效，去设置」；未配置 key 等其它类别沿用本地模式标注）。
    pub failure_kind: RequestFailureKind,
}

/// AI 生成的命令卡片数据（design：命令、解释段落数组、风险标签）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneratedCommand {
    pub command: String,
    /// 逐段中文解释（管道每段、每个参数）。
    pub segments: Vec<CommandSegment>,
    /// 模型给出的风险标签（仅展示参考；最终以安全闸门分级为准）。
    pub risk_tags: Vec<String>,
}

/// 一段解释：命令组成部分 → 中文说明。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSegment {
    pub part: String,
    pub explanation: String,
}

/// 需求→命令生成的系统 prompt（S4：结构化 JSON 约束 + 逐段解释要求）。
pub fn command_system_prompt() -> &'static str {
    "你是 Windows PowerShell 命令专家，服务不懂命令行的中文用户。用户用中文描述需求，\
你返回一条可直接执行的 PowerShell 命令，并逐段中文解释（管道每一段、每个参数都要覆盖）。\n\
只输出一个 JSON 对象，禁止输出其他文字或代码围栏，格式：\n\
{\"command\":\"完整命令\",\"explanations\":[{\"part\":\"命令组成部分\",\"explanation\":\"中文解释\"}],\"risk_tags\":[\"安全\"、\"需确认\"、\"危险\"中的一个或多个]}\n\
explanations 必须覆盖命令的每个组成部分；risk_tags 仅供展示参考，最终以本地安全闸门分级为准。"
}

/// 需求→命令生成的用户 prompt。
pub fn command_user_prompt(request: &str) -> String {
    format!("用户需求：{request}")
}

/// 解析失败后的纠错要求（重试一次，design）。
pub fn parse_retry_prompt() -> &'static str {
    "上一次输出无法解析为要求的 JSON。请严格只输出一个符合格式的 JSON 对象：\
{\"command\":...,\"explanations\":[...],\"risk_tags\":[...]}，不要任何其他文字。"
}

/// 一次诊断输入（design：命令、退出码、报错全文）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagnosisInput {
    pub command: String,
    /// 进程退出码；无（被中止等）为 `None`。
    pub exit_code: Option<i32>,
    /// 完整报错文本（stderr 与 stdout 中的错误信息）。
    pub error_text: String,
}

/// AI 诊断结果：原因分析 + 修复命令（design：修复命令必须经闸门）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiDiagnosis {
    /// 中文原因分析（应提及报错中的关键信息）。
    pub cause: String,
    /// 至少一条修复命令。
    pub fix_commands: Vec<FixCommand>,
}

/// 一条修复命令及其中文解释。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixCommand {
    pub command: String,
    pub explanation: String,
}

/// 一次诊断的返回。
#[derive(Debug, Clone, PartialEq)]
pub enum DiagnosisOutcome {
    /// AI 诊断成功。
    Ai(AiDiagnosis),
    /// 流式中断：保留已收内容，走重试入口（不回落）。
    Interrupted { partial: String },
}

/// 错误诊断的系统 prompt（S5：输入命令/退出码/报错全文，输出原因 + 修复命令）。
pub fn diagnose_system_prompt() -> &'static str {
    "你是 Windows PowerShell 诊断专家。用户给你一条执行失败的命令、退出码与完整报错，\
你输出中文原因分析（必须提及报错中的关键信息）与至少一条修复命令。\n\
只输出一个 JSON 对象，禁止输出其他文字或代码围栏，格式：\n\
{\"cause\":\"中文原因分析\",\"fix_commands\":[{\"command\":\"修复命令\",\"explanation\":\"中文解释\"}]}\n\
修复命令同样会经本地安全闸门分级，须经用户确认后才会执行。"
}

/// 错误诊断的用户 prompt。
pub fn diagnose_user_prompt(input: &DiagnosisInput) -> String {
    format!(
        "执行失败的命令：{}\n退出码：{}\n完整报错：\n{}",
        input.command,
        match input.exit_code {
            Some(code) => code.to_string(),
            None => "未知".to_string(),
        },
        input.error_text
    )
}

/// 诊断解析失败后的纠错要求（重试一次，design）。
pub fn diagnose_retry_prompt() -> &'static str {
    "上一次输出无法解析为要求的 JSON。请严格只输出一个符合格式的 JSON 对象：\
{\"cause\":...,\"fix_commands\":[...]}，不要任何其他文字。"
}

/// 解析模型输出的诊断结果（cause 非空、至少一条修复命令）。
pub fn parse_ai_diagnosis(text: &str) -> std::result::Result<AiDiagnosis, String> {
    let json_text = extract_json_object(text)?;
    let v: Value = serde_json::from_str(json_text).map_err(|e| format!("JSON 解析失败：{e}"))?;

    let cause = v
        .get("cause")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    if cause.is_empty() {
        return Err("缺少 cause 字段或原因为空".into());
    }

    let Some(items) = v.get("fix_commands").and_then(Value::as_array) else {
        return Err("缺少 fix_commands 数组".into());
    };
    let mut fix_commands = Vec::new();
    for item in items {
        let command = item
            .get("command")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        if command.is_empty() {
            return Err("fix_commands 存在空 command".into());
        }
        let explanation = item
            .get("explanation")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        fix_commands.push(FixCommand { command, explanation });
    }
    if fix_commands.is_empty() {
        return Err("fix_commands 为空（至少一条修复命令）".into());
    }

    Ok(AiDiagnosis { cause, fix_commands })
}

/// 从模型输出提取首个 `{` 到末个 `}` 的 JSON 文本（容忍代码围栏与多余文字）。
fn extract_json_object(text: &str) -> std::result::Result<&str, String> {
    let start = text.find('{').ok_or("输出中没有 JSON 对象")?;
    let end = text.rfind('}').ok_or("JSON 对象不完整")?;
    if end < start {
        return Err("JSON 对象不完整".into());
    }
    Ok(&text[start..=end])
}

/// 解析模型输出的结构化生成结果（命令非空、解释逐段非空、风险标签非空）。
pub fn parse_generated_command(text: &str) -> std::result::Result<GeneratedCommand, String> {
    let json_text = extract_json_object(text)?;
    let v: Value =
        serde_json::from_str(json_text).map_err(|e| format!("JSON 解析失败：{e}"))?;

    let command = v
        .get("command")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    if command.is_empty() {
        return Err("缺少 command 字段或命令为空".into());
    }

    let Some(items) = v.get("explanations").and_then(Value::as_array) else {
        return Err("缺少 explanations 数组".into());
    };
    let mut segments = Vec::new();
    for item in items {
        let part = item
            .get("part")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let explanation = item
            .get("explanation")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if part.is_empty() || explanation.is_empty() {
            return Err("explanations 存在空 part 或空 explanation".into());
        }
        segments.push(CommandSegment { part, explanation });
    }
    if segments.is_empty() {
        return Err("explanations 为空（必须逐段解释）".into());
    }

    let Some(tag_items) = v.get("risk_tags").and_then(Value::as_array) else {
        return Err("缺少 risk_tags 数组".into());
    };
    let mut risk_tags = Vec::new();
    for item in tag_items {
        if let Some(tag) = item.as_str() {
            let tag = tag.trim();
            if !tag.is_empty() && !risk_tags.iter().any(|t| t == tag) {
                risk_tags.push(tag.to_string());
            }
        }
    }
    if risk_tags.is_empty() {
        return Err("risk_tags 为空（必须附风险标签）".into());
    }

    Ok(GeneratedCommand {
        command,
        segments,
        risk_tags,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::provider::{BoxFuture, Provider};
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn config(provider_id: &str, api_key: Option<&str>, base_url: Option<&str>) -> GatewayConfig {
        GatewayConfig {
            provider_id: provider_id.to_string(),
            model: "m".into(),
            proxy: None,
            api_key: api_key.map(str::to_string),
            base_url: base_url.map(str::to_string),
        }
    }

    /// 预设列表包含 design 决定的「OpenAI 兼容（自定义 base URL）」，预设里
    /// 的 base URL 与默认模型为空（由用户自填）。
    #[test]
    fn preset_list_has_openai_compatible_with_empty_base_url() {
        let preset = provider_preset("openai-compatible").expect("应有自定义 base URL 预设");
        assert_eq!(preset.label, "OpenAI 兼容（自定义 base URL）");
        assert_eq!(preset.kind, ProviderKind::OpenAiCompatible);
        assert_eq!(preset.base_url, "");
        assert_eq!(preset.default_model, "");
    }

    /// 生效 base URL：填了用填的（trim），否则用预设；最终为空视为未配置。
    #[test]
    fn resolved_base_url_prefers_custom_then_preset() {
        // 预设自带 base URL 的 provider：空配置 → 用预设；填了 → 用填的
        let deepseek = config("deepseek", None, None);
        assert_eq!(
            deepseek.resolved_base_url().as_deref(),
            Some("https://api.deepseek.com/v1")
        );
        let custom = config("deepseek", None, Some("  https://proxy.example.com/v1  "));
        assert_eq!(
            custom.resolved_base_url().as_deref(),
            Some("https://proxy.example.com/v1"),
            "填了自定义地址就用填的（trim 后）"
        );
        // Claude 同样支持自定义 base URL
        let claude = config("claude", None, Some("https://claude.example.com"));
        assert_eq!(
            claude.resolved_base_url().as_deref(),
            Some("https://claude.example.com")
        );
        // 自定义预设：没填 base URL → None（视为未配置）
        let compatible = config("openai-compatible", None, None);
        assert_eq!(compatible.resolved_base_url(), None);
        let compatible_blank = config("openai-compatible", None, Some("   "));
        assert_eq!(compatible_blank.resolved_base_url(), None, "空白视为没填");
    }

    /// is_configured：预设存在 && key 非空 && 生效 base URL 非空。
    #[test]
    fn is_configured_requires_key_and_resolved_base_url() {
        assert!(config("deepseek", Some("sk-x"), None).is_configured());
        assert!(config(
            "openai-compatible",
            Some("sk-x"),
            Some("https://proxy.example.com/v1")
        )
        .is_configured());
        assert!(
            !config("openai-compatible", Some("sk-x"), None).is_configured(),
            "自定义预设没填 base URL → 未配置"
        );
        assert!(!config("openai-compatible", None, Some("https://x/v1")).is_configured());
        assert!(!config("deepseek", Some(""), None).is_configured());
        assert!(!config("unknown", Some("sk-x"), None).is_configured());
    }

    /// from_config 与 is_configured 同口径：自定义 base URL 预设填了地址且
    /// 有 key 才装配 provider；没填地址时 provider 为 None。
    #[test]
    fn from_config_matches_is_configured() {
        let ok = AiGateway::from_config(&config(
            "openai-compatible",
            Some("sk-x"),
            Some("https://proxy.example.com/v1"),
        ))
        .expect("自定义 base URL 网关构造必成功");
        assert!(ok.is_configured());
        let missing = AiGateway::from_config(&config("openai-compatible", Some("sk-x"), None))
            .expect("空 base URL 也构造成功（按未配置处理）");
        assert!(!missing.is_configured(), "没填 base URL 视为未配置");
    }

    /// 认证失败回落本地时带回失败类别（界面据此给「key 无效，去设置」提示）。
    struct AuthFailProvider {
        calls: AtomicUsize,
    }

    impl Provider for AuthFailProvider {
        fn name(&self) -> &'static str {
            "auth-fail"
        }

        fn chat_stream<'a>(
            &'a self,
            _messages: &'a [ChatMessage],
            _options: &'a ChatOptions,
            _on_delta: &'a mut (dyn FnMut(&str) + Send),
        ) -> BoxFuture<'a, std::result::Result<String, AiError>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let err = AiError::RequestFailed {
                kind: RequestFailureKind::Auth,
                message: "HTTP 401".into(),
            };
            Box::pin(async move { Err(err) })
        }
    }

    #[tokio::test]
    async fn local_fallback_carries_failure_kind() {
        let provider = Arc::new(AuthFailProvider {
            calls: AtomicUsize::new(0),
        });
        let gateway = AiGateway::from_provider(provider.clone(), "m");
        let outcome = gateway
            .generate_command("查一下端口占用")
            .await
            .expect("请求阶段失败回落为结果而非错误");
        let GenerationOutcome::Local(local) = outcome else {
            panic!("应回落本地：{outcome:?}")
        };
        assert_eq!(local.failure_kind, RequestFailureKind::Auth, "带回失败类别");
        assert_eq!(local.query, "查一下端口占用");
        assert_eq!(
            provider.calls.load(Ordering::SeqCst),
            1,
            "认证失败不重试（重试无意义）"
        );
    }
}
