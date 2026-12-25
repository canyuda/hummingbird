# Tasks

> 按组顺序推进；每组包含对应单测并跑通目标测试，零新增 Cargo 依赖、零数据库 Schema 迁移。

## 1. 接入层加固、流式响应与并发护栏

- [x] 1.1 在 `crates/server/src/config.rs` 新增 `HB_TRUST_PROXY`（默认 false）与 `HB_MAX_CONCURRENCY`（默认 64，`< 1` 回退默认），并在 `crates/server/src/http.rs` 实现 `BodyState`（超 2 MB 标 `TooLarge`、非空非法 JSON 标 `InvalidJson`）与可选可信反代 IP 解析；补充 `http::tests` 覆盖 413/400 状态与 `trust_proxy` 开关，验证 `cargo test http::` 全绿
- [x] 1.2 在 `crates/server/src/lib.rs` 将路由返回统一封装为 `ResponseBox`（`Box<dyn Read + Send>`），在 `dispatch` 拦截 `413` / `400`（豁免空体与 `/hb/*`），在 `InflightTracker` 新增 `try_enter(limit)` 于 `accept` 线程超限时快返 `503` 不派生线程，并接入 `Lockout::prune_expired()` 到每小时定时清扫；在 `api_admin.rs` 将 `settings_backup` 改为 `TempFileStream` 文件流式响应（含 `Content-Length` 与 Drop 清理）并验证 `cargo test auth::` 与 `cargo test api_admin::` 全绿

## 2. 渠道修复、高级参数、Webhook 签名与脱敏

- [x] 2.1 修复 `crates/server/src/channels.rs` 中 `wecom_app` 的 `corpsecret` 参数与 `(corpid, sha256(secret))` 缓存键、以及 `dingtalk_bot` 加签 `?`/`&` 自适应拼接；补齐 Bark（`group`/`sound`/`level`/`icon`/`url`）、ntfy（`token`/`priority`/`tags`）、Telegram（`message_thread_id`/`disable_notification`）可选参数及 SMTP Markdown `multipart/alternative` 安全 HTML（转义 `<>&"`）；编写单测验证载荷、转义与缺省兼容并通过 `cargo test channels::`
- [x] 2.2 在 `crates/server/src/channels.rs` 为通用 `webhook` 增加自定义 `headers`（过滤 CRLF 与保留头）与 `secret`（`X-Hummingbird-Signature: sha256=<hex>` 基于实际请求体字节）；扩展 `mask_config`/`restore_masked_config` 覆盖 `ntfy.token`、`webhook.secret` 与敏感 `webhook.headers`；编写单测验证签名计算、敏感头脱敏还原与非敏感头保留并通过 `cargo test channels::`

## 3. 引用完整性、推送直连与维护模式

- [x] 3.1 在 `crates/server/src/api_admin.rs` 与 `task.rs` 补齐：`PUT /api/channels/:id` 校验 404/空名 400 并忽略改 `type`、`DELETE /api/channels/:id` 被主/备渠道引用时返回 409、`DELETE /api/templates/:id` 同步校验 `heartbeats` 返回 409、`task::update` 禁止解绑仍被心跳引用的模板（409）；编写单测覆盖全部 4 条拦截路径并通过 `cargo test task::` 与 `cargo test api_admin::`
- [x] 3.2 在 `crates/server/src/push.rs` 支持 `POST /api/push?template=&dedup_key=`（query 优先于 body）与对称端点 `POST /push/<token>?template=&dedup_key=`（在 `lib.rs::dispatch` 放行并免 `X-Requested-With`）；编写单测验证 query 覆盖与路径直连原始 JSON 并通过 `cargo test push::`
- [x] 3.3 在 `crates/server/src/api_admin.rs` 与 `push.rs` 接入全局维护模式（`settings` 存 `maintenance_mode: off|drop|defer` + 可选 `maintenance_until`）：`drop` 不消耗去重冷却，`defer` 写入 `maintenance deferred` 延后队列，切回 `off` 时立即推进到期并唤醒定时线程；编写单测验证 `drop`、`defer`、关闭即刻重投及非法值 400 回滚并通过 `cargo test push::`

## 4. 活跃会话、模板草稿预览、日志检索与配置导入导出

- [x] 4.1 在 `crates/server/src/api_auth.rs` 与 `lib.rs::dispatch` 新增 `GET /api/auth/sessions`、`DELETE /api/auth/sessions/:id`（禁踢当前会话 400，不存在 404）与 `DELETE /api/auth/sessions/others`（复用 `sessions` 表与 `rowid`，不返回 `token_hash`）；编写单测验证列表标记、踢出他端失效与防自踢并通过 `cargo test api_auth::`
- [x] 4.2 在 `crates/server/src/api_admin.rs` 新增免保存草稿预览 `POST /api/templates/preview`（复用 `tmpl::render_message_with_format`，非法语法/格式返回 400）；在 `push_log.rs` 为 `list_messages` 添加 `q` 关键字搜索（参数化匹配 `title`/`content_brief`/`error`），为 `overview` 补齐 `user_id = 1` 索引条件及 `heartbeats_total` / `heartbeats_down`；编写单测并通过 `cargo test push_log::` 与 `cargo test api_admin::`
- [x] 4.3 在 `crates/server/src/api_admin.rs` 新增 `GET /api/settings/export`（默认脱敏，`?include_secrets=1` 可选，不含用户/会话/日志/`token_hash`）与单事务原子 `POST /api/settings/import`（默认 `mode="skip"`，任一项非法整批 400 回滚，返回新建任务/心跳一次性 token）；编写单测验证脱敏导出、全量导入、`skip` 幂等与非法语法整批回滚并通过 `cargo test api_admin::`

## 5. 前端界面更新与构建

- [x] 5.1 更新 `web/src/App.vue`（全局维护横幅与一键关闭）、`OverviewTab.vue`（失联告警统计卡）、`ChannelsTab.vue`（编辑态禁改 `type`、webhook `secret`/自定义 `headers`、Bark/ntfy/Telegram 高级字段）、`TemplatesTab.vue`（草稿预览弹窗 + Alertmanager/Grafana/Heartbeat 3 套示例预设）
- [x] 5.2 更新 `web/src/components/LogsTab.vue`（任务/渠道下拉、关键字 `q` 搜索与分页器）与 `SettingsTab.vue`（维护模式控制、活跃会话管理、配置 JSON 导出/导入及一次性 token 展示）；执行 `npm --prefix E:\hummingbird\web run build` 验证零报错并更新入库 `web/dist`

## 6. 端到端集成验证、文档与版本收口

- [x] 6.1 扩展 `crates/server/tests/http_e2e.rs` 覆盖 400/413 请求体拦截、503 并发护栏、`POST /push/<token>` 与 query 覆盖、webhook HMAC 签名与自定义头、维护模式 `drop`/`defer`、模板草稿预览、日志 `q` 搜索、活跃会话踢出、删除被引用渠道/模板 409、流式热备份及配置 JSON 导出/导入；运行 `cargo test -p hummingbird` 验证全部单元与集成测试通过且 **0 编译警告**
- [x] 6.2 更新 `crates/server/Cargo.toml` 至 `0.3.0`、升级 `docs/自研消息网关设计文档.md` 至 `v0.13` 并同步更新 `README.md` 与 `README.en.md`（及 `AGENTS.md` 设计文档版本号）；执行 `cargo build --release -p hummingbird` 确认 **0 警告**且 `target/release/hummingbird.exe` 体积仍在 `~7 MB` 实务目标与 `< 20 MB` 硬线内，回填实测值至设计文档

## Workflow follow-up

- 审阅全部实现与实测数据后，运行 `/openspec-sync-specs` / `/openspec-archive-change` 合并 8 份 delta specs 并归档 `harden-and-polish-v030`。
- 如需发布 `v0.3.0`，在提交并打 tag `v0.3.0` 后推送至 GitHub 触发 Release 构建。
