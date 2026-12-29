# Spec Delta

## MODIFIED Requirements

### Requirement: 渠道测试与任务测试保持单次发送

`POST /api/channels/:id/test` 与 `POST /api/tasks/:id/test` SHALL 保持单次发送实况，无论任务重试配置如何均不执行重试，且 `channels_test` 允许测试已停用渠道以验证连通性。`POST /api/tasks/:id/test` SHALL 绕过全局维护模式、静默时段与去重冷却拦截且不写入 `push_logs`；全部主渠道失败时 SHALL 按序单次测试 `fallback_channel_ids`（任一成功即停），结果项附带 `fallback` 与渲染后 `title`。

#### Scenario: 已停用渠道连通性测试

- **WHEN** 渠道当前为停用状态，管理员调用 `POST /api/channels/:id/test`
- **THEN** 系统仍执行单次发送并返回真实回执（`ok`、`via_proxy`、`error`、`cost_ms`）

#### Scenario: 任务测试在主渠道全败时单次触发备用渠道并标记角色

- **WHEN** 某绑定配置了主渠道 A（失败）与备用渠道 B（成功），管理员调用 `POST /api/tasks/:id/test`（即使处于全局维护模式或静默时段）
- **THEN** 测试绕过维护/降噪拦截且不写入 `push_logs`，响应 `results` 同时包含 A（`status: "failed"`, `fallback: false`）与 B（`status: "ok"`, `fallback: true`），每项携带渲染后的 `title`，主/备渠道均只执行单次发送

## ADDED Requirements

### Requirement: 渠道列表返回近 7 日投递与最近成功统计

`GET /api/channels` SHALL 为每个渠道附带近 7 日 UTC 终态推送计数 `ok_7d`、`failed_7d` 以及最近一次成功时间 `last_ok_at`（无成功记录时为 `null`），均不得包含任何未脱敏敏感配置。

#### Scenario: 查询渠道列表获取近 7 日统计与最近成功时间

- **WHEN** 某渠道在近 7 日（UTC）内有 2 条成功与 1 条失败日志，管理员调用 `GET /api/channels`
- **THEN** 该渠道对象返回 `ok_7d: 2`、`failed_7d: 1` 及最近成功记录的 `last_ok_at`；无日志的渠道返回 `ok_7d: 0`、`failed_7d: 0`、`last_ok_at: null`
