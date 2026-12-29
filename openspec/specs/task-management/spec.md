# task-management Specification

## Purpose

维护任务、模板绑定与任务 token 的完整性与安全不变量，保证创建/更新具备事务原子性与输入校验，避免非法请求导致进程 panic，并统一绑定解析与 token 校验语义。

## Requirements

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

### Requirement: 模板更新的唯一约束错误处理

`PUT /api/templates/:id` 修改模板名与他人冲突时 SHALL 返回 409，不得因未处理唯一约束错误而导致进程 panic/abort。

#### Scenario: 更新模板重名

- **WHEN** `PUT /api/templates/:id` 将模板名改为已存在的其他模板名
- **THEN** 返回 409 错误，原模板名称保持不变

### Requirement: 统一的绑定解析与多绑定省略模板语义

外部推送解析模板与渠道组时 SHALL 使用单一绑定解析语义：引用未绑定模板返回 403；单条请求省略 `template` 且任务恰有 1 条绑定时自动选中该绑定；省略 `template` 且任务存在多条绑定时 SHALL 返回 400 要求显式指定模板。

#### Scenario: 多绑定任务省略 template

- **WHEN** 任务绑定了 2 个以上模板，调用 `POST /api/push` 或 `GET /push/<token>` 且未传 `template`
- **THEN** 返回 400 明确提示需指定模板（而非 403）

#### Scenario: 单绑定任务省略 template

- **WHEN** 任务恰有 1 条绑定，调用 `POST /api/push` 未传 `template`
- **THEN** 自动解析并使用该唯一绑定执行推送

#### Scenario: 引用未绑定模板

- **WHEN** 调用方传入存在但未绑定到该任务的模板名或 ID
- **THEN** 返回 403（`not bound`）且不触发任何发送或重试

### Requirement: 集中的任务 token 生命周期

任务 token 的签发、重生成与校验 SHALL 遵守“库内仅存 SHA-256 哈希、明文仅在创建或重生成响应中返回一次”的安全不变量，重生成后旧 token 立即失效。

#### Scenario: 创建与轮换 token

- **WHEN** 创建任务后调用 `POST /api/tasks/:id/token/regenerate`
- **THEN** 返回新的 `hb` 前缀 token，列表接口仅暴露 `token_prefix`，旧 token 调用推送返回 401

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

### Requirement: 任务删除校验失联告警引用

`DELETE /api/tasks/:id` SHALL 在删除前检查 `heartbeats` 引用；若任务仍被任一失联告警引用，SHALL 返回 `409 Conflict` 并拒绝删除，不得静默级联删除相关失联告警。

#### Scenario: 删除仍被失联告警引用的任务返回 409

- **WHEN** 某任务仍被 `heartbeats` 表记录引用并调用 `DELETE /api/tasks/:id`
- **THEN** 返回 `409`，任务与关联失联告警记录均保持完整

#### Scenario: 解除失联告警引用后允许删除任务

- **WHEN** 先删除引用该任务的失联告警记录，再调用 `DELETE /api/tasks/:id`
- **THEN** 返回 `200`，任务及其绑定被正常删除

### Requirement: 任务列表返回近 7 日投递统计

`GET /api/tasks` SHALL 为每个任务附带近 7 日 UTC 终态日志计数 `total_7d` 与 `ok_7d`（命中 `idx_push_logs_user_time` 复合索引聚合，无记录时均为 `0`）。

#### Scenario: 查询任务列表获取近 7 日送达统计

- **WHEN** 某任务在近 7 日（UTC）内有 3 条成功与 1 条失败终态推送日志，管理员调用 `GET /api/tasks`
- **THEN** 该任务对象返回 `total_7d: 4` 与 `ok_7d: 3`；无日志的新任务返回 `total_7d: 0` 与 `ok_7d: 0`
