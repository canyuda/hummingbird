# Proposal

## Why

`v0.2.0` 上线后，代码排查暴露了企微应用鉴权参数拼写错误、多应用 token 串用、删除被心跳引用模板触发外键 panic、热备份整库读入堆内存、`overview` 未命中复合索引、`Lockout` 未清理及非法 JSON/超限请求体静默吞错等真实隐患；同时监控直连、模板草稿预览、日志检索、全局维护窗、会话管理、并发护栏与配置迁移仍有明显体验与运维缺口。本变更在零新增依赖、零表结构迁移的前提下，一次性完成全部 16 项加固与打磨，发布 `v0.3.0`。

## What Changes

- **BUG 修复与内存/性能加固（第一类 6 项）**
  - 修复 `wecom_app` 的 `corpsecret` 参数拼写并将 `access_token` 缓存键改为 `(corpid, sha256(secret))`；修复 `dingtalk_bot` 加签 URL 的 `?`/`&` 自适应拼接。
  - `DELETE /api/templates/:id` 同步校验 `heartbeats` 引用（409），`PUT /api/tasks/:id` 禁止解绑仍被心跳引用的模板（409）；`DELETE /api/channels/:id` 被主/备渠道引用时返回 409；`PUT /api/channels/:id` 补齐 404/空名 400、忽略改 `type`（前端编辑态禁用下拉框）。
  - `GET /api/settings/backup` 改为 `File` 流式响应（O(1) 堆内存），流结束自动删除临时文件。
  - `push_log::overview` 补齐 `user_id = 1` 条件命中 `(user_id, created_at DESC)` 索引。
  - `Lockout::prune_expired()` 接入单定时线程每小时清扫；新增 `HB_TRUST_PROXY=1` 可选信任 `X-Real-IP` / `X-Forwarded-For`。
  - **BREAKING**（仅异常请求体）：请求体超过 2 MB 返回 `413`，`/api/*` 非空非法 JSON 返回 `400`（空体与 `/hb/*` 豁免）。
- **高性价比体验补齐（第二类 5 项）**
  - `POST /api/push?template=&dedup_key=` 支持 query 优先于 body，并新增对称端点 `POST /push/<token>?template=&dedup_key=` 直传原始 JSON。
  - 新增免保存草稿预览 `POST /api/templates/preview`，前端接入渲染预览弹窗及 Alertmanager / Grafana / Heartbeat 3 套示例预设。
  - 日志列表 `GET /api/messages` 新增 `q` 搜索（匹配 `title`/`content_brief`/`error`），前端补齐分页器及任务/渠道/关键字筛选。
  - `GET /api/overview` 增加 `heartbeats_total` / `heartbeats_down`，概览页展示失联告警汇总卡片。
  - 通用 `webhook` 支持自定义 `headers`（敏感头名自动脱敏/对称还原）与可选 `secret`（下发 `X-Hummingbird-Signature: sha256=<hex>`）。
- **进阶运维与渠道增强（第三类 5 项）**
  - 全局维护模式（`settings` 存 `maintenance_mode: off|drop|defer` + 可选 `maintenance_until`）：`drop` 不消耗去重冷却，手动切回 `off` 即刻唤醒重投维护期延后条目；顶部展示全局横幅。
  - 活跃会话管理（复用现有 `sessions` 表与 `rowid`，无长连接）：新增 `GET /api/auth/sessions`、`DELETE /api/auth/sessions/:id`（禁踢当前会话 400）与 `DELETE /api/auth/sessions/others`。
  - 并发护栏：`HB_MAX_CONCURRENCY`（默认 64），超限在 accept 层直接返回 `503` 不派生线程。
  - 渠道可选高级参数：Bark（`group`/`sound`/`level`/`icon`/`url`）、ntfy（`token` 脱敏还原/`priority`/`tags`）、Telegram（`message_thread_id`/`disable_notification`）、SMTP Markdown 简洁 HTML `multipart/alternative`。
  - 配置 JSON 导出/导入：`GET /api/settings/export`（默认脱敏，`?include_secrets=1` 可选）与单事务原子 `POST /api/settings/import`（默认 `mode="skip"`，返回新建任务/心跳的一次性 token）。

## Non-goals

- 不引入任何新 Cargo 依赖、async 运行时、ORM 或前端路由/状态库。
- 不变更 SQLite 表结构（`PRAGMA user_version` 维持 `2`）。
- 不引入 WebSocket / SSE 长连接或多用户权限体系。

## Capabilities

### New Capabilities

无（全部改动自然归入现有 8 个能力规格）。

### Modified Capabilities

- `channel-delivery`: 企微/钉钉修复、Webhook 自定义头与签名、高级渠道参数与 SMTP HTML、渠道更新校验及删除 409 保护。
- `channel-security`: 扩展脱敏/还原规则覆盖 `ntfy.token`、`webhook.secret` 与敏感 `webhook.headers`。
- `task-management`: 模板删除/解绑校验心跳引用（409），以及 `POST /api/push` query 优先和 `POST /push/<token>` 直连。
- `alert-noise-control`: 新增全局维护模式（`off`/`drop`/`defer` + 可选截止时间）。
- `template-rendering`: 新增免保存草稿预览 `POST /api/templates/preview`。
- `push-logging`: `GET /api/messages` 增加 `q` 搜索，`overview` 走 `user_id = 1` 索引并返回心跳统计。
- `gateway-observability-ops`: 热备份改为流式响应，新增配置 JSON 导出与原子导入。
- `admin-security-hardening`: 请求体 413/400 校验、防爆破清扫与 `HB_TRUST_PROXY`、活跃会话管理与并发上限 503 护栏。

## Impact

- 后端：`http.rs`、`lib.rs`、`config.rs`、`auth.rs`、`api_auth.rs`、`api_admin.rs`、`channels.rs`、`push.rs`、`push_log.rs`、`task.rs`、`tmpl.rs`、`tests/http_e2e.rs`。
- 前端：`App.vue`、`OverviewTab.vue`、`ChannelsTab.vue`、`TemplatesTab.vue`、`LogsTab.vue`、`SettingsTab.vue` 及重编 `web/dist`。
- 文档：`docs/自研消息网关设计文档.md`（v0.13）、`README.md`、`README.en.md`、`crates/server/Cargo.toml`（`0.3.0`）。
- 资源预算：零新依赖、零迁移，预期 release 二进制维持 `~4.2 MB`（`< 20 MB`），常态空闲 RSS `< 16 MB`。
