use std::path::PathBuf;

fn main() {
    // 应用本体（win-ps-ui.exe）嵌入：发布打包脚本用 WSP_APP_EXE 指定；否则取
    // 同 profile 目录下的 win-ps-ui.exe（先 cargo build -p win-ps-ui）；都没有
    // 时放入空占位（安装器运行时再从自身同目录读取 win-ps-ui.exe）。
    println!("cargo:rerun-if-env-changed=WSP_APP_EXE");
    println!("cargo:rerun-if-changed=build.rs");
    let payload = std::env::var_os("WSP_APP_EXE")
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .or_else(|| {
            let out = PathBuf::from(std::env::var_os("OUT_DIR")?);
            // OUT_DIR = <target>/<profile>/build/<pkg>-<hash>/out
            let profile_dir = out.parent()?.parent()?.parent()?.to_path_buf();
            let candidate = profile_dir.join("win-ps-ui.exe");
            candidate.is_file().then_some(candidate)
        });
    let payload_path = match payload {
        Some(p) => {
            println!("cargo:rerun-if-changed={}", p.display());
            p
        }
        None => {
            let empty = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"))
                .join("win_ps_ui_payload_missing.bin");
            std::fs::write(&empty, []).expect("写入空占位失败");
            empty
        }
    };
    println!(
        "cargo:rustc-env=WSP_APP_PAYLOAD={}",
        payload_path.to_string_lossy().replace('\\', "/")
    );
    // 安装向导界面（Slint；带调试信息供集成测试定位界面元素）
    let config = slint_build::CompilerConfiguration::new().with_debug_info(true);
    slint_build::compile_with_config("ui/installer.slint", config).expect("Slint 编译失败");
}
