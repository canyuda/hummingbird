# Spec Delta

## MODIFIED Requirements

### Requirement: 在线 SQLite 热备份下载

系统 SHALL 提供需管理员会话的 `GET /api/settings/backup` 端点，在不停止服务的前提下以流式方式导出一致性 SQLite 数据库快照文件（`Content-Disposition: attachment`），不得将整份数据库一次性读入堆内存，并在传输完毕或中止后自动清理临时导出文件。

#### Scenario: 运行中下载一致性备份

- **WHEN** 已登录管理员调用 `GET /api/settings/backup`
- **THEN** 返回 200 与可正常打开的完整 SQLite `.db` 二进制响应，服务继续正常响应后续请求且不遗留临时文件

#### Scenario: 流式热备份不将整库载入堆内存

- **WHEN** 执行 `GET /api/settings/backup` 导出快照文件
- **THEN** 响应以文件句柄流式输出并携带 `Content-Length`，临时文件随响应流释放后自动删除

## ADDED Requirements

### Requirement: 配置 JSON 导出与原子导入

系统 SHALL 提供 `GET /api/settings/export` 导出站点设置、渠道、模板、任务（含绑定）与心跳配置 JSON（默认脱敏；传 `?include_secrets=1` 时导出明文凭据；绝不含用户、会话、日志与令牌哈希），以及 `POST /api/settings/import` 在单事务内原子校验导入（默认 `mode = "skip"` 跳过重名，任一项非法整批 400 回滚），并为新建任务与心跳返回一次性明文令牌。

#### Scenario: 默认脱敏导出与全量导入

- **WHEN** 管理员调用 `GET /api/settings/export` 检查无明文密钥后，再在空库调用 `POST /api/settings/import` 导入含渠道、模板、任务与心跳的配置 JSON
- **THEN** 全部对象原子创建成功并返回新建任务与心跳的一次性令牌，同名再次以 `mode = "skip"` 导入时跳过不报错

#### Scenario: 导入含非法模板语法时原子回滚

- **WHEN** `POST /api/settings/import` 批次中第 1 项渠道合法但第 2 项模板语法错误
- **THEN** 返回 400 且第 1 项渠道未被写入数据库
