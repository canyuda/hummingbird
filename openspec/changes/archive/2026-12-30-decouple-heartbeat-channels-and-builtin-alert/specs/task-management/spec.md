# Spec Delta

## ADDED Requirements

### Requirement: 任务与渠道模板绑定的单事务原子校验

`POST /api/tasks` 与 `PUT /api/tasks/:id` SHALL 在单个数据库事务内校验绑定引用的所有模板与渠道均存在且重试配置合法；引用不存在时 SHALL 返回 400 且不得修改既有任务或绑定数据；任务重名冲突 SHALL 返回 409。

#### Scenario: 更新任务传入不存在的模板 ID

- **WHEN** `PUT /api/tasks/:id` 的 `bindings` 引用了不存在的 `template_id`
- **THEN** 返回 400 错误，进程不发生 panic/abort，且该任务原有名称、重试配置与旧绑定保持不变

#### Scenario: 更新任务传入重复名称

- **WHEN** `PUT /api/tasks/:id` 将任务名改为已存在的另一任务名
- **THEN** 返回 409 错误，进程不发生 panic/abort，原任务保持不变

#### Scenario: 更新任务时重试配置越界

- **WHEN** `PUT /api/tasks/:id` 同时修改 `name` 和非法的 `retry.max = 11`
- **THEN** 返回 400 错误，且 `name` 未被部分写入

## REMOVED Requirements

### Requirement: 原子校验的任务创建与更新

**Reason**: 失联告警与任务解耦后，更新任务绑定不再受心跳模板引用 409 约束。

**Migration**: 由「任务与渠道模板绑定的单事务原子校验」承接全部任务创建与更新的事务原子校验语义。

### Requirement: 任务删除校验失联告警引用

**Reason**: 失联告警已独立持有主备渠道并移除 `task_id` 外键关联，删除任务不再影响任何失联告警。

**Migration**: `DELETE /api/tasks/:id` 直接删除目标任务及其绑定，无需预先修改或删除失联告警。
