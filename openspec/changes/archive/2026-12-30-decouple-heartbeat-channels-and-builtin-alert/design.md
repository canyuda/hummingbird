# Design

## Context

动机见 [proposal.md](./proposal.md)「Why」。与技术方案相关的现状与约束：

- **表结构现状**（`crates/server/src/db.rs`，`PRAGMA user_version = 3`）：
  - `heartbeats` 强依赖 `task_id NOT NULL REFERENCES tasks(id) ON DELETE CASCADE` 与 `template_id NOT NULL REFERENCES templates(id)`，且没有任何其他表外键引用 `heartbeats`，因此在 `IMMEDIATE` 写事务内重建 `heartbeats` 不会引发外键级联风险。
  - `push_logs.task_id` 与 `push_logs.template_id` **已是可空列**，无需改表即可写入失联告警终态日志（`task_id = NULL`）。
  - `retry_queue.task_id` 当前为 `NOT NULL REFERENCES tasks(id) ON DELETE CASCADE`，且无 `format` 列；`queue.rs` 的 `next_due_wait` 与 `drain` 使用 `JOIN tasks t ON t.id = q.task_id`，会导致无任务归属的心跳延迟/限频条目无法入队或被过滤。
- **投递链路现状**：`push.rs` 的 `do_push` 内联了主渠道并行投递、限频入队、异步重试入队、主备降级与 `BatchRecorder` 终态日志；`heartbeat.rs` 的 `ping` 与 `scan_overdue` 经 `push::trigger_internal_push(state, task_id, template_id, ...)` 借道业务任务投递。
- **前端现状**：`HeartbeatForm.vue` 接收 `:tasks` 并在选定任务后下拉其绑定模板；`Studio`/`Hardware`/`Editorial`/`Matrix` 四套外壳的失联告警列表均显示 `h.task_name / h.template_name`，队列与日志列表对空 `task` 回退为 `#-`。
- **约束**：零新增 Cargo / npm 依赖、不新增后台线程、保持同步栈与单连接 SQLite；`GET/POST /hb/<token>` 对外契约保持不变；`web/dist` 重建后入库。

## Goals / Non-Goals

**Goals:**

- 用户创建失联告警只需一步：名称 + 周期/宽限 + 主/备渠道，默认直接发送清晰的内置失联/恢复卡片。
- `user_version = 3 → 4` 升级零手工干预，自动从原 `(task_id, template_id)` 绑定继承主备渠道，并治愈误绑业务报表模板的存量心跳。
- 任务推送与心跳投递共用一套渠道组投递逻辑，完整保留并行、重试、主备降级、维护模式 `drop`/`defer`、限频入队与 `push_logs` 终态记录，不伪造内部 `Task`。

**Non-Goals:**

- 不改动公开上报端点 `GET/POST /hb/<token>` 的路径、鉴权或响应体。
- 不在本变更内为心跳引入独立静默时段（`quiet_hours`）或去重冷却（`dedup`）配置 UI：心跳状态机本身保证了每次失联仅告警一次，且全局维护模式仍对心跳生效。
- 不在本变更内修改 `tmpl::extract_defaults` 对空字符串 `""` 的处理（业务模板空默认值防呆留作独立议题，已在 `/grill-me` 确认另起小变更）。

## Decisions

### D1：Schema v4（`PRAGMA user_version = 4`）与存量心跳自动治愈

新建与迁移共用两份 v4 表 DDL：

- **`heartbeats`（重建，移除 `task_id`，`template_id` 可空，新增 `since_at`）**：
  `(id, user_id, name, enabled, token_hash, token_prefix, template_id NULL REFERENCES templates(id), channel_ids_json NOT NULL DEFAULT '[]', fallback_channel_ids_json NOT NULL DEFAULT '[]', interval_secs, grace_secs, status, since_at TEXT NOT NULL DEFAULT (datetime('now')), last_ping_at, last_alert_at, created_at, updated_at)`，保留 `UNIQUE (user_id, name)` 与 `idx_heartbeats_enabled_status`。
- **`retry_queue`（重建，`task_id` 改为可空，新增 `format` 列）**：
  `task_id INTEGER REFERENCES tasks(id) ON DELETE CASCADE`（允许 `NULL`），新增 `format TEXT NOT NULL DEFAULT 'text'`，保留 `idx_retry_queue_due`。新增 `format` 列是为了在内置心跳 Markdown 消息因全局维护或渠道限频进入延迟队列后，`drain` 仍能按 `Markdown` 还原发送（无 `template_id` 可查）。
- **v3 → v4 数据迁移（`migrate_v4`）**：
  1. 在 `IMMEDIATE` 事务内创建 `heartbeats_new`，通过 `LEFT JOIN task_bindings tb ON tb.task_id = h.task_id AND tb.template_id = h.template_id` 与 `LEFT JOIN templates tp ON tp.id = h.template_id` 迁移存量行：
     - `channel_ids_json = COALESCE(tb.channel_ids_json, '[]')`
     - `fallback_channel_ids_json = COALESCE(tb.fallback_channel_ids_json, '[]')`
     - `template_id = CASE WHEN tp.title_tpl LIKE '%heartbeat%' OR tp.body_tpl LIKE '%heartbeat%' THEN h.template_id ELSE NULL END`
     - `since_at = h.created_at`
     删除旧表并重命名为 `heartbeats`，重建索引。
  2. 在同事务内创建 `retry_queue_new`（`task_id` 可空 + `format TEXT NOT NULL DEFAULT 'text'`），拷贝既有队列行（`format` 取 `COALESCE(tp.format, 'text')`），删除旧表并重命名为 `retry_queue`，重建索引。
  3. **超时起算基准与防误报重置**：超期扫描与 `overdue_secs` 统一基于 `MAX(COALESCE(last_ping_at, created_at), since_at)`。当 `enabled` 从 `false` 切到 `true` 或执行 `regenerate_token` 时，原子重置 `status = 'pending'`、`since_at = datetime('now')`（保留历史 `last_ping_at` 不抹除）；普通编辑名称/渠道/周期/模板保持原 `status` 与 `since_at`。
  3. 幂等性：通过 `has_column(tx, "heartbeats", "task_id")` 与 `has_column(tx, "retry_queue", "format")` 判断是否需要重建，兼容中断或半迁移库。
  4. **锁外外键约束注意**：由于无任何表外键引用 `heartbeats` 或 `retry_queue`，重建这两张表无需在事务外关闭 `PRAGMA foreign_keys`。
- **关联模块可空适配**：
  - `queue.rs`：`enqueue_retry` / `enqueue_deferred` / `enqueue_maintenance_deferred` 接收 `task_id: Option<i64>`、`template_id: Option<i64>`，写入 `msg.format.as_str()`；`next_due_wait` 与 `drain` 改为 `LEFT JOIN tasks t ON t.id = q.task_id` 且过滤条件改为 `(q.task_id IS NULL OR t.enabled = 1)`；`drain` 直接使用 `q.format` 构造 `OutMessage`。
  - `push_log.rs`：`LogEntry` 改为 `task_id: Option<i64>`、`template_id: Option<i64>`；`load_replay_source` 在 `p.task_id IS NULL AND p.template_id IS NULL` 时默认 `MessageFormat::Markdown`，确保重发内置心跳日志仍保留 Markdown 格式。

备选方案：保留隐藏的“系统内置心跳 Task”行 → 会在任务列表、概览统计、导出 JSON 中污染用户任务概念，否决。

### D2：抽取共享渠道组投递助手，避免逻辑双份维护

在 `push.rs`（或 `delivery.rs`）抽取 `deliver_to_channel_group` 函数，统一承接：

```text
deliver_to_channel_group(
    state,
    owner_task_id: Option<i64>,
    template_id: Option<i64>,
    channel_ids: &[i64],
    fallback_channel_ids: &[i64],
    msg: &OutMessage,
    retry: &RetryPolicy,
    msg_idx: usize,
    template_ref: &str,
    batch: &mut BatchRecorder,
) -> (Vec<Value>, bool /* any_primary_ok */, bool /* any_primary_pending */)
```

- 任务 `do_push` 经过绑定解析、模板渲染、去重冷却与维护/静默抑制判定后调用该助手。
- 心跳 `deliver_heartbeat_alert` 先执行 `tmpl::validate_size` 与全局维护窗口 `MaintenanceWindow::load` 判定（维护 `drop` 返回 silenced 不入队；维护 `defer` 按 `channel_ids` 入队 `retry_queue` 并 `scheduler.wake()`），放行后直接以 `owner_task_id = None`、`retry = &RetryPolicy::default()`（默认同步重试）调用同一助手，无需伪造 `Task`。

### D3：内置 Markdown 失联/恢复卡片、全局显示时区与增强自定义模板变量

- **全局显示时区设置 `display_tz_offset_min`**：
  - `SETTING_DEFAULTS` 新增 `("display_tz_offset_min", "480")`（默认 `UTC+8`，不加入 `PUBLIC_SITE_KEYS`），校验为 `-720..=840` 整数分钟偏移（`PUT /api/settings` 与 `POST /api/settings/import` 共用）。
  - 复用 `chrono::FixedOffset::east_opt(offset_min * 60)` 做纯算术偏移（维持 `chrono` `default-features = false` 零膨胀）。提供 `format_utc_with_offset(utc_dt, offset_min)` → `YYYY-MM-DD HH:MM:SS (UTC+8)` 与 `tz_label(offset_min)` → `UTC+8`（或 `UTC+5:30` / `UTC` / `UTC-5`），同步用于心跳内置通知卡片与 `channels_test` 测试消息。
- **时长格式化助手** `fmt_duration_zh(secs: i64) -> String`：如 `45秒`、`2分05秒`、`1小时15分`、`1天02小时`。
- **内置失联卡片（`template_id = NULL`, `status = "down"`, `MessageFormat::Markdown`）**：
  - 标题：`🔴【失联告警】{name} 超时未上报`
  - 正文：
    ```markdown
    **监控对象**：{name}
    **期望周期**：{interval_secs}s + 宽限 {grace_secs}s
    **已超期**：{fmt_duration_zh(overdue_secs)}
    **上次心跳**：{last_ping_at_local 或 "从未上报"}
    **检测时间**：{at_local} ({tz_label})
    ```
- **内置恢复卡片（`template_id = NULL`, `status = "recovered"`, `MessageFormat::Markdown`）**：
  - 标题：`🟢【恢复通知】{name} 已恢复上报`
  - 正文：
    ```markdown
    **监控对象**：{name}
    **恢复时间**：{at_local} ({tz_label})
    **失联时长**：{fmt_duration_zh(downtime_secs)}
    ```
    （`downtime_secs` 取 `MAX(0, now - COALESCE(last_alert_at, last_ping_at, created_at))`；若 `last_ping_at` 为空则失联基准回退 `last_alert_at`。）
- **自定义模板变量（`template_id = Some(id)`，共 12 个）**：
  保留既有 UTC 变量并新增 3 个本地显示时区变量（无 `""` 占位）：
  `heartbeat`（名称）、`status`（`"down"`/`"recovered"`）、`event`（`"heartbeat_down"`/`"heartbeat_recovered"`）、`interval_secs`（整数）、`grace_secs`（整数）、`overdue_secs`（失联时非负整数，恢复时 `0`）、`downtime_secs`（恢复时非负整数，失联时 `0`）、`last_ping_at`（UTC 字符串或 `"从未上报"`）、`at`（UTC `YYYY-MM-DD HH:MM:SS`）、`last_ping_at_local`（按 `display_tz_offset_min` 格式化字符串或 `"从未上报"`）、`at_local`（按 `display_tz_offset_min` 格式化的 `YYYY-MM-DD HH:MM:SS`）、`tz_label`（如 `"UTC+8"`）。
  若引用的自定义模板因意外被删而不存，记错误日志并回退内置卡片投递，保证告警不静默丢失。

### D4：引用完整性校验、单次测试端点与导入导出向后兼容

- `api_admin::channels_delete`：同时扫描 `task_bindings` 与 `heartbeats` 的 `channel_ids_json` / `fallback_channel_ids_json`；任一命中返回 `409 Conflict`。
- `api_admin::templates_delete`：保持校验 `heartbeats WHERE template_id = ?1` 返回 `409`。
- `task::update_in_tx` 与 `task::delete`：移除不再需要的 `heartbeats` 引用校验（`PUT` 不再拦解绑，`DELETE` 直接删任务与绑定）。
- `POST /api/heartbeats/:id/test`（`lib.rs` `path_id_action(path, "/api/heartbeats/")` 增加 `("POST", "test")`）：接收可选 `kind`（`"down"` 默认 | `"recovered"`，非法 `400`，不存在 `404`），在数据库锁外按当前心跳内置卡片或自定义模板执行单次发送（主全败时按序单次测备用渠道，任一成功即停），绕过全局维护模式、不修改 `status`/`last_alert_at` 且不写 `push_logs`，返回 `{ "results": [...] }`（含 `channel`、`status`、`fallback`、`title`、`via_proxy`、`cost_ms`、`error`）。
- `heartbeat::create_in_tx` / `update_in_tx`：
  - `channel_ids` 必填、去重保序且非空，所有主/备渠道 ID 必须在 `channels` 表存在，否则 `400`；
  - `template_id` 为 `Some(id)` 时必须在 `templates` 表存在，否则 `400`；`None`（或请求体显式传 `null`）表示内置通知。
  - `heartbeat::update_in_tx` 中用双层 `Option<Option<i64>>`（未传 = 不改；显式 `null` = 切回内置；数值 = 设为自定义模板），与 JSON PATCH 语义一致。
  - `enabled` 由 `false` 切为 `true` 或执行 `regenerate_token` 时，重置 `status = 'pending', since_at = datetime('now')`（保留 `last_ping_at`）。
- `heartbeat::list`：返回 `{ id, name, enabled, token_prefix, channel_ids, fallback_channel_ids, template_id, template_name, interval_secs, grace_secs, status, since_at, last_ping_at, last_alert_at, created_at, updated_at, overdue_secs }`（移除 `task_id`、`task_name`）。
- **配置导出/导入**：
  - `GET /api/settings/export` 的 `heartbeats[]` 导出 `{ name, enabled, channel_names, fallback_channel_names, template_name, interval_secs, grace_secs }`（`template_name` 为 `null` 时代表内置通知），`settings` 包含 `display_tz_offset_min`。
  - `POST /api/settings/import` 对 `heartbeats[]` 支持双格式：若含 `channel_names` 走新路径（可选 `fallback_channel_names` 与可空 `template_name`）；否则若含旧版 `task_name`，在同一事务内从该任务在 `task_bindings` 的绑定解析出主备渠道，并仅在模板含 `heartbeat` 占位符时保留 `template_id`，其余自动设为 `NULL`（内置通知）。

### D5：四主题 Web 管理台最小一致性改造

- `HeartbeatForm.vue`：props 改为 `:channels` 与 `:templates`（替代 `:tasks`）；复用 `TaskForm.vue` 的主/备渠道多选 `.hb-check` 样式；通知方式提供下拉或单选：`系统内置失联/恢复通知（默认推荐）`（提交 `template_id: null`）与现有模板列表；底部说明随模式切换（内置卡片预览要点 / 自定义模板 12 个可用变量列表）。
- `SettingsPanel.vue`：站点设置卡片新增「全局显示时区（`display_tz_offset_min`）」选择框（预设常用时区，含默认 `UTC+8 北京/上海`、`UTC`、`UTC+9`、`UTC-5` 等，随 `saveSite` 保存）。
- `web/src/shared/`：新增纯 JS `formatUtcByOffset(utcStr, offsetMin)` 时间显示助手并在 `consoleActions.js` 新增一键 `testHeartbeat(h)`（调 `POST /api/heartbeats/:id/test` 模拟 `down` 通知并 Toast 送达渠道与耗时）。
- `StudioShell.vue`、`HardwareShell.vue`、`EditorialShell.vue`、`MatrixShell.vue`：
  - `HeartbeatForm` 调用点透传 `:channels="channels" :templates="templates"`；
  - 失联告警列表列头由「任务 / 模板」改为「渠道 / 通知方式」，显示主/备渠道名（通过共享 helper 映射 `channel_ids` / `fallback_channel_ids`）+ `h.template_name || '内置通知'`，每行/详情增加一键「测试」按钮；
  - 队列与日志列表以及 `LogDetailPanel.vue` 在 `task_id == null` 时展示 `失联告警` 标签（替代 `#-` 或 `#null`），并统一使用 `formatUtcByOffset` 渲染时间列。
- 重建 `npm --prefix web run build` 更新入库产物 `web/dist`。

## Risks / Trade-offs

- **[BREAKING 管理 API]** 外部脚本若直接调用 `POST /api/heartbeats` 传 `task_id` + `template_id` 会收到 `400` → 内嵌管理台同步更新；`POST /api/settings/import` 保留旧版 `{task_name, template_name}` 兼容导入；公开上报端点 `GET/POST /hb/<token>` 无变化。
- **[迁移回滚]** v4 重建了 `heartbeats` 与 `retry_queue` 表，旧版 v0.4.0 二进制会拒绝打开 `user_version = 4` 的数据库（fail fast）→ 升级前建议通过管理台下载 SQLite 热备份（`GET /api/settings/backup`）；回滚时恢复备份库并回退二进制。
- **[恢复上报同步投递延迟]** `POST /hb/<token>` 触发恢复通知时沿用同步投递（默认 `RetryPolicy::default()`），若上游渠道慢会延长本次上报响应 → 保持与现行实现一致的确定性语义；未来若有需要可独立切换为异步入队。
- **[存量库误判边缘]** `migrate_v4` 用 `title_tpl LIKE '%heartbeat%' OR body_tpl LIKE '%heartbeat%'` 判定专用心跳模板 → 极少数使用 `{{ heartbeat }}` 的业务模板会保留关联，用户可在管理台一键切回「内置通知」；而 `树莓派服务状态` 一类不含 `heartbeat` 的误绑模板会 100% 自动治愈。

## Migration Plan

1. 部署前建议通过 `GET /api/settings/backup` 保留一份 v3 备份（当前仓库根已有 `hummingbird-backup-20261229-100043.db`）。
2. 启动新二进制后，`db::init` 自动在单一 `IMMEDIATE` 事务内执行 `migrate_v4` 并推进 `PRAGMA user_version = 4`。
3. 检查管理台「失联告警」页确认存量心跳已继承主备渠道并切换为「内置通知」。
