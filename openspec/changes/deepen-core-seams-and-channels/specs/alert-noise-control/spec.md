## MODIFIED Requirements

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
