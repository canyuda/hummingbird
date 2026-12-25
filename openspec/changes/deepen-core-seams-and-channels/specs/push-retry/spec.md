## MODIFIED Requirements

### Requirement: 异步重试（落库 + 懒触发）

`mode=async` 时首发失败 SHALL 写入 `retry_queue`（含完整渲染文本、配置快照与条目类型 `kind = 'retry'`），响应该项 `status:"retrying"` 且首响 `batch_id` 为 null，并立即唤醒单定时线程。队列 drain SHALL 收敛至单一 single-flight 执行入口，仅由单定时线程按 `next_retry_at` 准时驱动及管理员 `POST /api/queue/drain` 同步触发（不再在推送收尾、`GET /api/messages` 或 `GET /api/overview` 中派生后台懒触发线程），单次至多处理 20 条，领取 SHALL 采用乐观占位防止并发双发。当全局维护模式处于激活状态（`drop` 或 `defer` 且未过截止时间）时，drain SHALL 暂停处理既有队列条目（不发送、不递增尝试次数、不因 `drop` 静默删除），待维护结束或切回 `off` 后恢复投递（仍受 1h/24h 滞留过期窗口约束）。

#### Scenario: 入队与终态日志

- **WHEN** 渠道第 1 次失败、第 2 次成功，任务配置 async / max=3 / base_ms=200
- **THEN** 首响该项 `status:"retrying"`；随后由单定时线程到期或 `POST /api/queue/drain` 推动 drain，`push_logs` 出现终态 ok 行且 `retries:1`，队列清空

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

#### Scenario: 维护窗口激活期间暂停既有队列投递

- **WHEN** 队列中已存在到期 `retry` 或 `deferred` 条目，且全局维护模式处于未过期的 `drop` 或 `defer` 状态，随后定时线程或 `POST /api/queue/drain` 触发 drain
- **THEN** 本次 drain 返回 `processed = 0`，既有条目保持原状（不外发、不递增 `attempts`、不被丢弃）；待维护到期或切回 `off` 后下一次 drain 恢复投递
