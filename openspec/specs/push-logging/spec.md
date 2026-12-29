# push-logging Specification

## Purpose

统一管理推送终态日志的批次归属、摘要截断、保留期限懒清理以及日志与概览统计查询，确保所有落库路径遵循一致的批次与计数口径。

## Requirements

### Requirement: 批次内终态日志统一回填 batch_id

同一次推送调用写入 `push_logs` 的所有终态行（含 `channel missing/disabled` 与正常发送回执）SHALL 统一生成不超过 80 个字符的 `content_brief`，并以本批次首条落库日志的 `id` 作为整批 `batch_id`；异步重试终态各自独立成批，其 `batch_id` 等于自身 `id`。

#### Scenario: 首条绑定渠道已缺失

- **WHEN** 某次推送包含 2 个渠道，第 1 个渠道已删除/停用、第 2 个渠道正常发送成功
- **THEN** 2 条日志的 `batch_id` 均等于第 1 条日志的 `id`，响应中的 `batch_id` 与之一致

#### Scenario: 全部绑定渠道已缺失

- **WHEN** 某次推送绑定的渠道全部已删除/停用
- **THEN** 落库的日志 `batch_id` 回填为首条日志 `id`（非 NULL），响应返回该非空 `batch_id`

### Requirement: 单一来源的日志保留期限与懒清理

`log_retention_days` 的默认值（`90` 天）SHALL 仅定义于一处并由设置读取与懒触发清理共用；推送收尾检查距上次清理超过 24 小时时 SHALL 删除早于保留天数的 `push_logs` 记录并更新清理时间标记。

#### Scenario: 默认保留天数清理过期日志

- **WHEN** 数据库未显式设置 `log_retention_days` 且存在创建于 91 天前的推送日志，执行一次推送
- **THEN** 91 天前的日志被清理，保留天数设置接口同时回显 `"90"`

### Requirement: 统一的日志列表与概览统计口径

`GET /api/messages` SHALL 支持按 `task`、`status`、`channel` 与关键字 `q`（参数化模糊匹配 `title`、`content_brief`、`error`）过滤及每页 50 条分页并返回一致的 `total`、全量对账统计与 `is_fallback`（详情亦含）；`GET /api/overview` SHALL 按 `user_id = 1` 命中复合索引并返回 UTC 口径的今日总数/成功/失败、近 7 天逐日统计、TOP8 渠道分布、`pending_retries`、`heartbeats_total`、`heartbeats_down`、`templates`、`logs_total` 与运行遥测 `runtime`。

#### Scenario: 过滤后总数一致

- **WHEN** 调用 `GET /api/messages?status=failed&page=1`
- **THEN** `total` 与符合 `status=failed` 的记录总数完全一致，`messages` 每项含 `retries`

#### Scenario: 关键字搜索标题摘要与错误

- **WHEN** 存在标题含 `DiskFull`、摘要含 `sda1` 与错误含 `timeout` 的日志，调用 `GET /api/messages?q=timeout`
- **THEN** 仅返回匹配项且 `total` 与返回数量一致，特殊通配符输入被安全转义或参数化处理

#### Scenario: 概览返回失联告警汇总计数

- **WHEN** 数据库中存在 2 条启用心跳（其中 1 条 `status = 'down'`）并调用 `GET /api/overview`
- **THEN** 响应同时返回 `heartbeats_total: 2` 与 `heartbeats_down: 1`

#### Scenario: 日志列表返回过滤全量对账统计与备用渠道降级标记

- **WHEN** 存在多条成功（含 1 条备用渠道降级投递）与失败日志并调用 `GET /api/messages?task=1&page=1`
- **THEN** 顶层返回该筛选条件全量的 `total`、`ok_count` 与 `avg_cost_ms`，每条消息均含 `task_id`、`channel_id` 与 `is_fallback`，降级记录及 `GET /api/messages/:id` 的 `is_fallback` 为 `true`（存量记录默认 `false`）

#### Scenario: 概览返回模板日志总数与零依赖运行遥测

- **WHEN** 管理员调用 `GET /api/overview`
- **THEN** 响应包含 `templates`、`logs_total` 及 `runtime`（含 `version`、`schema_version = 3`、`uptime_secs`、`db_bytes`、`binary_bytes`、`rss_bytes` 与 `rss_budget_bytes = 16777216`），且在 Linux、Windows 与 macOS 三端下无需新增依赖即返回真实的 `rss_bytes` 正整数字节数
