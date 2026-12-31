//! 首次启动引导与设置页（ui-setup）：纯 Rust 视图状态与文案映射（不持有 Slint 类型）。
//!
//! - 引导（S1）：产品一句话说明、「配置 AI」与「先不配置，直接使用」两个入口；
//!   完成后写「已完成引导」标记（核心 `AppSettings.onboarded`，与设置同存储）；
//! - 设置页（S2–S4）：AI 配置表单（provider 预设、key 掩码输入、模型名、代理）、
//!   连通测试结果与失败原因指引、清空历史二次确认。

use win_ps_core::ai::gateway::{provider_preset, PROVIDER_PRESETS};
use win_ps_core::{AiError, RequestFailureKind};

/// 引导：产品一句话说明（小白用户能看懂的说法）。
pub const PRODUCT_TAGLINE: &str =
    "说中文需求，得到 PowerShell 命令和逐段中文解释；确认后才执行，失败自动诊断。没配 AI 也能用本地模式。";

/// 引导：跳过说明（之后随时可在设置里配置）。
pub const ONBOARDING_SKIP_HINT: &str =
    "首次使用可以先配置 AI（填入自己的 API key，加密保存在本机）；也可以先跳过，以本地模式直接使用，之后随时可在设置里配置。";

/// 主界面本地模式提示（S3）：未配置 key 或 AI 不可用时显示在「本地模式」标注旁。
pub const LOCAL_MODE_HINT: &str =
    "未配置 AI key 或 AI 暂不可用：命令执行、智能提示与本地速查库仍可正常使用，去设置里配置后即可启用 AI。";

/// 主界面本地模式提示（P3）：已配置 key 但 AI 请求失败回落本地时显示（已配置
/// 用户不应被提示「去设置里配置后即可启用 AI」）。
pub const LOCAL_FALLBACK_HINT: &str =
    "AI 暂不可用：已回落本地模式，命令执行、智能提示与本地速查库仍可正常使用；可去设置里检查 AI 配置。";

/// 卡片区域提示（proposal：“key 无效仍在使用 AI 时，卡片区域给出「key 无效，
/// 去设置」的明确提示”）：AI 回落本地且失败类别为认证失败（401/403）时
/// 显示在主界面卡片区域（带可点击的「去设置」入口）。
pub const AUTH_INVALID_NOTICE: &str =
    "key 无效，去设置：AI 认证失败（401/403）已回落本地模式，请在设置里检查或重新填写 API key。";

/// 清空历史确认框文案：写明只清命令历史、不可恢复（S4）。
pub const CLEAR_HISTORY_CONFIRM_TITLE: &str = "确认清空命令历史";
pub const CLEAR_HISTORY_CONFIRM_TEXT: &str =
    "只清空命令历史（全部标签会话），不可恢复。设置、AI key 与其它数据不受影响。";

/// 清空历史后的反馈。
pub const CLEAR_HISTORY_DONE_FEEDBACK: &str = "已清空命令历史";
/// 取消清空后的反馈（不发生任何删除）。
pub const CLEAR_HISTORY_CANCELLED_FEEDBACK: &str = "已取消，命令历史未清空";

/// 引导步骤。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnboardingStep {
    /// 欢迎页：产品说明 + 「配置 AI」/「先不配置，直接使用」。
    Welcome,
    /// 配置页：provider、key、模型名、代理与测试连接。
    Configure,
}

/// 引导状态快照（S1）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OnboardingState {
    pub visible: bool,
    pub step: OnboardingStep,
}

/// provider 选项（来自核心预设列表）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderOption {
    pub id: String,
    pub label: String,
}

/// 核心内置 provider 预设 → 界面选项（DeepSeek / OpenAI 兼容各预设 / Claude）。
pub fn provider_options() -> Vec<ProviderOption> {
    PROVIDER_PRESETS
        .iter()
        .map(|p| ProviderOption {
            id: p.id.to_string(),
            label: p.label.to_string(),
        })
        .collect()
}

/// 未配置时默认选中的 provider id（第一个预设）。
pub fn default_provider_id() -> String {
    PROVIDER_PRESETS
        .first()
        .map(|p| p.id.to_string())
        .unwrap_or_default()
}

/// AI 配置表单（引导配置页与设置页共用）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiConfigForm {
    /// 选中的 provider 预设 id。
    pub provider: String,
    /// key 输入框内容（掩码显示；保存/关闭设置页后立即清空，界面不保留副本）。
    pub key_input: String,
    /// 模型名（空 = 用预设默认模型）。
    pub model: String,
    /// 代理地址（空 = 直连）。
    pub proxy: String,
    /// 自定义 base URL（仅「OpenAI 兼容（自定义 base URL）」预设用；
    /// 空 = 用预设自带 base URL）。
    pub base_url: String,
}

impl Default for AiConfigForm {
    fn default() -> Self {
        Self {
            provider: default_provider_id(),
            key_input: String::new(),
            model: String::new(),
            proxy: String::new(),
            base_url: String::new(),
        }
    }
}

/// 已保存 key 的脱敏状态（只显示已配置/未配置，不显示 key 本身）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyStatus {
    Configured,
    NotConfigured,
}

impl KeyStatus {
    pub fn label(self) -> &'static str {
        match self {
            KeyStatus::Configured => "已配置",
            KeyStatus::NotConfigured => "未配置",
        }
    }
}

/// 校验 provider id 是否为内置预设。
pub fn is_known_provider(id: &str) -> bool {
    provider_preset(id).is_some()
}

/// 设置页快照（绑定层与测试用，S2–S4）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsView {
    /// 设置页可见。
    pub visible: bool,
    /// AI 配置表单（provider、key 输入、模型名、代理、自定义 base URL）。
    pub form: AiConfigForm,
    /// 已保存 key 的脱敏状态（已配置 / 未配置）。
    pub key_status: KeyStatus,
    /// 保存/校验反馈文本。
    pub feedback: String,
    /// 连通测试结果（设置页与引导配置页「测试连接」，S2）。
    pub connection: ConnectionTest,
    /// 清空历史二次确认框可见（S4）。
    pub clear_confirm: bool,
}

/// 连通测试失败类别（design：失败时按错误类别映射指引：key 无效 / 网络不通 /
/// 代理不通）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionFailureKind {
    /// 认证失败（401/403）：key 无效。
    KeyInvalid,
    /// 未填写 key（或未选 provider）。
    NotConfigured,
    /// 网络不通（未填代理）。
    Network,
    /// 代理不通（填了代理但连接失败或超时）。
    Proxy,
    /// 配额不足（429）。
    Quota,
    /// 服务端错误（5xx 与其他非 2xx）。
    Server,
    /// 配置无效（代理地址非法等）。
    InvalidConfig,
    /// 响应中途断开。
    Interrupted,
    /// 返回内容异常（无法识别）。
    Response,
}

impl ConnectionFailureKind {
    /// 失败类别标签（显示在「测试失败：<标签>」）。
    pub fn label(self) -> &'static str {
        match self {
            ConnectionFailureKind::KeyInvalid => "key 无效",
            ConnectionFailureKind::NotConfigured => "未配置 key",
            ConnectionFailureKind::Network => "网络不通",
            ConnectionFailureKind::Proxy => "代理不通",
            ConnectionFailureKind::Quota => "配额不足",
            ConnectionFailureKind::Server => "服务端错误",
            ConnectionFailureKind::InvalidConfig => "配置无效",
            ConnectionFailureKind::Interrupted => "连接中断",
            ConnectionFailureKind::Response => "返回异常",
        }
    }

    /// 对应指引（告诉不懂术语的用户下一步怎么做）。
    pub fn guidance(self) -> &'static str {
        match self {
            ConnectionFailureKind::KeyInvalid => {
                "请检查 API key 是否正确（是否多复制了空格、是否已过期或被禁用），确认后重新填写。"
            }
            ConnectionFailureKind::NotConfigured => "请先填写 API key 再测试连接。",
            ConnectionFailureKind::Network => {
                "请检查网络连接是否正常；如果所在网络需要代理，请在「代理地址」里填写后重试。"
            }
            ConnectionFailureKind::Proxy => {
                "请检查代理地址与端口是否正确、代理软件是否已启动，然后重试。"
            }
            ConnectionFailureKind::Quota => {
                "账户配额不足（429）：请检查服务商账户余额或调用频率限制。"
            }
            ConnectionFailureKind::Server => "AI 服务暂时不可用（服务端错误）：请稍后重试。",
            ConnectionFailureKind::InvalidConfig => "配置无效：请检查服务商、模型名与代理地址。",
            ConnectionFailureKind::Interrupted => {
                "连接中断：响应中途断开，请检查网络或代理稳定性后重试。"
            }
            ConnectionFailureKind::Response => {
                "返回内容无法识别：请检查模型名是否正确后重试。"
            }
        }
    }
}

/// 连通测试失败 → 失败类别（`has_proxy` 表示表单填了代理：网络类失败归为「代理不通」）。
pub fn connection_failure(error: &AiError, has_proxy: bool) -> ConnectionFailureKind {
    match error {
        AiError::RequestFailed { kind, .. } => match kind {
            RequestFailureKind::Auth => ConnectionFailureKind::KeyInvalid,
            RequestFailureKind::NotConfigured => ConnectionFailureKind::NotConfigured,
            RequestFailureKind::Network | RequestFailureKind::Timeout => {
                if has_proxy {
                    ConnectionFailureKind::Proxy
                } else {
                    ConnectionFailureKind::Network
                }
            }
            RequestFailureKind::Quota => ConnectionFailureKind::Quota,
            RequestFailureKind::Server => ConnectionFailureKind::Server,
            RequestFailureKind::InvalidConfig => ConnectionFailureKind::InvalidConfig,
        },
        AiError::StreamInterrupted { .. } => ConnectionFailureKind::Interrupted,
        AiError::Parse(_) => ConnectionFailureKind::Response,
    }
}

/// 连通测试结果（设置页与引导配置页共用，S2）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionTest {
    /// 尚未测试（或表单已修改，旧结果作废）。
    Idle,
    /// 正在测试。
    Testing,
    /// 测试通过。
    Passed,
    /// 测试失败：失败类别 + 指引 + 详情（错误信息，带实际请求地址便于自查）。
    Failed {
        kind: ConnectionFailureKind,
        guidance: String,
        detail: String,
    },
}

impl ConnectionTest {
    /// 结果摘要（界面主行）：通过显示「✓ 测试通过」，失败显示「测试失败：<类别>」。
    pub fn summary(&self) -> String {
        match self {
            ConnectionTest::Idle => String::new(),
            ConnectionTest::Testing => "正在测试连接…".into(),
            ConnectionTest::Passed => "✓ 测试通过".into(),
            ConnectionTest::Failed { kind, .. } => {
                format!("测试失败：{}", kind.label())
            }
        }
    }

    /// 失败时的指引与详情（通过/测试中为空）。
    pub fn detail(&self) -> String {
        match self {
            ConnectionTest::Failed {
                guidance, detail, ..
            } => {
                if detail.is_empty() {
                    guidance.clone()
                } else {
                    format!("{guidance}\n{detail}")
                }
            }
            _ => String::new(),
        }
    }

    /// 是否测试通过（界面配色用）。
    pub fn passed(&self) -> bool {
        matches!(self, ConnectionTest::Passed)
    }
}
