# 产品

## 当前有效意图与约束

- **目标用户**：不懂命令行的中文 Windows 用户（Windows 10/11），界面、解释、速查库全中文；默认支持接入国内可用的 AI 服务（如 DeepSeek 等 OpenAI 兼容接口，预设参数模板），key 由用户自配，可自定义。
- **产品承诺**：说中文需求 → 得到命令并**看懂**（逐段解释）→ 确认后执行；失败时自动诊断给修复建议。不识字命令也能安全操作电脑。
- **离线可用底线**：没有 AI（未配 key、断网）时产品仍可正常执行命令、用智能命令提示、搜本地速查库；AI 是增强不是前提。
- **安全底线**：任何命令（AI 生成或用户输入）都不静默自动执行；高危命令必须二次确认。这条是跨变更不变量。
- **第一版范围**：主窗口（输入区/命令卡片/输出区/历史）、智能命令提示、智能错误诊断、本地速查库、多标签会话、设置页（AI 配置、key 加密、连通测试、清空历史）、首次启动引导、pwsh 7 优先回退 5.1、GBK/UTF-8 编码适配、历史记录、Windows 安装程序打包。
- **非目标（第一版不做）**：命令收藏夹、导出 .ps1 脚本、自动更新、macOS/Linux 支持、命令学习教程、托管 AI 服务。均列为后续扩展候选，用户点名才纳入。

## 重要决定

### 产品形态：增强壳，不重写引擎
- 背景与理由：用户原话「rust重写windowpowershell」；澄清后确认痛点是「命令不懂、提示等」，完整重写 PowerShell 是数十人年工程且解决不了该痛点（nushell 用 Rust 写新 shell 七年多才到 MVP）。所有现有命令、脚本、模块照常可用。
- 当前决定：Rust 桌面应用做界面与智能，执行交给系统 PowerShell。见 CONTEXT.md「增强壳」。
- 评审状态：待评审
- 实现情况：已验证实现；win-ps-core（executor/shell/session/encoding/gate/classify/history）承担 PowerShell 执行、会话状态、安全闸门与历史，win-ps-ui 为 Slint 界面层不重写引擎；core-engine 验收场景 S1–S14 通过（cargo test -p win-ps-core --test exec_scenarios / session_scenarios / shell_scenarios / history_scenarios / gate_scenarios）。

### AI 参与但离线可用
- 背景与理由：用户确认「接入ai，但是不能没有ai用不了」。
- 当前决定：BYOK 接 AI（OpenAI 兼容格式覆盖 DeepSeek/Kimi/通义/官方 GPT，另支持 Claude）；无 AI 时降级为本地速查库+智能命令提示。key 由用户自配，本地加密存储，产品方不托管模型。
- 评审状态：待评审
- 实现情况：已验证实现；win-ps-core/src/ai（gateway/provider/openai/claude/assist）、keystore（DPAPI 加密）、settings、cheatsheet 提供 BYOK、内置预设（DeepSeek/Kimi/通义千问/OpenAI GPT/Claude）、请求失败回落本地速查库与本地模式；win-ps-ui 有首次启动引导、设置页（AI 配置、连通测试、清空历史）与本地模式横幅；core-ai 验收场景 S1–S12 与 ui-setup 验收场景 S1–S4 通过。

### 多标签会话进入第一版
- 背景与理由：用户点名「多标签会话进入第一版」（原列为扩展候选，用户升级纳入）。
- 当前决定：第一版包含多标签会话，每个标签独立工作目录、历史与执行中任务。
- 评审状态：待评审
- 实现情况：已验证实现；win-ps-ui/src/controller.rs 实现多标签（每标签独立工作目录、历史与执行中任务，关闭执行中标签需二次确认并中止，pending_close 按稳定标签 id）；ui-main 验收场景 S1–S11 通过（cargo test -p win-ps-ui 的 ui_scenarios 与 ui_binding）。

### PowerShell 版本策略：优先 7、回退 5.1
- 背景与理由：用户明确「首先用7，没有找到在回退5.1」。
- 当前决定：检测 pwsh 7 可用则优先用；否则回退系统自带的 Windows PowerShell 5.1。5.1 在中文系统输出 GBK 编码，必须做编码适配（这是目标用户环境绕不开的现实，列为设计要点）。
- 评审状态：待评审
- 实现情况：已验证实现；win-ps-core/src/shell.rs resolve_shell 优先可启动的 pwsh 7、缺失或启动失败回退 5.1，win-ps-core/src/encoding.rs 做 UTF-8 强制与 GBK/ANSI 代码页兜底；cargo test -p win-ps-core --test shell_scenarios（S3）与 --test session_scenarios（S4）通过。

### 分发与仓库
- 背景与理由：用户要求做成给别人用的产品，并提供仓库 github.com/xiaoweizano/WinShellPilot 与仓库级提交身份（xiaoweizano / wangxiaowei.zzxx@gmail.com，不改全局）。
- 当前决定：GitHub 管理源码与协作；提交身份仅配置在仓库级；交付形态为 Windows 安装程序（向导安装 + 桌面快捷方式），支撑「双击即用」硬要求与干净机首启验收。
- 评审状态：待评审
- 实现情况：已验证实现；win-ps-installer crate（Slint 中文安装向导 + --silent 无人值守 + 桌面快捷方式 + HKCU 卸载入口与卸载器）与 scripts/build-installer.ps1 产出单文件 dist\WinShellPilot-Setup.exe；cargo test -p win-ps-installer --test installer_scenarios（S5）通过；干净机首启与卸载真机走查按 docs/qa/mvp-shell.md Q5 待真机验收。

## 变更记录

- 2026-12-29：初版对齐结论沉淀（意图批次 mvp-shell，父 issue #1）；来源：会话内用户逐条确认（增强壳、AI+离线、桌面应用、Slint、BYOK、pwsh7 优先、多标签进一版、仓库与身份）。
- 2026-12-29（评审 cycle 2 采纳 R9、细节 1）：第一版范围补「Windows 安装程序打包」，设置页括号补「清空历史」；评审依据：align-flow rvw_dde35c8f78e354cf3ca02adda402fa06 cycle 2；需求来源：mvp-shell。
- 2026-12-29（评审 cycle 1 裁决 3 与采纳 R11、细节 1）：交付形态补定 Windows 安装程序（向导 + 桌面快捷方式）；「默认接入」改为「默认支持接入……key 由用户自配」（与 BYOK 口径一致）；「基础补全」统一为「智能命令提示」；评审依据：align-flow rvw_dde35c8f78e354cf3ca02adda402fa06 cycle 1（用户选 3A、R11 采纳）；需求来源：mvp-shell。
