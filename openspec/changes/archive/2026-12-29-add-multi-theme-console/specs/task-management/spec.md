# Spec Delta

## ADDED Requirements

### Requirement: 任务删除校验失联告警引用

`DELETE /api/tasks/:id` SHALL 在删除前检查 `heartbeats` 引用；若任务仍被任一失联告警引用，SHALL 返回 `409 Conflict` 并拒绝删除，不得静默级联删除相关失联告警。

#### Scenario: 删除仍被失联告警引用的任务返回 409

- **WHEN** 某任务仍被 `heartbeats` 表记录引用并调用 `DELETE /api/tasks/:id`
- **THEN** 返回 `409`，任务与关联失联告警记录均保持完整

#### Scenario: 解除失联告警引用后允许删除任务

- **WHEN** 先删除引用该任务的失联告警记录，再调用 `DELETE /api/tasks/:id`
- **THEN** 返回 `200`，任务及其绑定被正常删除

### Requirement: 任务列表返回近 7 日投递统计

`GET /api/tasks` SHALL 为每个任务附带近 7 日 UTC 终态日志计数 `total_7d` 与 `ok_7d`（命中 `idx_push_logs_user_time` 复合索引聚合，无记录时均为 `0`）。

#### Scenario: 查询任务列表获取近 7 日送达统计

- **WHEN** 某任务在近 7 日（UTC）内有 3 条成功与 1 条失败终态推送日志，管理员调用 `GET /api/tasks`
- **THEN** 该任务对象返回 `total_7d: 4` 与 `ok_7d: 3`；无日志的新任务返回 `total_7d: 0` 与 `ok_7d: 0`
