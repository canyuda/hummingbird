# Spec Delta

## MODIFIED Requirements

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
