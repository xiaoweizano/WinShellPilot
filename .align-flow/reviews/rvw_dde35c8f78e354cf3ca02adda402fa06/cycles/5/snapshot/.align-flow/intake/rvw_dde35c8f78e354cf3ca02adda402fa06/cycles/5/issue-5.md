# #5 [change:ui-setup] 首次引导与设置页

- 链接：https://github.com/xiaoweizano/WinShellPilot/issues/5
- 状态：open
- 标签：执行:待执行、评审:待评审
- 里程碑：无

<!-- issue-read body lines=34 -->
<!-- issue-sync sha256=b785a6069fdefc7e4c88f63f383098b1a394180e7fa7da833032bf7a424fc137 source=a12c103b2d6b372ba3e2f6bb8016a03dcab3f8097da24849db491eb0bfb549c1 -->
Part of #1
Blocked by: #3, #2, #4

## Parent
#1

## What to build
现在：现在没有首次引导与设置页，用户无法配置 AI，降级状态不可见。
之后：首次启动引导可配置 AI 或跳过进入本地模式；设置页支持 provider、key（加密）、模型名、代理与连通测试；未配 AI 时本地模式标注与配置入口始终可达。

## Acceptance criteria
### 自动验收
- [S1] 引导可跳过并进入本地模式（验证：专项回归；触发：引导流程变更）
- [S2] 配置保存与连通测试（验证：专项回归；触发：设置流程变更）
- [S3] 本地模式提示与配置入口（验证：专项回归；触发：降级提示变更）
- [S4] 清空历史二次确认（验证：专项回归；触发：设置流程变更）
- [S5] 安装后应用可启动（验证：专项回归；触发：打包配置变更）

### 真机验收
清单：docs/qa/mvp-shell.md
- [Q5] 干净机器首次启动与引导

## Out of Scope
- 不做账号系统
- 不做外观设置

## Blocked by
- #3
- #2
- #4

凭证：openspec/changes/ui-setup

<!-- /issue-read body -->
