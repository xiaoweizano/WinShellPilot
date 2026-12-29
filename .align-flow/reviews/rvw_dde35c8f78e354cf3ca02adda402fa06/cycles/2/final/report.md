# 需要你定 1 件事

P0 × 0，P1 × 1（主线 1 / 异常路径 0），推荐采纳 × 9（P0 0 / P1 4 / P2 5）。对抗评审：意图评审员报出高风险信号：auth, external_exposure, irreversible_data。实际模型未溯源。结构判断：沿用现有结构，13 条发现全部是条文衔接缺口、范围口径缺失或文档枚举不同步，各自补一条条文或口径即可消除；命令历史、会话状态、风险分级、设置存储、诊断路由各状态归属单一清晰，不存在要在多处维护的同一规则，换掉任何自有决定（如签名查询绕开执行内核、历史库搬离 core-engine、弹窗文案改由界面生成）要么推翻台账已裁决话题、要么徒增迁移而不消除问题，发现照常逐条裁决。方案评审员结论同为 keep：新状态与规则各有单一维护者，补条文与任务即可，无替代结构收益。

## 逐轮趋势

| 评审次序 | 待决问题 | 主线问题 | 推荐采纳 | 新话题 |
|---|---|---|---|---|
| 1 | 4 | 4 | 11 | 17 |
| 2 | 1 | 1 | 9 | 10 |

边际效应判断：未到边际效应。依据：待决问题 1、R1、R2、R3 是上次修改引出的主线问题。建议：改完后再评一次，只看这几处。

## 材料

- issue #1 没读到：读取 issue #1 失败：HTTP 403: 403 Forbidden (https://api.github.com/graphql)；这次只评本地 K/O。

## 需要你决定

### 主线

#### 1. Enter 交给 AI 还是执行无判别规则　P1｜开工前确认

- 所属：ui-main
- 场景：用户在输入框输入文件路径或中英混合内容后按 Enter。
- 要你定：主窗口只有一个输入框、同一个 Enter 键：中文需求要交给 AI，完整命令要直接经安全闸门执行——什么输入算命令、什么输入算中文需求，Enter 到底走哪条路？
- 可选项：
  - A 自动判别 —— 输入命中本地提示候选或呈命令形态（命令名、路径）时按命令走安全闸门执行，其余作为中文需求交 AI；命令执行前的确认弹窗展示完整命令兜底误判。保持单一输入框零学习成本，但文件路径、中英混合内容可能被误判。
  - B 显式模式切换 —— 输入区提供「AI 需求 / 命令」切换（按钮或快捷键），Enter 行为由当前模式决定。行为完全可预期、无误判，但用户要记得切模式，多一步操作。
  - C 默认交 AI、前缀执行 —— Enter 默认把输入交给 AI，命令需加前缀（如 >）或用组合键触发执行。AI 优先体验不变，懂命令的用户每次要多输入一个前缀。
- 推荐：选自动判别并保留确认弹窗兜底：proposal 旅程已写「输入中文时下方提示 Enter 交给 AI」与「懂命令的用户直接输入完整命令按 Enter 直接执行」，自动判别最贴近已确认的旅程；需确认/危险命令本就要弹确认框，把完整命令展示在弹窗里即可兜住误判。
- 为什么需要你定：Enter 是主界面用得最多的操作，判别口径直接决定用户每条输入是发给外部 AI 服务还是本地执行，几种口径都是合理的产品交互，K、O 与用户材料都没有定，选哪种会改变主界面交互与误判风险，只能由用户定。

## 推荐采纳

委托修订时，未点名的项按推荐修改。不同意某项时可回复「R<n> 不采纳」。没有待决问题时可以带意见批准，尚未处理的项作为遗留记录，点名不采纳的另记；标「需复评」的除外，改完要再评一次。

- R1 P1｜所属：core-engine、ui-main｜手输需确认命令缺确认衔接（补写）：openspec/changes/ui-main/specs/main-window/spec.md 「直接输入命令执行」requirement 与 [S9] 场景把确认条件从「危险命令」改为「需确认及以上分级命令」，并在 S9 的 WHEN 补一条需确认命令（如未收录的新命令）用例：弹红色二次确认、确认后才执行、取消不执行，与 core-engine「需确认及以上未经确认一律不执行」衔接。
  - 影响：按 ui-main S9 字面只拦危险命令，需确认命令回车后直接执行，绕过 core-engine 确认不变量；处理：由 align-with-me 在获授权修订时调整本批任务
- R2 P1｜所属：core-engine、ui-setup｜清空历史的上游契约未定义（补写）：openspec/changes/core-engine/specs/command-execution/spec.md、openspec/changes/core-engine/tasks.md、openspec/changes/ui-setup/specs/settings-onboarding/spec.md core-engine「命令历史」能力补一条「清空命令历史」Requirement：范围是全部标签会话的历史记录（设置页是全局入口，确认文案「只清命令历史、不可恢复」的全量语义），清空之后执行中命令完成的写入按清空后的新历史保留；tasks 3.1 补清空 API 任务；ui-setup [S4] 场景写明确认后在全库范围查询不到原记录。
  - 影响：删除范围与执行中命令写入无口径，可能残留其他标签记录，S4 验收无法唯一判定；处理：由 align-with-me 在获授权修订时调整本批任务
- R3 P1｜所属：core-ai、core-engine｜签名查询内部执行污染用户历史（补写）：openspec/changes/core-ai/design.md、openspec/changes/core-engine/specs/command-execution/spec.md core-engine「命令历史」条文补内部调用旁路口径：执行内核的内部调用（签名查询的 Get-Command/Get-Help 探测）不写入命令历史、不进确认流程，只写签名缓存；core-ai design 签名查询条目补同一句，保证「用户历史」提示候选来源干净。
  - 影响：内部查询按「每条已执行命令」落历史，历史侧栏与用户历史候选混入用户从未输入的命令；处理：由 align-with-me 在获授权修订时调整本批任务
- R4 P1｜所属：ui-setup｜ui-setup 依赖行漏了 ui-main：openspec/changes/ui-setup/proposal.md 中「依赖 change：core-ai core-engine」改为「依赖 change：core-ai core-engine ui-main」
  - 影响：主界面与降级标注不存在，S3、S5 验收无法通过，依赖图排序缺 ui-main；处理：由 align-with-me 在获授权修订时调整本批任务
- R5 P2｜所属：core-ai、core-engine、ui-main｜确认弹窗后果文案闸门无条文（补写）：openspec/changes/core-engine/specs/safety-gate/spec.md、openspec/changes/core-engine/tasks.md safety-gate spec 补「按分级类别生成后果文案」能力条文（每个分级类别有固定中文后果模板，供界面确认弹窗取用）与验收场景；tasks 2.1 补「分级类别后果文案模板」任务。
- R6 P2｜所属：ui-setup｜安装程序打包缺 design 决定（补写）：openspec/changes/ui-setup/design.md Decisions 补打包决定：打包工具链候选与取舍、安装内容（应用本体、桌面快捷方式）与卸载口径，与 proposal 打包条目、tasks 3.1 和 [S5] 安装验收对齐。
- R7 P2｜所属：core-engine｜中止命令致会话状态变化丢失（补写）：openspec/changes/core-engine/design.md、openspec/changes/core-engine/specs/command-execution/spec.md design「中止」决定补状态口径：被中止的命令不捕获状态变化，会话状态以最后一条完成的命令为准；command-execution [S11] 场景 THEN 补「会话状态保持在最后一条完成命令的位置与变量」。
- R8 P2｜所属：core-ai｜AI 降级触发清单漏超时等服务端失败（补写）：openspec/changes/core-ai/proposal.md、openspec/changes/core-ai/specs/local-knowledge/spec.md 降级触发清单补「请求超时、服务端错误」（或注明列举非穷尽、凡 AI 调用失败均回落本地速查库），[S7] 场景补一种服务端失败触发（如 AI 返回 5xx 时中文需求返回速查库结果并标注本地模式）。
- R9 P2｜所属：ui-setup｜第一版范围枚举漏安装程序打包：docs/knowledge/product.md 中「- **第一版范围**：主窗口（输入区/命令卡片/输出区/历史）、智能命令提示、智能错误诊断、本地速查库、多标签会话、设置页（AI 配置、key 加密、连通测试…」改为「- **第一版范围**：主窗口（输入区/命令卡片/输出区/历史）、智能命令提示、智能错误诊断、本地速查库、多标签会话、设置页（AI 配置、key 加密、连通测试…」

## 细节（P3 × 1）

<details><summary>展开</summary>

- 设置页枚举漏清空历史：本批用户材料 ui-setup 设置页已补「数据（清空历史，需二次确认）」（cycle 1 裁决 A 落地，见 user-material changes.diff），K 的设置页括号未同步；按 fix 在括号内补「清空历史」。

</details>

## 编号回复

/align-with-me 1 <你的决定> [R<n> 不采纳]
