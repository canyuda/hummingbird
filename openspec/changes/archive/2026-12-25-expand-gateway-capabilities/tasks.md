# Tasks

> 按编号阶段顺序推进；每组完成后跑 `cargo test`（含新增单测），全绿再进入下一组。

## 1. 依赖、数据模型与词汇表

- [x] 1.1 在 `crates/server/Cargo.toml` 引入纯同步依赖 `minijinja`（`default-features = false`）、同步 `lettre`（关 async feature，复用 `rustls`）与 `ctrlc`；运行 `cargo tree -p hummingbird` 确认未拉入 `tokio`/async 运行时，且 `cargo check` 通过
- [x] 1.2 扩展 `crates/server/src/db.rs`：新增 `tasks.policy_json`、`task_bindings.fallback_channel_ids_json`、`templates.format`、`push_logs.content_full`、`retry_queue.kind` 列与 `heartbeats` 表（含 `PRAGMA table_info` 增量迁移与 `VACUUM INTO` 辅助）；编写旧库无新列升级单测并验证 `cargo test db::` 全绿
- [x] 1.3 更新根目录 `CONTEXT.md` 与 `AGENTS.md`：在 `CONTEXT.md` 补充 `Heartbeat`（失联告警）、`QuietHours`（静默时段）、`DedupPolicy`（去重冷却）纯领域定义；在 `AGENTS.md` 记录允许拆分 `web/src/components/*.vue`（无 router/pinia）并核对无实现细节混入 `CONTEXT.md`

## 2. 单定时线程与优雅退出（P0-1 / P2-9）

- [x] 2.1 新增 `crates/server/src/scheduler.rs`：实现 `(Mutex<bool>, Condvar)` 驱动的单定时线程，支持按最近到期时刻 `wait_timeout`、提前 `wake()` 唤醒与 `shutdown()` join 收口；周期执行队列 drain、心跳失联扫描、过期日志与过期会话清理及内存去重表清扫，并编写唤醒与退出单测验证 `cargo test scheduler::` 全绿
- [x] 2.2 在 `crates/server/src/main.rs` 接入 `ctrlc` 信号处理、在途 `Delivery` 计数收口与定时线程启动/退出顺序，验证 `cargo check` 通过且单实例仅启动 1 条常驻后台线程

## 3. 告警降噪与渠道限频（P0-2 / P2-7）

- [x] 3.1 新增 `crates/server/src/noise.rs`：实现内存 `DedupCache`（`cooldown_secs`、`dedup_key` 或内容哈希、过期清扫）与 `QuietHours`（起止 `HH:MM`、整数 `tz_offset_min`、跨午夜判断、`drop`/`defer` 算下次结束 UTC 时刻）及严格参数校验（400）；编写覆盖冷却抑制、不同键独立、跨午夜 `drop`/`defer` 与非法配置拒绝的单测并验证 `cargo test noise::` 全绿
- [x] 3.2 扩展 `crates/server/src/task.rs`、`retry.rs` 与 `push.rs`：接入 `tasks.policy_json`、`task_bindings.fallback_channel_ids_json` 与 `retry_queue.kind`（`retry` 1h 过期 / `deferred` 24h 过期）；在 `do_push` 依次接入去重冷却（`status: "deduped"`）、静默时段（`silenced` / `deferred`）与“全部主渠道耗尽才触发备用渠道”降级；编写单测验证全部 4 条路径并通过 `cargo test`
- [x] 3.3 在 `crates/server/src/delivery.rs` 新增内存令牌桶 `ChannelRateLimiter`（按渠道可选 `rate_limit_per_min`），超速投递自动转入 `retry_queue`（`kind = 'deferred'`）；编写突发超限测试验证前 N 条直发、超额入队延迟且 `cargo test delivery::` 全绿

## 4. 队列管理、日志详情与一键重发（P0-3）

- [x] 4.1 扩展 `crates/server/src/push_log.rs` 与 `api_admin.rs`：`push_logs` 落库写入 `content_full`，新增 `GET /api/messages/:id`（历史空值回退 `content_brief`）与 `POST /api/messages/:id/replay`（经 `delivery::send_once` 原渠道重发并写新终态日志）；编写单测验证长正文详情、历史回退与重发落库且 `cargo test push_log::` 全绿
- [x] 4.2 新增队列管理接口 `GET /api/queue`、`DELETE /api/queue/:id`、`POST /api/queue/drain`（路由集中于 `main.rs::dispatch`），并在 `push.rs` / `scheduler.rs` 暴露触发唤醒；编写查看、取消与手动 drain 单测并验证 `cargo test` 全绿

## 5. minijinja 模板引擎与富文本多渠道扩展（P1-4 / P1-6）

- [x] 5.1 升级 `crates/server/src/tmpl.rs` 为纯同步 `minijinja`（禁用文件加载器，缺失键渲染为空串，支持完整 JSON 类型、`if`/`for` 与点路径取值），增加 `format`（`text` | `markdown`）与保存前语法校验 `validate_syntax`（非法返回 400）；更新并扩展单测覆盖 Alertmanager 风格数组/数字渲染、兼容 `{{host}}`、缺失键空串、非法语法拒绝与 64KB 校验，验证 `cargo test tmpl::` 全绿
- [x] 5.2 扩展 `crates/server/src/channels.rs`：支持 `MessageFormat`（`Text` | `Markdown`）按渠道原生协议组装与优雅降级；新增 `discord`、`slack`、`pushplus`、`serverchan` 与同步 `smtp`（`lettre` + `rustls`）；同步扩展 `mask_config` 与 `restore_masked_config`（覆盖 `token`/`sendkey`/`password` 与 webhook URL 校验还原）；编写覆盖全部 13 种渠道脱敏/还原、基础路径变更不回填与 Markdown 降级的单测，验证 `cargo test channels::` 全绿

## 6. 失联告警 Heartbeat（P1-5）

- [x] 6.1 新增 `crates/server/src/heartbeat.rs` 并接入 `main.rs::dispatch` 与 `scheduler.rs`：实现 `heartbeats` CRUD（校验 `template_id` 绑定于 `task_id`、令牌仅存 SHA-256 哈希）、`token/regenerate`、公开 `GET/POST /hb/<token>`（非法返回 401、有效刷新 `last_ping_at`）以及失联 `down`（不重复告警）与恢复 `recovered` 通知（复用现有 `Task` + `Template`）；编写完整单测并验证 `cargo test heartbeat::` 全绿

## 7. 安全补强、可观测与热备份（P2-7 / P2-9）

- [x] 7.1 在 `crates/server/src/api_auth.rs` 与 `main.rs::dispatch` 对会话守卫的非 GET `/api/*` 管理接口强制校验 `X-Requested-With` 头（缺失返回 403，外部 `/api/push` 与 `/hb/<token>` 不受影响）；在 `api_admin.rs` 的 `settings_put` 原子校验 `log_retention_days` 为 `1..=3650` 整数（非法返回 400 不部分写入）；同步更新 `tests/e2e.sh` 的 `J()` 携带 `X-Requested-With`；补齐 `auth::Lockout` 5 次锁定与成功重置单测并验证 `cargo test` 全绿
- [x] 7.2 新增 `crates/server/src/metrics.rs` 并在 `main.rs::dispatch` 挂载 `GET /metrics`（OpenMetrics 文本格式，含推送计数/队列深度/心跳异常数，默认公开只读，设 `HB_METRICS_TOKEN` 后校验 `Bearer`）；在 `api_admin.rs` 新增 `GET /api/settings/backup`（`VACUUM INTO` 临时文件导出、释放锁后返回并在 Drop 清理临时文件）；编写 `/metrics` 鉴权与热备份 SQLite 可读性及临时文件清理单测，验证 `cargo test` 全绿

## 8. 跨平台 Rust HTTP 集成测试（P2-8）

- [x] 8.1 按需抽出薄库入口（如 `crates/server/src/lib.rs`）并在 `crates/server/tests/http_e2e.rs` 编写基于本地随机端口 `tiny_http` 与模拟 webhook 接收器的跨平台集成测试，覆盖登录、CSRF 403、渠道脱敏、模板 `minijinja`、任务/降级/静默/去重、同步+异步重试、心跳超时+恢复、队列管理、日志详情+重发、`/metrics` 与热备份主链路；在当前 Windows 环境运行 `cargo test --test http_e2e` 全绿

## 9. 前端组件拆分与界面联调

- [x] 9.1 将 `web/src/App.vue` 拆分为 `web/src/components/` 下的轻量纯 JS `.vue` 文件（保持无 `vue-router`/`pinia`）：`api()` 自动携带 `X-Requested-With: XMLHttpRequest`；补齐单定时/队列管理页（查看/取消/立即触发）、日志完整详情与一键重发、任务降噪策略（去重冷却/静默时段）与备用渠道绑定、模板 `format` 与语法错误提示、失联告警 `Heartbeat` 页、5 个新渠道配置表单与脱敏提示、设置页在线热备份下载按钮
- [x] 9.2 在 `web/` 执行 `npm run build` 更新入库的 `web/dist`，确认构建零报错且产物仍为单份内嵌静态资源

## 10. 设计文档更新与全量预算验收

- [x] 10.1 更新 `docs/自研消息网关设计文档.md`（升级至 v0.12）、`README.md` 与 `README.en.md`（中英同步）：记录新依赖论证、模块 DAG、增量表结构、`minijinja` 与 `X-Requested-With` 两项破坏性变更、13 种渠道与新端点说明
- [x] 10.2 运行 `cargo test` 验证全部单元测试与跨平台 HTTP 集成测试通过且 **0 编译警告**
- [x] 10.3 运行 `cargo build --release` 验证构建成功且 **0 警告**；实测 `target/release/hummingbird.exe` 体积（核对 `< 20 MB` 硬线与 `~7 MB` 实务目标，若偏高记录 `cargo tree` 原因）并回填实测值到设计文档验收清单

## Workflow follow-up

- 审阅全部实现与实测预算数据后，归档 `expand-gateway-capabilities` 并将 8 份 delta specs 合并进 `openspec/specs/`。
- 如具备 macOS/Linux 环境，补跑一次 `bash tests/e2e.sh` 核对 release 常态空闲 RSS（`< 16 MB`）。
