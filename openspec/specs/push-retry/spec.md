# push-retry 能力规格

> 基线规格（源自变更 add-push-retry，2026-11-16 归档；已合并 deepen-server-modules 变更）。

## Purpose

定义任务级消息推送失败自动重试能力，涵盖规范化重试配置、发送前确定性失败拦截、同步指数退避与异步落库懒触发 drain，以及终态日志与统计一致性约束。

## Requirements

### Requirement: 任务级重试配置

任务 SHALL 支持重试配置 `retry_json`，字段：`enabled`（bool，默认 true）、`max`（重试次数，
默认 3，不含首发）、`mode`（`sync` | `async`，默认 `sync`）、`base_ms`（退避基数，默认 1000）。
任务创建/更新接口 SHALL 接受并回传规范化后的完整重试配置；未指定字段或存量库存在缺省/坏数据时，
`GET /api/tasks` SHALL 回传补齐默认值的规范化对象，而非空对象 `{}`。

#### Scenario: 创建任务携带重试配置

- **WHEN** `POST /api/tasks` 携带 `"retry":{"enabled":true,"max":5,"mode":"async","base_ms":2000}`
- **THEN** 创建成功，`GET /api/tasks` 回传该规范化配置

#### Scenario: 非法参数被拒（fail fast）

- **WHEN** `retry.max = 11` 或 `retry.base_ms = 50` 或 `retry.mode = "later"`
- **THEN** 返回 400 与明确错误信息，任务不被创建/更新

#### Scenario: 存量库升级

- **WHEN** 使用无 `retry_json` 列的旧数据库启动新版本
- **THEN** 自动迁移加列，旧任务取默认配置（sync / 3 次 / 1s），推送行为不变

#### Scenario: 缺省或损坏 retry_json 回退为规范化对象

- **WHEN** 某任务 `retry_json` 为损坏 JSON 或仅包含部分字段
- **THEN** `GET /api/tasks` 始终回传补齐默认值的完整规范化对象（`enabled:true`、`max:3`、`mode:"sync"`、`base_ms:1000`），推送行为不受影响

### Requirement: 发送前确定性失败不重试

以下失败 SHALL NOT 触发重试：模板未绑定（403）、无绑定渠道、消息超 64KB、渠道缺失/停用。
渠道测试与任务测试接口 SHALL 保持单次发送实况。

#### Scenario: 渠道被删后的推送

- **WHEN** 任务绑定的渠道已删除，调用推送
- **THEN** 该渠道结果为 failed（`channel missing/disabled`），不产生重试或队列条目

### Requirement: 同步重试（指数退避）

`mode=sync` 且 `enabled=true` 且 `max>0` 时，单渠道发送失败 SHALL 按指数退避
`base_ms × 2^(n-1)` 重试至多 `max` 次；响应 `results[]` 每项 SHALL 含 `retries`
（0 = 首发成功）；`cost_ms` SHALL 为全程累计耗时。渠道间并行不受退避拖累。

#### Scenario: 两次失败后第三次成功

- **WHEN** 渠道前 2 次调用失败、第 3 次成功，任务配置 max=3、base_ms=100
- **THEN** 响应该项 `status:"ok"`、`retries:2`，耗时 ≥ 300ms（100+200 退避）

#### Scenario: 重试耗尽

- **WHEN** 渠道持续失败，max=3
- **THEN** 响应该项 `status:"failed"`、`retries:3`，`push_logs` 落一条终态 failed 日志（含 retries）

### Requirement: 异步重试（落库 + 懒触发）

`mode=async` 时首发失败 SHALL 写入 `retry_queue`（含完整渲染文本、配置快照与条目类型 `kind = 'retry'`），响应该项 `status:"retrying"` 且首响 `batch_id` 为 null，并立即唤醒单定时线程。队列 drain SHALL 收敛至单一 single-flight 执行入口，仅由单定时线程按 `next_retry_at` 准时驱动及管理员 `POST /api/queue/drain` 同步触发（不再在推送收尾、`GET /api/messages` 或 `GET /api/overview` 中派生后台懒触发线程），单次至多处理 20 条，领取 SHALL 采用乐观占位防止并发双发。当全局维护模式处于激活状态（`drop` 或 `defer` 且未过截止时间）时，drain SHALL 暂停处理既有队列条目（不发送、不递增尝试次数、不因 `drop` 静默删除），待维护结束或切回 `off` 后恢复投递（仍受 1h/24h 滞留过期窗口约束）。

#### Scenario: 入队与终态日志

- **WHEN** 渠道第 1 次失败、第 2 次成功，任务配置 async / max=3 / base_ms=200
- **THEN** 首响该项 `status:"retrying"`；随后由单定时线程到期或 `POST /api/queue/drain` 推动 drain，`push_logs` 出现终态 ok 行且 `retries:1`，队列清空

#### Scenario: 队列滞留过期

- **WHEN** `kind = 'retry'` 的队列条目 `created_at` 距今超过 1 小时
- **THEN** drain 将其判为终态失败（`error = retry expired`）出队，不再发送，终态日志记录真实已重试次数 `retries = attempts - 1`（首发后未重试过即过期时为 `0`，已重试 1 次后过期时为 `1`）

#### Scenario: 任务禁用与删除

- **WHEN** 任务被禁用
- **THEN** drain 跳过其队列条目（保留，重新启用后继续）
- **WHEN** 任务被删除
- **THEN** 其队列条目被级联清理

#### Scenario: 待重试计数可见

- **WHEN** 队列非空时请求 `GET /api/overview`
- **THEN** 响应含 `pending_retries` 计数

#### Scenario: 无外部请求时由单定时线程准时执行

- **WHEN** 异步条目写入 `retry_queue` 后系统没有任何后续 HTTP 请求
- **THEN** 单定时线程在条目到期后唤醒并完成 drain 与终态落库

#### Scenario: 静默延迟条目采用 24 小时过期窗口

- **WHEN** `kind = 'deferred'` 的静默延迟条目创建于 2 小时前（小于 24 小时）且已到 `next_retry_at`
- **THEN** drain 正常投递该条目而非判为 `retry expired`；创建超过 24 小时仍未投递的延迟条目判为过期失败

#### Scenario: 维护窗口激活期间暂停既有队列投递

- **WHEN** 队列中已存在到期 `retry` 或 `deferred` 条目，且全局维护模式处于未过期的 `drop` 或 `defer` 状态，随后定时线程或 `POST /api/queue/drain` 触发 drain
- **THEN** 本次 drain 返回 `processed = 0`，既有条目保持原状（不外发、不递增 `attempts`、不被丢弃）；待维护到期或切回 `off` 后下一次 drain 恢复投递

### Requirement: 终态日志与统计一致性

`push_logs` 每条消息×渠道 SHALL 只在终态写一行（含 `retries` 与最终结果）；`GET /api/messages`
行数据 SHALL 含 `retries`。重试过程不得产生重复计数行。

#### Scenario: 异步终态不重复计数

- **WHEN** 一条消息异步重试后成功
- **THEN** 概览统计（今日总数/成功）对该消息×渠道只计 1 次

### Requirement: 失败重试状态转移一致性

系统 SHALL 对同步与异步重试使用一致的退避与终止判定规则：第 `n` 次重试等待 `base_ms × 2^(n-1)`，累计尝试达 `max + 1` 次后判为终态失败并记录 `retries = max`。

#### Scenario: 首次重试前即达上限

- **WHEN** 任务配置 `max = 1`，首发失败且第 1 次重试仍失败
- **THEN** 状态转移判为终态失败，不再等待下一次退避，记录 `retries = 1`

#### Scenario: 尚有重试额度时继续等待

- **WHEN** 任务配置 `max = 3`，已尝试 2 次（含首发）仍失败
- **THEN** 状态转移判为继续等待第 2 次重试，退避时间为 `base_ms × 2`

### Requirement: 离线验证同步与异步重试成功路径

在不启动外部 HTTP 服务或依赖公网的前提下，系统 SHALL 支持通过注入测试替身驱动同步重试成功、同步重试耗尽、异步入队后 drain 成功以及并发占位跳过等行为断言。

#### Scenario: 注入前两次失败第三次成功的替身

- **WHEN** 离线测试向系统注入前 2 次返回失败、第 3 次返回成功的发送替身并触发推送
- **THEN** 同步模式下断言最终 `status:"ok"` 且 `retries:2`，异步模式下断言首响 `status:"retrying"` 且 drain 后落库终态 `ok`、`retries:2`

### Requirement: 待重试与延迟队列管理

管理台 SHALL 支持通过 `GET /api/queue` 查看待重试与延迟队列条目（每条记录返回待投递完整正文 `body`，顶层返回服务端计算的维护冻结状态 `paused`），通过 `DELETE /api/queue/:id` 取消指定条目，并通过 `POST /api/queue/drain` 立即触发一次队列处理。

#### Scenario: 查看并取消队列条目

- **WHEN** 队列中存在 1 条待重试或延迟条目，管理员依次调用 `GET /api/queue` 与 `DELETE /api/queue/:id`
- **THEN** 列表返回该条目的任务、渠道、类型 `kind`、已尝试次数与下次触发时间；取消后条目被移除且不再发送

#### Scenario: 手动立即触发队列处理

- **WHEN** 管理员调用 `POST /api/queue/drain`
- **THEN** 系统立即唤醒/执行一次队列 drain 并返回触发确认

#### Scenario: 查看队列返回待投递正文与维护冻结状态

- **WHEN** 全局维护模式处于激活状态且队列中存在 1 条含完整正文的待投递条目，管理员调用 `GET /api/queue`
- **THEN** 响应顶层返回 `paused: true`，且该队列条目包含完整的待投递正文 `body`；维护模式关闭或过期后 `paused` 返回 `false`
