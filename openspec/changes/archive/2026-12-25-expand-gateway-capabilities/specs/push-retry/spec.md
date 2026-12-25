# Spec Delta

## MODIFIED Requirements

### Requirement: 异步重试（落库 + 懒触发）

`mode=async` 时首发失败 SHALL 写入 `retry_queue`（含完整渲染文本、配置快照与条目类型 `kind = 'retry'`），响应该项 `status:"retrying"` 且首响 `batch_id` 为 null。drain SHALL 由单定时线程按 `next_retry_at` 准时驱动，同时兼容推送收尾、`GET /api/messages`、`GET /api/overview` 与手动触发入口，单次至多处理 20 条，领取 SHALL 采用乐观占位防止并发双发。

#### Scenario: 入队与终态日志

- **WHEN** 渠道第 1 次失败、第 2 次成功，任务配置 async / max=3 / base_ms=200
- **THEN** 首响该项 `status:"retrying"`；随后任一触发点推动 drain，`push_logs` 出现终态 ok 行
  且 `retries:1`，队列清空

#### Scenario: 队列滞留过期

- **WHEN** `kind = 'retry'` 的队列条目 `created_at` 距今超过 1 小时
- **THEN** drain 将其判为终态失败（`error = retry expired`）出队，不再发送，终态日志记录真实已重试次数 `retries = attempts - 1`（首发后未重试过即过期时为 `0`，已重试 1 次后过期时为 `1`）

#### Scenario: 任务禁用与删除

- **WHEN** 任务被禁用
- **THEN** drain 跳过其队列条目（保留，重新启用后继续）
- **WHEN** 任务被删除
- **THEN** 其队列条目被级联清理

#### Scenario: 待重试计数可见

- **WHEN** 队列非空时请求 `GET /api/overview`
- **THEN** 响应含 `pending_retries` 计数

#### Scenario: 无外部请求时由单定时线程准时执行

- **WHEN** 异步条目写入 `retry_queue` 后系统没有任何后续 HTTP 请求
- **THEN** 单定时线程在条目到期后唤醒并完成 drain 与终态落库

#### Scenario: 静默延迟条目采用 24 小时过期窗口

- **WHEN** `kind = 'deferred'` 的静默延迟条目创建于 2 小时前（小于 24 小时）且已到 `next_retry_at`
- **THEN** drain 正常投递该条目而非判为 `retry expired`；创建超过 24 小时仍未投递的延迟条目判为过期失败

## ADDED Requirements

### Requirement: 待重试与延迟队列管理

管理台 SHALL 支持通过 `GET /api/queue` 查看待重试与延迟队列条目，通过 `DELETE /api/queue/:id` 取消指定条目，并通过 `POST /api/queue/drain` 立即触发一次队列处理。

#### Scenario: 查看并取消队列条目

- **WHEN** 队列中存在 1 条待重试或延迟条目，管理员依次调用 `GET /api/queue` 与 `DELETE /api/queue/:id`
- **THEN** 列表返回该条目的任务、渠道、类型 `kind`、已尝试次数与下次触发时间；取消后条目被移除且不再发送

#### Scenario: 手动立即触发队列处理

- **WHEN** 管理员调用 `POST /api/queue/drain`
- **THEN** 系统立即唤醒/执行一次队列 drain 并返回触发确认
