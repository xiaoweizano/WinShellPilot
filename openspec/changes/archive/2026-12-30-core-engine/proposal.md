知识基线：docs/knowledge/product.md docs/knowledge/architecture.md
意图批次：mvp-shell
意图 issue：#1

## Why

产品的一切能力都建立在「可靠地执行 PowerShell 命令」之上：目标用户的中文 Windows 环境不一定装了 pwsh 7、自带的 5.1 输出 GBK 编码，AI 生成的命令要先解释、经用户确认才能执行，执行失败要能被诊断——这些都需要一个可控的执行内核，而不是让 UI 直接 spawn 进程。

## What Changes

- 新增核心 crate `win-ps-core` 的执行内核：按会话执行 PowerShell 命令，实时返回输出流与退出码。
- 版本策略：优先 pwsh 7，检测不到回退 Windows PowerShell 5.1，并向调用方报告实际使用的版本。
- 会话状态（工作目录、环境变量）由内核维护，随每条命令注入执行。
- 编码适配：强制 UTF-8 优先，对 5.1 的 GBK 输出兜底解码，中文不乱码。
- 安全闸门：命令风险分级（安全/需确认/危险），高危命令必须经二次确认才执行。
- 命令历史持久化（SQLite）：时间、命令文本、退出码，支持查询。

## Capabilities

### New Capabilities
- `command-execution`: PowerShell 命令执行、会话状态保持、版本选择与编码适配、历史记录
- `safety-gate`: 命令风险分级与高危命令二次确认

### Modified Capabilities

（无，全新仓库）

## Impact

- 新增 crate `win-ps-core`；`core-ai`（诊断需要结构化执行结果）与 `ui-main`（执行入口、闸门交互）依赖它。
- 新增依赖：tokio（异步进程）、rusqlite（历史存储）。
