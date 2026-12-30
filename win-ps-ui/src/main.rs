//! 主程序入口：任务 1.1 装配窗口骨架（输入区、输出区、卡片容器、历史侧栏）；
//! 控制器桥接在任务 1.2 接入。

slint::include_modules!();

fn main() {
    let app = AppWindow::new().expect("主窗口创建失败");
    app.set_output_phase("就绪".into());
    app.set_mode_hint("Enter 交给 AI".into());
    app.run().expect("Slint 事件循环异常退出");
}
