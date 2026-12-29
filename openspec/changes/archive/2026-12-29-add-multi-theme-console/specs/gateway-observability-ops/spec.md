# Spec Delta

## MODIFIED Requirements

### Requirement: 配置 JSON 导出与原子导入

系统 SHALL 提供 `GET /api/settings/export` 导出站点设置（含 `ui_theme`）、渠道、模板、任务（含绑定）与心跳配置 JSON（默认脱敏；传 `?include_secrets=1` 时导出明文凭据；导出任务的 `retry` 与 `policy` SHALL 经规范化补齐默认值而非透传原始残缺/损坏 JSON；绝不含用户、会话、日志与令牌哈希），以及 `POST /api/settings/import` 在单事务内复用与单资源 CRUD 一致的领域写校验规则（含 `ui_theme` 枚举白名单校验）原子导入（默认 `mode = "skip"` 跳过重名，任一项非法整批 400 回滚），并为新建任务与心跳返回一次性明文令牌。此外，管理员修改密码时的凭据更新与吊销其他会话 SHALL 在同一数据库事务内原子执行。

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
