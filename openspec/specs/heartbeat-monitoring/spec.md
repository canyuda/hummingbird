# heartbeat-monitoring Specification

## Purpose

提供失联告警（Dead Man's Switch / Heartbeat）监控能力，允许定时脚本或节点主动上报平安并在超过宽限窗口未上报时自动通过既有任务与模板发送失联及恢复通知。

## Requirements

### Requirement: 失联告警配置与独立令牌

系统 SHALL 支持通过管理接口对失联告警进行增删改查及令牌重生成，每条配置关联一个已有的任务与模板（须为该任务已绑定的模板）、期望间隔 `interval_secs` 与宽限秒数 `grace_secs`；令牌 SHALL 仅在库内保存 SHA-256 哈希，明文仅在创建或重生成响应中返回一次。

#### Scenario: 创建失联告警并返回独立令牌

- **WHEN** 管理员调用 `POST /api/heartbeats` 创建关联已绑定任务/模板的心跳监控
- **THEN** 响应返回一次性明文令牌，列表接口仅暴露 `token_prefix` 与当前状态

#### Scenario: 引用未绑定模板被拒

- **WHEN** `POST /api/heartbeats` 指定的 `template_id` 未绑定于对应 `task_id`
- **THEN** 返回 400 或 403 错误，心跳监控不被创建

### Requirement: 公开心跳上报端点

系统 SHALL 提供无需管理台会话的 `GET /hb/<token>` 与 `POST /hb/<token>` 公开端点，仅接受有效且启用的心跳令牌；非法或未知令牌 SHALL 返回 401，有效上报 SHALL 刷新 `last_ping_at` 并更新状态。

#### Scenario: 合法心跳上报刷新存活时间

- **WHEN** 外部脚本调用 `GET /hb/<token>` 或 `POST /hb/<token>`
- **THEN** 返回 200 并更新该心跳的 `last_ping_at`

#### Scenario: 伪造心跳令牌被拒

- **WHEN** 调用 `GET /hb/invalid-token`
- **THEN** 返回 401

### Requirement: 失联判定与恢复通知

单定时线程 SHALL 定期扫描已启用心跳；当 `now - last_ping_at > interval_secs + grace_secs` 且状态非 `down` 时，将其置为 `down` 并复用绑定任务/模板投递含 `status = "down"`、`event = "heartbeat_down"`、`heartbeat`、`last_ping_at` 与触发 UTC 时间 `at`（格式 `YYYY-MM-DD HH:MM:SS`）的告警；当处于 `down` 状态的心跳再次收到上报时，将其恢复为 `up` 并投递含 `status = "recovered"`、`event = "heartbeat_recovered"`、`heartbeat`、`last_ping_at` 与恢复 UTC 时间 `at`（格式 `YYYY-MM-DD HH:MM:SS`）的恢复通知，确保内置失联告警模板预设中的 `{{ at }}` 占位符正常渲染。

#### Scenario: 超时未上报仅触发一次失联告警

- **WHEN** 某心跳超过 `interval_secs + grace_secs` 未收到上报且连续经历两次扫描
- **THEN** 第一次扫描置状态为 `down` 并发送 `status = "down"` 告警，第二次扫描不重复发送

#### Scenario: 失联后重新上报触发恢复通知

- **WHEN** 处于 `down` 状态的心跳再次收到 `GET /hb/<token>`
- **THEN** 状态切回 `up` 并发送 `status = "recovered"` 恢复通知

#### Scenario: 失联与恢复通知携带与内置模板对齐的触发时间变量 at

- **WHEN** 心跳绑定包含 `{{ at }}` 占位符的模板并先后触发失联告警与恢复通知
- **THEN** 两次出站渲染文本中的 `{{ at }}` 均被替换为对应事件的 UTC `YYYY-MM-DD HH:MM:SS` 时间字符串而非空值

### Requirement: 失联告警列表返回服务端超期秒数

`GET /api/heartbeats` SHALL 在记录 `status = "down"` 时返回基于服务端当前 UTC 计算的非负整数 `overdue_secs`（超出 `COALESCE(last_ping_at, created_at) + interval_secs + grace_secs` 的秒数），在 `up` 或 `pending` 状态时返回 `null`。

#### Scenario: 失联状态返回服务端超期秒数

- **WHEN** 某心跳处于 `down` 状态且已超过 `interval_secs + grace_secs` 窗口 120 秒，管理员调用 `GET /api/heartbeats`
- **THEN** 该条记录返回非负整数 `overdue_secs`（约 `120`），无需客户端依赖本地时钟推算

#### Scenario: 正常与等待状态返回空超期秒数

- **WHEN** 心跳处于 `up` 或 `pending` 状态，管理员调用 `GET /api/heartbeats`
- **THEN** 该条记录返回 `overdue_secs: null`
