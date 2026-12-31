//! PowerShell 版本探测与 shell 定位。
//!
//! 版本策略（design 决定）：优先 pwsh 7，检测不到或启动失败时回退
//! Windows PowerShell 5.1，并报告实际使用的版本。

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use crate::error::{CoreError, Result};

/// 启动验证的超时上限：候选 shell 挂起时按启动失败处理。
const VERIFY_TIMEOUT: Duration = Duration::from_secs(15);

/// 实际使用的 PowerShell 版本类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellEdition {
    Pwsh7,
    WindowsPowerShell51,
}

impl ShellEdition {
    pub fn label(self) -> &'static str {
        match self {
            ShellEdition::Pwsh7 => "PowerShell 7 (pwsh)",
            ShellEdition::WindowsPowerShell51 => "Windows PowerShell 5.1",
        }
    }
}

/// 探测结果：可执行文件路径、版本类别与真实版本号。
#[derive(Debug, Clone)]
pub struct ShellExecutable {
    pub path: PathBuf,
    pub edition: ShellEdition,
    pub version: String,
}

impl ShellExecutable {
    /// 命令执行的启动参数前缀（design 决定 C1：`-NoProfile -NonInteractive -Command`，
    /// 后接要执行的脚本文本）。启动验证与执行管线共用这一处定义。
    pub fn base_args() -> [&'static str; 3] {
        ["-NoProfile", "-NonInteractive", "-Command"]
    }
}

/// 在给定目录列表（等价于 PATH 的展开顺序）中定位可用 shell。
///
/// 规则：找到 pwsh → 启动验证，成功则用 pwsh 7、失败同样回退 5.1；
/// 没找到 pwsh 直接回退 5.1。
pub fn resolve_shell(search_dirs: &[PathBuf]) -> Result<ShellExecutable> {
    if let Some(candidate) = find_exe("pwsh.exe", search_dirs) {
        if let Ok(shell) = verify_shell(&candidate, ShellEdition::Pwsh7) {
            return Ok(shell);
        }
    }
    let powershell = find_exe("powershell.exe", search_dirs)
        .or_else(system_powershell)
        .ok_or(CoreError::NoShellFound)?;
    verify_shell(&powershell, ShellEdition::WindowsPowerShell51)
}

/// 用当前进程的 PATH 定位 shell（生产入口）。
pub fn resolve_shell_from_env() -> Result<ShellExecutable> {
    resolve_shell(&path_dirs())
}

/// 当前进程的 PATH 目录列表。
pub fn path_dirs() -> Vec<PathBuf> {
    std::env::var_os("PATH")
        .map(|v| std::env::split_paths(&v).collect())
        .unwrap_or_default()
}

/// 系统自带的 Windows PowerShell 5.1 位置（PATH 之外的最后兜底）。
/// 测试夹具（tests/common）也复用这一处，避免重复拼 System32 路径。
pub fn system_powershell() -> Option<PathBuf> {
    let root = std::env::var_os("SystemRoot")?;
    let path = PathBuf::from(root).join("System32\\WindowsPowerShell\\v1.0\\powershell.exe");
    path.is_file().then_some(path)
}

fn find_exe(exe: &str, dirs: &[PathBuf]) -> Option<PathBuf> {
    dirs.iter()
        .find(|dir| dir.join(exe).is_file())
        .map(|dir| dir.join(exe))
}

/// 启动验证：能执行并返回真实版本号才算可用。
fn verify_shell(exe: &Path, edition: ShellEdition) -> Result<ShellExecutable> {
    let mut child = Command::new(exe)
        .args(ShellExecutable::base_args())
        .arg("$PSVersionTable.PSVersion.ToString()")
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .stdin(Stdio::null())
        .spawn()
        .map_err(CoreError::Io)?;

    let mut stdout = child.stdout.take().expect("stdout is piped");
    let reader = thread::spawn(move || {
        use std::io::Read;
        let mut buf = String::new();
        // 版本号是 ASCII，解码失败按空处理即可
        let _ = stdout.read_to_string(&mut buf);
        buf
    });

    let deadline = Instant::now() + VERIFY_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                thread::sleep(Duration::from_millis(20));
            }
            Err(e) => return Err(CoreError::Io(e)),
        }
    };

    let version = reader.join().unwrap_or_default();
    let version = version.trim().to_string();
    match status {
        Some(status) if status.success() && !version.is_empty() => Ok(ShellExecutable {
            path: exe.to_path_buf(),
            edition,
            version,
        }),
        _ => Err(CoreError::ShellNotVerified(exe.display().to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn label_reports_both_editions() {
        assert_eq!(ShellEdition::Pwsh7.label(), "PowerShell 7 (pwsh)");
        assert_eq!(
            ShellEdition::WindowsPowerShell51.label(),
            "Windows PowerShell 5.1"
        );
    }
}
