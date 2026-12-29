# Spec Delta

## ADDED Requirements

### Requirement: 失联告警列表返回服务端超期秒数

`GET /api/heartbeats` SHALL 在记录 `status = "down"` 时返回基于服务端当前 UTC 计算的非负整数 `overdue_secs`（超出 `COALESCE(last_ping_at, created_at) + interval_secs + grace_secs` 的秒数），在 `up` 或 `pending` 状态时返回 `null`。

#### Scenario: 失联状态返回服务端超期秒数

- **WHEN** 某心跳处于 `down` 状态且已超过 `interval_secs + grace_secs` 窗口 120 秒，管理员调用 `GET /api/heartbeats`
- **THEN** 该条记录返回非负整数 `overdue_secs`（约 `120`），无需客户端依赖本地时钟推算

#### Scenario: 正常与等待状态返回空超期秒数

- **WHEN** 心跳处于 `up` 或 `pending` 状态，管理员调用 `GET /api/heartbeats`
- **THEN** 该条记录返回 `overdue_secs: null`
