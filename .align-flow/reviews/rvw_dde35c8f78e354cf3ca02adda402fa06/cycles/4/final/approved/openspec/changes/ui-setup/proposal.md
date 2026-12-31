知识基线：docs/knowledge/product.md docs/knowledge/architecture.md
意图批次：mvp-shell
意图 issue：#1
依赖 change：core-ai core-engine ui-main

## Why

产品给别人用：首次打开的小白用户要能在不懂术语的情况下配好 AI（或明确地跳过进入本地模式）；key 按 BYOK 由用户自填并加密保存；「没 AI 也能用」的降级状态要让用户看得见、找得到配置入口。

## What Changes

- 首次启动引导：说明产品是什么、可选配置 AI（选 provider、填 key、测连通）、可跳过进入本地模式。
- 设置页：AI 配置（provider、key、模型名、代理）、连通测试、数据（清空历史，需二次确认）。
- Windows 安装程序打包：向导安装 + 桌面快捷方式（评审裁决 3A 定下的交付形态）。
- 降级状态提示：AI 请求阶段失败、尚未产生内容时回落本地模式（未配 key、断网、认证失败、配额不足、请求超时、服务端错误），主界面明确标注本地模式与配置入口（展示归属 ui-main，本 change 提供状态来源）；诊断场景的 AI 兜底失败同样如此。

## Capabilities

### New Capabilities
- `settings-onboarding`: 首次启动引导与设置页（AI 配置、连通测试、数据管理）

### Modified Capabilities

（无，全新仓库）

## Impact

- 依赖 `core-ai`（key 加密存储、provider 连通测试、代理配置、设置统一存储）与 `core-engine`（清空命令历史）；与 `ui-main` 共享 Slint 应用。
- 设置数据存本地，key 经 DPAPI 加密（core-ai 的 ai-gateway 能力）；引入打包工具链产出 Windows 安装程序。

## 用户旅程

- 入口与前置：安装后首次双击启动应用；此后从主窗口的设置入口进入设置页。
- 主路径：
  1. 首次启动引导：默认露出产品一句话说明、「配置 AI」与「先不配置，直接使用」两个入口；选择配置 → 依次露出 provider 选择（DeepSeek/OpenAI 兼容/Claude）、key 输入框、可选模型名与代理地址、「测试连接」按钮 → 测试通过显示 ✓ 并进入主界面；跳过 → 直接进入本地模式主界面。
  2. 设置页：露出当前 provider、脱敏的 key 状态（已配置/未配置）、模型名、代理地址、「测试连接」、清空历史按钮（点击后弹确认框，写明只清命令历史、不可恢复，确认后才清空并反馈）；修改保存后即时生效。
- 关键分支与出错恢复：
  - 连通测试失败：显示失败原因（key 无效/网络不通/代理不通）与对应指引，不阻塞保存。
  - key 无效仍在使用 AI 时：卡片区域给出「key 无效，去设置」的明确提示。
  - 引导被跳过后想配置：主界面降级提示与设置入口始终可达。
