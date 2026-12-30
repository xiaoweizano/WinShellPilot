## Context

全新仓库。知识基线 docs/knowledge/architecture.md 已定 UI 技术：Slint 自绘（W2，用户否决 Tauri、Rust 无法直接用 WinUI 3）；核心逻辑在 win-ps-core，UI 通过核心的事件流获得执行输出与 AI 增量。最大待验证项是 Slint 中文输入法支持（开工首周验证，不成立回退 W1 或换 egui/iced，届时说明）。

## Goals / Non-Goals

**Goals:**
- 说需求 → 卡片 → 确认执行 → 输出/诊断的完整主流程
- 本地提示弹出层（毫秒级）
- 多标签会话
- 中性灰阶低装饰风格，突出解释文本的可读性

**Non-Goals:**
- 不做主题切换、字体自定义（后续扩展候选）
- 不做命令收藏夹、导出脚本（product.md 非目标）
- UI 层不直接调用 AI 或 PowerShell，一切经核心

## Decisions

- 结构：Slint UI + Rust 侧控制器（tokio 任务桥接核心异步 API 与 UI 事件回调）；流式数据经事件推送到 Slint 列表模型。
- 命令卡片为 Slint 组件，数据结构含命令文本、解释段落列表、风险标签、状态（待确认/执行中/完成/失败）。
- 提示弹出层输入防抖后查核心签名接口（缓存命中为毫秒级）。
- 多标签：每个标签对应核心的一个会话实例；标签关闭时先中止任务再释放会话。
- 表格化：对结构化输出（如 Format-Table 文本）做轻量解析渲染，解析失败退回等宽文本。

## Risks / Trade-offs

- Slint 中文 IME 风险：首周验证（architecture.md 待验证项），不成立时按预案换框架，接口层已把 UI 与核心解耦。
- 富文本（解释段落）渲染能力有限：以纯文本段落 + 等宽代码块呈现，避免引入完整 Markdown 渲染的复杂度。

（本 change 无新增基础回归场景：界面行为的正确性由 core-engine / core-ai 的基础回归托底，UI 自身按专项回归管理。）
