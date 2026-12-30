//! 首次启动引导与设置页（ui-setup）：纯 Rust 视图状态与文案映射（不持有 Slint 类型）。
//!
//! - 引导（S1）：产品一句话说明、「配置 AI」与「先不配置，直接使用」两个入口；
//!   完成后写「已完成引导」标记（核心 `AppSettings.onboarded`，与设置同存储）；
//! - 设置页（S2–S4）：AI 配置表单（provider 预设、key 掩码输入、模型名、代理）、
//!   连通测试结果与失败原因指引、清空历史二次确认。

use win_ps_core::ai::gateway::{provider_preset, PROVIDER_PRESETS};

/// 引导：产品一句话说明（小白用户能看懂的说法）。
pub const PRODUCT_TAGLINE: &str =
    "说中文需求，得到 PowerShell 命令和逐段中文解释；确认后才执行，失败自动诊断。没配 AI 也能用本地模式。";

/// 引导：跳过说明（之后随时可在设置里配置）。
pub const ONBOARDING_SKIP_HINT: &str =
    "首次使用可以先配置 AI（填入自己的 API key，加密保存在本机）；也可以先跳过，以本地模式直接使用，之后随时可在设置里配置。";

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
    /// key 输入框内容（掩码显示；保存后立即清空，界面不保留副本）。
    pub key_input: String,
    /// 模型名（空 = 用预设默认模型）。
    pub model: String,
    /// 代理地址（空 = 直连）。
    pub proxy: String,
}

impl Default for AiConfigForm {
    fn default() -> Self {
        Self {
            provider: default_provider_id(),
            key_input: String::new(),
            model: String::new(),
            proxy: String::new(),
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
    /// AI 配置表单（provider、key 输入、模型名、代理）。
    pub form: AiConfigForm,
    /// 已保存 key 的脱敏状态（已配置 / 未配置）。
    pub key_status: KeyStatus,
    /// 保存/校验反馈文本。
    pub feedback: String,
}
