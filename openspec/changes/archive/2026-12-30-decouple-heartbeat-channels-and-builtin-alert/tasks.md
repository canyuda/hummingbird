# Tasks

> 按依赖顺序分 5 组推进；零新增 Cargo / npm 依赖、不新增后台线程，前端改动同步重编入库 `web/dist`，每个任务自带验证。

## 1. 数据库 Schema v4 迁移与队列/日志可空 task_id 基础设施

- [x] 1.1 在 `crates/server/src/db.rs` 将 `CURRENT_SCHEMA_VERSION` 升至 `4`，更新 `HEARTBEATS_DDL`（移除 `task_id`，`template_id` 可空，新增 `channel_ids_json` / `fallback_channel_ids_json` / `since_at`）与 `RETRY_QUEUE_DDL`（`task_id` 可空，新增 `format TEXT NOT NULL DEFAULT 'text'`），实现幂等 `migrate_v4`（存量 v3 心跳自动从 `task_bindings` 继承主备渠道、`since_at = h.created_at`，仅当模板含 `heartbeat` 占位符时保留 `template_id`、否则置 `NULL`；`retry_queue` 重建并保留既有条目 `format`）；补齐 v3→v4 迁移单测（覆盖误绑业务模板自动治愈、专用心跳模板保留与 `since_at` 回填）
- [x] 1.2 在 `crates/server/src/push_log.rs` 将 `LogEntry` 的 `task_id` 与 `template_id` 改为 `Option<i64>`，同步更新 `insert_log_row` / `record` / `record_standalone_in_tx` 调用方；在 `load_replay_source` 对 `task_id IS NULL AND template_id IS NULL` 的内置心跳日志默认返回 `MessageFormat::Markdown`
- [x] 1.3 在 `crates/server/src/queue.rs` 将 `enqueue_retry` / `enqueue_deferred` / `enqueue_maintenance_deferred` 适配为 `task_id: Option<i64>`、`template_id: Option<i64>` 并持久化 `msg.format.as_str()`；将 `next_due_wait`、`drain` 改为 `LEFT JOIN tasks t ON t.id = q.task_id` 且过滤 `(q.task_id IS NULL OR t.enabled = 1)`，`drain` 直接使用 `q.format` 还原 `OutMessage`；补齐无 `task_id` 队列条目 `drain` 与 `format` 保留单测

## 2. 失联告警直连主备渠道、内置通知卡片与共享投递实现

- [x] 2.1 在 `crates/server/src/push.rs` 抽取共享渠道组投递助手（主渠道并行、默认同步重试、限频入队、主全败按序备渠道降级、`BatchRecorder` 落库），供任务 `do_push` 与心跳投递共用；移除仅服务旧耦合路径的 `trigger_internal_push(task_id, template_id)`（或替换为直接投递入口），确保 `owner_task_id = None` 心跳通知正确处理全局维护模式 `drop` / `defer`
- [x] 2.2 在 `crates/server/src/heartbeat.rs` 更新 `HeartbeatCreate` / `HeartbeatUpdate` / `create_in_tx` / `update_in_tx` / `regenerate_token` / `list` / `scan_overdue`：校验非空主渠道与存在的渠道/模板 ID，用 `Option<Option<i64>>` 支持清空自定义模板切回内置；`list`（`overdue_secs`）与 `scan_overdue` 统一使用 `MAX(COALESCE(last_ping_at, created_at), since_at)` 基准；`enabled: false -> true` 与 `regenerate_token` 时重置 `status = 'pending', since_at = datetime('now')`（保留历史 `last_ping_at`）；`list` 返回 `channel_ids`、`fallback_channel_ids`、`template_id`、`template_name`、`since_at` 并移除 `task_id`/`task_name`；补齐重开/重置令牌不误报且保留 `last_ping_at` 单测
- [x] 2.3 在 `crates/server/src/heartbeat.rs` 与设置工具处实现纯算术 `display_tz_offset_min` 格式化（`format_utc_with_offset` / `tz_label`，复用 `chrono::FixedOffset` 保持 `default-features = false`）、`fmt_duration_zh`、内置 Markdown 失联/恢复通知卡片（`🔴【失联告警】{name} 超时未上报` / `🟢【恢复通知】{name} 已恢复上报`，时间带时区标注、未上报展示 `从未上报`），同步用于 `channels_test` 测试消息，以及自定义模板 12 个上下文变量（保留 UTC `at`/`last_ping_at`，新增 `at_local`/`last_ping_at_local`/`tz_label`）；补齐内置卡片、自定义变量、时区格式化、主备降级与缺失模板回退单测，运行 `cargo test -p hummingbird heartbeat::` 确认通过

## 3. 管理 API 引用完整性、导入导出兼容与任务解耦

- [x] 3.1 在 `crates/server/src/task.rs` 移除 `update_in_tx` 与 `delete` 中对 `heartbeats` 引用的 `409` 拦截逻辑并更新对应单测；在 `crates/server/src/api_admin.rs` 的 `channels_delete` 扩展校验 `heartbeats` 主/备渠道引用并返回 `409`（保持 `templates_delete` 对自定义 `template_id` 的 `409` 保护）
- [x] 3.2 在 `crates/server/src/api_admin.rs` 与 `crates/server/src/lib.rs`：① 新增 `SETTING_DEFAULTS` 项 `display_tz_offset_min`（默认 `"480"`，`-720..=840` 整数校验，不入 `PUBLIC_SITE_KEYS`）；② 新增 `POST /api/heartbeats/:id/test`（`kind = "down" | "recovered"` 默认 `"down"`，锁外单次实发主/备渠道、绕过维护、不改状态且不写 `push_logs`）；③ 更新 `heartbeats_create` / `heartbeats_update` 请求体解析（必填非空 `channel_ids`、可选 `fallback_channel_ids`、可选/可空 `template_id`）；④ 更新 `settings_export` 输出 `channel_names` / `fallback_channel_names` / 可空 `template_name`（及 `settings.display_tz_offset_min`），并在 `settings_import` 同时支持新格式与旧版 `{task_name, template_name}` 快照；补齐 `channels_delete` 409、`display_tz_offset_min` 原子回滚校验、`heartbeats_test` 与新/旧快照导出导入单测

## 4. 四主题 Web 管理台表单与列表适配

- [x] 4.1 更新 `web/src/components/forms/HeartbeatForm.vue`（props 改为 `:channels` 与 `:templates`，提供主/备渠道多选与「通知方式：系统内置失联/恢复通知（推荐） | 自定义模板」，动态切换 12 个变量说明并提交 `channel_ids` / `fallback_channel_ids` / `template_id`）、`web/src/components/forms/SettingsPanel.vue`（新增 `display_tz_offset_min` 全局显示时区选择框）与 `web/src/shared/`（新增纯 JS `formatUtcByOffset` 与 `consoleActions.js` 一键 `testHeartbeat`）
- [x] 4.2 更新 `web/src/shells/{Studio,Hardware,Editorial,Matrix}Shell.vue` 与 `web/src/components/forms/LogDetailPanel.vue`：透传 `:channels`/`:templates`，将失联告警列表列改为展示主备渠道名、`template_name || '内置通知'` 与一键「测试」按钮，在队列与日志视图对 `task_id == null` 显示 `失联告警` 标签，并统一使用 `formatUtcByOffset` 渲染日志/心跳/队列时间列；运行 `npm --prefix web run build` 更新入库 `web/dist`

## 5. 端到端测试、文档同步与资源预算核验

- [x] 5.1 更新 `crates/server/tests/http_e2e.rs` 与 `tests/e2e.sh` 覆盖独立渠道心跳 CRUD（含空 `channel_ids` 400、引用渠道删 409、任务删不拦 200）、`display_tz_offset_min` 校验与回显、`POST /api/heartbeats/:id/test` 单次实发（不改状态与日志）、内置失联/恢复卡片与自定义模板投递，以及 `task_id: null` 日志展示
- [x] 5.2 同步更新 `docs/自研消息网关设计文档.md`（追加 v0.17 修订、`PRAGMA user_version = 4`、`heartbeats` / `retry_queue` 表结构与 `display_tz_offset_min`）、`README.md` 与 `README.en.md`（中英同步说明失联告警直选渠道、内置通知、一键测试与显示时区设置）
- [x] 5.3 运行 `cargo test -p hummingbird`、`cargo build --release -p hummingbird` 与 `hummingbird.exe` 体积核验，确认全部测试通过且二进制体积/RSS 符合预算
