//! AI key 加密存储（spec「key 加密存储」，S1）：Windows DPAPI（当前用户
//! 作用域）加密后落盘用户数据目录的应用专属文件夹；明文不落盘、不写日志。
//!
//! DPAPI 绑定当前 Windows 用户：换用户/换机器解不开（design 已接受该取舍，
//! 设置页提供重新填写入口）。

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::error::{CoreError, Result};

/// 应用专属 DPAPI 熵（附加防御：解密必须携带同熵）。
const ENTROPY: &[u8] = b"WinShellPilot/ai-key/v1";

/// 加密落盘的载荷：provider id 与 key 一并保存（JSON → DPAPI）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredKey {
    pub provider: String,
    pub key: String,
}

/// AI key 存储：单文件（DPAPI 密文）。
pub struct ApiKeyStore {
    path: PathBuf,
}

impl ApiKeyStore {
    /// 打开指定路径的 key 存储。
    pub fn open(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// 默认文件位置：`%APPDATA%\WinShellPilot\ai.key.bin`（用户数据目录的
    /// 应用专属文件夹；与历史库同目录，不写安装目录）。
    pub fn default_path() -> Option<PathBuf> {
        let base = std::env::var_os("APPDATA")?;
        Some(PathBuf::from(base).join("WinShellPilot").join("ai.key.bin"))
    }

    /// 生产入口：默认路径打开；路径不可得时返回错误。
    pub fn open_default() -> Result<Self> {
        let path = Self::default_path().ok_or_else(|| {
            CoreError::InvalidRequest("无法定位用户数据目录（APPDATA）".into())
        })?;
        Ok(Self::open(path))
    }

    /// 保存 key：DPAPI 加密后写入（明文不落盘，S1）。
    pub fn save(&self, provider: &str, key: &str) -> Result<()> {
        if provider.trim().is_empty() || key.is_empty() {
            return Err(CoreError::InvalidRequest("provider 或 key 为空".into()));
        }
        let payload = serde_json::to_vec(&StoredKey {
            provider: provider.to_string(),
            key: key.to_string(),
        })?;
        let blob = dpapi_protect(&payload)?;
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&self.path, blob)?;
        Ok(())
    }

    /// 读取 key：文件不存在 → `None`；存在则 DPAPI 解密并解析。
    pub fn load(&self) -> Result<Option<StoredKey>> {
        if !self.path.exists() {
            return Ok(None);
        }
        let blob = std::fs::read(&self.path)?;
        let payload = dpapi_unprotect(&blob)?;
        let stored: StoredKey = serde_json::from_slice(&payload)
            .map_err(|e| CoreError::Execution(format!("key 文件解析失败：{e}")))?;
        Ok(Some(stored))
    }

    /// 清除 key（删除密文文件）。
    pub fn clear(&self) -> Result<()> {
        if self.path.exists() {
            std::fs::remove_file(&self.path)?;
        }
        Ok(())
    }
}

/// DPAPI 加密（当前用户作用域 + 应用专属熵）。
fn dpapi_protect(data: &[u8]) -> Result<Vec<u8>> {
    use windows::core::w;
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::{
        CryptProtectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };
    unsafe {
        let input = CRYPT_INTEGER_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_ptr() as *mut u8,
        };
        let entropy = CRYPT_INTEGER_BLOB {
            cbData: ENTROPY.len() as u32,
            pbData: ENTROPY.as_ptr() as *mut u8,
        };
        let mut output = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: std::ptr::null_mut(),
        };
        CryptProtectData(
            &input,
            w!("WinShellPilot AI Key"),
            Some(&entropy),
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
        .map_err(|e| CoreError::Execution(format!("DPAPI 加密失败：{e}")))?;
        let out = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        if !output.pbData.is_null() {
            LocalFree(HLOCAL(output.pbData.cast()));
        }
        Ok(out)
    }
}

/// DPAPI 解密（当前用户作用域 + 应用专属熵）。
fn dpapi_unprotect(blob: &[u8]) -> Result<Vec<u8>> {
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::{
        CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };
    unsafe {
        let input = CRYPT_INTEGER_BLOB {
            cbData: blob.len() as u32,
            pbData: blob.as_ptr() as *mut u8,
        };
        let entropy = CRYPT_INTEGER_BLOB {
            cbData: ENTROPY.len() as u32,
            pbData: ENTROPY.as_ptr() as *mut u8,
        };
        let mut output = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: std::ptr::null_mut(),
        };
        CryptUnprotectData(
            &input,
            None,
            Some(&entropy),
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        )
        .map_err(|e| {
            CoreError::Execution(format!("DPAPI 解密失败（key 文件损坏或来自其他用户）：{e}"))
        })?;
        let out = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        if !output.pbData.is_null() {
            LocalFree(HLOCAL(output.pbData.cast()));
        }
        Ok(out)
    }
}
