## Context

全新仓库。知识基线 docs/knowledge/architecture.md：BYOK（用户自配 key，DPAPI 加密在 core-ai 的 ai-gateway 能力中实现）；本 change 是设置与引导的界面层，与 ui-main 共享同一 Slint 应用。

## Goals / Non-Goals

**Goals:**
- 小白可完成的首次配置（或明确跳过）
- key 全程不明文显示（输入框掩码、保存后脱敏展示）
- 连通测试给出可操作的失败原因
- 本地模式状态可见、配置入口可达

**Non-Goals:**
- 不做账号系统、不托管 key（BYOK，product.md）
- 不做主题/字体等外观设置（后续扩展候选）

## Decisions

- 引导是主窗口的一个全屏遮罩状态而非独立窗口，跳过与完成后写「已完成引导」标记。
- provider 预设列表：DeepSeek、OpenAI 兼容（自定义 base URL）、Claude；「OpenAI 兼容」覆盖 Kimi/通义等。
- 连通测试调核心的最小对话请求（`AiGateway::test_connection`：ping 最小请求、max_tokens 1、不重试），失败时按错误类别映射指引（key 无效 / 网络不通 / 代理不通，其余类别按错误类型自然映射并给指引），失败信息附实际请求地址。测试连接只显示结果、不自动进入主界面也不落盘（不算已保存），仍需点「保存并进入」/「保存」。
- 设置数据经核心存储（非 key 部分明文 JSON，key 部分走加密路径）。
- 安装程序打包：候选工具链（Inno Setup / NSIS / WiX）本机未安装且无网络，实现改为仓库内自建 Rust 安装程序 crate `win-ps-installer`（Slint 中文向导 + `--silent` 无人值守 + 桌面快捷方式 via IShellLinkW/IPersistFile + HKCU 控制面板卸载入口 + 卸载器），`scripts/build-installer.ps1` 产出单文件 `dist\WinShellPilot-Setup.exe`；安装内容为应用本体与桌面快捷方式；卸载经系统控制面板移除安装文件（用户数据保留）；控制面板卸载真机走查并入 docs/qa/mvp-shell.md Q5。
- 新增界面元素：tab 栏「设置」入口按钮、主界面本地模式横幅（「本地模式」+「去设置」）、设置页「数据」区「清空历史」按钮与二次确认框、安装向导窗口。
- 用户数据目录：命令历史库、设置文件、加密后的 key 文件与签名缓存库（可重建的缓存文件）统一放用户数据目录（Windows 当前用户应用数据目录下应用专属文件夹），与安装目录分离；卸载只移除安装文件与快捷方式，不触碰用户数据目录，与 tasks 3.1/3.2 和 Q5 卸载走查对齐。

## Risks / Trade-offs

- 用户填错 base URL 或模型名：测试连接失败信息中带实际请求地址，便于自查。

（本 change 无新增基础回归场景：key 加密本身由 core-ai 的 S1 基础回归保护，本 change 界面行为按专项回归管理。）
