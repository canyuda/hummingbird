# Design

## Context

动机与问题背景见 [proposal.md](proposal.md)（Why）；可观测行为契约见 `specs/*/spec.md`。当前后端全部代码位于 `crates/server/src/`，其中 `push.rs`（936 行）与 `api_admin.rs`（759 行）承载了绝大多数重复逻辑与跨 `seam` 泄漏，且 release 构建启用了 `panic = "abort"`，任何对用户输入路径的 `.unwrap()` 失败都会终止整个进程。

所有设计严格受限于 `AGENTS.md` 铁律：同步栈（`tiny_http` + `std::thread` + `ureq` + `rusqlite`）、零新增 Cargo 依赖、单连接 SQLite + `Mutex`（无连接池）、无常驻后台线程、路由集中于 `main.rs::dispatch`、任务 token 仅存 SHA-256 哈希、常态空闲 RSS < 8 MB 且二进制 < 15 MB。

## Goals / Non-Goals

**Goals:**
- 将 7 项架构审查候选项（`#c1`–`#c7`）落成职责单一、依赖单向无环（DAG）的 `deep` `module`。
- 把锁纪律、事务原子性、凭据脱敏、批次键回填与重试状态转移收束到各自的单一 `locality` 点，从结构上消除重复与注释约定。
- 在 `AppState` 上建立由生产 HTTP `adapter` 与测试脚本假 `adapter` 支撑的 `ChannelSender` `seam`，让同步/异步重试成功与耗尽路径在 Windows 本地通过 `cargo test` 完整验证。
- 最小化前端 `web/src/App.vue` 联动并同步重建入库的 `web/dist`。
- 在根目录建立纯领域词汇表 `CONTEXT.md`（不含实现细节）。

**Non-Goals:**
- 不引入 async 运行时、连接池、新依赖 crate 或前端框架/路由库。
- 不改变 `main.rs::dispatch` 集中路由方式，也不为简单 CRUD（如 `settings_get`、`channels_delete`）强造透传 repository `module`。
- 不改变既有 SQLite 表结构（无 DDL 迁移；仅将 `db.rs` 中的 `retry_json` 默认值改为引用 `retry::DEFAULT_JSON`）。
- 不改变 `tmpl.rs` 的纯字符串变量渲染契约（Q4d）。

## Decisions

### 已确认决策总表（Round 1 全部按推荐确认）

| # | 决策 | 选择 | 理由 / 被否决备选 |
|---|---|---|---|
| Q1 | 改动范围 | `#c1`–`#c7` 后端全做 + `App.vue` 最小联动与 `web/dist` 重建 | 保持后端与前端一致，顺便去掉前端冗余兜底假设；不选纯后端或跳过 `#c7` |
| Q2 | 文件布局 | 新增 `retry.rs`、`delivery.rs`、`task.rs`、`push_log.rs`；就地深化 `channels.rs`、`tmpl.rs`、`db.rs` | 每领域 1 文件 1 `deep` `module`，`locality` 最优；不把所有逻辑堆回 `push.rs` |
| Q3 | `ChannelSender` `seam` 位置 | 挂在 `AppState`（`Arc<dyn ChannelSender + Send + Sync>`） | 让 `do_push`、`drain`、`tasks_test`、`channels_test` 走同一 `interface` 测试，符合 "the interface is the test surface"；不透传闭包给每个调用方 |
| Q4a | 多绑定省略 `template` | 返回 **400** 要求显式指定 | 与 `push.rs:670` 原注释一致，消除落空返回 403 空名的误导 |
| Q4b | 过期重试日志 `retries` | 记录真实 **`attempts - 1`** | 与其余终态路径口径统一；未重试即过期仍为 `0` |
| Q4c | 渠道脱敏与还原收紧 | 覆盖 `webhook`/`url` 查询串、`proxy` userinfo，删死字段，校验基础地址未变才还原 | 堵住通用 `url`/`proxy` 凭据泄露与 `?***` 误回填旧 URL 的 bug |
| Q4d | 模板非字符串变量 | 保留纯字符串语义（`non_string_values_ignored`） | 遵守现有单测契约，避免破坏性行为变化 |
| Q5 | 领域词汇表 | 根目录惰性创建 `CONTEXT.md` | 统一 `Channel`/`Template`/`Task`/`Binding`/`PushLog`/`RetryPolicy`/`Delivery` 术语，无实现细节 |
| Q6 | 实施节奏 | 按依赖序单轮连续完成（Phase 0 → 1 → 2 → 3 → 4 → 5） | `#c1`–`#c7` 互相咬合，一次收口减少过渡代码 |

### 模块划分与依赖方向（严格 DAG）

```text
main.rs (dispatch / AppState 装配 / reset-password)
  ├── api_auth.rs
  ├── api_admin.rs (参数解析与响应装配)
  └── push.rs      (外部推送入口编排 + drain 临时线程触发)
         ├── task.rs      (#c2 Task + Binding + Token 聚合)
         ├── delivery.rs  (#c1 短锁读渠道 + 锁外发送 + 同步/异步推进)
         ├── push_log.rs  (#c3 批次终态写入 + 懒清理 + 查询)
         ├── retry.rs     (#c4 纯 in-process 重试策略与状态机)
         ├── tmpl.rs      (#c6 默认值提取 + 变量合并 + 渲染 + 64KB 校验)
         ├── channels.rs  (#c5 渠道实现 + 敏感字段声明 + 脱敏/还原)
         └── db.rs        (#c7 单连接 Mutex 私有化 + 词法短锁)
```

- **切断反向依赖**：`push.rs` 不再引入 `api_admin::*`；`template_defaults` 移入 `tmpl.rs`。
- **HTTP 响应小泄漏顺带收口**：`push.rs` 与 `api_admin.rs` 共用 `delivery.rs` 与 `push_log.rs` 的结果结构组装，避免 5 处手拼不同键集的 `results[]` JSON。

### 关键 module 设计要点

1. **`retry.rs`（#c4，`in-process`）**
   - 单一常量：`DEFAULT_JSON`（`db.rs` SCHEMA 与 `migrate_columns` 通过常量/格式化构造，消除 6 份重复字符串）、`MAX_LIMIT = 10`、`BASE_MIN_MS = 100`、`BASE_MAX_MS = 60_000`、`DRAIN_BATCH = 20`、`STALE_SECS = 3600`。
   - `RetryPolicy` 结构体承载 `enabled`/`max`/`mode`/`base_ms`，提供严格校验（`from_input` 越界报错 400）与宽松读取（`from_stored` 逐字段回退默认并供 `GET /api/tasks` 序列化回传规范化对象）。
   - 纯状态转移：`next_after_failure(attempts_so_far) -> RetryDecision`（`Wait { delay_ms, next_attempt }` 或 `Exhausted { retries }`），供同步循环与异步 `drain` 共用同一份 `retries` 与退避计算；同时提供 `expired_retries(attempts) -> i64` 返回 `(attempts - 1).max(0)`。

2. **`channels.rs`（#c5，`in-process` 脱敏/还原 + 保留现有 `deep` 发送）**
   - 保留 `send(channel_type, config, msg) -> Receipt` 这一已有 `deep` `interface`。
   - 在 `channels.rs` 内按渠道类型集中声明 `secret_keys(channel_type) -> &'static [&'static str]` 与 `url_query_keys(channel_type) -> &'static [&'static str]`（如 `dingtalk_bot`/`feishu_bot` → `["secret"]` + `["webhook"]`、`wecom_bot` → `[]` + `["webhook"]`、`wecom_app` → `["secret"]`、`telegram` → `["bot_token"]`、`bark` → `["key"]`、`ntfy` → `[]`、`webhook` → `[]` + `["url"]`），删去死字段 `access_token` 与 `corp_secret`。
   - 提供成对纯函数 `mask_config(channel_type, &Value) -> Value` 与 `restore_masked_config(channel_type, &Value, &Value) -> Value`：
     - 纯密钥：非空脱敏为 `"***"`；回写等于 `"***"` 时还原旧值（旧值不存在则移除占位符）。
     - URL 查询串：含 `?` 时输出 `base?***`；回写以 `?***` 结尾时，仅当 `new_base == old_base` 才还原旧 URL，否则保留新输入（避免改基础路径残留 `?***` 时误回填旧 URL）。
     - `proxy` 凭据：解析 `scheme://userinfo@host...`（`://` 后第一个 `/` 之前若含 `@`），脱敏为 `scheme://***@host...`；回写含 `scheme://***@` 时，仅当 `scheme` 与 `@` 之后部分与原值一致才还原原 `proxy`，否则保留新输入。

3. **`tmpl.rs`（#c6，`in-process`）**
   - 保留 `render(template, vars)` 字符串核心与 `non_string_values_ignored` 契约。
   - 新增 `extract_defaults(vars_json_str) -> Map`、`merge_vars(defaults, caller_vars) -> Value`、`render_message(title_tpl, body_tpl, vars_json, caller_vars) -> OutMessage` 与 `MAX_MESSAGE_BYTES = 64 * 1024` / `validate_size(&OutMessage) -> Result<(), &'static str>`。
   - 消除 `load_template` 中 `variables_json` 的“解析→转字符串→再解析”往返。

4. **`db.rs`（#c7，`local-substitutable`）**
   - 将 `pub struct Db(Mutex<Connection>);` 字段私有化（不再 `pub`），提供：
     - `with_conn<R>(&self, f: impl FnOnce(&Connection) -> R) -> R`：词法短作用域持锁，闭包返回即释放，阻止调用方把锁 guard 跨出作用域或传进网络发送循环。
     - `with_tx<R, E>(&self, f: impl FnOnce(&Transaction<'_>) -> Result<R, E>) -> Result<R, E>`：单锁内开启 `unchecked_transaction`，`Ok` 提交、`Err` 自动回滚，杜绝半成品写入。
   - `SCHEMA` 与 `migrate_columns` 的 `retry_json` 默认值引用 `crate::retry::DEFAULT_JSON`。

5. **`push_log.rs`（#c3，`local-substitutable`）**
   - 单一常量 `DEFAULT_RETENTION_DAYS = 90`（`api_admin::SETTING_DEFAULTS` 复用）。
   - `BatchRecorder`（或 `record_in_batch`）封装 80 字 `content_brief`、`user_id = 1` 与首行 `batch_id` 自动回填，**覆盖 `channel missing/disabled` 与正常发送回执**；异步终态使用独立单条记录（`batch_id = 自身 id`）。
   - 收拢 `maybe_cleanup(db)`、`list_messages(db, query)` 与 `overview(db)`，确保 `total` 过滤条件与 `pending_retries` 统计口径同处一个 `module`。

6. **`task.rs`（#c2，`local-substitutable`）**
   - 统一 `Task` / `Binding` / token 生命周期：
     - `create(db, name, bindings, retry_opt) -> Result<CreatedTask, TaskError>`：单个 `with_tx` 内校验模板/渠道存在性（缺失→400）、`retry::from_input`（越界→400）、插任务（UNIQUE→409）、插绑定。
     - `update(db, id, patch) -> Result<(), TaskError>`：单个 `with_tx` 内先校验 `retry` 与全部 `bindings` 引用存在性（缺失→400，不先删旧绑定），更新 `name`/`enabled`/`retry_json`（UNIQUE→409），整体替换绑定；任务不存在返回 404。
     - `list(db)`：输出规范化 `retry`（`RetryPolicy::from_stored`）与展开后的绑定列表。
     - `regenerate_token(db, id)` 与 `auth_token(db, token)`：集中 `gen_task_token` + `sha256_hex` + 前 8 位前缀与惰性 `token_last_used_at` 更新。
     - `resolve_binding(db, task_id, template_ref) -> Result<ResolvedBinding, ResolveError>`：合并原 `load_template` + 二次查 `channel_ids_json` + `resolve_implicit_template`；当 `template_ref` 为空时，恰有 1 条绑定则选中，绑定数 > 1 返回 `400`（`template required`），绑定数 == 0 返回 `403`。
   - 同步修复 `api_admin::templates_update` 的 UNIQUE 约束冲突，返回 409 而非 `.unwrap()` panic。

7. **`delivery.rs`（#c1，`ports & adapters`）**
   - 定义 `pub trait ChannelSender: Send + Sync { fn send(&self, channel_type: &str, config: &Value, msg: &OutMessage) -> Receipt; }`。
   - 两个真实 `adapter`：
     - 生产：`RealChannelSender` 直接转调 `channels::send`。
     - 测试：`FakeChannelSender` 按调用计数返回预设 `Receipt` 序列（并支持记录调用次数与入参）。
   - `AppState` 持有 `pub sender: Arc<dyn ChannelSender>`（生产装配 `RealChannelSender`，单测注入 `FakeChannelSender`）。
   - 核心流程：
     - `load_channel(db, id, include_disabled) -> Option<LoadedChannel>`（短锁读库并解析 `config_json`，立刻放锁）。
     - `send_once(db, sender, id, include_disabled, msg) -> DeliveryOutcome`（`channels_test` 传 `include_disabled = true`，`tasks_test` 传 `false`，均在锁外调用 `sender.send`，彻底修复 `tasks_test` 阻塞全库的 bug）。
     - `deliver_with_sync_retry(sender, channel, msg, policy) -> DeliveryOutcome`（在既有每渠道短命线程内驱动 `RetryPolicy::next_after_failure`，累计 `cost_ms`）。
     - `DeliveryOutcome` 集中序列化单渠道 `results[]` 条目，消除 5 处不同键集的手拼 JSON。
   - `push.rs` 保留 HTTP 入口解析、`do_push` 编排与 `trigger_drain`/`drain`（使用 `RetryPolicy::expired_retries` 与 `delivery::send_once` + `push_log`）。

8. **前端最小联动（`web/src/App.vue` + `web/dist`）**
   - `editTask` 直接使用后端回传的规范化 `t.retry`（保留简洁表单初始值用于“新增任务”），消除旧任务无 `retry` 的兜底假设。
   - 渠道表单检查 `proxy` 与 `url` 占位符提示：保存逻辑已原样透传未修改字段，仅补充简短说明或确认 `proxy` 从 `c.config.proxy` 正确回填与回写不丢失脱敏占位符，随后执行 `cd web && npm run build` 更新入库的 `web/dist`。

### 测试策略（Replace, don't layer）

- **替换而非叠加**：旧的直接查 `push_logs` 裸 SQL 或硬编码 `"nope"` 渠道类型的浅层辅助逻辑逐步收敛为针对新 `module` `interface` 的行为测试。
- **零公网/零 HTTP 服务单测**：
  - `retry.rs`：默认值、解析回退、边界拒绝、退避序列、`next_after_failure` 状态机、`expired_retries`。
  - `channels.rs`：8 种渠道 `mask_config` / `restore_masked_config` 往返、查询串基础路径变更不回填、`proxy` userinfo 脱敏与主机变更不回填、无敏感字段原样保留。
  - `tmpl.rs`：默认值提取、合并覆盖、纯字符串契约（`non_string_values_ignored`）、64KB 体积上限。
  - `push_log.rs`：首条缺失渠道 `batch_id` 回填、全部缺失非空 `batch_id`、默认 90 天清理、过滤 `total` 一致性。
  - `task.rs`：`create`/`update` 原子回滚（坏 `template_id` / 坏 `channel_id` / 越界 `retry` / 重名 409）、token 轮换、多绑定省略 `template` 返回 400、单绑定自动选中。
  - `delivery.rs` / `push.rs`（注入 `FakeChannelSender`）：同步重试前 2 次失败第 3 次成功（`ok`、`retries=2`）、同步耗尽（`failed`、`retries=max`）、异步入队→drain 成功（`ok`、`retries=1`）、过期行真实 `retries = attempts - 1`、乐观占位并发跳过、`tasks_test` 在慢发送期间不持有 DB 锁（在假 `adapter` 回调内尝试 `db.with_conn` 验证不死锁）。
- **测试清理**：`test_state()` 创建的临时 SQLite 文件通过轻量 Drop guard 自动清理，并保留 `cargo test` 并行安全。

## Risks / Trade-offs

- **[Risk] 通用 webhook `url` 与 `proxy` 新增脱敏可能影响用户误改 URL 后以为凭据还在** → **Mitigation**：仅当基础路径 / host 完全未变时才还原旧值，避免凭据错配到新地址；在渠道编辑弹窗补充简短提示；`tests/e2e.sh` 现有无查询串 `url` 断言保持兼容。
- **[Risk] `tasks_test` 改为锁外发送后，测试结果中若渠道被并发删除** → **Mitigation**：已读出的快照发送完返回本次测试结果即可，与 `do_push` 语义一致；渠道测试/任务测试均不做重试。
- **[Risk] `db.rs` 私有化连接字段导致全库 52 处调用改动面较广** → **Mitigation**：先落地 `retry.rs`/`channels.rs`/`tmpl.rs`，再统一切换 `db.rs` 与上层 `push_log.rs`/`task.rs`/`delivery.rs`，一次编译检查即可静态验证无遗漏。
- **[Risk] 本机 Windows 无法运行 `tests/e2e.sh`（缺少 `lsof`/`/tmp`）** → **Mitigation**：通过 `FakeChannelSender` 在 `cargo test` 中完整覆盖原仅由 `e2e.sh` 覆盖的重试成功/耗尽/脱敏/任务更新路径，并逐项人工核对 `tests/e2e.sh` 中的断言 JSON 字段与状态码零回退。

## Migration Plan

- 无需数据库迁移脚本（表结构未变）；新二进制可直接使用现有 `hummingbird.db` 启动。
- 回滚方式：直接换回旧版二进制即可，数据完全兼容。
