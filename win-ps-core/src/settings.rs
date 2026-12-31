//! 非 key 设置统一存储（spec「设置数据存储」，S10）：provider、模型名、
//! 代理、「OpenAI 兼容」自定义 base URL 与「已完成引导」标记，明文 JSON
//! 存用户数据目录的应用专属文件夹；与 key 文件分离（key 在 `keystore`，
//! DPAPI 加密）。

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, Result};

/// 非 key 应用设置（明文 JSON，S10）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct AppSettings {
    /// provider id（预设模板 id，如 "deepseek"/"claude"；`None` = 未配置）。
    #[serde(default)]
    pub provider: Option<String>,
    /// 模型名（`None` = 用 provider 预设默认模型）。
    #[serde(default)]
    pub model: Option<String>,
    /// HTTP 代理地址（如 `http://127.0.0.1:7890`；`None`/空 = 直连）。
    #[serde(default)]
    pub proxy: Option<String>,
    /// 自定义 base URL（「OpenAI 兼容（自定义 base URL）」预设用；
    /// `None`/空 = 用预设自带的 base URL）。
    #[serde(default)]
    pub base_url: Option<String>,
    /// 「已完成引导」标记（与设置同存储，S10）。
    #[serde(default)]
    pub onboarded: bool,
}

/// 设置存储：单文件（明文 JSON）。
pub struct SettingsStore {
    path: PathBuf,
}

impl SettingsStore {
    /// 打开指定路径的设置存储。
    pub fn open(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// 默认文件位置：`%APPDATA%\WinShellPilot\settings.json`（用户数据目录的
    /// 应用专属文件夹，与 key 文件分离；定位规则统一在 `crate::paths`）。
    pub fn default_path() -> Option<PathBuf> {
        crate::paths::app_data_file("settings.json")
    }

    /// 生产入口：默认路径打开；路径不可得时返回错误。
    pub fn open_default() -> Result<Self> {
        let path = Self::default_path().ok_or_else(|| {
            CoreError::InvalidRequest("无法定位用户数据目录（APPDATA）".into())
        })?;
        Ok(Self::open(path))
    }

    /// 读取设置：文件不存在 → 默认值；存在但损坏 → 错误（不静默重置）。
    pub fn load(&self) -> Result<AppSettings> {
        if !self.path.exists() {
            return Ok(AppSettings::default());
        }
        let text = std::fs::read_to_string(&self.path)?;
        serde_json::from_str(&text)
            .map_err(|e| CoreError::Execution(format!("设置文件解析失败：{e}")))
    }

    /// 保存设置（pretty JSON；保存后可读回，S10）。
    pub fn save(&self, settings: &AppSettings) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = serde_json::to_string_pretty(settings)?;
        std::fs::write(&self.path, text)?;
        Ok(())
    }
}
