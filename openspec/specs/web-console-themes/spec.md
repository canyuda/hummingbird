# web-console-themes Specification

## Purpose

提供蜂鸟 Web 管理台的多套差异化界面与交互主题能力，将用户所选主题作为持久化记录存储于数据库 `settings` 表，并在登录、强制改密与全部管理模块间保持一致的视觉与交互体验。

## Requirements

### Requirement: 数据库主题记录初始化与版本化迁移

数据库 schema 升级至 `PRAGMA user_version = 3` 后，`settings` 表 SHALL 存在 `key = 'ui_theme'` 的物理记录（默认值为 `'studio'`），且 `push_logs` 与 `retry_queue` 表 SHALL 存在 `is_fallback INTEGER NOT NULL DEFAULT 0` 列。全新空库初始化与存量库升级均 SHALL 幂等完成上述变更，且不得覆盖已有自定义 `ui_theme` 值。

#### Scenario: 全新空库初始化写入默认主题记录与降级列

- **WHEN** 在空数据库路径首次启动服务并完成初始化
- **THEN** `PRAGMA user_version` 为 `3`，`SELECT value FROM settings WHERE key = 'ui_theme'` 返回 `'studio'`，且 `push_logs` 与 `retry_queue` 均含 `is_fallback` 列（默认 `0`）

#### Scenario: 存量 v2 数据库升级保留既有设置并补写主题记录

- **WHEN** 使用已有 `user_version = 2` 的数据库启动服务（`settings` 表不含 `ui_theme`，但含 `site_title` 等既有记录，且 `push_logs` / `retry_queue` 不含 `is_fallback` 列）
- **THEN** 升级后 `PRAGMA user_version` 为 `3`，既有 `site_title` 与历史日志完好保留，`settings` 表新增 `('ui_theme', 'studio')`（若已有合法自定义值则保留原值），且历史日志的 `is_fallback` 默认为 `0`

### Requirement: 公开站点外观引导端点

系统 SHALL 提供无需会话认证的只读端点 `GET /api/site`，仅返回 `{ site_title, site_slogan, site_icon, theme_color, ui_theme }` 五个非敏感外观字段，供未登录页与首登强制改密页渲染一致的主题与品牌信息；内嵌静态文件服务 SHALL 为 `.woff2` 与 `.txt` 返回对应标准 `Content-Type`。

#### Scenario: 未登录拉取公开站点外观

- **WHEN** 未携带会话 Cookie 的客户端请求 `GET /api/site`
- **THEN** 返回 `200` 及当前数据库保存的 `site_title`、`site_slogan`、`site_icon`、`theme_color` 与 `ui_theme`

#### Scenario: 不泄露运维状态或敏感配置

- **WHEN** 客户端请求 `GET /api/site`
- **THEN** 响应 JSON 不包含 `maintenance_mode`、`maintenance_until`、`log_retention_days` 或任何渠道凭据、令牌与会话信息

### Requirement: 四套差异化管理台主题与设置页实时切换

Web 管理台 SHALL 内置 `studio`、`hardware`、`editorial`（专属 `⌘K` 命令台）与 `matrix` 四套完整布局与交互主题，所有读数直连真实后端接口且不含原型假控件，设置页统一采用内置线性蜂鸟徽标（`site_icon` 仅作接口兼容透传）。点击主题卡片 SHALL 即刻切换、同步该主题代表色并调用 `PUT /api/settings` 落库，失败自动回滚。

#### Scenario: 点击主题卡片即刻落库联动代表色且刷新保持

- **WHEN** 管理员在「站点与系统设置」页点击 `hardware`、`editorial` 或 `matrix` 主题卡片，随后刷新浏览器或在新会话打开登录页
- **THEN** 界面立即切换并自动提交 `{ ui_theme, theme_color }`（代表色分别为 `#10b981`、`#1b6246`、`#1d4ed8`、`#1b60cc`），按相对亮度自动计算主按钮前景色保对比度；接口失败时自动回滚并提示；刷新及登录页均保持已落库主题；设置页支持手动改色及「恢复主题代表色」

#### Scenario: 全部主题保留完整原版功能与交互边界

- **WHEN** 管理员在任意一套主题下操作概览、渠道、模板、任务、失联告警、队列、推送日志与站点与系统设置 8 个模块
- **THEN** 全部既有 CRUD、测试、预设与草稿预览、主备绑定与降噪重试、一次性令牌、队列 Drain/取消与正文展示、日志筛选分页对账与重发、维护模式、改密、会话管理、配置导入导出与热备份均完整可用；多列表单同排控件水平对齐；`Ctrl+K`/`⌘K` 仅在 `editorial` 生效；顶栏快捷维护开启默认置空 `maintenance_until`；`matrix` 在 `< 900px` 视口切换为含「← 返回列表」的单屏推入模式
