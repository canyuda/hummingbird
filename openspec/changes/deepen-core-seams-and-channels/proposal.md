# Proposal

## Why

蜂鸟 `v0.3.0` 已具备完整的 13 渠道推送、异步重试、降噪、心跳监控与配置快照能力，且后续仍将持续迭代新版本与新功能。但当前核心写路径、队列调度、抑制判断与渠道协议层已出现多处横切散落和隐性不一致：

1. `api_admin.rs` 的单资源 CRUD 与 `settings_export` / `settings_import` 重复了约 250 行 SQL 与校验规则，导致 `name.trim()`、`config.is_object()` 以及导出任务 `retry`/`policy` 规范化出现偏差；`issue_token` 重复 4 处、`is_constraint_err` 重复 3 处；`heartbeat.rs` CRUD 直接耦合 HTTP `ReqCtx`/`Resp`；`api_auth.rs::change_password` 改密与清会话未包入单事务。
2. `retry_queue` 表 SQL 横跨 6 个文件，单定时线程 `spawn_scheduler` 与 `do_push`、`GET /api/messages`、`GET /api/overview` 遗留的后台 `trigger_drain` 线程并存，既破坏单一所有权也造成并发竞态；同时全局维护窗口激活期间 `drain` 对既有队列条目的处理语义尚未明确收口。
3. 维护窗口、任务静默时段与去重冷却的判定规则分散在 `push.rs`、`noise.rs`、`api_admin.rs` 与前端 `web/src/App.vue`（依赖浏览器 `Date.now()` 对比服务端 UTC 时间，存在时钟漂移与未保存编辑误闪横幅隐患）；`heartbeat.rs` 的 `down`/`recovered` 通知载荷缺少内置模板预设引用的 `{{ at }}` 变量。
4. `channels.rs` 的 13 种渠道分散在 6 处平行分支表，后续新增渠道易漏改脱敏或协议分支；`agent_cache` 无容量上限；12 种 HTTP 渠道协议载荷与 `wecom_app` 令牌缓存缺少锁外离线传输级单元测试接缝。

趁下一轮功能迭代前一次性深化这 4 条核心接缝并完成定点止血，可显著降低后续加渠道、改策略、扩快照字段时的回归成本。

## What Changes

- **事务化领域写接缝与配置快照收敛（#1）**：为 `Channel`、`Template`、`Task`、`Heartbeat`（解耦 HTTP 层）和 `Settings` 建立统一的 `&Transaction` 级领域写与校验原语（单资源 HTTP 入口仅做轻量 `&Db` 包装），在 `auth.rs` 收敛令牌签发 `IssuedToken`、在 `db.rs` 收敛唯一约束错误判定；重写 `settings_export`（导出规范化后的 `retry`/`policy`）与 `settings_import` 复用同一套领域原语；将 `api_auth.rs::change_password` 的密码更新与吊销其他会话包入单事务 `db.with_tx`。
- **独立投递队列模块 `queue.rs` 与单一 Drain 驱动（#2）**：将 `retry_queue` 全部 SQL、常量、乐观抢占、1h/24h 过期窗口、深度统计、维护延后释放与出队+终态日志原子写入收敛至 `crates/server/src/queue.rs`，内置 single-flight 守卫；移除 `do_push`、`GET /api/messages`、`GET /api/overview` 中遗留的后台 `trigger_drain` 线程派生，统一由 `scheduler.wake()`（入队/关闭维护时唤醒）与同步 `POST /api/queue/drain` 驱动；在全局维护模式激活期间（未过期 `drop`/`defer`），`queue::drain` 暂停投递既有队列条目（不发送、不递增尝试次数、不因 `drop` 静默删除），待维护过期或切回 `off` 后恢复投递。
- **时间参数化统一抑制门 `noise.rs` 与前后端时钟对齐（#3）**：将 `MaintenanceWindow` 解析、校验、归一化与到期判定迁入 `noise.rs`，暴露显式时钟参数 `now: DateTime<Utc>` 的统一抑制判定门（`Deliver | Deduped | Silenced | Defer`），内聚“drop 不消耗去重冷却，defer 与 deliver 消耗冷却”不变量；`db.rs` 复用 `noise::DEFAULT_POLICY_JSON`；`GET /api/settings` 新增顶层服务端计算布尔字段 `maintenance_active`，`web/src/App.vue` 改用服务端真值并重新构建 `web/dist`；同时在 `heartbeat.rs` 的 `down`/`recovered` 通知载荷补齐 UTC `at` 字段。
- **内聚渠道协议规格、有界 `agent_cache` 与私有传输测试接缝（#4）**：保持 `channels.rs` 对外签名不变，内部按渠道垂直内聚 13 种协议规格（消除平行分支表）；为 `agent_cache` 增加固定容量上限（16 条）防止长期运行内存无界增长；引入模块私有 `HttpTransport` 接缝、可实例化 `WecomTokenCache` 与 `smtp` `build_email` 纯构建函数，补齐 12 种 HTTP 渠道、`wecom_app` 令牌缓存轮换与 `smtp` MIME/HTML 转义的离线单元测试。
- **Non-goals（明确不做）**：
  - 不新增任何 Cargo 依赖，不修改 SQLite schema（`PRAGMA user_version` 维持 `2`），不引入异步运行时或新增常驻线程。
  - 不做低收益的文件搬家或纯导入方向调整（排除将 `api_admin.rs` 按资源强拆多文件、排除仅挪动 `Resp`/`err` 位置）。
  - 不变更既有外部 HTTP 路由路径及兼容语义。

## Capabilities

### New Capabilities

无。

### Modified Capabilities

- `push-retry`: 收敛异步重试与延迟队列 drain 至统一队列模块的 single-flight 入口，仅由单定时线程按 `next_retry_at` 准时驱动及 `POST /api/queue/drain` 同步触发（移除推送收尾与查询接口的后台懒触发线程）；明确维护窗口激活期间暂停 drain 既有队列条目。
- `alert-noise-control`: 全局维护模式由时间参数化抑制判定门统一协调，激活期间冻结既有队列投递且 `drop` 不误删队列条目；`GET /api/settings` 新增服务端计算的顶层 `maintenance_active` 布尔字段。
- `heartbeat-monitoring`: 失联（`down`）与恢复（`recovered`）通知变量补齐 UTC 时间 `at`（`YYYY-MM-DD HH:MM:SS`），与内置失联告警模板预设 `{{ at }}` 对齐。
- `channel-delivery`: 统一渠道创建、更新与导入的领域校验（`name.trim()` 非空、`config` 必为 JSON 对象）；新增有界代理连接缓存（上限 16 条）与离线全渠道协议载荷/回执/令牌缓存/邮件构建可验证性要求。
- `gateway-observability-ops`: `GET /api/settings/export` 输出规范化补齐后的 `retry` 与 `policy` 对象，`POST /api/settings/import` 在单事务内复用与单资源 CRUD 一致的领域写校验；管理员改密更新凭据与吊销其他会话在单事务内原子执行。

## Impact

- **Rust 后端**：`crates/server/src/{lib.rs, queue.rs（新增）, push.rs, retry.rs, push_log.rs, metrics.rs, noise.rs, channels.rs, heartbeat.rs, task.rs, api_admin.rs, api_auth.rs, auth.rs, db.rs}`（以及按需落点的轻量领域原语，详见 `design.md`）。
- **前端与内嵌静态资源**：`web/src/App.vue` 及重新构建后入库的 `web/dist`。
- **API 契约增量（向后兼容）**：`GET /api/settings` 新增顶层 `maintenance_active: bool`；`POST /api/queue/drain` 同步返回 `processed` 计数；渠道/模板创建校验收紧（纯空白名或非对象 `config` 返回 `400`）。
- **依赖与存储**：零新增 Cargo 依赖、零 SQLite schema 迁移，保持纯同步栈与树莓派 3B+ 内存/二进制体积预算。
