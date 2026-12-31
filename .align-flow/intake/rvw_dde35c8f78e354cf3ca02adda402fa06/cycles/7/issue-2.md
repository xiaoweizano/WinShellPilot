# #2 [change:core-engine] PowerShell 执行内核与会话状态

- 链接：https://github.com/xiaoweizano/WinShellPilot/issues/2
- 状态：open
- 标签：执行:待执行、评审:待评审
- 里程碑：无

<!-- issue-read body lines=45 -->
<!-- issue-sync sha256=ada8f568fda37dff737f204da46eb799e81e2fae08bdae7b3c16388159de340c source=bc52599f8f822a11d477af68e9ce3850a4543647eb92ad1c46fc7757844c3cae -->
Part of #1

## Parent
#1

## What to build
现在：现在没有任何执行内核，界面层无法安全可控地执行 PowerShell 命令。
之后：内核按会话执行命令（优先 pwsh 7、回退 5.1），实时返回输出与退出码，保持工作目录，中文输出不乱码；高危命令必须确认才执行；命令历史可查。

## Acceptance criteria
### 自动验收
- [S1] 执行单条命令返回输出与退出码（验证：基础回归）
- [S2] 工作目录与环境变量跨命令保持（验证：基础回归）
- [S3] 优先 pwsh 7 回退 5.1（验证：基础回归）
- [S4] GBK 输出不乱码（验证：基础回归）
- [S5] 查询最近历史（验证：专项回归；触发：历史存储或查询接口变更）
- [S6] 危险命令未经确认不执行、确认后执行（验证：基础回归）
- [S7] 只读查询命令无需确认直接执行（验证：基础回归）
- [S8] AI 生成命令走同一闸门（验证：基础回归）
- [S9] 危险类别命令的分级（验证：基础回归）
- [S10] 未识别命令与复合命令的 fail-safe 分级（验证：基础回归）
<details><summary>其余 4 条</summary>

- [S11] 中止执行中的命令（验证：专项回归；触发：执行生命周期变更）
- [S12] 清空后全库不可查（验证：专项回归；触发：历史功能变更）
- [S13] 内部调用不写入历史（验证：专项回归；触发：历史功能或签名查询变更）
- [S14] 分级类别返回后果模板（验证：专项回归；触发：分级模板变更）

</details>

### 真机验收
清单：docs/qa/mvp-shell.md
- [Q2] 中文 Windows PowerShell 5.1 真机输出不乱码

## Out of Scope
- 不解析 PowerShell 语法
- 不做长驻进程会话
- 不做任何界面

## Blocked by
None - can start immediately

凭证：openspec/changes/core-engine

<!-- /issue-read body -->
