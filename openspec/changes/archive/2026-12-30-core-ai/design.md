## Context

全新仓库。知识基线 docs/knowledge/architecture.md 已定：AI 调用归 Rust 核心统一网关（B1，弃选前端直连）、智能提示走本地签名库（D1，弃选 AI 逐键提示）、诊断分层（E1，弃选纯 AI 翻译）。依赖 core-engine 的执行结果结构与安全闸门。

## Goals / Non-Goals

**Goals:**
- 多 provider 统一抽象，流式、可重试、可配代理
- key DPAPI 加密，明文不落盘
- 中文需求 → 命令 + 逐段解释的结构化输出
- 分层诊断：本地规则秒级优先，AI 兜底
- 离线兜底：速查库、规则库、签名缓存

**Non-Goals:**
- 不做 AI 逐键实时提示（D1 弃选）
- 不做托管 AI 服务（BYOK，product.md）
- 不做模型微调或本地推理

## Decisions

- provider trait：`chat_stream(messages, options)`；OpenAI 兼容格式一个实现覆盖多家，Claude 单独实现；差异收敛在 provider 内。
- key 存储：DPAPI 加密（当前用户作用域）后写用户数据目录的应用专属文件夹（与 ui-setup design 的用户数据目录决定一致），不写安装目录；读取时解密进内存，不写日志。
- 非 key 设置存储：provider、模型名、代理与引导完成标记存用户数据目录的设置文件（JSON），与 key 文件分离。
- 生成 prompt：要求模型返回结构化 JSON（命令、解释段落数组、风险标签），解析失败重试一次；风险标签最终以安全闸门分级为准，模型标签仅作展示参考；二次确认弹窗的后果文案由本地安全闸门按分级类别模板生成，不使用模型生成的解释。
- 诊断 prompt：输入包含命令、退出码、报错全文；输出原因分析 + 修复命令；修复命令必须经闸门（safety-gate 分级来源无关要求）。
- 诊断路由：本地规则命中直接返回且不调用 AI，未命中才回落 AI 诊断。
- 速查库：内置静态数据（中文任务关键词 → 命令 + 解释），随应用分发；检索按关键词匹配。
- 签名查询：复用 core-engine 执行内核跑 `Get-Command`/`Get-Help` 动态获取并缓存到 SQLite，复用其编码适配保证中文 5.1 环境下输出不乱码；缓存库文件同放用户数据目录的应用专属文件夹（与 ui-setup design 的用户数据目录决定一致）；离线时仅可用缓存；内部调用不写入命令历史、不进确认流程。提示数据源另含常用外部工具静态命令表与用户历史（复用命令历史库）两路。
- HTTP：reqwest + 用户可配代理；超时在 provider 内分请求阶段（等待响应头，ChatOptions.request_timeout）与流式空闲两层控制，重试在网关层统一处理。
- 签名缓存格式：缓存值只认 JSON（`signature_cache` 表存 Get-Command + Get-Help 的结构化 JSON）；core-engine 的 `run_signature_probe` 写入的 Out-String 文本视为未命中并重新探测、以 JSON 覆盖（两种历史格式自愈，状态不改）。
- 自动化测试口径：AI 相关场景用本地 SSE mock 服务器与脚本化 MockProvider 代替真实 AI 服务（测试环境无法稳定访问真实服务、BYOK 无共享测试 key）；真实模型与网络行为归 docs/qa/mvp-shell.md 真机清单与发布前专项回归。

## Risks / Trade-offs

- 模型输出不稳定导致结构化解析失败：prompt 约束 + 重试 + 解析失败的明确错误反馈。
- DPAPI 绑定当前 Windows 用户：换用户/换机器 key 失效，属可接受的安全取舍，设置页提供重新填写入口。

### 基础回归准入依据

- S1（ai-gateway）：key 明文落盘是安全事故（用户凭据泄露），任何存储相关改动都可能引入，且漏检不可逆；现有无其他覆盖。
- S6（command-assistance）：「AI 产出不静默执行」是安全承诺（product.md 安全底线）的 AI 侧半边，破坏即绕过闸门危险执行。
- S7（local-knowledge）：离线可用是产品承诺（product.md 离线可用底线），「没 AI 也能用」被破坏时产品对断网用户完全失效。
