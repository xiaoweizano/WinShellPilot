# 架构

## 当前有效意图与约束

- 全栈 Rust，单一桌面应用进程；核心逻辑独立 crate（`win-ps-core`），UI 为独立 crate，二者同进程。
- 五个组件各只有一个维护者：桌面 UI（Slint）、命令引擎（PowerShell 调用、会话状态、编码、历史、安全闸门）、AI 网关（provider 抽象、流式、prompt）、本地知识层（速查库、诊断规则库、命令签名查询）、持久化（SQLite：历史、缓存；key 用 Windows DPAPI 加密）。
- AI key 用 DPAPI 加密存本地；key 不在界面层长期驻留或缓存，输入后立即交核心加密保存，界面不保存副本；所有 AI 调用经核心的 provider trait，流式结果以事件推给 UI。
- 智能命令提示由本地签名库驱动（毫秒级、零费用、离线可用）；AI 只负责「中文需求→命令+解释」与错误深度诊断。
- 网络与代理是目标用户现实：HTTP 客户端必须支持用户自配代理。

## 重要决定

### 进程架构：单体进程 + 核心 crate（弃选：常驻后台服务 + 多前端）
- 背景与理由：产品给小白用户，双击即用是硬要求；daemon 带来安装、升级、崩溃恢复复杂度。
- 当前决定：A1。核心逻辑做成独立 crate，未来可加命令行入口复用。
- 评审状态：待评审
- 实现情况：已验证实现；核心逻辑独立成 win-ps-core crate，win-ps-ui（Slint 界面 + 控制器）与 win-ps-installer 同进程消费；四成员验收场景测试均通过（cargo test -p win-ps-core 各 *_scenarios、win-ps-ui 的 ui_scenarios/ui_binding/setup_scenarios、win-ps-installer 的 installer_scenarios）。

### AI 调用归属：Rust 核心统一网关（弃选：前端直连）
- 背景与理由：key 不进前端内存，换模型厂商不动 UI；诊断与生成共用重试、限流与代理配置。
- 当前决定：B1。provider trait：OpenAI 兼容（DeepSeek/Kimi/通义/官方 GPT）+ Claude。
- 评审状态：待评审
- 实现情况：已验证实现；win-ps-core/src/ai（provider trait + openai/claude 实现）、gateway 统一装配预设/设置/key、集中请求重试与代理、流式结果推给 UI；cargo test -p win-ps-core --test provider_scenarios（S2/S3）、generation_scenarios（S4/S5）、diagnose_scenarios（S8/S11）、keystore_scenarios（S1）、settings_scenarios（S10）通过。

### PowerShell 执行模型：每命令独立启动 + Rust 维护会话状态（弃选：长驻进程）
- 背景与理由：每命令 spawn `powershell -Command`，进程崩溃不连环、编码可控；代价是用户自定义变量跨命令不保留（目标用户不定义变量，无感）。长驻进程的提示符解析、输出边界、GBK 处理脆弱。
- 当前决定：C1。工作目录、环境变量由 Rust 侧维护并注入每条命令。
- 评审状态：待评审
- 实现情况：已验证实现；win-ps-core/src/executor.rs 每命令独立 spawn，win-ps-core/src/session.rs 由 Rust 维护工作目录与环境变量并注入每条命令；cargo test -p win-ps-core --test exec_scenarios（S1）与 --test session_scenarios（S2/S4）通过。

### 智能命令提示：本地签名库 + 动态查询（弃选：输入全程 AI 实时提示）
- 背景与理由：AI 逐键提示有 1 秒以上延迟、token 费用高、离线全废；本地签名数据可从 `Get-Command`/`Get-Help` 动态获取并缓存（壳的优势：底下是真 PowerShell）。
- 当前决定：D1。本地即时提示；叠加常用外部工具（git 等）与用户历史。
- 评审状态：待评审
- 实现情况：已验证实现；win-ps-core/src/suggest.rs 与 internal.rs 从 Get-Command/Get-Help 探测签名并缓存（history 的 signature_cache）、前缀签名查询、外部工具与历史候选；win-ps-ui 候选弹层、↑/↓ 选择与回车补全即执行；cargo test -p win-ps-core --test suggest_scenarios（S9/S12）、history_scenarios（S13）与 ui-main 场景 S3/S9、ui_binding 通过。

### 智能错误诊断：分层诊断（弃选：纯 AI 翻译）
- 背景与理由：常见错（拼写、权限、编码、路径）本地规则可秒级给出且离线可用；疑难错才带上下文问 AI。
- 当前决定：E1。本地规则库优先，AI 兜底；AI 修复命令同样先解释、确认后执行。
- 评审状态：待评审
- 实现情况：已验证实现；win-ps-core/src/diagnose.rs 本地规则库优先、未命中回落 AI，修复命令经同一安全闸门；diagnose_scenarios（S8/S11）、local_knowledge_scenarios（S7）、gate_scenarios（S6）通过；界面诊断视图（含流式中断保留与重试入口）由 ui_scenarios（S4/S11）覆盖。

### UI 技术：Slint 自绘（弃选：Tauri；弃选：WinUI 3；弃选：Win32 原生控件）
- 背景与理由：用户否决 Tauri（不想 Web 前端），又要求原生 Win UI；但 WinUI 3 的 XAML 工具链只有 C#/C++，Rust 不可用，强行采用意味着双语言栈。用户在「纯 Rust 自绘（W2）」与「C# WinUI3 + Rust 核心（W1）」之间选了 W2。Win32 原生控件（native-windows-gui）表现力不足且维护停滞。
- 当前决定：W2，框架选 Slint（Fluent 风格主题）。
- 评审状态：待评审
- 实现情况：已验证实现；win-ps-ui/ui/appwindow.slint（单窗口 Slint 界面，std-widgets）+ win-ps-ui/src/{app,controller,setup,suggest,table}.rs 绑定层，win-ps-installer 向导同为 Slint；ui_scenarios、ui_binding（Slint 无头测试后端）、setup_scenarios 与 installer_scenarios 通过；Slint 中文输入法体验按 docs/qa/mvp-shell.md Q1 待真机验收。

## 待验证项（开工首周验证，不成立时的调整路径）

- Slint 中文输入法（IME 组合输入、候选窗）实际表现：不成立则回退 W1（C# WinUI3 + Rust 核心，子进程 stdio JSON-RPC 边界）或换 egui/iced，届时向用户说明。
- pwsh 7 与 5.1 的输出编码、错误对象差异：以内置评测用例覆盖两版本。
- C1 模型下 AI 生成多命令管道（含引号转义）的执行兼容性：不成立则对复杂命令升级为脚本文件执行方式，接口已隔离不影响 UI。

## 变更记录

- 2026-12-29：初版架构决定沉淀（意图批次 mvp-shell）；来源：会话内架构对比方案经用户逐项确认（推荐组合 A1+B1+C1+D1+E1 确认；UI 否决 Tauri 后在 W1/W2 间选 W2）。
- 2026-12-29（评审 cycle 1 裁决 2）：「AI key 不进 UI 层内存」→「key 不在界面层长期驻留或缓存，输入后立即交核心加密保存，界面不保存副本」；原因：任何带输入框的界面下字面承诺都无法成立，改口径后保住「DPAPI 加密、明文不落盘」的实际安全目标且可验收；评审依据：align-flow rvw_dde35c8f78e354cf3ca02adda402fa06 cycle 1 待决问题 2（用户选 A）；需求来源：mvp-shell。
