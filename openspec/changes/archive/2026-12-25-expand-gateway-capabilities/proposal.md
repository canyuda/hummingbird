# Proposal

## Why

资源预算已按 `v0.11` 口径放宽一倍（常态空闲 RSS `< 16 MB`、release 二进制 `< 20 MB` / 实务目标 `~7 MB` 内、允许至多 1 条轻量单定时线程与轻量纯同步依赖），且 `deepen-server-modules` 已将核心后端收拢为单向无环的 `deep` `module`。现在一次性补齐 P0（单定时线程、告警降噪、队列与日志排障闭环）、P1（`minijinja` 模板引擎、失联告警、Markdown 与包括 SMTP 在内的多渠道）与 P2（安全补强、跨平台 Rust HTTP 集成测试、`/metrics` 与热备份），使蜂鸟在不引入 async 运行时或外部依赖的前提下成为完备的 7×24 自托管告警网关。

## What Changes

- **单定时线程与优雅退出（P0-1 / P2-9）**：新增 1 条轻量 `Condvar` 驱动的单定时线程（`scheduler.rs`），替代仅靠请求触发的被动机制，准时驱动异步重试队列、延迟投递队列、心跳失联扫描、过期日志与过期会话清理及内存去重表清扫；捕获 `SIGINT`/`SIGTERM` 等待在途 `Delivery` 与定时线程收口后优雅退出。
- **告警降噪三件套（P0-2）**：
  - `Task` 级内存去重冷却（`cooldown_secs` + 可选 `dedup_key`），窗口内重复告警返回 `status: "deduped"`；
  - `Task` 级静默时段（`quiet_hours`，整数时区偏移），支持 `drop`（`status: "silenced"`）或 `defer`（复用 `retry_queue` 新增 `kind = 'deferred'`，24h 过期兜底，静默结束准时投递）；
  - `Binding` 级主备 `Channel` 降级（`fallback_channel_ids`），主 `Channel` 按 `RetryPolicy` 重试耗尽失败后才依次触发备用渠道。
- **队列管理与日志排障闭环（P0-3）**：新增 `GET /api/queue`、`DELETE /api/queue/:id`、`POST /api/queue/drain` 查看/取消/手动触发待重试与静默延迟条目；`push_logs` 新增 `content_full` 列，提供 `GET /api/messages/:id` 完整详情与 `POST /api/messages/:id/replay` 一键重发。
- **`minijinja` 模板引擎与监控 Webhook 直连（P1-4）**：**BREAKING** — 将模板引擎升级为纯同步 `minijinja`，放开数字/布尔/数组/嵌套对象完整 JSON 渲染、循环/条件分支与点路径访问，移除旧的“非字符串变量渲染为空串”契约（缺失键仍渲染为空串，既有 `{{host}}` 字符串模板 100% 兼容）；外部原始 Webhook JSON 可直接套模板渲染；`templates` 新增 `format`（`text` | `markdown`）。
- **失联告警 Heartbeat（P1-5）**：新增 `heartbeats` 表与 `heartbeat.rs` `module`，提供管理 CRUD 与公开心跳端点 `GET/POST /hb/<token>`（独立 SHA-256 哈希令牌）；复用现有 `Task` + `Template` 在超时未报平安时触发 `down` 告警、重新上报时触发 `recovered` 恢复通知。
- **Markdown 富文本与多渠道扩展（P1-6）**：支持 `text` / `markdown` 按渠道原生协议适配与优雅降级；新增 **Discord**、**Slack**、**PushPlus**、**ServerChan** 与 **SMTP/Email**（复用 `rustls` 的同步 `lettre`）共 5 个渠道（总数扩至 13 个），同步补全敏感字段与代理/URL 脱敏及对称还原规则。
- **安全与鲁棒性补强（P2-7）**：
  - **BREAKING** — 会话守卫的非 GET `/api/*` 管理接口强制校验 `X-Requested-With` 请求头（缺失返回 403；外部 `/api/push` 与 `/hb/<token>` 不受影响），同步更新前端 `api()` 与 `tests/e2e.sh`；
  - `PUT /api/settings` 校验 `log_retention_days` 为 `1..=3650` 整数（非法返回 400）；
  - 新增 `Channel` 级内存令牌桶轻限频（超速时延迟转入队列或返回限频结果，避免触发上游封禁）；
  - 补齐 `auth::Lockout` 单元测试。
- **跨平台 Rust HTTP 集成测试（P2-8）**：在 `crates/server/tests/` 新增基于本地 `tiny_http` 随机端口与模拟 webhook 接收器的端到端测试，`cargo test` 在 Windows/macOS/Linux 均可覆盖完整 HTTP 链路。
- **可观测与在线热备份（P2-9）**：新增 `GET /metrics`（OpenMetrics 文本格式，默认公开只读；设置 `HB_METRICS_TOKEN` 后要求 `Bearer` 认证）；新增 `GET /api/settings/backup`，利用 SQLite 原生 `VACUUM INTO` 在线生成并流式下载一致性 `.db` 备份。
- **前端组件拆分与文档同步**：允许将 `web/src/App.vue` 拆分为 `web/src/components/` 下的轻量纯 JS `.vue` 文件（不引入 `vue-router` / `pinia`，构建产物仍为单份内嵌 `web/dist`），覆盖全部新交互与 `X-Requested-With` 头；同步更新 `CONTEXT.md`、`AGENTS.md`、`docs/自研消息网关设计文档.md` 与中英 README。

## Capabilities

### New Capabilities
- `alert-noise-control`: 任务级内存去重冷却与静默时段（`drop` / `defer` 延迟投递）规则及结果语义。
- `heartbeat-monitoring`: 失联告警（Heartbeat）配置、独立哈希令牌公开上报端点、超时判定与恢复通知。
- `gateway-observability-ops`: 推送日志完整正文与一键重发、Prometheus `/metrics`（含可选令牌）、SQLite 在线热备份下载与单定时线程优雅退出。
- `admin-security-hardening`: 非 GET 管理接口 `X-Requested-With` CSRF 校验、`log_retention_days` 边界校验以及 `auth::Lockout` 与跨平台 HTTP 集成验证。

### Modified Capabilities
- `push-retry`: 异步重试升级为由单定时线程准时唤醒并兼容 `kind = 'deferred'`（24h 过期窗口），新增待重试与延迟队列管理（查看/取消/手动触发）。
- `channel-delivery`: 新增 `Binding` 主备渠道降级投递、渠道级内存令牌桶轻限频，以及 Markdown 富文本与 5 个新渠道（含 SMTP/Email）协议扩展。
- `channel-security`: 扩展 `mask_config` / `restore_masked_config` 覆盖新增渠道（Discord/Slack webhook URL、PushPlus `token`、ServerChan `sendkey`、SMTP `password`）脱敏与对称还原。
- `template-rendering`: 移除“纯字符串变量契约”（升级为 `minijinja` 完整 JSON 类型与 Jinja2 语法支持，**BREAKING**），新增 `format`（`text` | `markdown`）与原始 Webhook JSON 渲染能力。

## Impact

- **新增 Cargo 依赖（全部纯同步，对照 `v0.11` 预算）**：`minijinja`（预估 `+0.4–0.6 MB`）、同步 `lettre`（关 async feature，复用已有 `rustls`，预估 `+1.2–1.6 MB`）、`ctrlc`（信号捕获，`< 30 KB`）。预估合入后 release 二进制 `~5.3–6.0 MB`（远低于 `20 MB` 硬线、`~7 MB` 实务目标内），常态空闲 RSS `~8.5–10 MB`（低于 `16 MB` 红线）。
- **新增/修改文件**：新增 `scheduler.rs`、`noise.rs`、`heartbeat.rs`、`metrics.rs`、`crates/server/tests/` 与 `web/src/components/*.vue`；修改 `Cargo.toml`、`db.rs`、`tmpl.rs`、`channels.rs`、`delivery.rs`、`task.rs`、`push.rs`、`push_log.rs`、`api_admin.rs`、`api_auth.rs`、`main.rs`、`web/src/App.vue`、`web/dist/*`、`tests/e2e.sh`、`CONTEXT.md`、`AGENTS.md`、`docs/自研消息网关设计文档.md`、`README.md`、`README.en.md`。
- **数据库兼容**：全部为纯增量迁移（`PRAGMA table_info` 探测后 `ALTER TABLE ADD COLUMN` + `CREATE TABLE IF NOT EXISTS`），存量 `hummingbird.db` 启动即无缝升级。
- **架构铁律**：严守同步栈（零 tokio/async/ORM/连接池）、SQLite 单连接 + `Mutex`、常驻线程 `= 1`、路由集中于 `main.rs::dispatch`、token 仅存 SHA-256 哈希。
