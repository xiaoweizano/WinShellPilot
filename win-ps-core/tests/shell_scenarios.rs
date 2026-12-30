//! S3：优先 pwsh 7 回退 5.1（基础回归）。
//!
//! 用合成 PATH 目录驱动三个分支：
//! 1. PATH 中存在可启动的 pwsh → 选用并报告 pwsh；
//! 2. PATH 中存在 pwsh 但启动失败 → 回退 5.1 并如实报告；
//! 3. PATH 中没有 pwsh → 直接回退 5.1。
//!
//! 「可启动的 pwsh」用复制系统 powershell.exe 改名 pwsh.exe 造出
//! （验证的是「发现 pwsh → 启动验证 → 选用」的路径，不依赖机器是否装了 pwsh 7）。

use std::fs;
use std::path::PathBuf;

use win_ps_core::{resolve_shell, ShellEdition};

fn scenario_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "win-ps-core-s3-{}-{}-{}",
        tag,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn system_powershell() -> PathBuf {
    let root = std::env::var_os("SystemRoot").expect("SystemRoot must exist on Windows");
    let path = PathBuf::from(root).join("System32\\WindowsPowerShell\\v1.0\\powershell.exe");
    assert!(path.is_file(), "system powershell.exe missing: {path:?}");
    path
}

/// S3 THEN：第一次会话使用 pwsh 7，且报告实际使用的版本。
#[test]
fn s3_prefers_startable_pwsh_in_path() {
    let dir = scenario_dir("ok");
    fs::copy(system_powershell(), dir.join("pwsh.exe")).unwrap();

    let shell = resolve_shell(&[dir]).expect("resolve must succeed");

    assert_eq!(shell.edition, ShellEdition::Pwsh7);
    assert_eq!(shell.path.file_name().unwrap(), "pwsh.exe");
    assert!(!shell.version.is_empty(), "must report real version");
}

/// S3 THEN：存在 pwsh 但启动失败时回退 5.1 并如实报告。
#[test]
fn s3_falls_back_to_51_when_pwsh_fails_to_start() {
    let dir = scenario_dir("broken");
    // 非法 PE：spawn 阶段即失败（%1 不是有效的 Win32 应用程序）
    fs::write(dir.join("pwsh.exe"), b"this is not a win32 executable").unwrap();

    let shell = resolve_shell(&[dir]).expect("resolve must fall back to 5.1");

    assert_eq!(shell.edition, ShellEdition::WindowsPowerShell51);
    assert!(shell.version.starts_with("5."), "reported: {}", shell.version);
    assert!(
        shell.path.ends_with("powershell.exe"),
        "fallback path: {:?}",
        shell.path
    );
}

/// S3 THEN：PATH 没有 pwsh 时直接回退 5.1。
#[test]
fn s3_falls_back_to_51_when_pwsh_absent() {
    let dir = scenario_dir("absent");

    let shell = resolve_shell(&[dir]).expect("resolve must fall back to 5.1");

    assert_eq!(shell.edition, ShellEdition::WindowsPowerShell51);
    assert!(shell.version.starts_with("5."), "reported: {}", shell.version);
}
