# heartbeat-monitoring Specification

## Purpose

提供失联告警（Dead Man's Switch / Heartbeat）监控能力，允许定时脚本或节点主动上报平安，并在超过宽限窗口未上报时通过独立配置的主备渠道自动发送失联及恢复通知（默认内置通知卡片，可选自定义模板）。

## Requirements

### Requirement: 独立渠道失联告警配置与独立令牌

系统 SHALL 支持通过管理接口对失联告警进行增删改查及令牌重生成。每条配置直接持有必填非空主渠道列表 `channel_ids`、可选备用渠道列表 `fallback_channel_ids`、可选自定义模板 `template_id`（缺省或 `null` 表示内置通知卡片）、期望间隔 `interval_secs`（`1..=2592000`）与宽限秒数 `grace_secs`（`0..=86400`），不关联 `task_id`。令牌 SHALL 仅存 SHA-256 哈希，明文仅返回一次。停用→重新启用或重置令牌时 SHALL 重置为 `pending` 并刷新 `since_at`（保留 `last_ping_at`）；普通编辑保持原状态。`user_version = 4` 升级 SHALL 自动迁移存量渠道并治愈误绑模板。

#### Scenario: 创建失联告警并返回独立令牌

- **WHEN** 管理员调用 `POST /api/heartbeats` 创建配置了主渠道 `channel_ids`（省略 `template_id`）的心跳监控
- **THEN** 返回 200 及一次性明文令牌，列表接口仅暴露 `token_prefix`、`channel_ids`、`fallback_channel_ids`、`template_id: null` 与当前状态

#### Scenario: 未配置主渠道或引用不存在渠道与模板被拒

- **WHEN** `POST /api/heartbeats` 或 `PUT /api/heartbeats/:id` 传入空 `channel_ids`、不存在的渠道 ID 或不存在的 `template_id`
- **THEN** 返回 400 错误，心跳监控不被创建或修改

#### Scenario: 重新启用或重置令牌刷新起算窗口且保留历史上报时间

- **WHEN** 某处于 `down` 状态且含历史 `last_ping_at` 的心跳被停用后重新启用，或管理员调用 `POST /api/heartbeats/:id/token/regenerate`
- **THEN** 状态重置为 `pending`、`since_at` 刷新为当前时刻（不会立即重复误报失联），同时原有 `last_ping_at` 被保留；普通编辑名称/渠道/周期时状态与 `since_at` 不变

#### Scenario: 存量 v3 心跳升级自动迁移主备渠道并治愈误绑业务模板

- **WHEN** 使用 `user_version = 3` 的存量数据库启动服务，其中一条心跳关联的模板不含 `heartbeat` 占位符，另一条关联的模板含 `heartbeat` 占位符
- **THEN** 升级至 `user_version = 4` 后两条心跳均自动继承原 `(task_id, template_id)` 绑定的主备渠道；不含 `heartbeat` 的误绑模板自动置 `template_id = NULL`（内置通知），含 `heartbeat` 的专用模板保留原 `template_id`

### Requirement: 失联告警单次实况测试通知

系统 SHALL 提供受会话与 CSRF 守卫的 `POST /api/heartbeats/:id/test`，支持可选 `kind`（`"down"` 默认 | `"recovered"`；非法值返回 `400`，不存在返回 `404`）。端点 SHALL 在数据库锁外按当前心跳内置卡片或自定义模板单次实发模拟通知（主全败时按序单次测试 `fallback_channel_ids`，任一成功即停），绕过全局维护模式、不修改 `status` / `last_alert_at` 且不写入 `push_logs`，返回附带 `fallback` 与渲染后 `title` 的逐渠道回执。

#### Scenario: 一键单次测试失联通知且不污染状态与日志

- **WHEN** 管理员对某处于 `up` 状态的心跳调用 `POST /api/heartbeats/:id/test`（省略 `kind` 或传 `{"kind":"down"}`），即使全局维护模式处于激活状态
- **THEN** 网关向主渠道单次发送模拟失联通知并返回 `200` 与 `results[]`（含 `channel`、`status`、`fallback: false`、`title`、`cost_ms`），心跳仍保持 `up` 且 `push_logs` 行数不变

#### Scenario: 测试通知在主渠道全败时单次降级至备用渠道

- **WHEN** 某心跳配置主渠道 A（失败）与备用渠道 B（成功），管理员调用 `POST /api/heartbeats/:id/test`
- **THEN** 返回 `results` 同时包含 A（`status: "failed"`, `fallback: false`）与 B（`status: "ok"`, `fallback: true`），主/备渠道均只执行单次发送

### Requirement: 公开心跳上报端点

系统 SHALL 提供无需管理台会话的 `GET /hb/<token>` 与 `POST /hb/<token>` 公开端点，仅接受有效且启用的心跳令牌；非法或未知令牌 SHALL 返回 401，有效上报 SHALL 刷新 `last_ping_at` 并更新状态。

#### Scenario: 合法心跳上报刷新存活时间

- **WHEN** 外部脚本调用 `GET /hb/<token>` 或 `POST /hb/<token>`
- **THEN** 返回 200 并更新该心跳的 `last_ping_at`

#### Scenario: 伪造心跳令牌被拒

- **WHEN** 调用 `GET /hb/invalid-token`
- **THEN** 返回 401

### Requirement: 失联判定与恢复通知

单定时线程 SHALL 扫描已启用心跳；超期（`now - MAX(COALESCE(last_ping_at, created_at), since_at) > interval_secs + grace_secs`）且非 `down` 时置为 `down` 并仅发一次失联通知，再次上报恢复为 `up` 并发恢复通知。`template_id` 为 `null` 时发送内置 Markdown 卡片（按 `display_tz_offset_min` 标时区，纯文本渠道降级）；指定模板时注入完整心跳变量（含 UTC 与本地显示时区时间）。投递复用主备降级、默认同步重试、全局维护与限频入队并终态落库（`task_id = null`）。

#### Scenario: 默认免配模板发送内置失联与恢复卡片

- **WHEN** 未指定 `template_id` 且站点 `display_tz_offset_min = 480` 的心跳监控先后触发失联与恢复事件
- **THEN** 失联标题为 `🔴【失联告警】{name} 超时未上报` 且正文含监控对象、周期+宽限、已超期时长、上次心跳（未上报为 `从未上报`）与带 `(UTC+8)` 标注的检测时间；恢复标题为 `🟢【恢复通知】{name} 已恢复上报` 且正文含监控对象、带 `(UTC+8)` 标注的恢复时间与失联持续时长

#### Scenario: 超时未上报仅触发一次失联告警

- **WHEN** 某心跳超过 `interval_secs + grace_secs` 未收到上报且连续经历两次扫描
- **THEN** 第一次扫描置状态为 `down` 并发送 `down` 通知，第二次扫描不重复发送

#### Scenario: 失联后重新上报触发恢复通知

- **WHEN** 处于 `down` 状态的心跳再次收到 `GET /hb/<token>` 或 `POST /hb/<token>`
- **THEN** 状态切回 `up` 并发送 `recovered` 恢复通知

#### Scenario: 失联与恢复通知携带与内置模板对齐的触发时间变量 at

- **WHEN** 心跳显式指定自定义 `template_id`（含 `{{ at }}`、`{{ at_local }}` 或其他心跳变量占位符）并先后触发失联告警与恢复通知
- **THEN** 两次出站渲染文本中的 `{{ at }}` 仍为对应事件 UTC `YYYY-MM-DD HH:MM:SS`，并同时提供 `at_local`、`last_ping_at_local`、`tz_label`、`heartbeat`、`status`、`event`、`interval_secs`、`grace_secs`、`overdue_secs`、`downtime_secs` 与 `last_ping_at`

#### Scenario: 主渠道全部失败时降级至心跳备用渠道

- **WHEN** 心跳配置了主渠道 A 与备用渠道 B，触发失联通知时主渠道 A 耗尽默认同步重试仍失败
- **THEN** 系统自动按序向备用渠道 B 投递并写入 `task_id: null`、`is_fallback: true` 的推送日志

### Requirement: 失联告警列表返回服务端超期秒数

`GET /api/heartbeats` SHALL 在记录 `status = "down"` 时返回基于服务端当前 UTC 计算的非负整数 `overdue_secs`（超出 `MAX(COALESCE(last_ping_at, created_at), since_at) + interval_secs + grace_secs` 的秒数），在 `up` 或 `pending` 状态时返回 `null`。

#### Scenario: 失联状态返回服务端超期秒数

- **WHEN** 某心跳处于 `down` 状态且已超过 `interval_secs + grace_secs` 窗口 120 秒，管理员调用 `GET /api/heartbeats`
- **THEN** 该条记录返回非负整数 `overdue_secs`（约 `120`），无需客户端依赖本地时钟推算

#### Scenario: 正常与等待状态返回空超期秒数

- **WHEN** 心跳处于 `up` 或 `pending` 状态，管理员调用 `GET /api/heartbeats`
- **THEN** 该条记录返回 `overdue_secs: null`
