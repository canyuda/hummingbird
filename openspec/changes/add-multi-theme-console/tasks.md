# Tasks

> 按依赖顺序分 4 组推进；零新增 Cargo 依赖、零外链字体 CDN、不引入 `vue-router`/`pinia`，每个任务组自带对应验证。

## 1. 数据库 v3 迁移、主题设置与认证静态路由

- [ ] 1.1 在 `crates/server/src/db.rs` 定义 `DEFAULT_UI_THEME = "studio"` 与 `ALLOWED_UI_THEMES = ["studio", "hardware", "editorial", "matrix"]`，导出 `CURRENT_SCHEMA_VERSION = 3`，在 `SCHEMA` (`push_logs`) 与 `RETRY_QUEUE_DDL` (`retry_queue`) 新增 `is_fallback INTEGER NOT NULL DEFAULT 0`；在全新空库初始化与 `migrate_v3` 中共同调用幂等 `INSERT OR IGNORE INTO settings (key, value) VALUES ('ui_theme', ?1)` 并以 `has_column` 幂等补列 `is_fallback`；同步更新既有迁移测试预期并新增 `v2 -> v3` 升级（保留已有自定义 `ui_theme`、历史记录 `is_fallback = 0`）单测，运行 `cargo test -p hummingbird db::` 确认全部通过
- [ ] 1.2 在 `crates/server/src/api_admin.rs` 将 `("ui_theme", crate::db::DEFAULT_UI_THEME)` 加入 `SETTING_DEFAULTS` 并将 `theme_color` 默认值对齐 `"#10b981"`，在 `apply_settings_in_tx` 实现 `validate_ui_theme` 白名单校验（非法值或非字符串返回 `400` 且原子回滚，同时覆盖 `PUT /api/settings` 与 `POST /api/settings/import`；`PUT /api/settings` 仅写请求传入字段），并新增只读 `site_public_get`（仅返回 `site_title`、`site_slogan`、`site_icon`、`theme_color`、`ui_theme`）；补充 `api_admin::tests` 覆盖合法切换、非法主题 `400` 回滚、公开字段白名单及配置导入导出，运行 `cargo test -p hummingbird api_admin::` 确认全部通过
- [ ] 1.3 在 `crates/server/src/lib.rs` 的公开端点注册 `GET /api/site`、在 `admin_dispatch` 补齐常态已登录会话的 `PUT /api/auth/password`（受会话与 `X-Requested-With` CSRF 守卫），并在 `mime_of` 补充 `"woff2" => "font/woff2"` 与 `"txt" => "text/plain; charset=utf-8"`；运行 `cargo test -p hummingbird` 确认单元测试通过且 0 警告

## 2. 管理端遥测、统计对账与主备/删除保护补齐

- [ ] 2.1 在 `crates/server/src/queue.rs` 的 `queue::list` 补查 `q.body` 并顶层返回服务端计算的 `paused: bool`，在入队/出队与终态 `LogEntry` 中透传 `is_fallback`；在 `crates/server/src/heartbeat.rs` 的 `heartbeat::list` 为 `status = 'down'` 计算并返回服务端 UTC 非负整数 `overdue_secs`（`up`/`pending` 返 `null`）；在 `crates/server/src/task.rs` 的 `task::list` 补返命中 `idx_push_logs_user_time` 的近 7 日 `total_7d`/`ok_7d`，并将 `task::delete` 改为校验 `heartbeats` 引用（存在引用时返回 `409 Conflict` 拒绝静默级联删除）；补充对应模块单测并运行 `cargo test -p hummingbird queue::`、`cargo test -p hummingbird heartbeat::`、`cargo test -p hummingbird task::` 确认全部通过
- [ ] 2.2 在 `crates/server/src/push_log.rs` 为 `LogEntry`、`insert_log_row`、`get_message_detail`、`ReplaySource` 与 `list_messages` 贯穿 `is_fallback: bool`；将 `list_messages` 统计查询扩展为单次扫描返回全量 `ok_count` 与 `avg_cost_ms` 并补返行级 `task_id`/`channel_id`；在 `overview` 补返 `templates`、`logs_total` 及零新增依赖 `runtime` 对象（`version`、`schema_version`、`uptime_secs`、`db_bytes`、`binary_bytes`、`rss_bytes` [Linux 读 `/proc/self/status`、Windows 调 `K32GetProcessMemoryInfo`、macOS 调 `mach_task_basic_info`，其余平台 `null`]、`rss_budget_bytes = 16_777_216`）；补充 `push_log::tests`（含断言当前平台 `rss_bytes` 为 `Some(n > 0)`）并运行 `cargo test -p hummingbird push_log::` 确认全部通过
- [ ] 2.3 在 `crates/server/src/api_admin.rs` 的 `channels_list` 补返近 7 日 `ok_7d`/`failed_7d` 与最近成功时间 `last_ok_at`、`overview` 传入 `db_path`/`started_at`、`tasks_delete` 映射 `409`、`messages_replay` 透传源 `is_fallback`、`tasks_test`（协同 `delivery.rs` `to_test_result_json`）保持绕过维护/静默/去重拦截且不写入 `push_logs`，并在主渠道全败时按序单次测试备用渠道、附带 `fallback`/`title`；在 `crates/server/src/push.rs` 主/备分支准确传入 `is_fallback: false/true`；补充 `tasks_test` 维护期直通且不写 `push_logs` 及主败降级单测，运行 `cargo test -p hummingbird` 确认全部单元测试通过且 0 警告

## 3. 前端共享领域层、字体图标与四套主题外壳构建

- [ ] 3.1 将 `prototypes/fonts/` 中的 4 款 SIL OFL 拉丁可变 `.woff2`、`font.css` 与 `OFL.txt` 迁入 `web/public/fonts/`，在 `web/index.html` 引入本地 `fonts/font.css`；新增 `web/src/components/HbIcon.vue`（单色 `1.6px` 线性 SVG 图标集）与 `web/src/shared/constants.js`（8 模块定义、4 主题元数据、13 渠道字段与高级参数、3 模板预设），确认无外链 CDN 引用且无 Emoji 导航图标
- [ ] 3.2 在 `web/src/components/forms/` 与 `web/src/styles/base.css` 抽出共享 `.hb-*` 语义表单与图表组件（概览统计与 SVG 图表、渠道 13 协议/高级参数/Webhook 自定义请求头表单、模板 3 预设与 `POST /api/templates/preview` 草稿预览表单、任务主备绑定/降噪/重试表单与任务测试面板[展示 `[主]`/`[备]` 与渲染标题]、心跳表单、日志详情与重发面板[展示 `备` 降级徽标]、设置页 7 张卡片含「界面主题风格」点击即落库四选一预览卡、「恢复主题代表色」按钮与「修改管理员密码」表单；不增加 `site_icon` 上传框）；落实相对亮度自动计算 `--hb-accent-fg` 与 `.hb-form-grid` 内 `.hb-field` 控件 `margin-top: auto` 等高（`36px` / `matrix` `32px`）水平对齐纪律，运行 `npm --prefix E:\hummingbird\web run build` 确认零编译错误
- [ ] 3.3 实现 `web/src/styles/{studio,hardware,editorial,matrix}.css`（各自严格限定 `[data-hb-theme="<id>"]` 作用域，继承已通过 WCAG 对比度检验的色板）与 `web/src/shells/{StudioShell,HardwareShell,EditorialShell,MatrixShell}.vue`：直连真实 `runtime`、`ok_7d`/`failed_7d`/`last_ok_at`/`total_7d`、`overdue_secs`、`queue.body`/`paused`、日志 `ok_count`/`avg_cost_ms`/`is_fallback` 及模板右屏复用 `POST /api/templates/:id/render`；`Ctrl+K`/`⌘K` 仅挂在 `EditorialShell`；`MatrixShell` 在 `< 900px` 切换为含「← 返回列表」的单屏推入模式；快捷维护开启默认传 `maintenance_until: ""`；确认不包含原型演示栏、模拟故障或模拟上报等假控件；重构 `web/src/App.vue` 接入 `localStorage` 首屏预涂与 `--hb-accent-fg`、并行拉取 `GET /api/site` 与 `GET /api/auth/me`、登录后同步 `GET /api/settings`、点击主题卡片即刻提交 `{ ui_theme, theme_color }` 并支持失败回滚；清理临时目录 `prototypes/` 并运行 `npm --prefix E:\hummingbird\web run build` 更新入库 `web/dist`

## 4. 跨平台端到端验证、视觉巡检、预算核算与文档收口

- [ ] 4.1 扩展 `crates/server/tests/http_e2e.rs`（并同步补充 `tests/e2e.sh` 断言）覆盖：全新库 `settings` 表存在 `ui_theme='studio'` 记录、未登录 `GET /api/site` 仅含 5 个公开字段、`PUT /api/settings` 合法切换与非法主题 `400` 原子回滚、配置导出/导入携带与校验 `ui_theme`、常态已登录 `PUT /api/auth/password`（含缺失 `X-Requested-With` 返回 `403`）、`GET /api/queue` `body`/`paused`、`GET /api/messages` `ok_count`/`avg_cost_ms`/`is_fallback`、`GET /api/overview` `templates`/`logs_total`/`runtime`、`GET /api/channels` 与 `/api/tasks` 近 7 日统计、`GET /api/heartbeats` `overdue_secs`、`POST /api/tasks/:id/test` 主败单次降级与 `DELETE /api/tasks/:id` 被心跳引用返 `409`；运行 `cargo test -p hummingbird` 确认全部单元与集成测试通过且 0 警告
- [ ] 4.2 启动本地服务并用浏览器自动化在 `1440×900` 与 `390×844` 视口逐一验证 4 套主题的登录页、8 模块切换、真实读数显示（含 `rss_bytes` 无 NaN）、点击主题卡片联动代表色与即刻落库、自定义主题色自动前景色对比度、`editorial` 专属 `⌘K`、`matrix` `< 900px` 单屏推入及「全局维护模式」「修改管理员密码」输入框水平对齐，确认 0 运行时异常、0 控制台错误且 `.woff2`/`OFL.txt` MIME 正确；同时实机采集四套新主题高清截图更新 `docs/screenshots/`（清理临时巡检目录）
- [ ] 4.3 运行 `cargo build --release -p hummingbird` 核实 0 警告与 `target/release/hummingbird.exe` 体积符合 `< 20 MB` 硬上限及 `~7 MB` 实务目标（预计 `~4.35 MB`）；同步更新 `docs/自研消息网关设计文档.md`（schema v3、`is_fallback`、`GET /api/site`、常态 `PUT /api/auth/password`、新增管理端返回字段、全平台 `rss_bytes`、任务测试语义、任务删除 `409`、四主题前端架构与实测指标）、`README.md` 与 `README.en.md`（含新主题截图预览区）

## Workflow follow-up

- 实现与实测全部完成后，经评审通过可执行 `/openspec-sync-specs` / `/openspec-archive-change` 合并 8 份 delta specs 并归档 `add-multi-theme-console`。
- macOS / Linux 环境可选补跑 `bash tests/e2e.sh` 复核常态空闲 RSS（`< 16 MB`）与 Linux `/proc/self/status` `rss_bytes` 返回。
