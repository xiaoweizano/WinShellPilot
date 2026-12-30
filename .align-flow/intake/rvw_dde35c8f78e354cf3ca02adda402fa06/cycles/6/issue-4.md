# #4 [change:ui-main] 主窗口界面与多标签会话

- 链接：https://github.com/xiaoweizano/WinShellPilot/issues/4
- 状态：open
- 标签：执行:待执行、评审:待评审
- 里程碑：无

<!-- issue-read body lines=46 -->
<!-- issue-sync sha256=bace3bb4485daf2b24beb52299dd21d7b06d6cf7a5facd337aa933528cdaecc8 source=b394f537bcc785d19179d6588aa8e2c4bca660a82d3fe8f047771695fcfc0f47 -->
Part of #1
Blocked by: #2, #3

## Parent
#1

## What to build
现在：现在没有任何界面，用户无法使用产品的任何能力。
之后：主窗口提供输入区、命令卡片（命令、逐段解释、风险标签、执行按钮）、流式输出区与历史侧栏；输入时弹出本地提示；失败自动展示诊断卡片；多标签会话互相独立。

## Acceptance criteria
### 自动验收
- [S1] 中文需求展示命令卡片（验证：专项回归；触发：UI 主流程变更，发布前）
- [S2] 点击执行后输出流式展示（验证：专项回归；触发：UI 主流程变更，发布前）
- [S3] 输入前缀弹出候选（验证：专项回归；触发：提示 UI 变更）
- [S4] 失败后展示诊断卡片（验证：专项回归；触发：诊断 UI 变更）
- [S5] 断流后可重试（验证：专项回归；触发：AI 交互流程变更）
- [S6] 标签间状态互相独立（验证：专项回归；触发：标签会话变更）
- [S7] 关闭执行中标签需确认（验证：专项回归；触发：标签会话变更）
- [S8] 停止执行中的命令（验证：专项回归；触发：UI 主流程变更）
- [S9] 手输命令直接执行并走闸门（验证：专项回归；触发：UI 主流程变更）
- [S10] 模式切换决定 Enter 行为（验证：专项回归；触发：UI 主流程变更）
<details><summary>其余 1 条</summary>

- [S11] 诊断兜底失败显示不可用提示（验证：专项回归；触发：诊断兜底失败分支）

</details>

### 真机验收
清单：docs/qa/mvp-shell.md
- [Q1] 中文输入法在主输入框可用
- [Q3] 端到端：说需求到看懂并执行
- [Q4] 多标签切换与执行中任务的手感

## Out of Scope
- 不做主题切换与字体自定义
- 不做命令收藏夹
- 不做导出脚本

## Blocked by
- #2
- #3

凭证：openspec/changes/ui-main

<!-- /issue-read body -->
