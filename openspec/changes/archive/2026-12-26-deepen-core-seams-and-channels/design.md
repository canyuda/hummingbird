# Design

## Context

动机与问题背景见 [proposal.md](./proposal.md)。当前仓库为 `v0.3.0`（commit `ef2e382`），纯同步 Rust workspace（`tiny_http` + `std::thread` + `ureq` + `rusqlite` + `minijinja` + sync `lettre` + `ctrlc`），release 二进制实测 `4.24 MB`（远低于 `20 MB` 上限与 `~7 MB` 目标）。

现有硬约束：
- 零新增 Cargo 依赖、零 SQLite schema 迁移（`PRAGMA user_version` 维持 `2`）。
- 单 SQLite 连接 + `Mutex`；至多 1 条 Condvar 单定时线程；路由集中在 `lib.rs::dispatch`。
- 前端 `web/dist` 入库，改动 `web/src/App.vue` 后必须重新执行 `npm run build` 更新 `web/dist`。

## Goals / Non-Goals

**Goals:**
- 消除单资源 CRUD 与 `settings_export`/`settings_import` 之间的重复 SQL、校验与令牌签发逻辑，确保同一领域对象只有一套写规则。
- 让 `retry_queue` 的全部读写、抢占、过期与 single-flight drain 归属单一 `queue.rs` 模块，彻底消除查询/推送尾部的后台 `trigger_drain` 线程竞态，并明确维护窗口激活期间的队列冻结语义。
- 将维护窗口、任务静默时段与去重冷却收口为显式时钟参数化的统一抑制门，并由服务端输出 `maintenance_active` 真值消除浏览器时钟漂移。
- 将 `channels.rs` 13 种渠道的脱敏/恢复与发送分发垂直内聚为单表，给 `agent_cache` 加上限，并通过私有 `HttpTransport` 与 `smtp` `build_email` 实现全渠道离线传输级单测。
- 同步修复 `heartbeat.rs` 缺失 `{{ at }}` 变量和 `api_auth.rs::change_password` 非事务写入两处隐患。

**Non-Goals:**
- 不按资源强拆 `api_admin.rs` 多文件（避免低收益代码搬家）。
- 不挪动 `Resp`/`err` 定义所在模块。
- 不改变任何既有外部 HTTP 路由或请求体兼容结构（仅增加 `GET /api/settings` 顶层 `maintenance_active` 与 `POST /api/queue/drain` 同步 `processed` 字段）。

## Decisions

### Decision 1: 事务可组合领域写接缝（`&Transaction` 原语 + 薄 HTTP 适配）

- **令牌与约束公共原语**：
  - 在 `auth.rs` 新增 `pub struct IssuedToken { pub plaintext: String, pub hash: String, pub prefix: String }` 与 `pub fn issue_token() -> IssuedToken`（复用 `gen_task_token` + `sha256_hex` + 前 8 字符 prefix），替换 `task.rs`、`heartbeat.rs`、`api_admin.rs` 共 4 处重复逻辑。
  - 在 `db.rs` 新增 `pub fn is_unique_constraint_err(e: &rusqlite::Error) -> bool`（检查 `ConstraintViolation` / `ErrorCode::ConstraintViolation` 含 UNIQUE 判定，覆盖现有 3 处 `is_constraint_err` 语义），并在 `db.rs` 建表默认与迁移处复用 `crate::noise::DEFAULT_POLICY_JSON`。
- **统一轻量错误类型 `DomainError`**：
  - 定义 `DomainError { BadRequest(String), NotFound(&'static str), Conflict(String) }` 及转换为 `api_auth::Resp` 的 helper，使领域函数不再依赖 `ReqCtx`/`Resp`。
- **五大资源 `&Transaction` 写原语**：
  - `Channel`：校验 `name.trim()` 非空、`type` 合法、`config` 缺省 `{}` 且必须为 JSON 对象；提供 `create_in_tx` / `update_in_tx`（忽略 `type`、恢复脱敏密钥）/ `delete_in_tx`（检查主备引用返回 `409`）。
  - `Template`：校验 `name.trim()` 非空、`format` 合法、`tmpl::validate_syntax` 通过；提供 `create_in_tx` / `update_in_tx` / `delete_in_tx`（检查绑定与心跳引用返回 `409`）。
  - `Task`（落于 `task.rs`）：复用现有 `validate_bindings`、`RetryPolicy::from_input`、`TaskPolicy::from_input` 与 `auth::issue_token()`，抽出 `create_in_tx` / `update_in_tx`。
  - `Heartbeat`（落于 `heartbeat.rs`）：剥离 HTTP `ReqCtx`/`Resp`，提供 `list` / `create_in_tx` / `update_in_tx` / `delete_in_tx` / `regenerate_token_in_tx`，由 `api_admin.rs` 做薄 HTTP 适配；同时在 `ping`（`recovered` 分支）与 `scan_overdue` 通知载荷中补齐 `"at": now_utc_str`（`%Y-%m-%d %H:%M:%S`），对齐 `TemplatesTab.vue` 的 `{{ at }}`。
  - `Settings`：提供 `validate_and_apply_in_tx(tx, obj) -> Result<(usize, bool), DomainError>`，集中处理 `SETTING_DEFAULTS` 白名单、`log_retention_days`、`maintenance_mode`、`maintenance_until` 校验与 upsert，返回是否切回 `off`（如果是则在同一事务内调用 `queue::release_maintenance_deferred_in_tx(tx)`）。
- **配置快照与改密事务**：
  - `settings_export` 改用 `RetryPolicy::from_stored(&retry_raw).to_value()` 与 `TaskPolicy::from_stored(&policy_raw).to_value()`，保证导出与 `GET /api/tasks` 一样始终是补齐默认值的规范化对象。
  - `settings_import` 在单次 `db.with_tx` 内按 `settings -> channels -> templates -> tasks -> heartbeats` 顺序解析跨库名称引用并直接调用上述 `*_in_tx` 原语，删去约 250 行重复 SQL/校验代码。
  - `api_auth.rs::change_password` 改用 `state.db.with_tx` 原子执行 `UPDATE users` 与 `DELETE FROM sessions WHERE user_id = ?1 AND token_hash != ?2`。
- **备选方案对比**：曾考虑只把 SQL helper 抽在 `api_admin.rs` 内部，但 `task.rs`/`heartbeat.rs` 仍需反向复制校验且无法解耦 `heartbeat.rs` 对 HTTP 的依赖，故选择下沉到 `&Transaction` 领域原语。

### Decision 2: 独立队列模块 `crates/server/src/queue.rs` 与单一 Drain 拥有者

```text
  do_push (async/defer) ----+
  settings_put (off) -------+--> state.scheduler.wake() --> [Single Timer Thread]
  settings_import (off) ----+                                      |
                                                                   v
  POST /api/queue/drain (sync) --------------------------> queue::drain(state)
                                                            (single-flight guard)
                                                                   |
                                           maintenance active? ----+---- yes --> return 0 (freeze)
                                                                   no
                                                                   v
                                                     claim <= 20 due rows -> send (lock-free)
                                                     -> atomic dequeue + push_logs / reschedule
```

- **独占范围**：新建 `crates/server/src/queue.rs`，独占 `retry_queue` 的全部 SQL 与常量：
  - `DRAIN_BATCH = 20`、`RETRY_STALE_SECS = 3600`、`DEFERRED_STALE_SECS = 86400`。
  - `QueueKind::{Retry, Deferred}`（对应 `'retry'` / `'deferred'`）。
  - 模块私有 `MAINTENANCE_DEFERRED_TAG = "maintenance deferred"`（消除跨模块字符串耦合）。
- **窄接口**：
  - 入队与维护释放：`enqueue_retry`、`enqueue_deferred`、`enqueue_maintenance_deferred`、`release_maintenance_deferred_in_tx(tx)`。
  - 查询与管理：`list(db)`、`cancel(db, id)`、`stats(conn) -> QueueStats`（供 `push_log::overview` 与 `metrics::render` 共用，删掉两处散落 SQL）、`purge_all_in_tx(tx)`（供 `push_log::messages_clear` 共用）。
  - 调度与执行：`next_due_wait(db, max_wait)`、`drain(state) -> usize`。
- **Single-flight 驱动与移除遗留懒触发**：
  - `queue::drain(state)` 内使用 `state.drain_inflight` 做 `compare_exchange` single-flight 守卫（配合 RAII guard 防 panic 泄漏），同一时刻至多 1 个执行者在跑 drain，另一方直接返回 `0`。
  - 彻底删除 `push::trigger_drain` 及 `do_push`、`api_admin::messages_list`、`api_admin::overview` 中的后台线程派生，消除与 `spawn_scheduler` 的双驱动竞态与单元测试自旋等待。
  - `do_push` 在发生入队（异步重试、静默延迟、维护延后或限频延迟）后仅调用 `state.scheduler.wake()`。
  - `POST /api/queue/drain` 同步执行 `let processed = queue::drain(state); state.scheduler.wake();`，返回 `{"ok": true, "triggered": true, "processed": processed}`（同时兼容已有 `ok`/`triggered` 字段）。
- **维护窗口冻结语义**：
  - `queue::drain` 启动前读取 `noise::load_maintenance(&state.db, Utc::now())`；若 `is_active()` 为真则立即返回 `0`，既不外发也不递增 `attempts`，更不在 `drop` 模式下误删既有队列条目。
  - `next_due_wait` 若检测到维护激活且 `maintenance_until` 非空，返回 `min(max_wait, until - now)`（保底 1s 或极短正数等待），确保维护自然过期后单定时线程无需等待无关请求即自动恢复投递；若维护无限期（`until` 为空），返回 `max_wait`。
- **备选方案对比**：曾考虑在维护 `drop` 模式下把队列里的老条目也直接判为 `silenced` 丢弃，但维护窗口本质上用于临时挡住变更期间的新告警噪音，静默销毁此前已在重试的历史故障通知过于危险，因此按用户确认选择“维护期间冻结、结束恢复（仍受 1h/24h 过期兜底）”。

### Decision 3: 时间参数化抑制判定门 `noise.rs` 与服务端 `maintenance_active`

- **维护窗口收口**：将 `push.rs` 中的 `active_maintenance` 与 `api_admin.rs` 中的 `validate_maintenance_mode`/`normalize_maintenance_until` 全部迁入 `noise.rs`，统一定义为 `MaintenanceMode` 与 `MaintenanceWindow`。
  - 支持 `""`（无限期）、`YYYY-MM-DD HH:MM:SS` 与 RFC3339 UTC 解析归一化，复用同一套判定逻辑计算 `is_active(now)`、`active_mode(now)`、`remaining_wait(now)`。
  - 删除 `noise.rs` 中未使用的死代码 `DedupCache::check_and_mark`。
- **显式时钟判定门**：
  - `evaluate_suppression(maint, policy, dedup, dedup_key, now: DateTime<Utc>, mono_now: Instant) -> SuppressionDecision`：
    - `Deliver`（已记录冷却）
    - `Deduped`
    - `Silenced { reason }`（维护 `drop` 不记录冷却；任务静默 `drop` 不记录冷却）
    - `Defer { until_utc, is_maintenance, reason }`（记录冷却，防止维护/静默窗口内重复堆积相同告警）
  - 优先级顺序保持现有语义不变：全局维护窗口 > 去重冷却检查 > 任务静默时段（注：仅在放行或延后时记录冷却键；维护 `drop` 绝不消耗冷却）。
  - 通过注入 `now` 与 `mono_now`，无需 `std::thread::sleep` 即可离线穷举跨午夜、跨时区偏移、截止秒边界与“drop 不烧冷却”场景。
- **服务端状态真值**：
  - `GET /api/settings` 保持 `"settings": { ... }` 结构不变，仅在顶层新增 `"maintenance_active": bool`（避免污染 `PUT /api/settings` 未知键白名单）。
  - `web/src/App.vue` 新增 `maintenanceActive = ref(false)`（由 `GET /api/settings` 更新），替换基于 `Date.parse(...) > Date.now()` 的 `isMaintenanceActive` computed；同时横幅文案展示已保存的生效模式（`activeMaintenanceMode` 或仅在 `maintenanceActive` 时读取服务端快照值），避免用户在设置页切换下拉框尚未点击保存时误闪横幅。

### Decision 4: `channels.rs` 垂直协议表、有界 `agent_cache` 与私有传输接缝

- **对外接口零破坏**：保持 `CHANNEL_TYPES`、`OutMessage`、`MessageFormat`、`Receipt`、`mask_config`、`restore_masked_config`、`send`、`hmac_sha256_hex` 签名不变。
- **垂直 `ChannelSpec` 表**：
  - 用静态表 `CHANNEL_SPECS: &[ChannelSpec]` 将 13 种渠道各自的类型名、脱敏字段 `secret_keys`、URL 查询脱敏参数 `url_query_keys`、`mask_final_path_segment`、`mask_headers` 以及发送函数指针/枚举处理器放在同一结构体条目内，取代散落 6 处的平行分支。
  - `CHANNEL_TYPES` 或单测显式断言 `CHANNEL_SPECS` 覆盖全部 13 种渠道且无重复、无遗漏。
- **有界 `agent_cache`**：
  - 将 `OnceLock<Mutex<HashMap<String, ureq::Agent>>>` 替换为 `VecDeque<(String, ureq::Agent)>`，容量上限 `const MAX_AGENT_CACHE: usize = 16`。
  - 命中时复用并移至队尾（简易 LRU）或直接返回，未命中且达上限时 `pop_front()` 淘汰最早条目。O(16) 线性扫描无哈希分配开销且零新依赖。
- **私有 `HttpTransport` 与测试接缝**：
  - 在 `channels.rs` 内部定义私有 `trait HttpTransport`（统一 `execute(&self, req: &HttpRequest) -> Result<HttpResponse, String>`）。
  - 生产实现 `UreqTransport` 复用有界 `agent_cache`；测试实现 `RecordingTransport` 记录请求方法、URL、headers、body、proxy 并按脚本返回状态码与响应正文。
  - `wecom_app` 的进程内 token 缓存抽为可独立构造的 `WecomTokenCache`（生产挂载于 `OnceLock` 全局实例，单测独立实例化注入 `&dyn HttpTransport` 与模拟时钟），可离线断言 `corpsecret=` 参数、按 `(corpid, sha256(secret))` 隔离、命中复用与过期刷新。
  - `smtp` 拆出纯函数 `build_email(cfg: &Value, msg: &OutMessage) -> Result<lettre::Message, String>`，`send_smtp` 只负责调用 `build_email` 与实际投递，离线单测可直接解析生成的 MIME 字节断言 `text/plain` 降级与 HTML 转义 `multipart/alternative`。

## Risks / Trade-offs

- **[Risk] 移除查询/推送尾部后台 `trigger_drain` 后，调用方若不启动单定时线程且不调 `POST /api/queue/drain`，异步队列不会自行消化** → Mitigation：生产入口 `serve_listener` 与 `http_e2e` 均启动 `spawn_scheduler`，入队与关闭维护时立即 `scheduler.wake()`；纯单元测试显式调用 `queue::drain(&state)`，反而彻底消除了此前后台线程并发竞态导致的自旋等待。
- **[Risk] 收紧渠道/模板创建校验（纯空白 `name`、`config` 非对象返回 `400`）可能拒绝历史上脏输入** → Mitigation：与既有 `PUT` 和 `settings_import` 契约完全一致，且前端表单默认传 trim 字符串与对象。
- **[Risk] 维护窗口激活期间暂停 `drain` 可能导致长时间维护超过 1h/24h 后历史条目在维护结束时触发 `retry expired`** → Mitigation：符合 `push-retry` 既有 1h/24h 滞留过期保护不变量，防止维护结束后一口气倾泻早已过时的告警风暴。
- **[Risk] 前端 `web/src/App.vue` 改动后若未重建 `web/dist`，内嵌二进制仍会运行旧版前端** → Mitigation：在 `tasks.md` 中显式纳入 `npm run build` 并在最终验收前核对 `web/dist` 已更新。
