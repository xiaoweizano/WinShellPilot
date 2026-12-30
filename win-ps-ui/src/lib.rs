//! win-ps-ui：增强壳主窗口（Slint UI + Rust 控制器）。
//!
//! 控制器（controller）是纯 Rust 状态机，桥接 win-ps-core 异步 API 与
//! UI 事件；绑定层把控制器状态映射到窗口属性。
