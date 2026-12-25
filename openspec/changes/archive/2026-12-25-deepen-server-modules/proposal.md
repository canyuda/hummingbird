# Proposal

## Why

架构审查（2026-12-25）在 `crates/server/src/` 识别出 7 项真实的 `shallow` 摩擦与缺陷：`tasks_test` 在网络发送期间全程占住全局 SQLite `Mutex` 阻塞全库；`tasks_update` 与 `templates_update` 跳过校验并对外键/唯一约束直接 `.unwrap()`，在 release（`panic = "abort"`）下可打死整进程；首条“渠道缺失”日志漏回填 `batch_id`、过期异步重试 `retries` 写死为 `0`；重试默认值在后端与前端复制 6 份靠注释同步；`SECRET_KEYS` 脱离 `channels.rs` 字段定义产生死字段且漏脱敏通用 webhook `url` 与 `proxy` 凭据；`push.rs` 反向依赖 `api_admin::template_defaults`；`channels::send` 前没有 `seam`，同步/异步重试成功路径在 Windows 本地无法单测（`e2e.sh` 仅覆盖 macOS/Linux 且测的是 debug 构建）。现在一次性深化这些核心 `module`，可以把安全不变量、锁纪律与测试表面收束到各自唯一的 `seam`。

## What Changes

- **深化渠道投递 `module`（`delivery.rs`，#c1）**：统一短锁读启用渠道、锁外网络发送、同步退避循环与异步单次推进；修复 `tasks_test` 持全局 SQLite `Mutex` 跨网络发送的阻塞缺陷；在 `AppState` 上引入 `ChannelSender` `seam`，挂接生产 HTTP `adapter`（调用 `channels::send`）与测试脚本假 `adapter`，使成功/重试/耗尽路径可在本地离线单测。
- **深化任务聚合 `module`（`task.rs`，#c2）**：单事务创建与更新任务和绑定，统一校验模板/渠道存在性（返回 400）并将唯一约束冲突映射为 409（同时修复 `templates_update` 唯一约束 `.unwrap()`）；合并 5 种绑定查询为统一解析；修复多绑定任务省略 `template` 时落空返回 403 空名的缺陷，改为返回 **400**（Q4a）；集中 token 签发/轮换/校验（仅存 SHA-256 哈希）。
- **深化推送日志 `module`（`push_log.rs`，#c3）**：收敛 3 处重复 `INSERT INTO push_logs` 为统一批次记录器（80 字摘要与首行 `batch_id` 回填覆盖所有落库行，含 `channel missing/disabled`）；统一过期异步重试日志 `retries = attempts - 1`（Q4b）；统一日志保留天数默认值（`"90"` 天）、懒触发清理与管理台查询口径。
- **深化重试策略 `module`（`retry.rs`，#c4）**：将默认值、边界、解析/校验/规范化、指数退避与“第 k 次失败后继续等待还是终态”纯状态机收拢到单一 `in-process` `module`；`GET /api/tasks` 始终回传规范化 `retry` 对象而非 `{}` 兜底；`db.rs` 从单一常量构建 `DEFAULT`。
- **深化渠道凭据脱敏（`channels.rs`，#c5）**：按渠道类型声明敏感字段并删去死字段（`access_token`、`corp_secret`）；在 `channels.rs` 内提供成对的脱敏/还原逻辑，新增对 `webhook`/`url` 查询串及 `proxy` 凭据（`scheme://user:pass@host` → `scheme://***@host`）的脱敏；**仅在未脱敏基础 URL/host 未变更时**才还原旧查询串或代理凭据（Q4c）。
- **深化模板渲染 `module`（`tmpl.rs`，#c6）**：收拢默认值提取、变量合并（默认值 < 调用方变量）、`OutMessage` 组装与 64KB 体积上限校验；保留纯字符串变量语义（`non_string_values_ignored` 不变，Q4d）；消除 `push.rs` 对 `api_admin::template_defaults` 的反向依赖与 `variables_json` 冗余解析往返。
- **收敛裸 DB Mutex 访问（`db.rs`，#c7）**：私有化 `Db` 内部连接并暴露词法短锁 `interface`，从编译期显式收束剩余 CRUD 的持锁作用域（仍为单连接 + `Mutex`，无连接池）。
- **前端最小联动与领域词汇表**：清理 `web/src/App.vue` 中重复的 `RETRY_DEFAULT` 兜底依赖并适配收紧后的 `proxy`/`url` 脱敏占位符交互，重新执行 `npm run build` 更新入库的 `web/dist`；在仓库根目录惰性创建纯领域词汇表 `CONTEXT.md`（仅含领域术语，无实现细节）。

## Capabilities

### New Capabilities
- `channel-delivery`: 渠道出站投递、锁外发送、统一渠道缺失/停用结果，以及用于生产与离线测试的双 `adapter` `seam`。
- `task-management`: 任务/绑定单事务校验与更新、唯一约束 409 错误映射、统一绑定解析（含多绑定省略模板返回 400）及 token 生命周期管理。
- `push-logging`: 批次内终态日志记录（含首行 `batch_id` 回填）、统一保留天数默认与懒清理、日志与概览查询口径。
- `channel-security`: 与渠道类型定义同处的敏感字段声明，以及覆盖密钥、URL 查询串和 `proxy` 凭据的对称脱敏/还原规则。
- `template-rendering`: 模板默认值提取、变量合并（保留字符串语义）、消息渲染与 64KB 上限校验。

### Modified Capabilities
- `push-retry`: 变更 3 项规格行为——`GET /api/tasks` 回传规范化 `retry` 对象（不再回退 `{}`）；过期异步重试终态日志记录真实 `retries = attempts - 1`（而非写死 `0`）；补充纯状态转移与双 `adapter` 离线验证要求。

## Impact

- **新增文件**：`crates/server/src/retry.rs`、`crates/server/src/delivery.rs`、`crates/server/src/task.rs`、`crates/server/src/push_log.rs`、`CONTEXT.md`。
- **修改文件**：`crates/server/src/channels.rs`、`crates/server/src/tmpl.rs`、`crates/server/src/db.rs`、`crates/server/src/push.rs`、`crates/server/src/api_admin.rs`、`crates/server/src/main.rs`、`web/src/App.vue`、`web/dist/*`、`docs/自研消息网关设计文档.md`。
- **依赖与预算**：**零新增 Cargo 依赖**；严守 `AGENTS.md` 全部铁律（同步栈、无 async 运行时、常态空闲 RSS < 8 MB、二进制 < 15 MB、单连接 SQLite + `Mutex`、无常驻后台线程、路由集中于 `main.rs` `dispatch`）。
- **验证**：`cargo test` 全量离线覆盖全部 7 项 `module` 的 `interface`（含假 `adapter` 驱动同步/异步重试成功与耗尽）；`cargo build --release` 核对 0 warning 与二进制体积；保持 `tests/e2e.sh` 全部现有断言兼容。
