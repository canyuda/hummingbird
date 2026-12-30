# Spec Delta

## MODIFIED Requirements

### Requirement: 渠道更新校验与引用删除保护

渠道创建、更新与配置导入 SHALL 共用同一领域写校验规则：`name` 去除首尾空白后不得为空（空或纯空白返回 `400`），`config` 缺省为空对象 `{}` 且若提供则必须为 JSON 对象（非对象返回 `400`）。`PUT /api/channels/:id` SHALL 对不存在渠道返回 `404`、对空或纯空白 `name` 返回 `400`，并忽略修改 `type`；`DELETE /api/channels/:id` 若该渠道仍被任意任务或失联告警的主渠道或备用渠道引用，SHALL 返回 `409` 并拒绝删除。

#### Scenario: 更新不存在渠道或空名称被拒

- **WHEN** 调用 `PUT /api/channels/999` 或提交 `{"name": ""}`
- **THEN** 分别返回 `404` 与 `400`，数据库不被修改

#### Scenario: 删除仍被任务主备渠道引用的渠道返回 409

- **WHEN** 某渠道存在于任一任务的 `channel_ids` 或 `fallback_channel_ids` 中，调用 `DELETE /api/channels/:id`
- **THEN** 返回 `409`，渠道记录保持完整

#### Scenario: 删除仍被失联告警主备渠道引用的渠道返回 409

- **WHEN** 某渠道存在于任一失联告警的 `channel_ids` 或 `fallback_channel_ids` 中，调用 `DELETE /api/channels/:id`
- **THEN** 返回 `409`，渠道记录与失联告警配置保持完整

#### Scenario: 创建或导入渠道统一校验空白名称与非对象配置

- **WHEN** 通过 `POST /api/channels` 或 `POST /api/settings/import` 提交 `name: "   "` 或 `config: "not-an-object"`
- **THEN** 两者均返回 `400`，不写入脏渠道记录
