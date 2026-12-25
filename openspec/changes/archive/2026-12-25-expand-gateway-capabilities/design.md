# Design

## Context

动机与范围见 [proposal.md](proposal.md)（Why / What Changes）；可观测行为契约见 `specs/*/spec.md`。当前基线已在 `deepen-server-modules` 归档后形成单向无环（DAG）的 `deep` `module` 布局（`main.rs` → `api_*`/`push.rs` → `task`/`delivery`/`push_log`/`retry`/`tmpl`/`channels` → `db`），`v0.11` 资源预算为常态空闲 RSS `< 16 MB`、release 二进制 `< 20 MB`（实务目标 `~7 MB` 内）、允许至多 `1` 条轻量单定时线程及预算内轻量纯同步依赖。

## Goals / Non-Goals

**Goals:**
- 在不引入 async 运行时、ORM 或连接池的前提下，用一个内聚变更完整落地 P0 + P1 + P2 全部 9 项能力，并维持单向 DAG 与 `deep` `module` 风格。
- 对每一项新增依赖做好编译体积与运行时内存论证，保持 release 二进制落在 `~7 MB` 实务目标内。
- 全部数据库演进为纯增量迁移，存量 `hummingbird.db` 原地启动即可升级。
- 把前端从单文件 `web/src/App.vue` 拆分为 `web/src/components/` 下的轻量纯 JS `.vue` 文件（无 `vue-router` / `pinia`），构建产物仍为单份内嵌 `web/dist`。

**Non-Goals:**
- 不引入 `tokio`、`hyper`、`tower`、`sqlx`、多用户权限体系或双向聊天机器人交互。
- 不改变 `main.rs::dispatch` 集中路由方式与“任务 token 仅存 SHA-256 哈希、调用方不能指定渠道”安全不变量。
- 不引入独立时区数据库 crate（`chrono` 保持 `default-features = false`，静默时段采用整数分钟偏移 `tz_offset_min`）。

## Decisions

### 已确认决策总表

| # | 决策 | 选择 | 理由 / 被否决备选 |
|---|---|---|---|
| D1 | 变更粒度 | P0 + P1 + P2 合并为 1 个变更 `expand-gateway-capabilities` | 需求方确认一次统一设计、落库与交付 |
| D2 | SMTP 渠道 | 纳入本次（同步 `lettre`，关 async feature，复用已有 `rustls`） | 在 `< 20 MB` / `~7 MB` 新预算内可提供最通用兜底渠道 |
| D3 | 前端拆分 | 允许拆分 `web/src/components/*.vue`（无 router/pinia） | 避免单文件膨胀到 1500+ 行；打包仍为单份内嵌 `web/dist` |
| D4 | `minijinja` 契约 | 正式升级 `template-rendering` 支持完整 JSON 类型与 Jinja2 语法 | 支撑 Alertmanager / Grafana / Uptime Kuma 原始 JSON 直出，保留缺失键为空串 |
| D5 | 去重冷却存储 | 进程内存 `DedupCache`（单定时线程清理过期键） | 零额外 SQLite 表与写盘放大，符合几十秒到数十分钟告警防抖场景 |
| D6 | 静默 `defer` 存储 | 复用 `retry_queue` 增列 `kind`（`retry` \| `deferred`），`deferred` 24h 兜底 | 队列管理页统一展示与取消，无需另建表 |
| D7 | 心跳监控复用 | 新建 `heartbeats` 表绑定 `task_id` + `template_id`，支持 `down`/`recovered` | 天然复用 `Binding`、重试、降级与 `PushLog` |
| D8 | CSRF 头校验 | 非 GET 会话守卫 `/api/*` 强制 `X-Requested-With`（403） | 补齐设计 §8 承诺，同步改前端 `api()` 与 `tests/e2e.sh` `J()` |
| D9 | `/metrics` 认证 | 默认公开只读；配 `HB_METRICS_TOKEN` 后要求 `Bearer` | 零配置适配内网 Prometheus，暴露公网时一键加锁 |

### 新增 Cargo 依赖与预算论证

| Crate | 配置 | 预估 release 增量 | 预估空闲 RSS 增量 | 用途 |
|---|---|---|---|---|
| `minijinja` | `default-features = false` + 精简内置特性（按需开 `builtins`/`serde`） | `+0.4–0.6 MB` | `+~0.2 MB` | 纯同步 Jinja2 模板渲染（替代 30 行手写替换） |
| `lettre` | `default-features = false` + `builder` + `hostname` + `smtp-transport` + `rustls-tls`（**零 tokio/async**） | `+1.2–1.6 MB` | `+~0.1 MB` | SMTP/Email 兜底渠道（复用现有 `rustls`） |
| `ctrlc` | 默认（极轻同步信号处理） | `< 0.03 MB` | `~0 MB` | 跨平台捕获 `SIGINT`/`SIGTERM` 触发优雅退出 |

- **合计预估**：在现基线 `3.53 MB` / `7.5 MB` 基础上，预期 release 二进制 **`~5.3–6.0 MB`**（`< 20 MB` 硬线、`< ~7 MB` 实务目标内），常态空闲 RSS **`~8.5–10 MB`**（`< 16 MB` 硬线内）。

### 扩展后的模块划分（严格 DAG）

```text
main.rs (dispatch / AppState 装配 / 信号监听 / 优雅退出 / reset-password)
  ├── scheduler.rs  (唯一常驻 Condvar 单定时线程: drain + heartbeat + 清理)
  ├── metrics.rs    (OpenMetrics 文本导出 + HB_METRICS_TOKEN 可选校验)
  ├── api_auth.rs   (含 X-Requested-With CSRF 守卫辅助)
  ├── api_admin.rs  (参数解析/响应装配/热备份下载/队列管理/日志详情与重发)
  ├── heartbeat.rs  (heartbeats CRUD / 独立 token / GET+POST /hb/<tok> / 扫描)
  └── push.rs       (外部推送入口 / 噪声拦截 / 降级编排 / drain)
         ├── noise.rs     (内存 DedupCache + QuietHours drop/defer 计算)
         ├── task.rs      (Task + Binding[主/备渠道] + policy_json + Token)
         ├── delivery.rs  (短锁读 / 内存令牌桶限频 / 锁外发送 / ChannelSender seam)
         ├── push_log.rs  (content_full + 详情查询 + 重发来源 + 懒/定时清理)
         ├── retry.rs     (RetryPolicy + kind=retry/deferred 过期规则)
         ├── tmpl.rs      (minijinja 环境 + format + 64KB 上限校验)
         ├── channels.rs  (13 种渠道 + Markdown 适配降级 + 脱敏/还原)
         └── db.rs        (单连接 Mutex + with_conn/with_tx + 增量迁移 + VACUUM INTO)
```

- **单定时线程（`scheduler.rs`）**：内部持 `(Mutex<bool>, Condvar)` 停机与提前唤醒信号；每次循环计算最近到期时间（队列最小 `next_retry_at`、心跳超时扫描间隔、每小时过期 session / 日志 / `DedupCache` 清扫），`wait_timeout` 阻塞，零忙轮询；收到 `notify_all`（如新入队或手动触发）或 `shutdown` 标志立即唤醒。
- **优雅退出（`main.rs`）**：`tiny_http::Server::unblock()`（或短超时 `recv_timeout` 检查 `shutdown: AtomicBool`）在 `ctrlc` 回调触发后停止接收新请求 → 唤醒并 `join` 定时线程 → 等待已派生投递线程完成或超时收口（通过 `AtomicUsize` 在途计数 + `Condvar`）后退出。
- **公开端点顺序（维持 `main.rs::dispatch` 铁律）**：`/api/health`、`/metrics`、`/api/auth/login`、`/api/auth/logout` → 外部推送 `/api/push`、`/push/<token>` 与心跳 `/hb/<token>` → 会话守卫（非 GET 额外检 `X-Requested-With`）的管理 API → 内嵌静态前端。

### 数据库增量迁移（`db.rs`）

全部经 `PRAGMA table_info` 探测后 `ALTER TABLE ADD COLUMN` 或 `CREATE TABLE IF NOT EXISTS`，不破坏任何存量库数据：

```sql
-- 1. tasks: 去重冷却与静默时段策略
ALTER TABLE tasks ADD COLUMN policy_json TEXT NOT NULL
  DEFAULT '{"cooldown_secs":0,"quiet_hours":null}';

-- 2. task_bindings: 主备降级备用渠道列表
ALTER TABLE task_bindings ADD COLUMN fallback_channel_ids_json TEXT NOT NULL
  DEFAULT '[]';

-- 3. templates: 模板格式（text | markdown）
ALTER TABLE templates ADD COLUMN format TEXT NOT NULL DEFAULT 'text';

-- 4. push_logs: 完整渲染正文（供详情弹窗与一键重发；存量为空回退 content_brief）
ALTER TABLE push_logs ADD COLUMN content_full TEXT NOT NULL DEFAULT '';

-- 5. retry_queue: 条目类型（retry | deferred）
ALTER TABLE retry_queue ADD COLUMN kind TEXT NOT NULL DEFAULT 'retry';

-- 6. heartbeats: 失联告警（Dead Man's Switch）
CREATE TABLE IF NOT EXISTS heartbeats (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id       INTEGER NOT NULL,
    name          TEXT NOT NULL,
    enabled       INTEGER NOT NULL DEFAULT 1,
    token_hash    TEXT NOT NULL UNIQUE,
    token_prefix  TEXT NOT NULL,
    task_id       INTEGER NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    template_id   INTEGER NOT NULL REFERENCES templates(id),
    interval_secs INTEGER NOT NULL,
    grace_secs    INTEGER NOT NULL DEFAULT 60,
    status        TEXT NOT NULL DEFAULT 'pending', -- pending | up | down
    last_ping_at  TEXT,
    last_alert_at TEXT,
    created_at    TEXT NOT NULL DEFAULT (datetime('now')),
    updated_at    TEXT NOT NULL DEFAULT (datetime('now')),
    UNIQUE (user_id, name)
);
```

### 关键模块实现要点

- **`tmpl.rs`（`minijinja`）**：构建无文件系统加载器的精简 `Environment`（`UndefinedBehavior::Chainable` 缺失键静默输出空串，兼容既有 `{{host}}` 写法）；`validate_syntax(title_tpl, body_tpl)` 在 `templates_create`/`templates_update` 时 fail fast 返回 400；`merge_vars` 保留完整 `serde_json::Value`（数字、布尔、数组、嵌套对象）作为渲染上下文；`OutMessage` 新增 `format: MessageFormat`（`Text` | `Markdown`）。
- **`channels.rs`（Markdown 与 5 新渠道）**：
  - `dingtalk_bot`（`msgtype: "markdown"`）、`wecom_bot`（`msgtype: "markdown"`）、`feishu_bot`（`interactive` markdown 卡片）、`telegram`（`parse_mode: "Markdown"`）、`ntfy`（`markdown: true`）支持原生 Markdown；`wecom_app` / `bark` / `webhook` / `pushplus` / `serverchan` / `discord` / `slack` / `smtp` 按自身协议字段映射（纯文本渠道直接降级可读文本，SMTP 使用 `text/plain` + 可选简明 HTML）。
  - 敏感字段扩展：`pushplus` → `["token"]`、`serverchan` → `["sendkey"]`、`smtp` → `["password"]`、`discord`/`slack` → URL 查询串与路径脱敏（`webhook` 含 `?` 走 `?***`，同时对 Discord/Slack 标准 webhook token 路径段保留前缀打码或在 `url_query_keys` 外按 `secret_url_rules` 对称处理并校验前缀未变才还原）。
  - SMTP 保持与现有 `ChannelSender` `seam` 一致：生产通过 `RealChannelSender` 调 `lettre::SmtpTransport`（按 `timeout_ms` 建连接）；单测全部走 `FakeChannelSender`，不连外网。
- **`noise.rs`（去重冷却 + 静默时段）**：
  - `DedupCache`：`Mutex<HashMap<String, Instant>>`，键为 `{task_id}:{dedup_key}`（未传 `dedup_key` 时对 `template_id + title + body` 取 SHA-256 哈希）；仅在首次真正进入发送/入队后写入有效期，`scheduler` 每轮清扫过期项；冷却命中返回 `status: "deduped"`。
  - `QuietHours`：`{ start: "HH:MM", end: "HH:MM", tz_offset_min: i32, action: "drop"|"defer" }`；纯整数分钟算术判断是否落在窗口（支持跨午夜如 `23:00–07:00`），`defer` 计算下一次窗口结束的 UTC 时间戳写入 `retry_queue`（`kind = 'deferred'`）。
- **`delivery.rs`（主备降级 + 内存令牌桶限频）**：
  - `ChannelRateLimiter`：`Mutex<HashMap<i64, TokenBucket>>`，按渠道可选 `rate_limit_per_min` 控制；单渠道超速时立即以 `rate_limited` 交由外层转入 `retry_queue`（`kind = 'deferred'`，`next_retry_at = now + refill_wait_ms`），避免触发上游 20/min 封禁。
  - 主备降级：在 `do_push` 汇总单条消息的主渠道终态结果后，仅当**所有主渠道均失败**（不含 `deduped`/`silenced`/`deferred`）且 `binding.fallback_channel_ids` 非空时，依次投递备用渠道并记入同一 `BatchRecorder` 批次。
- **`api_admin.rs` 热备份（`VACUUM INTO`）**：在 `db.with_conn` 短锁内执行 `VACUUM INTO ?1` 生成至 OS 临时目录唯一路径 → 释放 DB 锁 → 读入/流式返回 `application/octet-stream`（`Content-Disposition: attachment; filename="hummingbird-backup-YYYYMMDD-HHMMSS.db"`）→ Drop guard 确保临时文件必删。
- **跨平台集成测试（`crates/server/tests/`）**：为方便复用，将服务启动/路由装配提取为薄库入口或 `crates/server/src/lib.rs`（仅薄导出 `AppState` / `serve_listener`），或在测试内起 `tiny_http::Server::http("127.0.0.1:0")` + 本地 mock webhook 接收器线程，全程无 `lsof`、无 `/tmp` 硬编码、无公网依赖。
- **前端拆分（`web/src/components/`）**：保留 `App.vue` 负责状态、会话探测、`api()`（自动附带 `'X-Requested-With': 'XMLHttpRequest'`）与导航外壳，按页面/弹窗拆分如 `OverviewView.vue`、`ChannelsView.vue`、`TemplatesView.vue`、`TasksView.vue`、`HeartbeatsView.vue`、`QueueView.vue`、`LogsView.vue`、`SettingsView.vue`（均纯 JS、无 router/pinia）。

## Risks / Trade-offs

- **[Risk] `lettre` + `minijinja` 实际编译体积超出预估** → **Mitigation**：严格关掉无关 default features（尤其禁止拉入 `tokio`），落地后立即跑 `cargo build --release` 实测；若超出 `~7 MB` 实务目标（仍 `< 20 MB`），检查 `cargo tree` 并裁剪多余特性（如关闭不必要的 `lettre` mime/charset 特性）。
- **[Risk] `X-Requested-With` 强校验会阻断未带该头的旧 Cookie 脚本** → **Mitigation**：在 `proposal.md` 与修订说明中标为 **BREAKING**，同步更新前端 `api()` 与 `tests/e2e.sh` `J()`；外部 `/api/push`、`/push/<token>` 与 `/hb/<token>` 完全不受影响。
- **[Risk] `minijinja` 改变了非字符串变量行为（数字/布尔不再输出空串）** → **Mitigation**：标为 **BREAKING** 并通过 `REMOVED` 规格说明迁移；既有 `{{host}}` 字符串模板与缺失键行为完全不变。
- **[Risk] `content_full` 增大 SQLite 文件体积** → **Mitigation**：复用现有 `log_retention_days`（`1..=3650`）定时清理，且单条消息本身已有 `64KB` 上限。
- **[Risk] `VACUUM INTO` 在极大型数据库上短暂占锁** → **Mitigation**：蜂鸟面向小设备单实例（通常几 MB–几十 MB 库），`VACUUM INTO` 毫秒级完成且不中断后续请求；流式/响应读取放在释放 DB 锁之后。

## Migration Plan

- 存量 `hummingbird.db` 启动时自动执行全部 `PRAGMA table_info` + `ALTER TABLE` 与 `CREATE TABLE IF NOT EXISTS`，无需手工 SQL。
- 旧任务默认 `cooldown_secs = 0`、`quiet_hours = null`、旧绑定 `fallback_channel_ids = []`、旧模板 `format = 'text'`、旧队列行 `kind = 'retry'`、旧日志 `content_full = ''`（详情回退 `content_brief`），平滑无缝升级。
- 回滚：若需回退旧二进制，建议在升级前通过备份或复制 `.db` 文件保留快照（新增列对旧查询基本无碍，但旧二进制不含新表/字段逻辑）。
