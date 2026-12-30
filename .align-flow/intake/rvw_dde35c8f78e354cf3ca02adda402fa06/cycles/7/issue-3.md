# #3 [change:core-ai] AI 网关与本地知识层

- 链接：https://github.com/xiaoweizano/WinShellPilot/issues/3
- 状态：open
- 标签：执行:待执行、评审:待评审
- 里程碑：无

<!-- issue-read body lines=44 -->
<!-- issue-sync sha256=b5d13c0a3fc2ff17657d528613d877d9ba10818d2eec55a38fa956f9d6d8adb5 source=bc52599f8f822a11d477af68e9ce3850a4543647eb92ad1c46fc7757844c3cae -->
Part of #1
Blocked by: #2

## Parent
#1

## What to build
现在：现在没有 AI 接入与本地知识层，中文需求无法转成命令，失败无法诊断，离线场景没有兜底。
之后：AI 网关支持多家模型流式调用（key 加密、可配代理）；中文需求返回命令与逐段解释，失败返回原因与修复命令；本地速查库、诊断规则库与命令签名查询提供离线兜底。

## Acceptance criteria
### 自动验收
- [S1] key 加密落盘且读回可用（验证：基础回归）
- [S2] 流式返回增量（验证：专项回归；触发：provider 实现、prompt 或模型变更，发布前）
- [S3] 代理配置生效（验证：专项回归；触发：网络层变更）
- [S4] 中文需求返回命令与逐段解释（验证：专项回归；触发：AI prompt、provider 或模型变更，发布前）
- [S5] 失败命令返回原因与修复建议（验证：专项回归；触发：AI prompt、provider 或模型变更，发布前）
- [S6] AI 修复命令需确认才执行（验证：基础回归）
- [S7] AI 不可用时中文需求返回速查库结果（验证：基础回归）
- [S8] 拼写错误给出相似命令建议（验证：专项回归；触发：诊断规则库变更）
- [S9] 查询命令签名返回说明与参数（验证：专项回归；触发：签名查询或缓存变更）
- [S10] 设置保存与读回（验证：专项回归；触发：设置存储变更）
<details><summary>其余 2 条</summary>

- [S11] 本地规则命中时不调用 AI（验证：专项回归；触发：诊断路由变更）
- [S12] 外部工具与用户历史候选（验证：专项回归；触发：提示数据源变更）

</details>

### 真机验收
清单：docs/qa/mvp-shell.md
- [Q3] 端到端：说需求到看懂并执行

## Out of Scope
- 不做 AI 逐键实时提示
- 不做托管 AI 服务
- 不做本地模型推理

## Blocked by
- #2

凭证：openspec/changes/core-ai

<!-- /issue-read body -->
