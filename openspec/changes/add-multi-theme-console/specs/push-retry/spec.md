# Spec Delta

## MODIFIED Requirements

### Requirement: 待重试与延迟队列管理

管理台 SHALL 支持通过 `GET /api/queue` 查看待重试与延迟队列条目（每条记录返回待投递完整正文 `body`，顶层返回服务端计算的维护冻结状态 `paused`），通过 `DELETE /api/queue/:id` 取消指定条目，并通过 `POST /api/queue/drain` 立即触发一次队列处理。

#### Scenario: 查看并取消队列条目

- **WHEN** 队列中存在 1 条待重试或延迟条目，管理员依次调用 `GET /api/queue` 与 `DELETE /api/queue/:id`
- **THEN** 列表返回该条目的任务、渠道、类型 `kind`、已尝试次数与下次触发时间；取消后条目被移除且不再发送

#### Scenario: 手动立即触发队列处理

- **WHEN** 管理员调用 `POST /api/queue/drain`
- **THEN** 系统立即唤醒/执行一次队列 drain 并返回触发确认

#### Scenario: 查看队列返回待投递正文与维护冻结状态

- **WHEN** 全局维护模式处于激活状态且队列中存在 1 条含完整正文的待投递条目，管理员调用 `GET /api/queue`
- **THEN** 响应顶层返回 `paused: true`，且该队列条目包含完整的待投递正文 `body`；维护模式关闭或过期后 `paused` 返回 `false`
