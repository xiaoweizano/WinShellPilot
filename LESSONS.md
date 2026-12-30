# 错题本（WinShellPilot）

dev-flow retro 维护。每条：规则 / 自检动作 / 原因 / 证据（MR 分支 · change · 哪一轮 · 什么问题）/ 出现次数 / 类型。
`【待升级】`：普通教训出现满 3 次，或返工类教训出现 1 次时加在标题后。

## 复用与去重

### L1 测试夹具集中放 `tests/common/mod.rs`，新测试文件只引用不复制
- 规则：写新的测试文件或测试夹具，先看 `win-ps-core/tests/common/mod.rs`、`win-ps-ui/tests/common/mod.rs` 有没有现成的 `MockProvider` / `mock_gateway` / `temp_dir` / 控制器装配 / 等待 helper；有就 `mod common;` 引用，不在文件里另写一份，也不做「简化分叉版」。
- 自检动作：动手前 `grep -rn "struct MockProvider" win-ps-core/tests win-ps-ui/tests`、`grep -rn "fn temp_dir" win-ps-core/tests win-ps-ui/tests`、`grep -rn "fn make_controller" win-ps-ui/tests`；同一个夹具命中两处以上就改成引用。
- 原因：夹具一复制就分叉（简化版不调 on_delta、panic 文案不同），provider / 控制器接口一变，几份都要同步改。
- 证据：feat/issue-1 · core-ai · 第 1 轮修复 fixedFindings（MockProvider 在 generation_scenarios.rs:11 与 diagnose_scenarios.rs:12 几乎逐行相同、local_knowledge_scenarios.rs:14 是简化分叉版，temp_dir 在 keystore/settings/suggest/local_knowledge 四个测试文件逐字相同 → 新建 win-ps-core/tests/common/mod.rs）；同轮 ui-main fixedFindings（make_controller_with_history 与 make_controller_with_suggest 重复装配 → 合并为 make_controller_full；ui_scenarios.rs 30 处 wait_for 样板 → 抽 wait_phase / wait_cards / wait_diagnosis / wait_pending / wait_suggestions）；ui-setup 第 1 轮修复 fixedFindings（make_controller_full 与 make_setup_controller_at 重复装配，mock_gateway 变成无调用方死代码 → 抽 assemble_controller）。
- 出现次数：1
- 类型：普通

### L2 生产代码与界面文案先找仓库里现成的定义（含 core 已导出的常数与判定）
- 规则：写新的判定、文案或辅助函数前，先搜 `win-ps-core/src` 有没有已经导出（或已有）的同名逻辑，例如 `LOCAL_MODE_LABEL`、`GatewayConfig::resolve`、`validate_command_name`；同一规则只留一处定义，界面不写死字面量，测试不重写核心判定。
- 自检动作：动手前 `grep -rn "<关键词>" win-ps-core/src win-ps-ui/src`，并看 `win-ps-core/src/lib.rs` 的 `pub use`；提交前 `grep -rn "<文案或规则名>" win-ps-core/src win-ps-ui` 确认只有一处定义（界面里不再出现同一段中文字面量）。
- 原因：复制后口径分叉（命令名字符集不一致、兜底值不同），改一处另一处不知情。
- 证据：feat/issue-1 · core-ai · 第 1 轮修复 fixedFindings（`%APPDATA%\WinShellPilot` 定位在 history.rs:120-124 已有，keystore.rs:36 与 settings.rs:41 又各复制一份 → 新建 win-ps-core/src/paths.rs::app_data_file）、（generate_command 与 diagnose_failure 的「重试 + 解析失败重试一次」约 40 行骨架 ×2 → gateway.rs 私有 `structured_chat`）；ui-main 第 1 轮修复 fixedFindings（main.rs risk_label_cn 复制 controller.rs 的 `risk_label`，且兜底返回「安全」→ `PendingExec.level` 直接存 `RiskLevel`）、（UI `is_command_like` 只允许字母数字 - _，核心 `validate_command_name` 允许 `. : \` → 导出 `pub fn is_command_name`）、（appwindow.slint 写死「本地模式」，未用核心 cheatsheet.rs:20 的 `pub const LOCAL_MODE_LABEL`）；ui-setup 第 1 轮修复 fixedFindings（界面层 `key_status_of` 重写核心 `GatewayConfig::resolve` 的判定、测试 `saved_configured` 再写一遍 → 新增 `GatewayConfig::is_configured`）、（`ONBOARDING_SKIP_HINT` 定义后从未被引用，slint 又硬编码同文 → 绑成窗口属性）。
- 出现次数：1
- 类型：普通

### L3 Slint 里同形的控件块抽共用组件
- 规则：两个页面 / 步骤用同一套表单或控件时，抽成一个 Slint 组件（属性 + 回调），两处各实例化一次，不各写一遍。
- 自检动作：写 slint 页面前先搜同一个控件的 id / 文本是否在 appwindow.slint 已出现过；发现几十行以上的同形块就抽组件，并把测试里查元素 id 改到组件路径。
- 原因：约 100 行控件逐字重复，改一处漏一处，测试元素 id 也要两边维护。
- 证据：feat/issue-1 · ui-setup · 第 1 轮修复 fixedFindings（appwindow.slint:773-866 设置页与 984-1070 引导配置步骤的表单控件（provider 按钮循环、key 密码框、key 状态、模型名、代理、测试连接按钮、连通结果）约 100 行几乎逐字重复 → 新增共用组件 `AiConfigPanel`，setup_scenarios.rs 改查 `AiConfigPanel::key-input` 等）。
- 出现次数：1
- 类型：普通

### L4 同一份对外状态只留一个快照入口，不并存单项 getter
- 规则：状态读取 API 要么给聚合快照（`SettingsView`），要么给单项 getter，不要两套并存；绑定层每次刷新只取一个快照，别多次加锁读同一批状态。
- 自检动作：新增 `xxx_view()` 快照后全仓 grep 已有单项 getter（`ai_form()` / `key_status()` / `feedback()`），让绑定层只调快照，删掉重复的单项读取。
- 原因：两套读取同一批状态，来源不一致、加锁次数多。
- 证据：feat/issue-1 · ui-setup · 第 1 轮修复 fixedFindings（`SettingsView` 已含 form/key_status/feedback，Controller 又提供 `ai_form()` / `key_status()` / `feedback()`，app.rs 的 refresh_setup 同时用两套 → refresh_setup 只调一次 `settings_view()`，删三个单项读取）。
- 出现次数：1
- 类型：普通

## 不留没有调用方的抽象

### L5 新增的 pub 函数、参数、结构体没有调用方就删掉
- 规则：为「将来可能用到」加的 builder、访问器、参数（包括 `_unused` 前缀的）一律不加；写出来没人用就删掉并内联回默认值，等真实需求出现再加。
- 自检动作：提交前对新加的每个 `pub fn` / 参数 / struct 做 `grep -rn "<名字>" --include=*.rs .`，只有定义处 = 删。
- 原因：投机性抽象与死代码会掩盖真实需求（注释宣称「跨 tokio 任务共享」实际没有），评审要再花一轮删。
- 证据：feat/issue-1 · core-ai · 第 1 轮修复 fixedFindings（`AiGateway::with_max_retries` 全仓库无调用方 → 删，`max_retries` 字段与默认值 2 保留）；ui-main 第 1 轮修复 fixedFindings（suggest.rs `source_label` 与 controller.rs `OutputPhase::is_failed` 本次新增却无人引用 → 删）；ui-setup 第 1 轮修复 fixedFindings（win-ps-installer `register_uninstall` 的 `_uninstaller` 参数从未使用、`InstallerWizard::options()` 无调用方 → 删）、（测试夹具 `make_setup_controller_at` 的 `_onboarded` 参数从未使用 → 删）、（`SetupShared` 结构体 / `setup_shared()` / `save_form_shared` 注释为「跨 tokio 任务共享」而设，唯一调用方是同步的 `save_form` → 合并为 Controller 私有方法）。
- 出现次数：1
- 类型：普通

## 界面状态与口径

### L6 Slint 边界用枚举 / 状态码传状态，不在 .slint 里比较中文文案
- 规则：界面行为（按钮 enabled、visible 等）不能以中文文案当判别式；Slint 侧用 `export enum` 或稳定 ASCII 码，文本另设属性展示。
- 自检动作：写 `enabled:` / `visible:` / `if` 条件前看属性是不是 string；是就改导出 enum（如 `CardStatusKind` / `OutputRowKind` / `DiagnosisKind`）。
- 原因：文案一改行为就变，控制器与 slint 只能靠文案对齐。
- 证据：feat/issue-1 · ui-main · 第 1 轮修复 fixedFindings（appwindow.slint 用 `card.status == "待执行"` 等中文文案决定执行按钮可用性，main.rs 传 kind `"text"` / `"table"` → 导出 `CardStatusKind` / `OutputRowKind` / `ModeKind` / `DiagnosisKind`）。
- 出现次数：1
- 类型：普通

### L7 确认弹窗的目标用稳定 id 记录，不用会变动的下标
- 规则：挂起的确认（如关闭执行中标签）记 id（`pending_close: Option<u64>`），对外再换算下标；切换 / 新建标签时清空挂起的确认。
- 自检动作：写「待确认」状态前确认目标是 id 而不是 index；蒙层 / 弹窗不拦截点击时，弹出期间列表变动也不能指向别的目标。
- 原因：列表变动（删 / 切标签）后下标指向别的标签，确认后删错目标。
- 证据：feat/issue-1 · ui-main · 第 1 轮修复 added deviations（待确认关闭按稳定标签 id 记录 `pending_close: Option<u64>`，对外 `pending_close_tab()` 换算回当前下标；`select_tab` / `new_tab` 清空挂起的关闭确认请求）。
- 出现次数：1
- 类型：普通

### L8 共享存储 / 缓存：后写者先读前一位成员写的格式
- 规则：往别人已经写过的表 / 缓存（如 history.db 的 `signature_cache`）写数据前，先读它写入的格式；不兼容时定一个权威格式（这里只认 JSON），解析失败视为未命中并覆盖自愈，不再写第三种格式。
- 自检动作：动手前 `grep -rn "<表名>" win-ps-core/src` 看已有写入点（如 `run_signature_probe`）的序列化方式，并在偏离里写明统一策略。
- 原因：同名条目两种历史格式（Out-String 文本 vs JSON）会让读取侧二义。
- 证据：feat/issue-1 · core-engine 实现阶段计划偏离 #2（新增 `signature_cache` 表 + `run_signature_probe` 写 Out-String 文本）；core-ai 实现阶段偏离 #2（`run_command_signature_probe` 写 JSON；决定 `suggest::query_signature` 只认 JSON，解析失败视为未命中、重新探测并以 JSON 覆盖）。
- 出现次数：1
- 类型：普通

## 返工（上一轮的结论被评审推翻）

### L9【待升级】不要把「Slint 控件不暴露事件」当能力限制写偏离
- 规则：控件要键盘交互时，先查它有没有 `key-pressed` 之类的回调、Window 有没有 `forward-focus`；写「框架做不到」的偏离前要先试过最小绑定或用 ui_binding 测试证明。Slint 的 LineEdit 支持 `key-pressed`（Ctrl+M、候选可见时 ↑/↓），`Window forward-focus` 可把初始焦点给输入框。
- 自检动作：落笔写「受 xx 能力限制 / 未绑定」前，先在 .slint 里加 `key-pressed` 回调试编译，或写最小 ui_binding 用例证明；做不到要有试过的证据。
- 原因：第一轮偏离写「LineEdit 不暴露按键事件，方向键导航未绑定」与「Ctrl+M 仅在 FocusScope 持有焦点时生效」，评审 P1-2 / P1-3 指出后第 1 轮修复全部接上（该条偏离被 revised 覆盖）。
- 证据：feat/issue-1 · ui-main · 第 1 轮修复 revised（旧偏离 1)、2) 被「（本轮已解除）S3 方向键选择与 Ctrl+M 已接到界面：appwindow.slint 的 input-field（LineEdit）key-pressed 处理 Ctrl+M 与候选可见时 ↑/↓（回调 suggestion-move → controller.suggestion_move），Window forward-focus 把初始焦点给输入框 — 原因：本轮评审 P1-2/P1-3 要求，ui_binding 测试证明」替换并合并）。
- 出现次数：1
- 类型：返工

### L10【待升级】交互语义照 proposal 原文，不自行加一步
- 规则：proposal 把交互写成一条句子（「按 Enter 执行，采纳候选先补全到输入框再回车」）就按这句话实现；不要自作主张把「补全」与「回车」拆成两次回车，也不要另加「整段输入替换为候选文本」。
- 自检动作：实现交互前把 proposal / design 里对应的句子抄下来，按句子逐项写断言（例如「一次回车 = 补全并执行」「保留已输入参数」）。
- 原因：第一轮偏离写「候选可见时 Enter 先补全再回车的语义」，评审 P1-4 按 proposal 改为一次回车即补全并执行（不再要求第二次回车）。
- 证据：feat/issue-1 · ui-main · 第 1 轮修复 revised 旧偏离第 1) 条（含「候选可见时 Enter 先补全再回车的语义」）+ 第 1 轮修复 added deviations「命令模式回车语义：一次回车 = 按选中候选补全命令名（保留已输入参数）后立即经安全闸门执行、候选弹层收起，不再要求第二次回车……原因：proposal「按 Enter 执行，采纳候选先补全到输入框再回车」+ 评审 P1-4」。
- 出现次数：1
- 类型：返工

## UI 测试写法

### L11 UI 验收测试要驱动真实窗口（绑定层），只调 controller 不算证明界面接线
- 规则：UI 场景测试用 Slint 无头测试后端 `init_no_event_loop` 建真实主窗口，手动调 `win_ps_ui::app::refresh` 模拟监听刷新（dev-dependency `i-slint-backend-testing =1.19.1`，build.rs 开 `with_debug_info`），断言窗口属性 / 模型 / 绑定回调。
- 自检动作：写 UI 场景断言时问一句「如果 .slint 里回调没接或属性没绑，这测试会失败吗？」——不会就是只调了 controller，改写成经窗口属性或绑定回调断言。
- 原因：评审指出 P1-1/2/3/8/9/10 的测试只调控制器、未证明界面接线；无头后端里 ListView 视口只有 50px 高、卡片里的「执行」按钮被裁剪不在元素树里，改为绑定层断言模型带卡片 id（`app.get_cards()[0].id`）+ 以 id 调 `invoke_execute_card`。
- 证据：feat/issue-1 · ui-main · 第 1 轮修复 added planDeviations（新增 win-ps-ui/tests/ui_binding.rs + dev-dependency i-slint-backend-testing + build.rs with_debug_info；P1-8 的界面驱动测试改了做法）。
- 出现次数：1
- 类型：普通

### L12 降级 / 中断状态分别建模，按 proposal 给重试入口
- 规则：proposal 说「诊断流式中断保留已收内容与重试入口（同命令卡片断流口径）」时，就建独立状态（`DiagnosisView{ interrupted: true, unavailable: false }`）并给重试入口，不把中断归到「AI 诊断不可用」。
- 自检动作：看 proposal 的降级 / 失败句子有几态，代码里就给几态；测试分别断言各态标题与入口。
- 原因：第一轮实现把流式中断当成「AI 诊断不可用」，评审 P1-10 要求区分并补 `retry_diagnosis`（复用上次诊断输入）。
- 证据：feat/issue-1 · ui-main · 第 1 轮修复 added deviations「诊断流式中断改为 DiagnosisView{ interrupted: true, unavailable: false }（不再是「AI 诊断不可用」），标题「AI 诊断流式中断」……原因：proposal「诊断流式中断保留已收内容与重试入口（同命令卡片断流口径）」+ 评审 P1-10」。
- 出现次数：1
- 类型：普通

## 测试与实现环境的坑

### L13 失败路径测试用显式 `exit N` 制造稳定失败
- 规则：pwsh 7 下未知命令报错后探测段会把退出码归 0，失败场景不要依赖未知命令报错；用显式 `exit N`。`exit` 不在安全白名单，`confirmed=true`（与既有 s2 失败测试口径一致）。
- 自检动作：写失败断言前先在目标 shell 上跑一遍命令看退出码，别假设。
- 原因：测试环境事实，否则断言 flaky 或误判。
- 证据：feat/issue-1 · ui-main · 实现阶段 planDeviations「测试环境事实的两处适配：exit 命令不在安全白名单（fail-safe 需确认），失败路径测试（S4/S11/S7）用 confirmed=true 与既有 s2 失败测试口径一致；pwsh7 下未知命令报错后探测段使退出码归 0，失败场景统一用显式 exit N 制造稳定失败」。
- 出现次数：1
- 类型：普通

### L14 std::sync::Mutex 不可重入：持锁期间不要再调用会加同一把锁的方法
- 规则：Controller 的状态都在 `inner: Mutex<Inner>` 里；持锁时不要调用会再次 `lock()` 的方法，用 `apply(&self.inner, |g| …)` 的闭包形式或先取值释放锁。
- 自检动作：新写「读锁 → 调用方法 → 写锁」的路径时，检查被调方法里有没有 `self.inner.lock()`；有就改成一次 `apply`。
- 原因：ui-main 3.1 期间 wait_for 超时根因排查定位为 std Mutex 重入死锁并修复。
- 证据：feat/issue-1 · ui-main · 实现阶段 planDeviations「过程性事件（均已闭环）：3.1 期间 wait_for 超时根因排查定位为 std Mutex 重入死锁并修复」。
- 出现次数：1
- 类型：普通

### L15 改上千行的 .slint 后立刻编译并看 diff 的删除行
- 规则：改 .slint 大文件后马上 `cargo build -p win-ps-ui` 并看 `git diff` 的删除行，确认没误删别的控件。
- 自检动作：每次编辑 .slint 后构建 + 看 diff（或 `git diff -U0 -- '*.slint' | grep '^-'`）。
- 原因：一次 slint 编辑误删二次确认弹窗按钮行，当场发现并补回。
- 证据：feat/issue-1 · ui-main · 实现阶段 planDeviations「一次 slint 编辑误删二次确认弹窗按钮行，当场发现并补回，最终全量测试与编译均通过」。
- 出现次数：1
- 类型：普通

## 已确认的裁决（下次不用重新纠结）

### L16 分级规则对外部工具无法细分子命令时整体从严（fail-safe）
- 规则：reg / net / sc / schtasks / taskkill 等外部工具不解析子命令，整体判「危险」需二次确认；宁可 reg query、schtasks /query 等只读用法多确认一次。
- 自检动作：给外部工具加分级规则时，别为子命令解析加复杂度——整体从严即可，并在偏离里写明。
- 原因：避免子命令解析复杂度与误判，符合 fail-safe；可用性小损、安全性从严。
- 证据：feat/issue-1 · core-engine · 实现阶段 planDeviations #4。
- 出现次数：1
- 类型：普通

### L17 真实 AI 服务的测试用本地 SSE mock 服务器 + 脚本化 MockProvider
- 规则：AI 场景的自动化测试不打真实 AI 服务（环境无法稳定访问、BYOK 无共享 key）；用本地 SSE mock 服务器与脚本化 MockProvider（tests/common）覆盖 SSE 协议、prompt 组装与结构化解析；真实模型 / 网络行为归真机清单与发布前专项回归。
- 自检动作：写 AI 测试前先看 win-ps-core/tests/common 的 `mock_gateway`；要测 SSE 协议时参考 provider_scenarios 的本地 SSE mock 服务器。
- 原因：mock 与真实服务会分叉（SSE 边界、超时表现），需真机回归兜底。
- 证据：feat/issue-1 · core-ai · 实现阶段 deviations #1（S2/S4/S5/S7/S11 的自动化测试用本地 SSE mock 服务器与脚本化 MockProvider 代替真实 AI 服务）。
- 出现次数：1
- 类型：普通
