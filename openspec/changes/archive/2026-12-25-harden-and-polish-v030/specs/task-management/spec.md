# Spec Delta

## MODIFIED Requirements

### Requirement: 原子校验的任务创建与更新

`POST /api/tasks` 与 `PUT /api/tasks/:id` SHALL 在单个数据库事务内校验绑定引用的所有模板与渠道均存在且重试配置合法；引用不存在时 SHALL 返回 400 且不得修改既有任务或绑定数据；任务重名冲突 SHALL 返回 409；若更新试图解绑仍被心跳监控引用的 `(task_id, template_id)` SHALL 返回 409 并回滚。

#### Scenario: 更新任务传入不存在的模板 ID

- **WHEN** `PUT /api/tasks/:id` 的 `bindings` 引用了不存在的 `template_id`
- **THEN** 返回 400 错误，进程不发生 panic/abort，且该任务原有名称、重试配置与旧绑定保持不变

#### Scenario: 更新任务传入重复名称

- **WHEN** `PUT /api/tasks/:id` 将任务名改为已存在的另一任务名
- **THEN** 返回 409 错误，进程不发生 panic/abort，原任务保持不变

#### Scenario: 更新任务时重试配置越界

- **WHEN** `PUT /api/tasks/:id` 同时修改 `name` 和非法的 `retry.max = 11`
- **THEN** 返回 400 错误，且 `name` 未被部分写入

#### Scenario: 解绑仍被心跳引用的模板返回 409

- **WHEN** 某心跳监控引用了 `(task_id=1, template_id=2)`，调用 `PUT /api/tasks/1` 的新 `bindings` 移除了模板 `2`
- **THEN** 返回 409，任务原有名称与旧绑定保持不变

## ADDED Requirements

### Requirement: 模板删除同步校验心跳引用

`DELETE /api/templates/:id` SHALL 同时校验 `task_bindings` 与 `heartbeats` 引用；若模板仍被任一心跳监控引用，SHALL 返回 `409` 并拒绝删除，不得触发外键约束 panic。

#### Scenario: 删除被心跳引用的模板返回 409

- **WHEN** 某模板仍被 `heartbeats` 表记录引用并调用 `DELETE /api/templates/:id`
- **THEN** 返回 `409`，模板记录保留且进程不 panic

### Requirement: POST 推送支持 URL 查询参数与对称路径直连

`POST /api/push` SHALL 支持通过 URL 查询参数传递 `template` 与 `dedup_key`（优先级高于 JSON body 同名字段）；系统 SHALL 同步提供 `POST /push/<token>?template=&dedup_key=` 端点，直接接受原始 JSON body 作为模板变量，兼容无法配置 `Authorization` 头的监控系统。

#### Scenario: 查询参数覆盖 JSON body 同名字段

- **WHEN** 多绑定任务调用 `POST /api/push?template=alert&dedup_key=q1`，且 JSON body 中自带 `"template": "ignored"`
- **THEN** 系统按 `template = "alert"` 与 `dedup_key = "q1"` 解析绑定与去重

#### Scenario: POST 路径令牌直连原始 JSON

- **WHEN** 调用 `POST /push/<token>?template=alert` 携带原始 Alertmanager JSON 且无 `Authorization` 头
- **THEN** 系统校验路径令牌、渲染原始 JSON 并按绑定完成投递
