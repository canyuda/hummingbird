# Spec Delta

## ADDED Requirements

### Requirement: 全局维护模式

系统 SHALL 支持在 `settings` 中配置全局维护模式 `maintenance_mode`（`off` | `drop` | `defer`，默认 `off`）与可选截止时间 `maintenance_until`（UTC）。维护期未过期时，推送请求在 `drop` 模式下返回 `status: "silenced"` 且不消耗去重冷却，在 `defer` 模式下入队 `kind = 'deferred'`（原因标记 `maintenance deferred`）并返回 `status: "deferred"`；手动切回 `off` SHALL 立即把维护延后条目推进为到期并唤醒定时线程。渠道/任务测试与日志重发不受维护模式阻断。

#### Scenario: 维护模式 drop 不消耗去重冷却

- **WHEN** 维护模式为 `drop` 且任务开启 `cooldown_secs = 60`，先推送一次被返回 `silenced`，再关闭维护模式后立刻用同一 `dedup_key` 推送
- **THEN** 关闭维护后的首次推送正常投递并返回 `status: "ok"`

#### Scenario: 维护模式 defer 在关闭时立即唤醒重投

- **WHEN** 维护模式为 `defer` 期间收到一条推送进入队列，随后将 `maintenance_mode` 改为 `off`
- **THEN** 该延后条目被立即置为到期并由单定时线程唤醒投递

#### Scenario: 非法维护模式参数被拒

- **WHEN** `PUT /api/settings` 传入未知 `maintenance_mode` 或非法 `maintenance_until` 时间格式
- **THEN** 返回 400 且整批设置原子回滚
