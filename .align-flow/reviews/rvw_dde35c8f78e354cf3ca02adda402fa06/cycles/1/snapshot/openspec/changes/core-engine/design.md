## Context

全新仓库，无既有代码。知识基线 docs/knowledge/architecture.md 已定执行模型：每命令独立启动 + Rust 维护会话状态（决定 C1，弃选长驻进程）；版本策略优先 pwsh 7 回退 5.1（product.md）。

## Goals / Non-Goals

**Goals:**
- 可靠执行：实时输出流、退出码、可中止
- 会话状态（工作目录、环境变量）由内核唯一维护
- 中文 Windows 环境的版本与编码适配
- 安全闸门：分级 + 二次确认，AI 与手输同规则
- 历史持久化

**Non-Goals:**
- 不解析 PowerShell 语法（交给引擎本身）
- 不做长驻进程会话（C1 弃选，见 architecture.md）
- 不涉及任何 UI

## Decisions

- 每命令独立启动（C1）：`pwsh/powershell -NoProfile -NonInteractive -Command`，工作目录用进程 cwd 注入、环境变量显式注入。弃选长驻管道进程：提示符与输出边界解析脆弱、GBK 处理复杂（architecture.md 已记录）。
- 版本探测：在 PATH 中找 pwsh，找到则用 pwsh 7；否则回退 powershell（5.1），实际版本写入会话信息。
- 编码：优先通过启动参数强制 UTF-8 输出；对 5.1 按控制台代码页检测做 GBK 解码兜底。
- 中止：执行任务持有子进程句柄，中止时结束整个进程树。
- 历史用 SQLite（rusqlite），按标签页会话组织。
- 引号转义兜底：对含复杂嵌套引号的命令改走临时脚本文件执行（对应 architecture.md 待验证项，验证后定稿）。
- 状态归属：会话状态只归内核；AI 层与 UI 只读查询。

## Risks / Trade-offs

- 每命令 spawn 有数百毫秒启动开销：异步执行不阻塞 UI，可接受。
- AI 生成的多命令管道在 `-Command` 下的兼容性：列为待验证项，不成立时升级为脚本文件执行路径。

### 基础回归准入依据

- S1、S2、S3、S4（command-execution）：执行正确性、会话状态、版本策略、GBK 编码是产品一切功能的底线（product.md 产品承诺）；任何看似无关的改动（依赖升级、进程参数调整）都可能破坏它，且中文用户环境漏检即乱码不可用；现有无任何其他测试覆盖。
- S6、S7、S8、S9（safety-gate）：「高危必确认、AI 与手输同规则」是安全承诺（product.md 安全底线，跨变更不变量），破坏即静默危险执行，漏检后果不可逆。
