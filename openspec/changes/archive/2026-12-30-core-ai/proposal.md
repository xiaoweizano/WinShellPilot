知识基线：docs/knowledge/product.md docs/knowledge/architecture.md
意图批次：mvp-shell
意图 issue：#1
依赖 change：core-engine

## Why

「命令不懂」的核心解法在这一层：中文需求 → 命令 + 逐段解释、失败 → 原因 + 修复建议，由 AI 与本地知识层提供；同时产品承诺没 AI 也能用（本地速查库兜底，product.md 离线可用底线）。key 必须加密存储，AI 流量必须支持用户自配代理（目标用户的网络现实）。

## What Changes

- AI 网关：provider 抽象（OpenAI 兼容格式覆盖 DeepSeek/Kimi/通义/官方 GPT，另支持 Claude）、流式输出、超时与重试、代理配置。
- key 管理：Windows DPAPI 加密存储，明文不落盘。
- 命令助手：中文需求 → 命令 + 逐段中文解释的结构化生成（含风险标签）；执行失败 → 带命令上下文的原因分析与修复命令。
- 本地知识层：中文速查库（常见任务 → 命令 + 解释）、常见错误诊断规则库（拼写、权限、编码、路径）、命令签名查询（`Get-Command`/`Get-Help` 动态获取 + 缓存）。
- 降级路径：AI 调用在尚未产生内容时失败（未配 key、断网、认证失败、配额不足、请求阶段的超时与服务端错误）时，中文需求自动回落本地速查库检索；流式中断不回落，保留已收到的内容并走重试入口。
- 诊断兜底失败：AI 诊断兜底失败（同降级触发场景）且本地规则库未命中时，诊断区展示「AI 诊断不可用」的本地模式提示与设置入口，不出空卡片。
- 诊断流式中断：AI 诊断分析流式生成中途断开时，沿用断流口径——保留已收到的诊断内容并提供「重试」入口，不回落速查库。

## Capabilities

### New Capabilities
- `ai-gateway`: AI provider 抽象、流式调用、key 加密存储与代理支持
- `command-assistance`: 中文需求生成命令与解释、错误生成原因与修复建议
- `local-knowledge`: 离线速查库、诊断规则库、命令签名查询

### Modified Capabilities

（无，全新仓库）

## Impact

- 依赖 `core-engine` 的结构化执行结果（诊断的输入）、安全闸门（AI 产出命令必须过闸门）与执行内核入口（签名查询经它跑 `Get-Command`/`Get-Help`，复用编码适配）；被 `ui-main`（卡片内容、提示数据、诊断展示）与 `ui-setup`（provider 配置）依赖。
- 新增依赖：reqwest（HTTP）、Windows DPAPI 绑定（windows crate）。
