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

系统 SHALL 提供需管理员会话的 `GET /api/settings/backup` 端点，在不停止服务的前提下导出一致性 SQLite 数据库快照文件（`Content-Disposition: attachment`）并清理临时导出文件。

#### Scenario: 运行中下载一致性备份

- **WHEN** 已登录管理员调用 `GET /api/settings/backup`
- **THEN** 返回 200 与可正常打开的完整 SQLite `.db` 二进制响应，服务继续正常响应后续请求且不遗留临时文件

### Requirement: 单定时线程与优雅退出

服务运行时 SHALL 至多维护 1 条轻量单定时线程，定期执行到期队列投递、心跳失联扫描、过期日志与过期会话清理及内存去重表清扫；收到 `SIGINT`/`SIGTERM` 时 SHALL 停止接收新连接、唤醒并等待定时线程与在途投递收口后退出。

#### Scenario: 收到停止信号后平滑退出

- **WHEN** 进程收到退出信号
- **THEN** 定时线程被唤醒并干净退出，不发生强杀挂起或数据库损坏
