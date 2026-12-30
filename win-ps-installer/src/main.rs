#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! WinShellPilot 安装程序入口（ui-setup 3.1/3.2）：默认打开中文安装向导；
//! `--silent` 无人值守安装，`--uninstall` 卸载；`--install-dir` / `--desktop-dir`
//! 可覆盖安装目录与桌面目录（测试与自定义安装用），`--no-registry` 不写控制面板
//! 卸载入口。

use std::path::PathBuf;

use slint::ComponentHandle;

use win_ps_installer::{install, uninstall, InstallOptions, InstallerWizard};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut silent = false;
    let mut uninstall_mode = false;
    let mut register_uninstall = true;
    let mut install_dir: Option<PathBuf> = None;
    let mut desktop_dir: Option<PathBuf> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--silent" => silent = true,
            "--uninstall" => uninstall_mode = true,
            "--no-registry" => register_uninstall = false,
            "--install-dir" => {
                i += 1;
                install_dir = args.get(i).map(PathBuf::from);
            }
            "--desktop-dir" => {
                i += 1;
                desktop_dir = args.get(i).map(PathBuf::from);
            }
            other => {
                eprintln!("未知参数：{other}");
                std::process::exit(2);
            }
        }
        i += 1;
    }
    let defaults = InstallOptions::system_default();
    let options = InstallOptions {
        install_dir: install_dir.unwrap_or(defaults.install_dir),
        desktop_dir: desktop_dir.unwrap_or(defaults.desktop_dir),
        register_uninstall,
    };

    if uninstall_mode {
        match uninstall(&options) {
            Ok(()) => std::process::exit(0),
            Err(e) => {
                eprintln!("卸载失败：{e}");
                std::process::exit(1);
            }
        }
    }
    if silent {
        match install(&options) {
            Ok(summary) => {
                println!(
                    "已安装到 {}，桌面快捷方式：{}",
                    summary.install_dir.display(),
                    summary.shortcut.display()
                );
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("安装失败：{e}");
                std::process::exit(1);
            }
        }
    }
    match InstallerWizard::new(options) {
        Ok(wizard) => {
            if let Err(e) = wizard.window().run() {
                eprintln!("安装向导异常退出：{e}");
                std::process::exit(1);
            }
        }
        Err(e) => {
            eprintln!("安装向导启动失败：{e}");
            std::process::exit(1);
        }
    }
}
