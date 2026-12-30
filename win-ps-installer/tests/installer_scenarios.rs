//! 安装程序场景测试（S5）：运行安装程序完成向导安装 → 桌面出现快捷方式，
//! 双击可启动应用；安装内容不含用户数据目录；卸载移除安装文件并保留用户数据。

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use win_ps_installer::{
    InstallOptions, InstallerWizard, APP_EXE_NAME, APP_NAME, SHORTCUT_NAME, UNINSTALLER_NAME,
    UNINSTALL_REG_KEY,
};

/// 进程内唯一的临时目录。
fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "win-ps-installer-{}-{}-{}",
        tag,
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// 构建产物里的安装程序可执行文件。
fn installer_exe() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_win-ps-installer"))
}

/// 用 PowerShell 的 WScript.Shell COM 解析 .lnk 快捷方式的目标路径。
fn resolve_shortcut_target(lnk: &Path) -> String {
    let script = format!(
        "$s = (New-Object -ComObject WScript.Shell).CreateShortcut('{}'); Write-Output $s.TargetPath",
        lnk.display()
    );
    let out = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .output()
        .expect("运行 PowerShell 解析快捷方式");
    assert!(
        out.status.success(),
        "解析快捷方式失败：{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// 控制面板卸载入口注册表项是否存在。
fn uninstall_registry_exists() -> bool {
    Command::new("reg")
        .args(["query", &format!("HKCU\\{UNINSTALL_REG_KEY}")])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// S5：运行安装程序完成安装 → 桌面出现快捷方式（指向安装后的应用本体），
/// 双击可启动应用；安装内容不含用户数据目录；卸载移除安装文件与卸载入口、
/// 保留用户数据。
#[test]
fn s5_silent_install_creates_desktop_shortcut_and_app_starts() {
    let root = temp_dir("silent");
    let install_dir = root.join("program");
    let desktop_dir = root.join("desktop");
    let appdata = root.join("appdata");

    // 运行安装程序完成安装（等价于向导里点「开始安装」到完成）
    let out = Command::new(installer_exe())
        .args([
            "--silent",
            "--install-dir",
            install_dir.to_str().unwrap(),
            "--desktop-dir",
            desktop_dir.to_str().unwrap(),
        ])
        .output()
        .expect("运行安装程序");
    assert!(
        out.status.success(),
        "安装失败：{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );

    // 安装内容：应用本体与卸载器；不含用户数据目录的文件
    let installed_exe = install_dir.join(APP_EXE_NAME);
    assert!(installed_exe.is_file(), "安装目录应有应用本体");
    assert!(
        install_dir.join(UNINSTALLER_NAME).is_file(),
        "安装目录应有卸载器"
    );
    for user_data in ["history.db", "settings.json", "ai.key.bin"] {
        assert!(
            !install_dir.join(user_data).exists(),
            "安装内容不得含用户数据文件 {user_data}"
        );
    }
    assert!(!appdata.exists(), "安装不应创建用户数据目录");

    // 控制面板卸载入口已注册
    assert!(uninstall_registry_exists(), "应写入控制面板卸载入口");

    // 桌面出现快捷方式，目标指向安装后的应用本体
    let lnk = desktop_dir.join(SHORTCUT_NAME);
    assert!(lnk.is_file(), "桌面应出现快捷方式 {}", lnk.display());
    let target = resolve_shortcut_target(&lnk);
    assert_eq!(
        target.to_lowercase(),
        installed_exe.to_string_lossy().to_lowercase(),
        "快捷方式目标应为安装后的应用本体"
    );

    // 双击快捷方式可启动应用（用隔离的 APPDATA 启动快捷方式指向的应用本体）
    let mut child = Command::new(&installed_exe)
        .env("APPDATA", &appdata)
        .spawn()
        .expect("启动安装后的应用");
    std::thread::sleep(Duration::from_secs(2));
    let running = child.try_wait().expect("查询进程状态").is_none();
    let _ = child.kill();
    let _ = child.wait();
    assert!(running, "双击快捷方式目标应能启动应用并保持运行");

    // 卸载：移除安装文件、快捷方式与卸载入口，保留用户数据目录
    let user_data_dir = appdata.join(APP_NAME);
    std::fs::create_dir_all(&user_data_dir).unwrap();
    std::fs::write(user_data_dir.join("settings.json"), "{}").unwrap();
    let out = Command::new(install_dir.join(UNINSTALLER_NAME))
        .args([
            "--uninstall",
            "--install-dir",
            install_dir.to_str().unwrap(),
            "--desktop-dir",
            desktop_dir.to_str().unwrap(),
        ])
        .output()
        .expect("运行卸载程序");
    assert!(
        out.status.success(),
        "卸载失败：{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!installed_exe.exists(), "卸载后应用本体应被移除");
    assert!(!lnk.exists(), "卸载后桌面快捷方式应被移除");
    assert!(!uninstall_registry_exists(), "卸载后卸载入口应被移除");
    assert!(
        user_data_dir.join("settings.json").is_file(),
        "卸载不得触碰用户数据目录"
    );
}

/// S5（向导）：向导首页展示安装目录，点「开始安装」完成安装并进入完成页，
/// 桌面出现快捷方式、安装目录有应用本体；点「完成」收尾。
#[test]
fn s5_wizard_install_creates_shortcut_and_completes() {
    i_slint_backend_testing::init_no_event_loop();
    let root = temp_dir("wizard");
    let options = InstallOptions {
        install_dir: root.join("program"),
        desktop_dir: root.join("desktop"),
        // 向导界面流程不写注册表，避免测试改用户注册表
        register_uninstall: false,
    };
    let wizard = InstallerWizard::new(options.clone()).expect("安装向导窗口");
    let window = wizard.window();
    assert_eq!(window.get_page(), 0, "向导首页");
    assert!(
        window.get_install_dir().contains("program"),
        "向导首页展示安装目录：{:?}",
        window.get_install_dir()
    );

    // 点「开始安装」→ 向导完成安装并进入完成页
    let start = i_slint_backend_testing::ElementHandle::find_by_element_id(
        window,
        "InstallerWindow::start-install-button",
    )
    .next()
    .expect("向导应有「开始安装」按钮");
    assert_eq!(start.accessible_label().as_deref(), Some("开始安装"));
    start.mock_single_click(slint::platform::PointerEventButton::Left);
    assert_eq!(window.get_page(), 1, "安装完成后进入完成页");
    assert!(
        window.get_done_text().contains("桌面创建了快捷方式"),
        "完成页说明已创建快捷方式：{:?}",
        window.get_done_text()
    );
    assert!(window.get_error_text().is_empty(), "向导无错误文本");

    // 桌面出现快捷方式、安装目录有应用本体
    let installed_exe = options.install_dir.join(APP_EXE_NAME);
    assert!(installed_exe.is_file(), "安装目录应有应用本体");
    let lnk = options.desktop_dir.join(SHORTCUT_NAME);
    assert!(lnk.is_file(), "桌面应出现快捷方式");
    assert_eq!(
        resolve_shortcut_target(&lnk).to_lowercase(),
        installed_exe.to_string_lossy().to_lowercase()
    );

    // 完成页有「完成」按钮
    let finish = i_slint_backend_testing::ElementHandle::find_by_element_id(
        window,
        "InstallerWindow::finish-button",
    )
    .next()
    .expect("完成页应有「完成」按钮");
    assert_eq!(finish.accessible_label().as_deref(), Some("完成"));
    finish.mock_single_click(slint::platform::PointerEventButton::Left);
}
