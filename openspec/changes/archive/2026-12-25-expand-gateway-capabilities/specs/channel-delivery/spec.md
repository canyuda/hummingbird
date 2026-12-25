# Spec Delta

## ADDED Requirements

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
