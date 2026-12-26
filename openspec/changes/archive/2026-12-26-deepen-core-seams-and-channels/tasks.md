# Tasks

## 1. 基础原语与时间参数化抑制门（auth / db / noise / api_auth）

- [x] 1.1 在 `auth.rs` 提取 `IssuedToken` / `issue_token()`，在 `db.rs` 提取统一约束错误判定并复用 `noise::DEFAULT_POLICY_JSON`，将 `api_auth::change_password` 包入 `db.with_tx`；补齐并运行 `api_auth` / `auth` / `db` 单元测试验证改密与清会话原子执行且无重复默认策略字符串
- [x] 1.2 在 `noise.rs` 收敛 `MaintenanceMode` / `MaintenanceWindow` 解析、归一化与到期判定，提供显式时钟参数化的 `evaluate_suppression` 抑制判定门并删除死代码 `DedupCache::check_and_mark`；补齐并运行 `noise` 单元测试验证跨时区偏移、跨午夜静默、`maintenance_until` 截止边界与“维护 `drop` 不消耗去重冷却、`defer`/`deliver` 消耗冷却”不变量

## 2. 统一投递队列模块与单一 Drain 驱动（queue / push / lib / metrics / push_log）

- [x] 2.1 新建 `crates/server/src/queue.rs` 收敛全部 `retry_queue` SQL、常量（`DRAIN_BATCH = 20`、1h/24h 过期窗口、`QueueKind`、模块私有 `MAINTENANCE_DEFERRED_TAG`）、乐观占位、统计、维护释放与 single-flight `drain`，实现激活维护窗口期间暂停投递既有队列条目（返回 `0`、不递增 `attempts`、不因 `drop` 误删）以及 `next_due_wait` 到期对齐；运行 `queue` 单元测试验证入队/过期/乐观占位/维护冻结与到期恢复语义
- [x] 2.2 重构 `push.rs`、`lib.rs`、`push_log.rs`、`metrics.rs` 与 `api_admin.rs` 接入 `queue.rs`，移除遗留 `trigger_drain` 后台线程派生（`do_push`、`GET /api/messages`、`GET /api/overview`）及测试自旋等待，并将 `POST /api/queue/drain` 改为同步调用 `queue::drain` + `scheduler.wake()` 返回 `processed`；运行相关单元测试验证单飞 drain、队列管理与概览/指标统计一致性

## 3. 事务化领域写接缝、快照导入导出与心跳变量修复（task / heartbeat / api_admin）

- [x] 3.1 建立统一 `DomainError` 与 `Channel`、`Template`、`Task`、`Heartbeat`（解耦 HTTP 层）、`Settings` 的 `&Transaction` 可组合写校验接缝，对齐 `name.trim()` 与 `config.is_object()`，并在 `heartbeat.rs` 的 `down`/`recovered` 通知载荷补齐 UTC `at` 字段（`%Y-%m-%d %H:%M:%S`）；补齐并运行 `task` / `heartbeat` / `api_admin` 单元测试验证空白名称与非对象配置返回 `400`、`{{ at }}` 占位符正确渲染
- [x] 3.2 基于上述 `&Transaction` 领域写接缝重写 `settings_export`（使用 `RetryPolicy::from_stored` / `TaskPolicy::from_stored` 输出规范化对象）与 `settings_import`（移除重复 SQL 与校验逻辑），并在 `GET /api/settings` 顶层输出服务端计算的 `maintenance_active: bool`；补齐并运行快照导出/原子导入及 `GET /api/settings` 契约单元测试

## 4. 渠道协议内聚、有界代理缓存与离线协议单测（channels）

- [x] 4.1 在 `channels.rs` 建立垂直 `ChannelSpec` 协议表统一收敛 13 种渠道的脱敏/恢复规则与发送分发（含 1:1 覆盖断言），并将 `agent_cache` 改造为固定上限（16 条）有界缓存；运行 `channels` 单元测试验证脱敏/恢复全覆盖及超 16 个代理地址时缓存条数有界且最早项被淘汰
- [x] 4.2 引入模块私有 `HttpTransport` 接缝、可实例化 `WecomTokenCache` 与 `smtp` `build_email` 纯构建函数，补齐并运行 12 种 HTTP 渠道请求 URL/头/HMAC 签名/回执判定、`wecom_app` 多应用令牌隔离与过期刷新，以及 `smtp` `multipart/alternative` 纯文本降级与 HTML 转义的离线单元测试（零真实网络与监听套接字）

## 5. 前端维护状态对齐与全链路回归验证（web / cargo test / release 预算）

- [x] 5.1 更新 `web/src/App.vue` 消费 `GET /api/settings` 返回的服务端 `maintenance_active` 真值（避免浏览器时钟漂移与未保存下拉编辑误闪顶部横幅），执行 `cd web && npm run build` 重新生成并核对入库的 `web/dist`
- [x] 5.2 运行 `cargo test -p hummingbird`（含单元测试与跨平台 `http_e2e` 集成测试，确保 0 warning）与 `cargo build --release -p hummingbird`，核实 release 二进制体积低于 20 MB（`~7 MB` 目标内），并同步核对 `docs/自研消息网关设计文档.md` 中涉及本变更模块与行为的说明
