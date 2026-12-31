//! 应用用户数据目录定位（用户数据目录的应用专属文件夹；crate 内部复用）。
//!
//! history（history.db）、keystore（ai.key.bin）、settings（settings.json）
//! 共用同一定位规则：`%APPDATA%\WinShellPilot\<文件名>`，不写安装目录。

use std::path::PathBuf;

/// 应用专属数据目录下的文件：`%APPDATA%\WinShellPilot\<name>`。
/// `APPDATA` 不可得时返回 `None`。
pub fn app_data_file(name: &str) -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(base).join("WinShellPilot").join(name))
}
