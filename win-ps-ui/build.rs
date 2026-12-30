fn main() {
    // 生成调试信息（元素 id）供集成测试经 Slint 测试后端定位界面元素
    let config = slint_build::CompilerConfiguration::new().with_debug_info(true);
    slint_build::compile_with_config("ui/appwindow.slint", config).expect("Slint 编译失败");
}
