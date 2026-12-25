## MODIFIED Requirements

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
