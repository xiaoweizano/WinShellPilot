## ADDED Requirements

### Requirement: key 加密存储
系统 SHALL 使用 Windows DPAPI 加密保存 AI API key，密钥明文不得出现在任何落盘文件中。

#### Scenario: [S1] key 加密落盘且读回可用（验证：基础回归）
- **WHEN** 保存一个 API key 后检查存储文件内容，再通过读取接口取回
- **THEN** 存储文件中不含该 key 的明文，读取接口返回的 key 与保存值一致

### Requirement: provider 流式调用
系统 SHALL 通过统一的 provider 抽象发起对话请求，以流式方式返回增量内容，超时或失败可重试。

#### Scenario: [S2] 流式返回增量（验证：专项回归；触发：provider 实现、prompt 或模型变更，发布前）
- **WHEN** 配置一个合法 provider 后发起对话请求
- **THEN** 调用方分多次收到增量内容，最终拼接为完整回答

### Requirement: 代理支持
系统 SHALL 支持为 AI 请求配置 HTTP 代理，配置后请求经代理发出。

#### Scenario: [S3] 代理配置生效（验证：专项回归；触发：网络层变更）
- **WHEN** 配置本地代理地址后发起 AI 请求
- **THEN** 请求经该代理发出并成功返回（代理侧可见请求记录）

### Requirement: 设置数据存储
系统 SHALL 通过核心统一存储非 key 设置（provider、模型名、代理等，明文 JSON），保存后可读回；「已完成引导」标记一并纳入该存储。

#### Scenario: [S10] 设置保存与读回（验证：专项回归；触发：设置存储变更）
- **WHEN** 保存 provider、模型名与代理设置后重新读取
- **THEN** 读回的设置与保存值一致，且「已完成引导」标记在同一存储中可读写
