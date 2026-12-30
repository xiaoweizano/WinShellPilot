//! WinShellPilot Windows 安装程序（ui-setup 3.1/3.2）：中文向导安装、桌面
//! 快捷方式与控制面板卸载入口。
//!
//! - 安装内容只有应用本体（win-ps-ui.exe）与卸载器，不含用户数据目录
//!   （历史、设置、加密 key 与签名缓存库由应用自己写到
//!   `%APPDATA%\WinShellPilot`）；
//! - 卸载移除全部安装文件、桌面快捷方式与控制面板卸载入口，不触碰用户数据目录。

use std::path::{Path, PathBuf};

use slint::ComponentHandle;

slint::include_modules!();

/// 应用本体文件名。
pub const APP_EXE_NAME: &str = "win-ps-ui.exe";
/// 安装目录里的卸载器文件名（安装时复制本安装程序）。
pub const UNINSTALLER_NAME: &str = "WinShellPilot-uninstall.exe";
/// 桌面快捷方式文件名。
pub const SHORTCUT_NAME: &str = "WinShellPilot.lnk";
/// 应用显示名（快捷方式说明、控制面板卸载入口显示名）。
pub const APP_NAME: &str = "WinShellPilot";
/// 控制面板卸载入口注册表项（HKCU，无需管理员）。
pub const UNINSTALL_REG_KEY: &str =
    "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\WinShellPilot";

/// 构建期嵌入的应用本体（发布打包脚本用 `WSP_APP_EXE` 指定）；为空时从
/// 安装器同目录读取 win-ps-ui.exe（开发/测试构建）。
const EMBEDDED_PAYLOAD: &[u8] = include_bytes!(env!("WSP_APP_PAYLOAD"));

/// 安装选项。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallOptions {
    /// 安装目录（默认 `%LOCALAPPDATA%\Programs\WinShellPilot`）。
    pub install_dir: PathBuf,
    /// 桌面目录（默认 `%USERPROFILE%\Desktop`）。
    pub desktop_dir: PathBuf,
    /// 是否写控制面板卸载入口（注册表 HKCU\...\Uninstall\WinShellPilot）。
    pub register_uninstall: bool,
}

impl InstallOptions {
    /// 系统默认：当前用户的安装目录与桌面。
    pub fn system_default() -> Self {
        Self {
            install_dir: default_install_dir(),
            desktop_dir: default_desktop_dir(),
            register_uninstall: true,
        }
    }
}

/// 默认安装目录：当前用户的应用安装目录（`%LOCALAPPDATA%\Programs\WinShellPilot`）。
pub fn default_install_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("Programs").join(APP_NAME)
}

/// 默认桌面目录：`%USERPROFILE%\Desktop`。
pub fn default_desktop_dir() -> PathBuf {
    let base = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("Desktop")
}

/// 安装结果摘要（向导完成页与测试用）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallSummary {
    pub install_dir: PathBuf,
    pub app_exe: PathBuf,
    pub shortcut: PathBuf,
}

/// 应用本体内容：嵌入的负载优先，否则取安装器同目录（或其上级目录，
/// 对应 `target/<profile>` 下的测试二进制）的 win-ps-ui.exe。
pub fn app_payload() -> Result<Vec<u8>, String> {
    if !EMBEDDED_PAYLOAD.is_empty() {
        return Ok(EMBEDDED_PAYLOAD.to_vec());
    }
    let exe = std::env::current_exe().map_err(|e| format!("无法定位安装程序：{e}"))?;
    let mut dir = exe.parent().map(Path::to_path_buf);
    for _ in 0..2 {
        let Some(current) = dir else { break };
        let candidate = current.join(APP_EXE_NAME);
        if candidate.is_file() {
            return std::fs::read(&candidate).map_err(|e| {
                format!("读取应用本体失败（{}）：{e}", candidate.display())
            });
        }
        dir = current.parent().map(Path::to_path_buf);
    }
    Err(format!(
        "安装包缺少应用本体（未找到 {}）：请先构建 win-ps-ui 或使用打包脚本",
        APP_EXE_NAME
    ))
}

/// 安装（应用本体取嵌入负载或同目录的 win-ps-ui.exe）。
pub fn install(options: &InstallOptions) -> Result<InstallSummary, String> {
    let payload = app_payload()?;
    install_with(&payload, options)
}

/// 安装：写入应用本体、复制卸载器、创建桌面快捷方式、写控制面板卸载入口。
/// 不创建、不写入用户数据目录。
pub fn install_with(payload: &[u8], options: &InstallOptions) -> Result<InstallSummary, String> {
    if payload.is_empty() {
        return Err("安装包缺少应用本体".into());
    }
    std::fs::create_dir_all(&options.install_dir)
        .map_err(|e| format!("创建安装目录失败：{e}"))?;
    let app_exe = options.install_dir.join(APP_EXE_NAME);
    std::fs::write(&app_exe, payload).map_err(|e| format!("写入应用本体失败：{e}"))?;
    // 卸载器：复制本安装程序到安装目录（控制面板卸载调用它）
    let uninstaller = options.install_dir.join(UNINSTALLER_NAME);
    let current = std::env::current_exe().map_err(|e| format!("无法定位安装程序：{e}"))?;
    std::fs::copy(&current, &uninstaller).map_err(|e| format!("写入卸载程序失败：{e}"))?;
    // 桌面快捷方式
    std::fs::create_dir_all(&options.desktop_dir)
        .map_err(|e| format!("创建桌面目录失败：{e}"))?;
    let shortcut = options.desktop_dir.join(SHORTCUT_NAME);
    create_shortcut(&shortcut, &app_exe, &options.install_dir)?;
    // 控制面板卸载入口（HKCU，无需管理员）
    if options.register_uninstall {
        register_uninstall(options, &uninstaller)?;
    }
    Ok(InstallSummary {
        install_dir: options.install_dir.clone(),
        app_exe,
        shortcut,
    })
}

/// 控制面板卸载命令（带安装目录与桌面目录参数，直接可执行）。
pub fn uninstall_command(options: &InstallOptions) -> String {
    format!(
        "\"{}\" --uninstall --install-dir \"{}\" --desktop-dir \"{}\"",
        options.install_dir.join(UNINSTALLER_NAME).display(),
        options.install_dir.display(),
        options.desktop_dir.display()
    )
}

/// 卸载：移除全部安装文件（应用本体与卸载器）、桌面快捷方式与控制面板卸载
/// 入口；不触碰用户数据目录（历史、设置、加密 key 与签名缓存库保留）。
pub fn uninstall(options: &InstallOptions) -> Result<(), String> {
    let app_exe = options.install_dir.join(APP_EXE_NAME);
    let uninstaller = options.install_dir.join(UNINSTALLER_NAME);
    let shortcut = options.desktop_dir.join(SHORTCUT_NAME);
    remove_file_if_exists(&app_exe)?;
    remove_file_if_exists(&shortcut)?;
    if options.register_uninstall {
        remove_uninstall_registry()?;
    }
    // 卸载器自身正在运行：由后台命令在进程退出后删除
    let current = std::env::current_exe().ok();
    let self_is_uninstaller = current
        .as_ref()
        .map(|p| same_path(p, &uninstaller))
        .unwrap_or(false);
    if self_is_uninstaller {
        schedule_self_delete(&uninstaller);
    } else {
        remove_file_if_exists(&uninstaller)?;
    }
    // 安装目录变空时一并移除（不留空目录；不触碰用户数据目录）
    if options.install_dir.is_dir() && dir_is_empty(&options.install_dir) {
        let _ = std::fs::remove_dir(&options.install_dir);
    }
    Ok(())
}

fn remove_file_if_exists(path: &Path) -> Result<(), String> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("删除 {} 失败：{e}", path.display())),
    }
}

fn dir_is_empty(dir: &Path) -> bool {
    std::fs::read_dir(dir)
        .map(|mut it| it.next().is_none())
        .unwrap_or(false)
}

/// 路径比较（Windows 不区分大小写与斜杠方向）。
fn same_path(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| p.to_string_lossy().replace('/', "\\").to_lowercase();
    norm(a) == norm(b)
}

/// 卸载器自删：起一个隐藏的后台命令，等本进程退出后删除卸载器文件。
fn schedule_self_delete(path: &Path) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let cmd = format!(
        "/C ping -n 2 127.0.0.1 >NUL & del /F /Q \"{}\"",
        path.display()
    );
    let _ = std::process::Command::new("cmd.exe")
        .raw_arg(cmd)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}

/// 在 `lnk` 创建指向 `target` 的快捷方式（IShellLinkW + IPersistFile）。
fn create_shortcut(lnk: &Path, target: &Path, working_dir: &Path) -> Result<(), String> {
    use windows::core::{Interface, HSTRING};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};

    let target_w = HSTRING::from(target.to_string_lossy().as_ref());
    let dir_w = HSTRING::from(working_dir.to_string_lossy().as_ref());
    let lnk_w = HSTRING::from(lnk.to_string_lossy().as_ref());
    let desc_w = HSTRING::from("WinShellPilot：说中文需求，得到 PowerShell 命令和解释");
    unsafe {
        // COM 初始化：S_OK / S_FALSE 成功初始化，负值表示已由别处初始化（继续）
        let init = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let built = (|| -> Result<(), String> {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("创建桌面快捷方式失败：{e}"))?;
            link.SetPath(&target_w)
                .map_err(|e| format!("创建桌面快捷方式失败（目标）：{e}"))?;
            let _ = link.SetWorkingDirectory(&dir_w);
            let _ = link.SetDescription(&desc_w);
            let _ = link.SetIconLocation(&target_w, 0);
            let persist: IPersistFile = link
                .cast()
                .map_err(|e| format!("创建桌面快捷方式失败（保存接口）：{e}"))?;
            persist
                .Save(&lnk_w, true)
                .map_err(|e| format!("创建桌面快捷方式失败（写文件）：{e}"))?;
            Ok(())
        })();
        if init.0 >= 0 {
            CoUninitialize();
        }
        built
    }
}

/// 写控制面板卸载入口（HKCU，无需管理员）：「应用和功能」里可见并可卸载。
fn register_uninstall(options: &InstallOptions, _uninstaller: &Path) -> Result<(), String> {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, HKEY, HKEY_CURRENT_USER, KEY_WRITE, REG_OPTION_NON_VOLATILE,
    };
    unsafe {
        let mut key = HKEY::default();
        let status = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(UNINSTALL_REG_KEY),
            0,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut key,
            None,
        );
        if status != ERROR_SUCCESS {
            return Err(format!("写控制面板卸载入口失败（创建注册表项）：{}", status.0));
        }
        let result = (|| -> Result<(), String> {
            let icon = options.install_dir.join(APP_EXE_NAME);
            let command = uninstall_command(options);
            let values: [(&str, String); 7] = [
                ("DisplayName", APP_NAME.to_string()),
                ("DisplayVersion", env!("CARGO_PKG_VERSION").to_string()),
                ("Publisher", APP_NAME.to_string()),
                ("InstallLocation", options.install_dir.display().to_string()),
                ("DisplayIcon", icon.display().to_string()),
                ("UninstallString", command.clone()),
                ("QuietUninstallString", command),
            ];
            for (name, value) in values {
                set_reg_sz(key, name, &value)?;
            }
            Ok(())
        })();
        let _ = RegCloseKey(key);
        result
    }
}

/// 写一条 REG_SZ 注册表值（UTF-16 + 结尾 NUL 的字节）。
unsafe fn set_reg_sz(
    key: windows::Win32::System::Registry::HKEY,
    name: &str,
    value: &str,
) -> Result<(), String> {
    use windows::core::HSTRING;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{RegSetValueExW, REG_SZ};
    let data: Vec<u8> = value
        .encode_utf16()
        .chain(std::iter::once(0))
        .flat_map(|u| u.to_le_bytes())
        .collect();
    let status = RegSetValueExW(key, &HSTRING::from(name), 0, REG_SZ, Some(data.as_slice()));
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(format!("写控制面板卸载入口失败（{name}）：{}", status.0))
    }
}

/// 移除控制面板卸载入口注册表项（不存在视为已移除）。
fn remove_uninstall_registry() -> Result<(), String> {
    use windows::core::HSTRING;
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS};
    use windows::Win32::System::Registry::{RegDeleteTreeW, HKEY_CURRENT_USER};
    unsafe {
        let status = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(UNINSTALL_REG_KEY));
        if status == ERROR_SUCCESS
            || status == ERROR_FILE_NOT_FOUND
            || status == ERROR_PATH_NOT_FOUND
        {
            Ok(())
        } else {
            Err(format!("移除控制面板卸载入口失败：{}", status.0))
        }
    }
}

/// 安装向导：Slint 中文向导窗口 + 安装选项。
pub struct InstallerWizard {
    window: InstallerWindow,
    options: InstallOptions,
}

impl InstallerWizard {
    /// 装配向导：首页展示安装目录；点「开始安装」完成安装后进入完成页；
    /// 点「完成」关闭窗口。
    pub fn new(options: InstallOptions) -> Result<Self, slint::PlatformError> {
        let window = InstallerWindow::new()?;
        window.set_page(0);
        window.set_install_dir(options.install_dir.display().to_string().into());
        window.set_done_text(String::new().into());
        window.set_error_text(String::new().into());

        let weak = window.as_weak();
        let install_options = options.clone();
        window.on_start_install(move || {
            let Some(window) = weak.upgrade() else {
                return;
            };
            match install(&install_options) {
                Ok(summary) => {
                    window.set_error_text(String::new().into());
                    window.set_done_text(
                        format!(
                            "已安装到 {}，并在桌面创建了快捷方式 {}。",
                            summary.install_dir.display(),
                            SHORTCUT_NAME
                        )
                        .into(),
                    );
                    window.set_page(1);
                }
                Err(e) => window.set_error_text(format!("安装失败：{e}").into()),
            }
        });
        let weak = window.as_weak();
        window.on_finish(move || {
            if let Some(window) = weak.upgrade() {
                let _ = window.hide();
            }
        });

        Ok(Self { window, options })
    }

    /// 向导窗口（测试与入口用）。
    pub fn window(&self) -> &InstallerWindow {
        &self.window
    }

    /// 安装选项。
    pub fn options(&self) -> &InstallOptions {
        &self.options
    }
}
