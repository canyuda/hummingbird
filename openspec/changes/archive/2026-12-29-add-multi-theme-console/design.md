# Design

## Context

变更动机与范围见 [proposal.md](proposal.md)；对外可观测行为契约见 8 份 delta specs。当前代码基线为 `v0.3.2`（设计文档 `v0.14`），`PRAGMA user_version = 2`，Windows x64 release 二进制实测 `4.23 MB`（macOS arm64 常态空闲 RSS `7.5 MB`），纯同步 Rust 栈，零 `tokio` / async 运行时，内嵌 Vue 3 纯 JS 管理台（`web/dist`）。

四套独立原型（A 右抽屉流 / B 工业硬件电传台 / C 瑞士极简画册 / D 暗夜高密双屏矩阵）已在 `1440×900` 与 `390×844` 下完成交互、对比度与表单对齐验证。逐行比对原型与后端源码后，除 `ui_theme` 物理记录、`GET /api/site` 与 `admin_dispatch` 缺失 `PUT /api/auth/password` 外，还需补齐 G1–G6 返回字段与 O1/O2 一致性保护，避免前端落地时砍掉原型读数或填造假数字。

## Goals / Non-Goals

**Goals:**
- 以最小后端改动（`v2 -> v3` 幂等迁移 + `ui_theme` 白名单 + `GET /api/site` + 常态 `PUT /api/auth/password` + `woff2`/`txt` MIME + G1–G6 数据补齐 + O1/O2 保护）支撑四主题 100% 真实数据驱动与无闪烁首屏渲染。
- 通过「共享领域数据与语义表单 + 四套独立外壳容器 + `[data-hb-theme="<id>"]` 独立样式域」避免 4 倍 CRUD 逻辑复制，保证功能一致与长期可维护性。
- 将多列表单水平对齐、单色线性 SVG 图标与本地 variable `.woff2` 字体固化为前端基线约束，同时严守 `< 20 MB`（目标 `~7 MB`）二进制与 `< 16 MB` 空闲 RSS 预算。

**Non-Goals:**
- 不引入任何新 Cargo 依赖、前端路由/状态库、UI 组件库或外部 CDN。
- 不支持按用户多账号隔离主题（延续蜂鸟单管理员模型，全站共享 `settings.ui_theme`）。
- 不保留原型演示栏、渠道「模拟故障」或无令牌「模拟上报」等非生产功能。
- 设置页表单不增加 `site_icon` 上传框（统一使用内置线性蜂鸟 SVG 徽标，`site_icon` 仅在接口与导入导出中保留兼容透传）。

## Decisions

### 决策总表（D1–D8）

| # | 决策点 | 选择 | 理由 / 被否决备选 |
|---|---|---|---|
| D1 | 主题键名、枚举与默认值 | `settings` 表存 `key = 'ui_theme'`，允许值 `studio \| hardware \| editorial \| matrix`，默认 `studio`；`SETTING_DEFAULTS` 的 `theme_color` 默认 `#10b981` | 与四套原型语义一一对应；默认 `studio` 层次清晰；枚举短小稳定（否决 `variant-a` 等临时命名） |
| D2 | 数据库物理记录方案 | `CURRENT_SCHEMA_VERSION = 3`；全新建库与 `migrate_v3` 均执行 `INSERT OR IGNORE INTO settings (key, value) VALUES ('ui_theme', ?1)` | 满足「数据库表中新增主题的记录」且对存量库与重跑幂等、不覆盖已有自定义值（否决仅靠内存默认值兜底或新建 `themes` 表） |
| D3 | 登录与强制改密页外观引导 | 新增无会话 `GET /api/site`（仅返回 5 个非敏感展示字段，`site_icon` 保持兼容透传）+ 前端 `localStorage`（`hb_ui_theme` / `hb_theme_color`）首屏预涂 | 无痕窗口/新设备首屏即匹配数据库主题；隔离运维字段防泄露（否决放开 `/api/settings` 公开读取） |
| D4 | 常态改密与静态字体 MIME | `admin_dispatch` 补齐 `("PUT", "/api/auth/password")`；`mime_of` 补充 `woff2` 与 `txt` | 修复常态设置页改密 404 缺陷并与设计文档 §5 对齐；正确返回字体与 `OFL.txt` 响应头 |
| D5 | 四主题前端架构与交互边界 | 共享领域操作与 `.hb-*` 语义表单组件 + 4 个主题外壳组件 + `[data-hb-theme="<id>"]` 独立样式域；`⌘K` 命令台仅 `editorial` 专属；`matrix` `< 900px` 为单屏推入模式；快捷维护开启默认置空 `maintenance_until` | CRUD 逻辑完全复用一份且保留各主题纯粹交互范式；杜绝快捷维护中途超时引发告警风暴 |
| D6 | 字体、图标、主题色联动与对齐 | 本地打包 4 款 SIL OFL 拉丁可变 `.woff2`（约 `96 KB`）+ `OFL.txt`；单色 `1.6px` 线性 SVG `HbIcon.vue`；点击主题卡即刻落库并同步代表色（`studio #10b981` / `hardware #1b6246` / `editorial #1d4ed8` / `matrix #1b60cc`）+ 保留手动改色与「恢复主题代表色」+ 自动计算 `--hb-accent-fg` 对比度；`.hb-field` 启用 `margin-top: auto` 等高底对齐 | 零外链 CDN、离线合规、去除 Emoji；主题切换零多余点击且自定义任意强调色均满足 WCAG 对比度；根治双列标签换行错位 |
| D7 | 全平台零新依赖运行遥测与聚合 | `GET /api/overview` 增加 `templates`/`logs_total` 与 `runtime`（`rss_bytes` 在 Linux 读 `/proc/self/status`，Windows 调 `K32GetProcessMemoryInfo`，macOS 调 `mach_task_basic_info`，零新增 Cargo 依赖）；`GET /api/channels`、`GET /api/tasks`、`GET /api/messages` 复用 `idx_push_logs_user_time` 与同一次筛选扫描做轻量聚合 | 树莓派/Linux、Windows 与 macOS 三端均获真实 RSS 字节数，零新增依赖、零常驻线程（否决引入 `sysinfo` crate 或仅 Linux 采集） |
| D8 | `v3` `is_fallback` 列、任务测试语义与删除 `409` | 同一次 `migrate_v3` 为 `push_logs` 与 `retry_queue` 幂等补列 `is_fallback INTEGER NOT NULL DEFAULT 0`；`POST /api/tasks/:id/test` 绕过维护/静默/去重拦截且不写 `push_logs`，主败后单次测备用渠道；`DELETE /api/tasks/:id` 被心跳引用返 `409` | 趁 `v3` 收口主备降级可观测性与删除保护一致性；支持维护期安全验活且不污染线上日志统计 |

## 关键模块技术设计

### 1. 后端模块（`crates/server/src/`）

- **`db.rs`**：
  - 导出常量 `pub const DEFAULT_UI_THEME: &str = "studio";` 与 `pub const ALLOWED_UI_THEMES: &[&str] = &["studio", "hardware", "editorial", "matrix"];`；将 `CURRENT_SCHEMA_VERSION` 设为 `pub const CURRENT_SCHEMA_VERSION: i32 = 3;`。
  - 在 `SCHEMA` 的 `push_logs` 表与 `RETRY_QUEUE_DDL` 的 `retry_queue` 表新增 `is_fallback INTEGER NOT NULL DEFAULT 0`。
  - `seed_default_ui_theme(tx)` 参数化执行 `INSERT OR IGNORE INTO settings (key, value) VALUES ('ui_theme', ?1)`，在全新空库初始化与 `migrate_v3` 中共同调用。
  - `migrate_v3(tx)` 在调用 `seed_default_ui_theme(tx)` 后，通过 `has_column` 幂等为存量 `push_logs` 与 `retry_queue` 执行 `ALTER TABLE ... ADD COLUMN is_fallback INTEGER NOT NULL DEFAULT 0`。
- **`api_admin.rs`**：
  - `SETTING_DEFAULTS` 新增 `("ui_theme", crate::db::DEFAULT_UI_THEME)` 并将 `theme_color` 默认值对齐 `#10b981`；新增 `validate_ui_theme(v)`（仅接受白名单字符串，否则 `DomainError::BadRequest` 触发事务回滚），同时覆盖 `PUT /api/settings` 与 `POST /api/settings/import`；`PUT /api/settings` 保持纯粹按请求传入字段原子落库（不做隐式附带改写）。
  - 新增只读 `pub fn site_public_get(state: &AppState) -> Resp`，固定返回 `["site_title", "site_slogan", "site_icon", "theme_color", "ui_theme"]` 五个字段。
  - `channels_list` 新增一条命中 `idx_push_logs_user_time` 的近 7 日聚合查询与最近成功时间查询，为每个渠道补返 `"ok_7d"`、`"failed_7d"`、`"last_ok_at"`（均不涉及敏感配置）。
  - `overview` 透传 `state.cfg.db_path` 与 `state.started_at` 组装 `runtime` 对象。
  - `tasks_test`：绕过全局维护模式、静默时段与去重冷却拦截且不写入 `push_logs`；保持单次发送；某绑定下主渠道全部失败时按序单次发送 `fallback_channel_ids`（任一备用成功即停），结果项补返 `"fallback": bool` 与 `"title": String`。
  - `tasks_delete`：适配 `task::delete` 返回 `Result<(), DomainError>`，引用心跳时映射为 `409 Conflict`。
  - `messages_replay`：保留源日志的 `is_fallback` 字段写入重发新日志。
- **`lib.rs`**：
  - 公开端点注册 `("GET", "/api/site") => return box_resp(into_response(api_admin::site_public_get(state)))`。
  - `admin_dispatch` 兜底 match 补齐 `("PUT", "/api/auth/password") => api_auth::change_password(state, session, ctx)`。
  - `mime_of` 补充 `"woff2" => "font/woff2"` 与 `"txt" => "text/plain; charset=utf-8"`。
- **`queue.rs`**：
  - `queue::list` 的 `SELECT` 补查 `q.body`，返回 `"body"`；顶层补返服务端计算的 `"paused": MaintenanceWindow::load(db).is_active_at(chrono::Utc::now())`。
  - 入队/出队函数透传 `is_fallback: bool`（写 `retry_queue.is_fallback` 并在终态 `LogEntry` 中回传，含过期/渠道缺失等终态）。
- **`push_log.rs`**：
  - `LogEntry` 新增 `pub is_fallback: bool`（主渠道 `false`，备用渠道 `true`）；`insert_log_row`、`get_message_detail` 与 `ReplaySource` 均读写 `is_fallback`。
  - `list_messages` 将计数查询扩展为单次扫描返回 `COUNT(*)`、`ok_count`、`avg_cost_ms`，每行补充 `"task_id"`、`"channel_id"`、`"is_fallback"`。
  - `overview` 补查 `templates`（`COUNT(*) FROM templates`）与 `logs_total`（`COUNT(*) FROM push_logs WHERE user_id = 1`），并由零新增依赖辅助函数 `collect_runtime(db_path, started_at)` 计算 `runtime`：`db_bytes` 统计 `.db` + `-wal` 文件字节数，`binary_bytes` 读 `current_exe().metadata().len()`，`rss_bytes` 由 `current_rss_bytes()` 按平台采集（`#[cfg(target_os = "linux")]` 安全读 `/proc/self/status` `VmRSS:` kB×1024；`#[cfg(windows)]` 极简 `kernel32` FFI 调 `GetCurrentProcess` + `K32GetProcessMemoryInfo` 取 `WorkingSetSize`；`#[cfg(target_os = "macos")]` 极简 `libSystem` FFI 调 `mach_task_self` + `task_info(MACH_TASK_BASIC_INFO)` 取 `resident_size`；其余冷门平台返回 `None`）。
- **`task.rs`**：
  - `list` 增加近 7 日 UTC 聚合查询（命中 `idx_push_logs_user_time`），每项补返 `"total_7d"` 与 `"ok_7d"`。
  - `delete` 改为事务内先查 `SELECT COUNT(*) FROM heartbeats WHERE task_id = ?1`，`> 0` 返回 `Err(TaskError::Conflict("task is referenced by heartbeats; update or delete them first"))`，否则删绑定与任务。
- **`heartbeat.rs`**：
  - `list` 在 SQL 层或 Rust 层对 `status == "down"` 的记录按服务端当前 UTC 计算 `overdue_secs = max(0, now - (last_ping_at/created_at + interval_secs + grace_secs))`，`up`/`pending` 返回 `null`。
- **`delivery.rs` & `push.rs`**：
  - `DeliveryOutcome::to_test_result_json` 新增 `fallback: bool` 与 `title: &str` 参数。
  - `push.rs` 在主渠道 `LogEntry` 与 `enqueue_*` 传入 `is_fallback: false`，在备用渠道 `LogEntry` 与 `enqueue_deferred` 传入 `is_fallback: true`。

### 2. 前端模块（`web/src/`）

- **静态字体与图标**：`prototypes/fonts/`（4 款 `.woff2`、`font.css`、`OFL.txt`）迁入 `web/public/fonts/`；`HbIcon.vue` 封装单色 `1.6px` 线性 SVG 图标集，全站零 Emoji。
- **共享领域数据、表单与图表（`web/src/shared/` + `web/src/components/forms/`）**：
  - `constants.js`：8 导航模块、4 主题元数据、13 渠道字段与高级参数、3 模板预设。
  - `forms/`：概览图表、渠道/模板（含 `POST /api/templates/preview`）/任务/任务测试（含 `[主]`/`[备]` 徽标与渲染标题）/心跳/日志详情（含 `is_fallback`）/设置 7 张卡片（界面主题风格、站点品牌与保留策略、全局维护模式、修改管理员密码、活跃会话管理、配置 JSON 导出导入、在线 SQLite 热备份）。
  - 多列表单对齐纪律：`.hb-form-grid` 下所有 `.hb-field` 设 `display: flex; flex-direction: column`，输入/下拉控件 `margin-top: auto` 且定高（`studio`/`hardware`/`editorial` `36px`，`matrix` `32px`）。
- **四套主题外壳容器（`web/src/shells/`）**：
  - `StudioShell.vue`、`HardwareShell.vue`、`EditorialShell.vue`、`MatrixShell.vue` 均严格限定在 `[data-hb-theme="<id>"]` 作用域 CSS 下，直连真实后端字段；模板右屏「示例实时渲染结果」直接复用既有 `POST /api/templates/:id/render`。
  - `EditorialShell.vue` 独占挂载 `Ctrl+K / ⌘K` 全局命令面板（不在 A/B/D 拦截该快捷键）；`MatrixShell.vue` 在桌面端（`≥ 900px`）保持 `58/42` 常驻双屏，在窄屏（`< 900px`）切换为单屏推入模式（默认列表，选中/新建/编辑全宽展示并配「← 返回列表」）。
  - 顶栏快捷维护开关（`HardwareShell` 三档拨杆、`MatrixShell` 顶栏按钮、`EditorialShell` `⌘K` 命令）开启 `defer`/`drop` 时统一提交 `maintenance_until: ""`（持续生效直至手动关闭，定时结束仅在设置页配置）。
  - `rss_bytes` 在 Linux/Windows/macOS 三端均直接展示真实常驻内存；仅当冷门平台返回 `null` 时回退展示 `SQLite {kb}KB · 运行 {uptime}`。
  - 严禁带入原型演示栏、渠道「模拟故障」或心跳「模拟上报」。
- **根外壳 `App.vue`**：启动时读 `localStorage` 预涂 `dataset.hbTheme`、`--theme` 与按相对亮度计算的 `--hb-accent-fg`（深/浅前景色自动保 WCAG 对比度），并行请求 `GET /api/site` 与 `GET /api/auth/me`；登录后由 `GET /api/settings` 同步权威值。在设置页点击主题卡片时即刻切换 UI、写入 `localStorage` 并立即 `PUT /api/settings` 提交 `{ ui_theme, theme_color: THEME_ACCENTS[ui_theme] }`（失败自动回滚并提示）；保留手动调色与「恢复主题代表色」按钮；不增加 `site_icon` 表单框，统一采用内置线性蜂鸟 SVG。

### 3. 真实 API 数据映射核对

- `GET /api/overview`：`days7[i]` 为 `{ date, total, ok }`（前端算 `failed = total - ok`）；新增 `templates`、`logs_total`、`runtime`。
- `GET /api/channels`：`proxy`/`rate_limit_per_min`/`headers` 位于 `c.config`；新增 `ok_7d`、`failed_7d`、`last_ok_at`；`PUT` 忽略 `type` 并保留 `***` 占位符。
- `GET /api/tasks`：新增 `total_7d`、`ok_7d`；`DELETE` 被心跳引用返 `409`。
- `POST /api/tasks/:id/test`：主全败时单次测备用渠道，每项含 `fallback` 与 `title`。
- `GET /api/heartbeats`：新增 `overdue_secs`（`down` 为非负整数，其余 `null`）。
- `GET /api/queue`：每项含 `body`，顶层含 `paused`。
- `GET /api/messages`：每页 50 条，筛选 `status`/`task`/`channel`/`q`/`page`，顶层新增 `ok_count`/`avg_cost_ms`，行对象含 `task_id`/`channel_id`/`is_fallback`（详情亦含 `is_fallback`）。
- `GET /api/settings`：`{ settings: { ..., ui_theme }, maintenance_active }`；`GET /api/settings/backup` 经 `fetch` 拿 Blob 下载。

## Risks / Trade-offs

- **[Risk] 四套主题共用表单但容器交互差异大，切换可能残留草稿** → **Mitigation**：各外壳维护独立编辑态并在切模块/保存成功后清空；保存操作统一触发父级刷新并回显服务端错误。
- **[Risk] `DELETE /api/tasks/:id` 由级联删改为 `409` 保护可能影响依赖旧行为的脚本** → **Mitigation**：核查现有 `http_e2e.rs` 与 `tests/e2e.sh` 清理顺序，并在前端删除确认文案与文档中明确提示先删除关联失联告警。
- **[Risk] `db.rs` 既有单测断言 `CURRENT_SCHEMA_VERSION`** → **Mitigation**：同步更新既有 v0/v1 升级测试预期并新增 `v2 -> v3` 迁移、自定义 `ui_theme` 保留及 `is_fallback` 默认 `0` 单测。
- **[Risk] `push_logs` / `retry_queue` 聚合查询在大数据量下的开销** → **Mitigation**：所有近 7 日统计均带 `user_id = 1 AND created_at >= date('now', '-6 days', 'start of day')` 命中既有复合索引 `idx_push_logs_user_time`；日志 `ok_count`/`avg_cost_ms` 复用原有过滤扫描。
- **[Risk] 跨平台 `rss_bytes` 极简 FFI（Windows / macOS）可能触发结构体布局或平台编译警告** → **Mitigation**：仅封装约 15–18 行 `#[cfg]` 隔离函数（`kernel32` `K32GetProcessMemoryInfo` / `libSystem` `task_info`），按字段对齐校验并配合 `cargo test` 断言三端返回值 `> 0`，零新增 Cargo 依赖；其他冷门平台优雅回退 `None`。
- **[Risk] 自定义 `theme_color` 过亮或过暗导致按钮文字对比度不足** → **Mitigation**：前端基于 sRGB 相对亮度公式实时计算 `--hb-accent-fg`（深墨 `#0b0e11` 或纯白 `#ffffff`），保障任意选色均清晰可读。

## Migration Plan

1. **数据库升级**：服务启动时自动通过 `IMMEDIATE` 事务将 `user_version` 从 `0/1/2` 顺序迁移至 `3`，在 `settings` 表幂等补写 `('ui_theme', 'studio')`，并为 `push_logs` 与 `retry_queue` 幂等补齐 `is_fallback` 列（默认 `0`）。
2. **回滚策略**：旧版二进制在遇到 `user_version = 3` 时按版本保护拒绝启动；回滚须恢复升级前热备份 `.db` 快照。
3. **清理与交付**：全部测试及双视口视觉巡检通过后，清理临时目录 `prototypes/`，保留重编后的 `web/dist/` 入库，并用自动化浏览器实机采集四套新主题高清截图更新 `docs/screenshots/` 与中英 `README` 预览区。
