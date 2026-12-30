# 重构台账（WinShellPilot）

按文件记项目里已知、还没修的问题实例（报告里只报告的评审问题）和大重构候选。实施代理改到这些文件时先查这里：不要照着这里记的写法写，整理时顺带做掉。
每条：位置 / 问题 / 来源（MR 分支 · 成员 · 报告里的哪条）。来源里的「只报告」指 `feat/issue-1` 报告该成员「只报告的评审问题」条目（按 kind/severity + 问题短名对照）；行号已在 `feat/issue-1` 当前代码上核对过，问题都还在。
越界改动（scope-creep）与不合格的小整理（tidy）不进台账（由用户在报告里确认）。

## win-ps-core/src/classify.rs

- `normalize_head`（classify.rs:141-145 与 :155-158）—— 死代码：注释宣称的「模块限定 Module\Command → Command」分支永不命中（前置的路径剥离已保证 `name` 不含 `\`），且剥路径做了两遍。来源：feat/issue-1 · core-engine 只报告（standards/smell/P3：normalize_head 永不命中）。

## win-ps-core/src/executor.rs

- `ExecutionMeta`（executor.rs:35-39）与 `ExecutionResult`（executor.rs:51-58）—— Data Clumps：`exit_code` / `aborted` / `duration` 三字段一组在两处平铺，gate 层收尾要手工拆开重组。来源：feat/issue-1 · core-engine 只报告（standards/smell/P3：Data Clumps）。
- `spawn_execution`（executor.rs:182）—— `["-NoProfile", "-NonInteractive", "-Command"]` 与 shell.rs:91 各自字面写死，而 `ShellExecutable::base_args()` 没有调用方（见 shell.rs 节）。来源：feat/issue-1 · core-engine 只报告（standards/smell/P3：base_args 无调用方）。

## win-ps-core/src/gate.rs

- `run_and_finalize` 收尾处（gate.rs:251-256）—— 手工 `Some(ExecutionMeta { exit_code: result.exit_code, aborted: result.aborted, duration: result.duration })` 把 ExecutionResult 三字段拆开重组成 ExecutionMeta（上面 Data Clumps 的伴生）。来源：feat/issue-1 · core-engine 只报告（standards/smell/P3：Data Clumps）。

## win-ps-core/src/shell.rs

- `ShellExecutable::base_args()`（shell.rs:42-44）—— 全仓库无调用方（Speculative Generality）；启动参数实际在 shell.rs:91 与 executor.rs:182 字面写死。来源：feat/issue-1 · core-engine 只报告（standards/smell/P3：base_args 无调用方）。
- `system_powershell`（shell.rs:76-79）—— `System32\WindowsPowerShell\v1.0\powershell.exe` 路径拼接与测试两处（session_scenarios.rs:119、shell_scenarios.rs:30）重复。来源：feat/issue-1 · core-engine 只报告（standards/smell/P2：测试夹具 temp_dir 与 System32 路径重复）。

## win-ps-core/src/history.rs

- `record`（history.rs:139-142）与 `signature_upsert`（history.rs:171-174）—— `SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or_default()` 逐字重复（Duplicated Code）。来源：feat/issue-1 · core-engine 只报告（standards/smell/P3：Unix 时间戳重复）。

## win-ps-core/src/ai/openai.rs

- `build_http_client`（openai.rs:44，只设 `connect_timeout(CONNECT_TIMEOUT)`）与 `send().await`（openai.rs:95）—— 请求阶段没有整体超时：服务端 TCP 可连但应用层不返回响应头（挂起的代理 / 网关）时 provider 调用永不返回，不报错、不重试、不回落本地，spec「超时或失败可重试」在这条路径不成立。来源：feat/issue-1 · core-ai 只报告（spec/wrong/P2：请求阶段缺少整体超时）。

## win-ps-core/src/ai/claude.rs

- `send().await`（claude.rs:102）—— 与 openai.rs 相同，请求阶段没有整体超时。来源：feat/issue-1 · core-ai 只报告（spec/wrong/P2：请求阶段缺少整体超时）。

## win-ps-core/src/ai/provider.rs

- 模块注释（provider.rs:5）声称「超时在请求与流式两层控制」，但请求阶段只有 connect_timeout（openai.rs:44 / claude.rs:102），`RequestFailureKind::Timeout` 实际只可能来自连接阶段或流式空闲阶段。来源：feat/issue-1 · core-ai 只报告（spec/wrong/P2：请求阶段缺少整体超时）。

## win-ps-core/src/suggest.rs

- `query_prefix_signatures`（suggest.rs:93-117）—— 每次调用都经 `run_command_names_probe` spawn 一次 PowerShell 取候选命令名，无缓存（本机实测单条约 4.0 s），不满足 S3「毫秒级」。来源：feat/issue-1 · ui-main 只报告（spec/wrong/P2：前缀候选不满足毫秒级）。

## win-ps-core/src/internal.rs

- `run_command_names_probe`（internal.rs:96-115）—— 每次 `spawn_probe_command` spawn 新进程、没有缓存（与上一并）。来源：feat/issue-1 · ui-main 只报告（spec/wrong/P2：前缀候选不满足毫秒级）。

## win-ps-ui/src/suggest.rs

- `CoreSuggestSource::candidates`（suggest.rs:114-158）—— 外部工具 / 历史候选要 await `query_prefix_signatures(...)`（suggest.rs:142）结束才一起返回，prefix 每变一次就多等一次秒级 probe。来源：feat/issue-1 · ui-main 只报告（spec/wrong/P2：前缀候选不满足毫秒级）。

## win-ps-core/tests/exec_scenarios.rs

- `s11_abort_stops_process_and_marks_aborted`（exec_scenarios.rs:54，文件头 :2 自注「S11：中止执行中的命令（专项回归）」）—— S11 的 executor 层测试落在 S1 基础回归入口 `cargo test -p win-ps-core --test exec_scenarios` 里每次带跑；S11 专项命令只跑 gate_scenarios，执行不到它。来源：feat/issue-1 · core-engine 只报告（spec/wrong/P3：专项测试落位）。

## win-ps-core/tests/history_scenarios.rs

- `temp_db`（history_scenarios.rs:9-21）—— 与 shell_scenarios.rs:16、session_scenarios.rs:11、gate_scenarios.rs:69 / :94 重复的「temp_dir + pid + 纳秒时间戳」唯一目录构造（win-ps-core/tests/common/mod.rs:78 的 `temp_dir` 现成不用）。来源：feat/issue-1 · core-engine 只报告（standards/smell/P2：temp_dir 重复）。
- `s12_clear_all_wipes_every_session_but_keeps_signature_cache`（history_scenarios.rs:194）—— 放在 S5/S13 的专项入口文件里且未列入对应表任何 expect，由 `cargo test -p win-ps-core --test history_scenarios` 带跑。来源：feat/issue-1 · core-engine 只报告（spec/wrong/P3：专项测试落位）。

## win-ps-core/tests/shell_scenarios.rs

- `scenario_dir`（shell_scenarios.rs:16-28）与 `system_powershell`（shell_scenarios.rs:30-35）—— 与 session_scenarios.rs:11 / :119、history_scenarios.rs:9、gate_scenarios.rs:69 / :94、shell.rs:76 重复（`common::temp_dir` 现成不用）。来源：feat/issue-1 · core-engine 只报告（standards/smell/P2：temp_dir 重复与 System32 路径重复）。

## win-ps-core/tests/session_scenarios.rs

- `scenario_dir`（session_scenarios.rs:11-23）与 `system_powershell_51`（session_scenarios.rs:119-124）—— 同上重复。来源：feat/issue-1 · core-engine 只报告（standards/smell/P2：temp_dir 重复与 System32 路径重复）。

## win-ps-core/tests/gate_scenarios.rs

- `test_engine`（gate_scenarios.rs:69-82）与 `make_target`（gate_scenarios.rs:94-106）—— 同上 temp_dir 唯一目录构造重复。来源：feat/issue-1 · core-engine 只报告（standards/smell/P2：temp_dir 重复）。

## win-ps-ui/tests/common/mod.rs

- `MockProvider`（tests/common/mod.rs:31-84）、`temp_dir`（:129-141）、`GOOD_JSON`（:24）与 `win-ps-core/tests/common/mod.rs`（MockProvider 15-40、mock_gateway 71-75、temp_dir 78-90）、`win-ps-core/tests/generation_scenarios.rs:11` 的 GOOD_JSON 逐字相同（仅 model 名 `mock-model` vs `deepseek-chat`、临时目录前缀不同）—— **大重构候选**：抽共享测试支持（win-ps-core 加 `test-support` feature 导出 MockProvider / mock_gateway / temp_dir，或新建 `win-ps-testkit` crate），两个 crate 的 tests/common 改引用它，避免 provider 接口变动时两份 mock 分叉。涉及文件：win-ps-core/tests/common/mod.rs、win-ps-ui/tests/common/mod.rs、win-ps-core/tests/generation_scenarios.rs、win-ps-ui/tests/ui_scenarios.rs。来源：feat/issue-1 · ui-main 只报告（standards/refactor/P3：跨 crate 测试夹具重复）与报告「重构建议（需要你决定）」。

## win-ps-ui/src/controller.rs

- 文件体量（controller.rs，1721 行）—— 评审时 1052 行、ui-setup 又加约 290 行：单文件承载提示防抖、AI 生成、执行管道、确认弹窗、诊断桥接、标签生命周期、引导 / 设置 / 连通测试 / 清空历史（standards/size/P3：体量偏大，ui-main 只报告）。
- **大重构候选**（ui-setup 建议）：把引导 / 设置的状态与逻辑抽成子状态或子模块——`Inner` 的 `onboarding_visible` / `onboarding_step` / `settings_visible` / `connection_test` / `connection_seq` / `clear_history_confirm` / `form` / `key_status` / `ai_fallback` / `settings_feedback` 挂成 `SetupState`，约 290 行方法（`open_settings` / `close_settings` / `settings_save` / `settings_key_changed` / `settings_test_connection` / `clear_history` 等）移到单独模块，与 win-ps-ui/src/setup.rs 的视图类型同层。涉及文件：win-ps-ui/src/controller.rs、win-ps-ui/src/setup.rs、win-ps-ui/src/app.rs。来源：feat/issue-1 · ui-setup 只报告（standards/refactor/P3）与报告「重构建议（需要你决定）」。
- `settings_key_changed`（controller.rs:592-597）把明文 key 写进 `Inner.form.key_input`，`close_settings`（controller.rs:548-553）只关可见性、不清 `key_input` / 不重置 form，`app.rs:254` 每次 refresh 把它写回窗口属性 key-input —— 违反 docs/knowledge/architecture.md:7「key 不在界面层长期驻留或缓存，界面不保存副本」。来源：feat/issue-1 · ui-setup 只报告（standards/violation/P2），报告开头「未阻塞的权限、安全、不可逆数据问题」。
- `submit_ai_request`（controller.rs:1117 `let Some(entry) = local.entries.first() else { return; }`、:1147 `Err(_) => return`）与 `execute_command` 的 `Err(_) => {}`（controller.rs:1288）—— 失败分支没有任何界面反馈（速查库未命中、结构化解析两次失败、execute Err 都被静默吞掉）。来源：feat/issue-1 · ui-main 只报告（spec/missing/P2：失败分支无界面反馈）。
- `settings_test_connection`（controller.rs:619-664）—— 引导配置页「测试连接」通过后只显示「✓ 测试通过」并停留配置页，不写 onboarded、不自动进入主界面（proposal 用户旅程写「测试通过显示 ✓ 并进入主界面」，spec S2 把测试与保存分开）。来源：feat/issue-1 · ui-setup 只报告（spec/missing/P3）。
- 全仓没有 proposal 要求的「key 无效，去设置」卡片提示（`GenerationOutcome::Local` 不带失败类别，controller 只有 bool `ai_fallback`）。来源：feat/issue-1 · ui-setup 只报告（spec/missing/P2：「key 无效」提示缺失）。

## win-ps-ui/src/app.rs

- `refresh`（app.rs:274-456，约 183 行）—— 单函数每次状态变更重设 20+ 个 Slint 属性（评审时在 main.rs:184-357、174 行，绑定层后来移到 app.rs）。来源：feat/issue-1 · ui-main 只报告（standards/size/P3：体量偏大）。
- `refresh_setup`（app.rs:254）—— `app.set_key_input(form.key_input.clone().into())`：关闭设置页后未保存的明文 key 仍每次刷新写回窗口属性。来源：feat/issue-1 · ui-setup 只报告（standards/violation/P2），报告开头「未阻塞的权限、安全、不可逆数据问题」。

## win-ps-ui/src/setup.rs

- `LOCAL_MODE_HINT`（setup.rs:20-21）+ app.rs:266 恒 set 该文案 —— 已配置 key 但 AI 请求失败回落（`ai_fallback=true`）时仍显示「未配置 AI key 或 AI 暂不可用……去设置里配置后即可启用 AI」，对已配置用户不准确。来源：feat/issue-1 · ui-setup 只报告（spec/wrong/P3）。
- `provider_options`（setup.rs:57-66）、`AiConfigForm`（setup.rs:77-89）只有 5 个固定预设（provider / key_input / model / proxy），没有自定义 base URL 入口 —— design 决定的预设含「OpenAI 兼容（自定义 base URL）」。来源：feat/issue-1 · ui-setup 只报告（spec/missing/P2）。涉及 win-ps-core/src/ai/gateway.rs:41 `PROVIDER_PRESETS` 与 win-ps-ui/ui/appwindow.slint 的配置表单。

## win-ps-ui/ui/appwindow.slint

- 诊断区标题（appwindow.slint:537）—— S11 要求的「本地模式提示与设置入口」只在文本里拼「（可在设置中检查 API 配置）」，纯 Text 无按钮；ui-setup 后来在主界面本地模式横幅加了「去设置」按钮（appwindow.slint:403-406），诊断区本身仍不可点。来源：feat/issue-1 · ui-main 只报告（spec/missing/P3：S11 设置入口不可点）。

## win-ps-installer/src/lib.rs

- 整个 crate（lib.rs:1-10 自研安装 / 卸载器）—— 安装程序未按 design 的候选工具链（Inno Setup / NSIS / WiX）选型，改自研 Rust+Slint 安装器（HKCU Uninstall 项 + IShellLinkW 快捷方式）；提交 dead7f5 说明与 design.md 未记录偏离理由，openspec/changes/archive/2026-12-30-ui-setup/design.md:23 仍写「工具链实现期从候选（Inno Setup / NSIS / WiX）选型」。来源：feat/issue-1 · ui-setup 只报告（spec/wrong/P3：安装程序未按设计选型）。
