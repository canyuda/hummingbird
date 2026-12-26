# alert-noise-control Specification

## Purpose

提供任务级告警去重冷却与静默时段控制能力，防止故障风暴期间重复轰炸并在非工作时段按策略丢弃或推迟低优先级通知，提升 7×24 自托管告警的信噪比。

## Requirements

### Requirement: 任务级告警去重冷却

任务 SHALL 支持策略配置 `cooldown_secs`（整数 `0..=86400`，`0` 表示关闭），调用方推送时可传可选 `dedup_key`（未传时按任务、模板与渲染内容生成键）。在冷却窗口内命中相同键且前次未丢弃时，系统 SHALL 跳过出站发送并返回 `status: "deduped"`。

#### Scenario: 冷却窗口内重复告警被抑制

- **WHEN** 任务配置 `cooldown_secs = 60`，连续两次推送相同 `dedup_key`
- **THEN** 第一次正常投递并记录日志，第二次返回 `status: "deduped"` 且不触发出站发送

#### Scenario: 不同去重键互不影响

- **WHEN** 任务配置 `cooldown_secs = 60`，先后推送 `dedup_key = "disk"` 与 `dedup_key = "cpu"`
- **THEN** 两条告警均正常投递

### Requirement: 任务级静默时段

任务 SHALL 支持可选静默时段 `quiet_hours`（含起止 `HH:MM`、整数时区偏移 `tz_offset_min` 与动作 `drop` | `defer`），支持跨午夜窗口（如 `23:00` 至 `07:00`）。命中静默窗口时，`drop` SHALL 跳过发送并返回 `status: "silenced"`；`defer` SHALL 写入 `retry_queue`（`kind = 'deferred'`，`next_retry_at` 设为窗口结束时刻）并返回 `status: "deferred"`。

#### Scenario: 跨午夜静默时段 drop 动作

- **WHEN** 任务配置静默时段 `23:00`–`07:00`（`+08:00`，`action = "drop"`），在当地 `02:00` 发起推送
- **THEN** 返回 `status: "silenced"`，不发起出站发送也不入队

#### Scenario: 静默时段 defer 动作推迟到结束时刻

- **WHEN** 任务配置静默时段 `23:00`–`07:00`（`+08:00`，`action = "defer"`），在当地 `02:00` 发起推送
- **THEN** 返回 `status: "deferred"`，消息以 `kind = 'deferred'` 写入队列，`next_retry_at` 对齐至当日 `07:00` 对应的 UTC 时刻

#### Scenario: 非法静默配置被拒

- **WHEN** 创建或更新任务时传入非法时间格式、`cooldown_secs < 0` 或未知 `action`
- **THEN** 返回 400 且不修改既有任务数据

### Requirement: 全局维护模式

系统 SHALL 支持在 `settings` 中配置 `maintenance_mode`（`off` | `drop` | `defer`，默认 `off`）与可选 `maintenance_until`（UTC），由统一抑制门协同维护窗口、去重冷却与静默时段。维护未过期时，`drop` 返回 `silenced` 且不烧去重冷却，`defer` 入队 `kind = 'deferred'`（标记 `maintenance deferred`）并返回 `deferred`；期间 drain 暂停投递既有队列条目且不误删，维护到期后自动恢复。切回 `off` SHALL 立即放行维护延后条目并唤醒定时线程。`GET /api/settings` SHALL 在顶层返回服务端计算的 `maintenance_active` 布尔字段；测试与重发不受阻断。

#### Scenario: 维护模式 drop 不消耗去重冷却

- **WHEN** 维护模式为 `drop` 且任务开启 `cooldown_secs = 60`，先推送一次被返回 `silenced`，再关闭维护模式后立刻用同一 `dedup_key` 推送
- **THEN** 关闭维护后的首次推送正常投递并返回 `status: "ok"`

#### Scenario: 维护模式 defer 在关闭时立即唤醒重投

- **WHEN** 维护模式为 `defer` 期间收到一条推送进入队列，随后将 `maintenance_mode` 改为 `off`
- **THEN** 该延后条目被立即置为到期并由单定时线程唤醒投递

#### Scenario: 非法维护模式参数被拒

- **WHEN** `PUT /api/settings` 传入未知 `maintenance_mode` 或非法 `maintenance_until` 时间格式
- **THEN** 返回 400 且整批设置原子回滚

#### Scenario: 服务端统一输出维护模式激活状态

- **WHEN** `maintenance_mode` 为 `drop` 或 `defer` 且 `maintenance_until` 为空或晚于服务端当前 UTC 时间，管理员调用 `GET /api/settings`
- **THEN** 响应顶层含 `"maintenance_active": true`；当 `maintenance_mode` 为 `off` 或 `maintenance_until` 早于等于服务端当前 UTC 时间时，顶层含 `"maintenance_active": false`

#### Scenario: 维护模式 drop 期间不误删既有队列条目

- **WHEN** 队列中存在待投递条目且管理员将 `maintenance_mode` 切换为 `drop` 并触发 drain
- **THEN** 既有队列条目仍保留在队列中且未产生失败日志，维护关闭后可继续正常投递
