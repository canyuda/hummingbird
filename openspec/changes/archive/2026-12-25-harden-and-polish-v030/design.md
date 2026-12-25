# Design

## Context

动机与范围见 [proposal.md](proposal.md)；可观测行为契约见 8 份 delta specs。当前基线为 `v0.2.0`（`PRAGMA user_version = 2`，`4.14 MB` Windows x64 release 二进制，62 个单元测试 + `http_e2e.rs` 全绿，零 `tokio` / async 运行时，唯一常驻 `Condvar` 单定时线程）。本变更全程**零新增 Cargo 依赖、零数据库 Schema 迁移、零新增常驻线程**。

## Goals / Non-Goals

**Goals:**
- 修复 `v0.2.0` 已确认的 6 类真实隐患与性能/内存短板，并补齐监控直连、草稿预览、日志检索、全局维护模式、会话管理、并发护栏、渠道高级参数与配置 JSON 导入导出。
- 维持既有单向 DAG 模块边界与 `deep` `module` 风格，不改变“任务 token 仅存 SHA-256 哈希、调用方不能指定渠道、路由集中于 `lib.rs::dispatch`”的核心不变量。

**Non-Goals:**
- 不引入任何新 crate、WebSocket/SSE 长连接、表结构 v3 迁移或前端 `vue-router`/`pinia`。
- 不在日志搜索 `q` 中扫描 64KB `content_full`，避免树莓派上换入大量数据库页。

## Decisions

### 已确认决策总表（D1–D6）

| # | 决策 | 选择 | 理由 / 被否决备选 |
|---|---|---|---|
| D1 | 第三方直连 `POST` | `POST /api/push?template=&dedup_key=` 中 **query 优先于 body**；同时开放 **`POST /push/<token>?template=&dedup_key=`** | 防止监控原始 JSON 自带同名字段冲突，兼容无 Bearer Header 的工具 |
| D2 | Webhook 扩展 | `headers` 按**敏感头名**（含 `auth`/`token`/`key`/`secret`/`cookie`/`pass`，不区分大小写）脱敏为 `"***"` 并对称还原；`secret` 输出 `X-Hummingbird-Signature: sha256=<hex>` | 普通头如 `X-Env: prod` 保持排障可读 |
| D3 | 删除被引用的渠道 | `DELETE /api/channels/:id` 被任一任务主/备渠道引用时返回 `409 Conflict` | 与 `templates_delete` 保持一致，避免任务残留悬挂 ID |
| D4 | 日志搜索与预览 | `GET /api/messages?q=` 匹配 `title`/`content_brief`/`error`；新增免保存 `POST /api/templates/preview` | 保护树莓派 IO/内存，提升 Jinja2 编写体验 |
| D5 | 维护模式与会话 | `settings` KV 存储（`maintenance_mode` + `maintenance_until`），关闭即刻重投 `maintenance deferred`；会话复用 `sessions` 表与 `rowid`，禁踢当前会话（400） | 零表迁移、零长连接、零额外常驻线程 |
| D6 | 配置 JSON 导入导出 | `GET /api/settings/export` 默认脱敏（`?include_secrets=1` 可选）；`POST /api/settings/import` 单事务原子校验，默认 `mode="skip"`，返回新建任务/心跳一次性 token | 任一项语法或引用非法时整批 400 回滚 |

### 关键模块技术设计

1. **流式热备份（`lib.rs` / `api_admin.rs`）**
   - 将 `dispatch`、`route` 与 `settings_backup` 返回类型统一改为 `ResponseBox = tiny_http::Response<Box<dyn Read + Send>>`（普通 JSON/静态资源装箱 `Cursor<Vec<u8>>`）。
   - `TempFileStream { file: File, _guard: TempBackupFile }` 实现 `Read`，挂入 `Response::new(..., Some(file_len))`；响应传输结束或客户端中断导致 `Box` 被 `Drop` 时，先关闭 `File` 再由 `TempBackupFile::Drop` 删除临时文件，实现 **O(1) 堆内存（~8KB 缓冲）**。

2. **并发护栏（`lib.rs` / `config.rs`）**
   - `Config` 新增 `max_concurrency: usize`（`HB_MAX_CONCURRENCY`，默认 `64`，`< 1` 回退默认）与 `trust_proxy: bool`（`HB_TRUST_PROXY=1` 或 `true`）。
   - `InflightTracker::try_enter(self: &Arc<Self>, limit: usize) -> Option<OwnedInflightGuard>`：在 `accept` 循环**派生线程之前**原子检查与占位；若已满则在主线程直接回写 `503 Service Unavailable`，零额外线程开销。

3. **请求体校验与可信反代 IP（`http.rs`）**
   - `take_ctx(req, trust_proxy: bool)` 引入 `BodyState { Empty, Json(Value), InvalidJson, TooLarge }`（`raw.len() > MAX_BODY` 置 `TooLarge`；非空 `serde_json::from_slice` 失败置 `InvalidJson`）。
   - 在 `dispatch` 层：对 `BodyState::TooLarge`（豁免 `/hb/*` 与空体）直接返回 `413`；对 `/api/*` 收到 `BodyState::InvalidJson` 直接返回 `400`。
   - `trust_proxy = true` 时按 `X-Real-IP`（trim 非空）→ `X-Forwarded-For` 首段 IP 解析，否则固定取 `remote_addr().ip()`。

4. **渠道修复、高级参数与脱敏（`channels.rs`）**
   - `wecom_app`：`corp_secret=` → `corpsecret=`；缓存键改为 `(corpid, sha256_hex(secret))`。
   - `dingtalk_bot`：若 `webhook` 含 `?` 则拼 `&timestamp=...`，否则拼 `?timestamp=...`。
   - `webhook_channel`：读取 `config.headers`（过滤含 `\r`/`\n` 的键值及 `Host`/`Content-Length`/`Transfer-Encoding`），序列化最终 JSON 字符串字节后，若配置 `secret` 则用 `hmac_sha256_hex` 计算 `X-Hummingbird-Signature: sha256=<hex>`，通过 `.send_string(&payload_str)` 发送并确保签名字节与线上字节完全一致。
   - 可选高级参数：`bark`（`group`/`sound`/`level`/`icon`/`url`）、`ntfy`（`Authorization: Bearer <token>`、`priority`/`tags`）、`telegram`（`message_thread_id`/`disable_notification`）；`smtp` 在 `MessageFormat::Markdown` 下构造 `MultiPart::alternative_plain_html`，经轻量零依赖 `markdown_to_safe_html`（先 HTML 转义 `<>&"` 再映射 `#`/`**`/`\n`）生成安全 HTML。
   - 脱敏/还原：`secret_keys` 为 `ntfy` 新增 `"token"`、为 `webhook` 新增 `"secret"`；新增 `is_sensitive_header_name(name)` 对 `webhook.headers` 敏感头值对称打码 `"***"` / 还原旧值。

5. **维护模式与推送直连（`push.rs` / `task.rs` / `api_admin.rs`）**
   - `settings` 校验并存储 `maintenance_mode`（`off|drop|defer`）与 `maintenance_until`（空串或 `%Y-%m-%d %H:%M:%S` / RFC3339 UTC 规范化）。
   - `do_push` 在去重冷却检查之后、`quiet_hours` 之前查询生效中的维护模式（若 `maintenance_until` 已过期则视同 `off`）：`drop` 返回 `silenced`（不调 `dedup.mark`）；`defer` 写入 `retry_queue`（`kind = 'deferred'`, `last_error = 'maintenance deferred'`，唤醒定时线程）并返回 `deferred`。
   - `settings_put` 当 `maintenance_mode` 切回 `"off"` 时，事务内将 `last_error = 'maintenance deferred'` 的行 `next_retry_at` 置为 `datetime('now')` 并在提交后调用 `state.scheduler.wake()`。
   - `POST /api/push` 解析 URL query 中的 `template` 与 `dedup_key` 覆盖 body 同名字段；新增 `POST /push/<token>` 复用 `api_push` 的 JSON body 解析但改用路径令牌校验（无 Bearer 要求）。

6. **引用完整性与活跃会话（`task.rs` / `api_admin.rs` / `api_auth.rs` / `auth.rs`）**
   - `templates_delete` 同时查 `task_bindings` 与 `heartbeats`（任一 > 0 返回 `409`）；`task::update` 在删旧绑定前校验所有被 `heartbeats` 引用的 `(task_id, template_id)` 仍存在于新 `bindings`（否则返回 `409` 回滚）。
   - `channels_update` 校验存在性（404）与非空 `name`（400），忽略 `type`；`channels_delete` 扫描 `task_bindings` 的 `channel_ids_json` 与 `fallback_channel_ids_json`（匹配到 `id` 即返回 `409`）。
   - `auth::Lockout::prune_expired()` 在 `spawn_scheduler` 每小时 housekeep 中调用。
   - `api_auth.rs`：`sessions_list` 查询 `rowid, ip, user_agent, expires_at, token_hash`（比对当前 hash 得 `is_current`，不输出 `token_hash`）；`sessions_delete(id)` 禁止删当前会话（400），不存在返回 404；`sessions_delete_others` 删 `user_id = ?1 AND token_hash != ?2`。

7. **日志查询与配置 JSON 导入导出（`push_log.rs` / `api_admin.rs`）**
   - `push_log::list_messages` 支持 `q`（`LIKE ?n ESCAPE '\'` 匹配 `title`/`content_brief`/`error`）；`overview` 全部 `push_logs` 查询补齐 `user_id = 1` 并新增 `heartbeats_total` / `heartbeats_down`。
   - `settings_export` 输出 `{version: 1, exported_at, settings, channels, templates, tasks, heartbeats}`（渠道默认经 `mask_config`，传 `?include_secrets=1` 时导出明文；任务绑定以 `template_name` + `channel_names` 跨库无 ID 依赖表达；心跳以 `task_name` + `template_name` 表达）。
   - `settings_import` 在单个 `db.with_tx` 内按 `settings → channels → templates → tasks → heartbeats` 顺序校验与写入：`mode = "skip"` 跳过重名；任意语法/字段/引用错误立即返回 `400` 触发整批回滚；提交后返回 `{imported, skipped, tokens: {tasks: {...}, heartbeats: {...}}}`。

8. **前端更新（`web/src/`）**
   - `App.vue`：读取并维护全局维护模式状态，开启时在 `<main>` 顶部渲染醒目横幅（含一键关闭按钮）。
   - `OverviewTab.vue`：增加失联告警汇总卡片（`heartbeats_down / heartbeats_total`）。
   - `ChannelsTab.vue`：编辑态禁用 `type` 选择；通用 `webhook` 增加 `secret` 与动态 `headers` 键值编辑；Bark/ntfy/Telegram 增加可选高级字段分组。
   - `TemplatesTab.vue`：增加 3 套一键示例预设（Alertmanager / Grafana / Heartbeat）与「草稿预览」弹窗（调用 `POST /api/templates/preview`）。
   - `LogsTab.vue`：补齐任务下拉、渠道下拉、关键字搜索框 `q` 与上一页/下一页分页器（每页 50 条）。
   - `SettingsTab.vue`：新增「维护模式」控制卡、「活跃会话管理」表格（踢单台 / 踢其他全部）与「配置 JSON 导出（脱敏 / 含凭据）与导入（展示一次性生成 token）」卡片。

## Risks / Trade-offs

- **[Risk] `400`/`413` 严格体校验可能影响发脏 JSON 的老脚本** → **Mitigation**：已标为异常边界 `BREAKING`，空体与 `/hb/*` 明确豁免，合法 JSON 完全不受影响。
- **[Risk] `DELETE /api/channels/:id` 409 改变既有行为** → **Mitigation**：与模板删除保护一致，前端删除失败清晰提示解绑对应任务。
- **[Risk] `ResponseBox` 涉及 `Box<dyn Read + Send>` 对 `tiny_http` 响应泛型的影响** → **Mitigation**：仅封装 `into_box_resp` 辅助函数，既有 handler 返回 `Resp` 元组完全不变，改动集中于 `lib.rs` / `api_admin.rs` / `metrics.rs`。
- **[Risk] 配置 JSON 导入若遇到 `***` 占位符会导致写入无效凭据** → **Mitigation**：导出 UI 默认提示「脱敏导出仅适合备份结构/分享，跨机迁移请勾选包含凭据」，导入时若 `mode="skip"` 不覆盖既有渠道。

## Migration Plan

- **零数据库迁移**：`PRAGMA user_version` 维持 `2`，存量 `v0.2.0` 库直接启动即可运行。
- **回滚**：二进制可直接回退至 `v0.2.0`，数据格式 100% 向前/向后兼容。
