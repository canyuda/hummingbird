# Proposal

## Why

在现行数据模型中，`Task` 自身不保存渠道，渠道只存在于 `task_bindings(task_id, template_id)`，迫使 `Heartbeat`（失联告警）强行关联某个业务任务的 `(task_id, template_id)`。实测 `hummingbird.db` 中失联告警 `test`（`id=2`）关联了 `树莓派4B状态上报` 与业务报表模板 `树莓派服务状态`；超时触发时网关只注入心跳事件字段，没有任何业务指标，导致模板变量全部回落到空字符串 `""`——叠加 `minijinja 2` 按类型序比较（`"" > 0` 为真），飞书收到 `【】服务状态 · 个异常` 与空表头、`⚠️ 请关注异常服务`。从领域语义看，**失联告警**（网关主动判定超时/恢复）与**业务任务**（外部脚本上报指标载荷）是两个平级的触发源，不应强迫用户为心跳创建或复用业务报表模板。

## What Changes

- **失联告警直选主/备渠道，彻底解耦业务 Task**：`heartbeats` 移除 `task_id`，直接持有必填主渠道 `channel_ids`（至少 1 个）与可选备用渠道 `fallback_channel_ids`。投递复用统一发送接缝（主渠道并行 + 默认同步重试 `RetryPolicy::default()` + 主全败按序备渠道降级 + 全局维护模式 `drop`/`defer` + 渠道限频入队 `retry_queue` + 终态写 `push_logs`）。
- **超时起算基准 `since_at`（重开与重置令牌防误报）**：`heartbeats` 新增 `since_at` 列（默认 `datetime('now')`，v3 迁移取 `created_at`）。新建按 `created_at` 起算；「停用 → 重新启用」与「重置令牌」时将 `status` 重置为 `pending` 并刷新 `since_at = now`（保留历史 `last_ping_at` 不抹除），超期判定与 `overdue_secs` 统一基于 `MAX(COALESCE(last_ping_at, created_at), since_at)`；普通编辑名称/渠道/周期/模板保持当前状态不重复发告警。
- **全站显示时区 `display_tz_offset_min`（默认 `+480` 即 `UTC+8`）**：站点设置新增 `display_tz_offset_min`（`-720..=840` 分钟，默认 `"480"`，不暴露于公开 `GET /api/site`，随导入导出同步），底层 SQLite 存储仍保持纯 UTC。统一作用于：① 失联/恢复内置卡片与渠道测试消息时间（如 `2026-12-29 17:52:43 (UTC+8)`）；② Web 管理台 4 套主题的日志、心跳最近上报与队列下次执行时间列；③ 自定义心跳模板保留 UTC 的 `at`/`last_ping_at` 兼容既有契约，同时新增 `at_local`、`last_ping_at_local`、`tz_label`（共 12 个变量）。
- **失联告警一键测试通知 `POST /api/heartbeats/:id/test`**：支持可选 `kind: "down" | "recovered"`（默认 `"down"`），锁外单次实发模拟通知（主全败按序单次测备用渠道），绕过全局维护模式、不改心跳真实状态、不写 `push_logs`；管理台 4 套主题新增一键「测试」按钮并 Toast 回执。
- **默认内置失联/恢复通知卡片（自定义模板改为可选）**：`template_id` 改为可空，默认 `null` 表示使用系统内置 Markdown 通知卡片（不支持 Markdown 的渠道自动优雅降级纯文本）：
  - 失联（`down`）：标题 `🔴【失联告警】{name} 超时未上报`，正文含监控对象、期望周期+宽限、当前已超期时长、上次心跳（从未上报显示 `从未上报`）、检测时间（按 `display_tz_offset_min` 格式化并标注时区）；
  - 恢复（`recovered`）：标题 `🟢【恢复通知】{name} 已恢复上报`，正文含监控对象、恢复时间（按 `display_tz_offset_min` 格式化并标注时区）、失联持续时长；
  - 显式指定 `template_id` 时渲染自定义模板，并注入完整心跳变量（`heartbeat`、`status`、`event`、`interval_secs`、`grace_secs`、`overdue_secs`、`downtime_secs`、`last_ping_at`[无则 `"从未上报"`]、`at`、`last_ping_at_local`[无则 `"从未上报"`]、`at_local`、`tz_label`）。
- **SQLite Schema v4 平滑迁移（`PRAGMA user_version = 4`）**：幂等重建 `heartbeats`（去 `task_id`、`template_id` 可空、增 `channel_ids_json` / `fallback_channel_ids_json` / `since_at`）与 `retry_queue`（`task_id` 改为可空以承载无任务归属的心跳延迟/维护延后条目，增 `format` 列保留内置 Markdown/自定义格式）。存量 v3 心跳自动从原 `(task_id, template_id)` 绑定提取主备渠道，仅当旧模板标题或正文含 `heartbeat` 占位符时保留 `template_id`，否则自动置 `NULL`（内置通知），自动治愈误绑业务模板的存量心跳。
- **引用完整性与导入导出对齐**：`DELETE /api/channels/:id` 扩展校验 `heartbeats` 主备渠道引用并返回 `409`；`PUT /api/tasks/:id` 与 `DELETE /api/tasks/:id` 移除对 `heartbeats` 的 `409` 耦合限制；`DELETE /api/templates/:id` 仍保护被自定义 `template_id` 引用的模板。`GET /api/settings/export` 导出 `channel_names`、`fallback_channel_names` 与可选 `template_name`（及 `settings.display_tz_offset_min`）；`POST /api/settings/import` 同时兼容导入新版与旧版 `{task_name, template_name}` 快照。
- **四主题 Web 管理台同步更新**：`HeartbeatForm.vue` 改为选择主/备渠道与「通知方式：系统内置失联/恢复卡片（推荐） | 自定义模板」；`SettingsPanel.vue` 新增全局显示时区选择；`Studio`/`Hardware`/`Editorial`/`Matrix` 四套外壳的失联告警列表展示主备渠道、通知方式与一键「测试」按钮，队列与日志视图对 `task_id = null` 展示 `失联告警` 标签并按 `display_tz_offset_min` 格式化时间；同步重新构建入库 `web/dist`。
- **BREAKING（管理 API）**：`POST /api/heartbeats` 与 `PUT /api/heartbeats/:id` 请求体由必填 `task_id` + `template_id` 改为必填非空 `channel_ids` + 可选 `fallback_channel_ids` + 可选 `template_id`（`null` 表示内置通知）；公开上报端点 `GET/POST /hb/<token>` 100% 不变。

## Capabilities

### New Capabilities

（无）

### Modified Capabilities

- `heartbeat-monitoring`: 心跳改为独立持有主/备渠道与可选自定义模板（默认内置失联/恢复卡片），升级 v4 迁移自动提取渠道并治愈误绑业务模板，新增 `since_at` 窗口重置、显示时区变量与 `POST /api/heartbeats/:id/test` 单次测试通知。
- `admin-security-hardening`: `PUT /api/settings` 与配置导入新增 `display_tz_offset_min`（`-720..=840`）整数分钟时区偏移原子校验。
- `task-management`: 移除 `PUT /api/tasks/:id` 与 `DELETE /api/tasks/:id` 对 `heartbeats` 引用的 `409` 耦合限制。
- `channel-delivery`: `DELETE /api/channels/:id` 扩展校验 `heartbeats` 主备渠道引用并返回 `409`。
- `gateway-observability-ops`: 配置导出导入中的心跳项切换为 `channel_names` / `fallback_channel_names` / 可空 `template_name`（及 `settings.display_tz_offset_min`），导入兼容旧版 `{task_name, template_name}` 快照。

## Impact

- **后端代码**：`crates/server/src/lib.rs`、`crates/server/src/db.rs`、`crates/server/src/heartbeat.rs`、`crates/server/src/push.rs`、`crates/server/src/queue.rs`、`crates/server/src/push_log.rs`、`crates/server/src/task.rs`、`crates/server/src/api_admin.rs`。
- **前端代码与内嵌产物**：`web/src/components/forms/HeartbeatForm.vue`、`web/src/components/forms/SettingsPanel.vue`、`web/src/components/forms/LogDetailPanel.vue`、`web/src/shared/`（`consoleActions.js` 与时区格式化工具）、`web/src/shells/{Studio,Hardware,Editorial,Matrix}Shell.vue`、`web/dist`。
- **测试与文档**：`crates/server/tests/http_e2e.rs`、`tests/e2e.sh`、`docs/自研消息网关设计文档.md`、`README.md`、`README.en.md`。
- **依赖与资源预算**：零新增 Cargo / npm 依赖，不增加后台线程，常态空闲 RSS 与 release 二进制体积无显著变化。
