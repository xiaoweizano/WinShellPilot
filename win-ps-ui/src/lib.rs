//! win-ps-ui：增强壳主窗口（Slint UI + Rust 控制器）。
//!
//! 控制器（controller）是纯 Rust 状态机，桥接 win-ps-core 异步 API 与
//! UI 事件；Slint 绑定层（main.rs）把控制器状态映射到窗口属性。

pub mod app;
pub mod controller;
pub mod setup;
pub mod suggest;
pub mod table;

pub use controller::{
    risk_label, Card, CardSegment, CardStatus, Controller, ControllerConfig, CoreGatewayBuilder,
    DiagnosisView, FixSuggestion, GatewayBuilder, HistoryItem, InputMode, OutputPhase, PendingExec,
    TabState,
};
pub use setup::{
    AiConfigForm, ConnectionFailureKind, ConnectionTest, KeyStatus, OnboardingState, OnboardingStep,
    ProviderOption, SettingsView,
};
pub use suggest::{CoreSuggestSource, SuggestSource, SuggestionItem};
pub use table::{OutputRow, TableData};
