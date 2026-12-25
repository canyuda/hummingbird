# channel-delivery Specification

## Purpose

统一管理所有渠道出站投递的读取、发送与失败语义，确保数据库锁不在网络请求期间被占用，并支持离线测试注入发送替身以验证完整投递行为。

## Requirements

### Requirement: 锁外执行渠道网络发送

推送发送、异步重试 drain、任务测试与渠道测试在执行出站网络发送时 SHALL NOT 持有 SQLite 数据库连接锁，以确保单次慢请求或超时不阻塞其他读写请求。

#### Scenario: 任务测试遇慢渠道不阻塞其他请求

- **WHEN** `POST /api/tasks/:id/test` 向响应缓慢的渠道发送测试消息
- **THEN** 并发执行的健康检查、登录、推送或列表读取请求仍可立即获得数据库锁并正常返回

### Requirement: 统一的渠道缺失或停用判定

推送投递、异步重试 drain 与任务测试在引用不存在或已停用的渠道时 SHALL 统一返回失败状态及错误文本 `channel missing/disabled`，且不得发起出站请求或触发重试。

#### Scenario: 任务测试包含已停用渠道

- **WHEN** 任务绑定中某个渠道已被停用或删除，调用 `POST /api/tasks/:id/test`
- **THEN** 该渠道结果为 `failed` 且 `error` 为 `channel missing/disabled`，不向该渠道发起网络请求

### Requirement: 可替换的出站发送接缝

渠道投递能力 SHALL 通过可注入的发送接缝隔离底层网络传输：生产环境使用真实 HTTP 发送实现，离线测试可注入可控发送替身而无需修改业务流程。

#### Scenario: 生产与测试共用同一投递路径

- **WHEN** 离线测试注入返回预设成功/失败序列的发送替身并执行推送或任务测试
- **THEN** 投递流程完整经过渠道读取、缺失判定、重试与结果组装，且不产生真实网络 I/O

### Requirement: 渠道测试与任务测试保持单次发送

`POST /api/channels/:id/test` 与 `POST /api/tasks/:id/test` SHALL 保持单次发送实况，无论任务重试配置如何均不执行重试，且 `channels_test` 允许测试已停用渠道以验证连通性。

#### Scenario: 已停用渠道连通性测试

- **WHEN** 渠道当前为停用状态，管理员调用 `POST /api/channels/:id/test`
- **THEN** 系统仍执行单次发送并返回真实回执（`ok`、`via_proxy`、`error`、`cost_ms`）

### Requirement: 主备渠道降级投递

绑定 SHALL 支持可选备用渠道列表 `fallback_channel_ids`。仅当该绑定中全部主渠道均在按重试策略执行后进入终态失败时，系统 SHALL 依次向备用渠道执行投递；任一主渠道成功时 SHALL NOT 触发备用渠道。

#### Scenario: 主渠道重试耗尽后触发备用渠道

- **WHEN** 绑定配置主渠道 A 与备用渠道 B，主渠道 A 持续失败直至耗尽重试额度
- **THEN** 系统自动向备用渠道 B 投递，备用渠道 B 成功后返回对应结果并写入推送日志

#### Scenario: 主渠道成功时不触发备用渠道

- **WHEN** 绑定配置主渠道 A 与备用渠道 B，主渠道 A 首发或重试后成功
- **THEN** 备用渠道 B 不被调用，不产生多余告警

### Requirement: 渠道级出站限频保护

渠道 SHALL 支持可选每分钟出站速率上限（如 `rate_limit_per_min`），在超速时不得直接打穿上游限流接口。超速投递 SHALL 延迟转入异步队列等待后续投递，或按配置返回明确限频结果，避免触发上游平台封禁。

#### Scenario: 突发流量超过渠道每分钟上限

- **WHEN** 某渠道配置 `rate_limit_per_min = 2` 且 1 秒内连续发起 3 条投递
- **THEN** 前 2 条立即出站发送，第 3 条被限频拦截并转入延迟队列等待下一时间窗口投递

### Requirement: 富文本 Markdown 与多渠道协议扩展

渠道投递 SHALL 扩展支持 Discord、Slack、PushPlus、ServerChan 与 SMTP/Email 共 5 种新渠道（累计 13 种），并按模板格式 `text` / `markdown` 使用各渠道原生协议输出；不支持 Markdown 的渠道 SHALL 自动降级为纯文本。

#### Scenario: 发送至新增 HTTP 与 SMTP 渠道

- **WHEN** 配置合法的 Discord、Slack、PushPlus、ServerChan 或 SMTP 渠道并调用投递
- **THEN** 经由统一发送接缝组装对应协议载荷并完成发送或返回明确字段校验错误

#### Scenario: 不支持 Markdown 的渠道优雅降级

- **WHEN** 模板格式为 `markdown` 并投递至纯文本渠道
- **THEN** 消息被降级为可读纯文本发送，不因格式不兼容报错失败
