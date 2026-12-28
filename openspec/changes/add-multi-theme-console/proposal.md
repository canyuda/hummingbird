# Proposal

## Why

当前蜂鸟 Web 管理台仅提供单一固定浅色侧栏界面，且对照四套已验证原型的真实交互需求，后端尚存在若干数据与一致性缺口：SQLite `settings` 表在初始化时为空（缺少主题偏好物理记录）；未登录页与首登强制改密页无法读取非敏感站点外观信息；常态已登录管理员调用 `PUT /api/auth/password` 未接入 `admin_dispatch`（仅强制改密分支放行，返回 `404`）；`GET /api/queue` 漏查 `body` 与维护冻结态；`GET /api/messages` 缺过滤全量对账统计与 `is_fallback` 持久化标记；`GET /api/overview` 缺模板/日志总数与零依赖运行遥测；`GET /api/channels`、`GET /api/tasks`、`GET /api/heartbeats` 与 `POST /api/tasks/:id/test` 缺近 7 日统计、服务端 `overdue_secs` 与主败降级测试；`DELETE /api/tasks/:id` 被心跳引用时会静默级联删除而非返 `409`。本变更将四套差异化界面与交互主题正式纳入管理台，并一次性补齐全部后端数据缺口与一致性保护。

## What Changes

- **数据库主题记录、`is_fallback` 列与 `v2 -> v3` 版本化迁移**：
  - 将 `PRAGMA user_version` 递增至 `3`，在 `db.rs` 集中定义允许主题枚举常量（`studio` | `hardware` | `editorial` | `matrix`，默认 `studio`）。
  - 全新空库初始化与存量库 `migrate_v3` 均幂等执行 `INSERT OR IGNORE INTO settings (key, value) VALUES ('ui_theme', 'studio')`，确保 `settings` 表存在真实的主题记录且不覆盖既有自定义值。
  - 在 `push_logs` 与 `retry_queue` 表新增 `is_fallback INTEGER NOT NULL DEFAULT 0`（存量库通过 `has_column` 幂等补列，存量记录默认 `0`），并贯穿投递、队列与重发落库，真实驱动日志页的备用渠道降级徽标。
- **主题设置校验、公开外观引导与路由补齐**：
  - `GET /api/settings` 与 `GET /api/settings/export` 新增 `ui_theme` 字段；`PUT /api/settings` 与 `POST /api/settings/import` 复用统一的领域校验白名单，对非法值或非字符串类型返回 `400` 并整事务原子回滚。
  - 新增无需会话的只读公开外观引导端点 `GET /api/site`，仅返回 `{ site_title, site_slogan, site_icon, theme_color, ui_theme }`（绝不暴露维护状态、日志保留天数或任何凭据），供登录页与首登强制改密页渲染一致外观。
  - 在 `admin_dispatch` 中补齐常态已登录会话的 `PUT /api/auth/password` 路由（受会话与 `X-Requested-With` CSRF 守卫，同事务更新密码哈希并吊销其他会话）。
  - 在静态资源 `mime_of` 中补充 `"woff2" => "font/woff2"` 与 `"txt" => "text/plain; charset=utf-8"`，正确服务内嵌可变字体与 `OFL.txt`。
- **原型对齐的管理端数据补齐与删除保护（G1–G6 + O2，零新路由/零新依赖）**：
  - `GET /api/queue`（G1）：补查并返回已有列 `body`，顶层补返服务端 `MaintenanceWindow` 计算的维护冻结标志 `paused`。
  - `GET /api/messages`（G2）：同一次扫描补返筛选全量的 `ok_count` 与 `avg_cost_ms`，行对象补齐 `task_id`、`channel_id` 与 `is_fallback`（`GET /api/messages/:id` 亦返 `is_fallback`）。
  - `GET /api/overview`（G3）：补返 `templates`、`logs_total` 及零新增依赖的 `runtime` 遥测对象（`version`、`schema_version`、`uptime_secs`、`db_bytes`、`binary_bytes`、`rss_bytes`、`rss_budget_bytes`；Linux 读 `/proc/self/status`、Windows 调 `K32GetProcessMemoryInfo`、macOS 调 `mach_task_basic_info`，三端均返回真实常驻内存字节数，其他平台回退 `null`）。
  - `GET /api/channels` 与 `GET /api/tasks`（G4）：基于命中 `idx_push_logs_user_time` 的近 7 日 UTC 聚合分别补返渠道 `ok_7d`/`failed_7d`/`last_ok_at` 与任务 `total_7d`/`ok_7d`。
  - `POST /api/tasks/:id/test`（G5）：绕过全局维护模式、静默时段与去重冷却拦截且不写入 `push_logs`；主渠道单次发送全败时按序单次测试 `fallback_channel_ids`（任一备用成功即停），结果项补返 `fallback` 与渲染后的 `title`。
  - `GET /api/heartbeats`（G6）：`status == "down"` 时返回服务端 UTC 计算的非负整数 `overdue_secs`，否则返回 `null`。
  - `DELETE /api/tasks/:id`（O2）：若仍被 `heartbeats` 引用则返回 `409 Conflict` 拒绝删除，不再静默级联删除失联告警。
- **管理台四套结构与交互主题正式落地（保留 100% 原版功能）**：
  - 内置 `studio`（工作台右抽屉流，默认）、`hardware`（工业硬件电传台）、`editorial`（瑞士极简画册与专属 `⌘K` 命令台）、`matrix`（暗夜高密双屏矩阵；`≥ 900px` 常驻 `58/42` 双屏，`< 900px` 降级为单屏推入模式并附「← 返回列表」）四套完整布局与交互范式，全部读数直连上述真实 API。
  - 在「站点与系统设置」页新增可视化「界面主题风格」选择器（7 张设置卡片齐全：界面主题风格、站点品牌与保留策略、全局维护模式、修改管理员密码、活跃会话管理、配置 JSON 导出导入、在线 SQLite 热备份）；点击主题卡片即时切换、写入 `localStorage` 并立即 `PUT /api/settings` 落库（同步提交对应代表色 `studio #10b981` / `hardware #1b6246` / `editorial #1d4ed8` / `matrix #1b60cc`，失败自动回滚；设置页保留手动调色与「恢复主题代表色」，自动按相对亮度计算按钮深/浅前景色 `--hb-accent-fg`）；`SETTING_DEFAULTS` 的 `theme_color` 默认对齐 `#10b981`。
  - 顶栏快捷维护开关（`hardware` 三档拨杆、`matrix` 顶栏按钮、`editorial` `⌘K` 指令）开启 `defer`/`drop` 时默认置空 `maintenance_until`（持续生效直至手动关闭，定时结束仅在设置页显式配置）；`site_icon` 保持极简兼容（表单不增图标框，统一内置线性蜂鸟 SVG，接口与导入导出保留透传）。
  - 全主题 100% 保留既有 8 大模块与全部 CRUD、测试、预设与草稿预览、任务主/备绑定/降噪/重试/一次性 token、心跳管理、队列 Drain/取消、日志 4 维筛选/分页/详情/重发能力；多列表单输入与下拉框统一水平对齐（解决双列标签换行导致的错位问题）。
  - 全站采用单色 `1.6px` 线性 SVG 图标替代 Emoji，内嵌 4 款本地 SIL OFL 拉丁可变 `.woff2` 字体及 `OFL.txt`；实施收尾清理临时 `prototypes/` 目录、重新构建入库 `web/dist`，并用自动化浏览器实机采集四套新主题高清截图更新 `docs/screenshots/` 及中英 `README` 预览区。

## Non-goals

- 不引入任何新的 Cargo 依赖、async 运行时（`tokio` 等）、ORM 或数据库连接池。
- 不引入 `vue-router`、`pinia`、第三方 UI 组件库或任何外链字体 CDN。
- 不变更外部推送（`/api/push`、`/push/:token`）、心跳上报（`/hb/:token`）协议或核心安全不变量。
- 不将原型演示专用的假功能（顶栏原型切换条、渠道「模拟故障」、无令牌「模拟上报」）带入生产代码。

## Capabilities

### New Capabilities

- `web-console-themes`: 管理台四套差异化界面与交互主题、设置页可视化主题切换器、SQLite `settings` 表 `ui_theme` 物理记录持久化及公开只读外观引导端点 `GET /api/site`。

### Modified Capabilities

- `admin-security-hardening`: `PUT /api/settings` 新增 `ui_theme` 枚举白名单校验与非法值 `400` 原子回滚；常态已登录会话开放 `PUT /api/auth/password`（含 `X-Requested-With` CSRF 守卫）。
- `gateway-observability-ops`: `GET /api/settings/export` 与 `POST /api/settings/import` 纳入 `settings.ui_theme` 字段导出与单事务领域校验回滚。
- `push-logging`: `GET /api/messages` 返回筛选全量 `ok_count`、`avg_cost_ms` 及行级 `task_id`/`channel_id`/`is_fallback`；`GET /api/overview` 返回 `templates`、`logs_total` 与零依赖 `runtime` 遥测。
- `push-retry`: `GET /api/queue` 返回待投递正文 `body` 与顶层维护冻结标志 `paused`。
- `task-management`: `DELETE /api/tasks/:id` 被失联告警引用时返回 `409`；`GET /api/tasks` 返回近 7 日 `total_7d` 与 `ok_7d`。
- `heartbeat-monitoring`: `GET /api/heartbeats` 在 `down` 状态返回服务端 UTC 计算的 `overdue_secs`。
- `channel-delivery`: `POST /api/tasks/:id/test` 主渠道全败时单次触发备用渠道并返回 `fallback` 与 `title`；`GET /api/channels` 返回近 7 日 `ok_7d`/`failed_7d`/`last_ok_at`。

## Impact

- **后端代码**：`crates/server/src/{db.rs, api_admin.rs, lib.rs, queue.rs, push_log.rs, task.rs, heartbeat.rs, delivery.rs, push.rs}`、`crates/server/tests/http_e2e.rs` 及 `tests/e2e.sh`。
- **前端代码与静态产物**：`web/src/**`（共享领域层、线性 SVG 图标组件、语义表单组件与 4 套主题外壳/样式）、`web/public/fonts/**`（4 款 `.woff2` 与 `OFL.txt`）、重编入库的 `web/dist/**`；实施完成后清理临时目录 `prototypes/`。
- **文档与截图同步**：`docs/自研消息网关设计文档.md`、`docs/screenshots/*.png`、`README.md`、`README.en.md`（同步 schema v3、`is_fallback`、`GET /api/site`、常态 `PUT /api/auth/password`、管理端新增返回字段、任务删除 `409` 与四主题实机截图及说明）。
- **资源预算**：零新增 Rust 依赖；内嵌字体增量约 `96 KB`，release 二进制体积预计约 `4.35 MB`（基线 `4.23 MB`，远低于 `< 20 MB` 硬上限与 `~7 MB` 实务目标）；常态空闲 RSS 预计维持 `~7.5 MB`（`< 16 MB`）。
