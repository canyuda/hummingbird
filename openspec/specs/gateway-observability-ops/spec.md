# gateway-observability-ops Specification

## Purpose

提供完整的运维排障与可观测能力，包括推送日志完整正文查看与一键重发、Prometheus 指标导出、不停机在线 SQLite 热备份下载，以及单定时线程驱动的优雅退出。

## Requirements

### Requirement: 推送日志完整正文与一键重发

推送日志 SHALL 保存渲染后的完整标题与正文（`content_full`），并提供 `GET /api/messages/:id` 查询完整详情与 `POST /api/messages/:id/replay` 按原渠道一键重发（重发结果作为新日志落库并保留真实耗时与回执）。

#### Scenario: 查看日志详情并一键重发

- **WHEN** 一条正文超过 80 字符的推送日志已落库，管理员调用 `GET /api/messages/:id` 后调用 `POST /api/messages/:id/replay`
- **THEN** 详情接口返回完整未截断的正文与错误信息，重发向原渠道执行投递并写入新的终态日志

#### Scenario: 存量日志缺少完整正文

- **WHEN** 对升级前的历史日志（无 `content_full`）调用 `GET /api/messages/:id`
- **THEN** 回退展示 `content_brief`，不报错或崩溃

### Requirement: Prometheus 指标导出端点

系统 SHALL 提供 `GET /metrics` 端点输出 OpenMetrics/Prometheus 文本格式指标（包含按状态/渠道的推送计数、队列深度、心跳异常数与运行信息），默认公开只读且绝不包含消息内容或密钥；若环境变量 `HB_METRICS_TOKEN` 非空，则 SHALL 校验 `Authorization: Bearer <token>`，不匹配返回 401。

#### Scenario: 未配置令牌时公开抓取指标

- **WHEN** 未设置 `HB_METRICS_TOKEN` 并请求 `GET /metrics`
- **THEN** 返回 200 与 `text/plain` 格式指标正文，不含任何消息正文或密钥

#### Scenario: 配置令牌时校验 Bearer

- **WHEN** 已设置 `HB_METRICS_TOKEN = "secret-m"` 并请求 `GET /metrics`
- **THEN** 无令牌或错误令牌返回 401，携带 `Authorization: Bearer secret-m` 返回 200

### Requirement: 在线 SQLite 热备份下载

系统 SHALL 提供需管理员会话的 `GET /api/settings/backup` 端点，在不停止服务的前提下以流式方式导出一致性 SQLite 数据库快照文件（`Content-Disposition: attachment`），不得将整份数据库一次性读入堆内存，并在传输完毕或中止后自动清理临时导出文件。

#### Scenario: 运行中下载一致性备份

- **WHEN** 已登录管理员调用 `GET /api/settings/backup`
- **THEN** 返回 200 与可正常打开的完整 SQLite `.db` 二进制响应，服务继续正常响应后续请求且不遗留临时文件

#### Scenario: 流式热备份不将整库载入堆内存

- **WHEN** 执行 `GET /api/settings/backup` 导出快照文件
- **THEN** 响应以文件句柄流式输出并携带 `Content-Length`，临时文件随响应流释放后自动删除

### Requirement: 单定时线程与优雅退出

服务运行时 SHALL 至多维护 1 条轻量单定时线程，定期执行到期队列投递、心跳失联扫描、过期日志与过期会话清理及内存去重表清扫；收到 `SIGINT`/`SIGTERM` 时 SHALL 停止接收新连接、唤醒并等待定时线程与在途投递收口后退出。

#### Scenario: 收到停止信号后平滑退出

- **WHEN** 进程收到退出信号
- **THEN** 定时线程被唤醒并干净退出，不发生强杀挂起或数据库损坏

### Requirement: 配置 JSON 导出与原子导入

系统 SHALL 提供 `GET /api/settings/export` 导出站点设置（含 `ui_theme`）、渠道、模板、任务（含绑定）与心跳配置 JSON（心跳导出 `channel_names`、`fallback_channel_names` 与可选 `template_name`；默认脱敏，`?include_secrets=1` 时导出明文凭据；任务的 `retry` 与 `policy` 经规范化补齐默认值；绝不含用户、会话、日志与令牌哈希），以及 `POST /api/settings/import` 在单事务内按统一领域规则校验原子导入（默认 `mode = "skip"`，非法整批 400 回滚），同时兼容旧版 `{task_name, template_name}` 心跳快照，并为新建任务与心跳返回一次性明文令牌。改密与吊销其他会话 SHALL 在同一事务内原子执行。

#### Scenario: 默认脱敏导出与全量导入

- **WHEN** 管理员调用 `GET /api/settings/export` 检查无明文密钥后，再在空库调用 `POST /api/settings/import` 导入含渠道、模板、任务与心跳的配置 JSON
- **THEN** 全部对象原子创建成功并返回新建任务与心跳的一次性令牌，同名再次以 `mode = "skip"` 导入时跳过不报错

#### Scenario: 导入含非法模板语法时原子回滚

- **WHEN** `POST /api/settings/import` 批次中第 1 项渠道合法但第 2 项模板语法错误
- **THEN** 返回 400 且第 1 项渠道未被写入数据库

#### Scenario: 存量缺省策略任务导出规范化对象并与 CRUD 校验一致

- **WHEN** 库中某任务的 `retry_json` 或 `policy_json` 缺失字段或损坏，管理员调用 `GET /api/settings/export` 并在新库导入
- **THEN** 导出 JSON 中该任务的 `retry` 与 `policy` 均为补齐默认值的完整规范化对象，且导入阶段对渠道、模板、任务、心跳与设置的校验行为与单资源 CRUD 接口完全一致

#### Scenario: 导入含非法界面主题时原子回滚

- **WHEN** `POST /api/settings/import` 载荷中渠道合法但 `settings.ui_theme` 为未知主题名
- **THEN** 返回 `400` 且同批次渠道与其他设置均未被写入数据库

#### Scenario: 导出独立渠道心跳并兼容导入旧版任务关联心跳快照

- **WHEN** 管理员导出现有独立渠道心跳（含内置通知与自定义模板）得到 `channel_names` / `fallback_channel_names` / 可选 `template_name`，并另行导入一份旧版仅含 `task_name` 与 `template_name` 的心跳快照
- **THEN** 新格式心跳按指定主备渠道与模板导入；旧版快照自动从同名任务绑定解析主备渠道，仅在模板含 `heartbeat` 占位符时保留 `template_id`、否则自动设为内置通知
