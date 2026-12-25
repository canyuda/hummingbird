# Tasks

> 按编号阶段顺序推进；每组完成后跑 `cargo test`，全绿再进入下一组。

## 1. 领域词汇表（Phase 0）

- [x] 1.1 在仓库根目录创建纯领域词汇表 `CONTEXT.md`（遵循简洁术语格式：定义 `Channel`、`Template`、`Task`、`Binding`、`PushLog`、`RetryPolicy`、`Delivery`，列出 `_Avoid_` 词，不含实现细节），并人工核对全文无函数名/表名/实现细节

## 2. 纯进程内 module 深化（Phase 1：#c4 / #c5 / #c6）

- [x] 2.1 新增 `crates/server/src/retry.rs`（#c4）：集中 `DEFAULT_JSON`、`MAX_LIMIT`、`BASE_MIN_MS`、`BASE_MAX_MS`、`DRAIN_BATCH`、`STALE_SECS`、`RetryPolicy`（`from_input` 严格校验 400 / `from_stored` 宽松回退并输出规范化对象）、`backoff_ms`、`next_after_failure` 状态机与 `expired_retries(attempts)`；编写覆盖默认值、边界拒绝、退避序列、状态转移与过期重试计数的单测，并验证 `cargo test retry::` 全绿
- [x] 2.2 深化 `crates/server/src/channels.rs`（#c5）：按渠道类型声明 `secret_keys` 与 `url_query_keys`（删除死字段 `access_token`、`corp_secret`），实现成对纯函数 `mask_config` 与 `restore_masked_config`（覆盖密钥 `"***"`、`webhook`/`url` 的 `?***` 基础路径校验还原、`proxy` 的 `scheme://***@host` 主机校验还原）；编写覆盖全部 8 种渠道类型、基础路径变更不回填与代理主机变更不回填的单测，并验证 `cargo test channels::` 全绿
- [x] 2.3 深化 `crates/server/src/tmpl.rs`（#c6）：新增 `extract_defaults`、`merge_vars`（`defaults < caller vars`）、`render_message`（组装 `OutMessage`）与 `MAX_MESSAGE_BYTES` / `validate_size`，保留既有纯字符串渲染契约（`non_string_values_ignored`）；编写对应单测并验证 `cargo test tmpl::` 全绿

## 3. 锁纪律、数据聚合与投递 module（Phase 2：#c7 / #c3 / #c2 / #c1）

- [x] 3.1 深化 `crates/server/src/db.rs`（#c7）：私有化 `Db` 内部 `Mutex<Connection>`，暴露词法短锁 `with_conn` 与事务封装 `with_tx`；`SCHEMA` 与 `migrate_columns` 的 `retry_json` 默认值改引用 `crate::retry::DEFAULT_JSON`；同步迁移现有 `api_auth.rs` 与 `main.rs` 的裸 `.0.lock().unwrap()` 调用并验证 `cargo check` 通过
- [x] 3.2 新增 `crates/server/src/push_log.rs`（#c3）：集中 `DEFAULT_RETENTION_DAYS = 90`、批次终态写入（统一 80 字 `content_brief` 与首行 `batch_id` 自动回填，覆盖 `channel missing/disabled` 与正常发送回执；异步终态独立成批）、`maybe_cleanup`、`list_messages` 与 `overview`；编写覆盖首条渠道缺失回填、全部渠道缺失非空 `batch_id`、默认 90 天清理与过滤 `total` 一致性的单测（临时 SQLite + Drop 自动清理），并验证 `cargo test push_log::` 全绿
- [x] 3.3 新增 `crates/server/src/task.rs`（#c2）：单事务 `create`/`update`（先校验 `retry` 与全部模板/渠道存在性返回 400，UNIQUE 冲突返回 409，零 `.unwrap()` panic 路径）、输出规范化 `retry` 的 `list`、集中 `regenerate_token`/`auth_token`（仅存 SHA-256 哈希）与统一 `resolve_binding`（空模板单绑定自动选中、多绑定返回 400、未绑定返回 403）；同步修复 `api_admin::templates_update` 的 UNIQUE 冲突返回 409；编写覆盖坏 `template_id` 回滚、越界 `retry` 不部分写入、重名 409、token 轮换及多绑定省略模板返回 400 的单测并验证 `cargo test task::` 全绿
- [x] 3.4 新增 `crates/server/src/delivery.rs`（#c1）：定义 `ChannelSender` trait、生产 `RealChannelSender` `adapter`（转调 `channels::send`）与测试 `FakeChannelSender` `adapter`；实现短锁读渠道（`include_disabled` 参数）、锁外 `send_once`、同步退避 `deliver_with_sync_retry` 与统一 `DeliveryOutcome` 序列化；在 `AppState` 装配 `sender: Arc<dyn ChannelSender>`，验证 `cargo check` 无 warning
- [x] 3.5 瘦身 `crates/server/src/push.rs`、`crates/server/src/api_admin.rs` 与 `crates/server/src/main.rs`：接入 `retry`/`delivery`/`task`/`push_log`/`tmpl`/`channels`（删除 `push.rs` 对 `api_admin::template_defaults` 的反向依赖、`api_admin.rs` 中的 `SECRET_KEYS` 与重复 `mask_config`/还原代码、`api_admin.rs` 中重复 `"90"` 默认值，修复 `tasks_test` 持锁跨网络发送问题，修复 `drain` 过期行记录 `expired_retries(attempts)`）；将原 `push::retry_tests` 替换为基于 `FakeChannelSender` 的 `interface` 行为测试（同步重试 2 败 1 胜 `retries=2`、同步耗尽 `retries=max`、异步入队→drain 成功 `retries=1`、过期行真实 `retries = attempts - 1`、乐观占位并发跳过、`tasks_test` 发送回调内可成功获取 `db.with_conn` 不阻塞），并验证 `cargo test` 全绿

## 4. 前端最小联动与设计文档更新（Phase 3）

- [x] 4.1 更新 `web/src/App.vue`：`editTask` 直接使用后端规范化回传的 `t.retry`（保留新增表单初始默认）；渠道编辑表单补充简短提示说明留空/保持 `***`、`?***` 与 `scheme://***@host` 仅在基础地址未变时保留原凭据；在 `web/` 执行 `npm run build` 更新入库的 `web/dist` 并确认 `web/dist/index.html` 与 `assets/` 已刷新
- [x] 4.2 更新 `docs/自研消息网关设计文档.md`：记录本次 7 项 `deep` `module` 结构、依赖 DAG、脱敏收紧规则（`url` 查询串与 `proxy` 凭据）、多绑定省略模板 400 与过期 `retries = attempts - 1` 行为变更；核对文档描述与代码一致

## 5. 集成验证与预算核对（Phase 4）

- [x] 5.1 运行 `cargo test` 确认全量单元测试通过且 **0 编译警告**
- [x] 5.2 运行 `cargo build --release` 确认构建成功、**0 警告**，并检查 `target/release/hummingbird.exe` 体积远低于 15 MB 预算（记录实测值）
- [x] 5.3 对照 `tests/e2e.sh` 全部 65 项断言逐项核对 JSON 字段、状态码与错误文本兼容性（注明 Windows 本地无法执行 `e2e.sh` 的前提与已由离线单测替代验证的路径）

## Workflow follow-up

- 审阅全部实现与验证结果后，将本变更归档并将 delta specs 合并进 `openspec/specs/`（新建 `channel-delivery`、`task-management`、`push-logging`、`channel-security`、`template-rendering` 基线规格，更新 `push-retry`）。
- 如条件允许，在 macOS/Linux 环境补跑一次 `bash tests/e2e.sh` 并记录 release 空闲 RSS 实测值。
