# channel-delivery Specification

## Purpose

统一管理所有渠道出站投递的读取、发送与失败语义，确保数据库锁不在网络请求期间被占用，并支持离线测试注入发送替身以验证完整投递行为。

## Requirements

### Requirement: 锁外执行渠道网络发送

推送发送、异步重试 drain、任务测试与渠道测试在执行出站网络发送时 SHALL NOT 持有 SQLite 数据库连接锁，以确保单次慢请求或超时不阻塞其他读写请求。

#### Scenario: 任务测试遇慢渠道不阻塞其他请求

- **WHEN** `POST /api/tasks/:id/test` 向响应缓慢的渠道发送测试消息
- **THEN** 并发执行的健康检查、登录、推送或列表读取请求仍可立即获得数据库锁并正常返回

### Requirement: 统一的渠道缺失或停用判定

推送投递、异步重试 drain 与任务测试在引用不存在或已停用的渠道时 SHALL 统一返回失败状态及错误文本 `channel missing/disabled`，且不得发起出站请求或触发重试。

#### Scenario: 任务测试包含已停用渠道

- **WHEN** 任务绑定中某个渠道已被停用或删除，调用 `POST /api/tasks/:id/test`
- **THEN** 该渠道结果为 `failed` 且 `error` 为 `channel missing/disabled`，不向该渠道发起网络请求

### Requirement: 可替换的出站发送接缝

渠道投递能力 SHALL 通过可注入的发送接缝隔离底层网络传输：生产环境使用真实 HTTP 发送实现，离线测试可注入可控发送替身而无需修改业务流程。

#### Scenario: 生产与测试共用同一投递路径

- **WHEN** 离线测试注入返回预设成功/失败序列的发送替身并执行推送或任务测试
- **THEN** 投递流程完整经过渠道读取、缺失判定、重试与结果组装，且不产生真实网络 I/O

### Requirement: 渠道测试与任务测试保持单次发送

`POST /api/channels/:id/test` 与 `POST /api/tasks/:id/test` SHALL 保持单次发送实况，无论任务重试配置如何均不执行重试，且 `channels_test` 允许测试已停用渠道以验证连通性。`POST /api/tasks/:id/test` SHALL 绕过全局维护模式、静默时段与去重冷却拦截且不写入 `push_logs`；全部主渠道失败时 SHALL 按序单次测试 `fallback_channel_ids`（任一成功即停），结果项附带 `fallback` 与渲染后 `title`。

#### Scenario: 已停用渠道连通性测试

- **WHEN** 渠道当前为停用状态，管理员调用 `POST /api/channels/:id/test`
- **THEN** 系统仍执行单次发送并返回真实回执（`ok`、`via_proxy`、`error`、`cost_ms`）

#### Scenario: 任务测试在主渠道全败时单次触发备用渠道并标记角色

- **WHEN** 某绑定配置了主渠道 A（失败）与备用渠道 B（成功），管理员调用 `POST /api/tasks/:id/test`（即使处于全局维护模式或静默时段）
- **THEN** 测试绕过维护/降噪拦截且不写入 `push_logs`，响应 `results` 同时包含 A（`status: "failed"`, `fallback: false`）与 B（`status: "ok"`, `fallback: true`），每项携带渲染后的 `title`，主/备渠道均只执行单次发送

### Requirement: 主备渠道降级投递

绑定 SHALL 支持可选备用渠道列表 `fallback_channel_ids`。仅当该绑定中全部主渠道均在按重试策略执行后进入终态失败时，系统 SHALL 依次向备用渠道执行投递；任一主渠道成功时 SHALL NOT 触发备用渠道。

#### Scenario: 主渠道重试耗尽后触发备用渠道

- **WHEN** 绑定配置主渠道 A 与备用渠道 B，主渠道 A 持续失败直至耗尽重试额度
- **THEN** 系统自动向备用渠道 B 投递，备用渠道 B 成功后返回对应结果并写入推送日志

#### Scenario: 主渠道成功时不触发备用渠道

- **WHEN** 绑定配置主渠道 A 与备用渠道 B，主渠道 A 首发或重试后成功
- **THEN** 备用渠道 B 不被调用，不产生多余告警

### Requirement: 渠道级出站限频保护

渠道 SHALL 支持可选每分钟出站速率上限（如 `rate_limit_per_min`），在超速时不得直接打穿上游限流接口。超速投递 SHALL 延迟转入异步队列等待后续投递，或按配置返回明确限频结果，避免触发上游平台封禁。

#### Scenario: 突发流量超过渠道每分钟上限

- **WHEN** 某渠道配置 `rate_limit_per_min = 2` 且 1 秒内连续发起 3 条投递
- **THEN** 前 2 条立即出站发送，第 3 条被限频拦截并转入延迟队列等待下一时间窗口投递

### Requirement: 富文本 Markdown 与多渠道协议扩展

渠道投递 SHALL 扩展支持 Discord、Slack、PushPlus、ServerChan 与 SMTP/Email 共 5 种新渠道（累计 13 种），并按模板格式 `text` / `markdown` 使用各渠道原生协议输出；不支持 Markdown 的渠道 SHALL 自动降级为纯文本。

#### Scenario: 发送至新增 HTTP 与 SMTP 渠道

- **WHEN** 配置合法的 Discord、Slack、PushPlus、ServerChan 或 SMTP 渠道并调用投递
- **THEN** 经由统一发送接缝组装对应协议载荷并完成发送或返回明确字段校验错误

#### Scenario: 不支持 Markdown 的渠道优雅降级

- **WHEN** 模板格式为 `markdown` 并投递至纯文本渠道
- **THEN** 消息被降级为可读纯文本发送，不因格式不兼容报错失败

### Requirement: 企微应用令牌接口与多应用缓存隔离

`wecom_app` 获取企业微信 `access_token` 时 SHALL 使用正确参数名 `corpsecret`，并按 `(corpid, sha256(secret))` 隔离进程内缓存；`dingtalk_bot` 追加加签参数时 SHALL 自适应判断 webhook URL 是否已含 `?`。

#### Scenario: 同企业配置两个不同应用互不串用缓存

- **WHEN** 同一 `corpid` 下配置了两个不同 `secret` 的 `wecom_app` 渠道
- **THEN** 两者分别请求并缓存各自的 `access_token`，请求查询参数使用 `corpsecret=` 而非 `corp_secret=`

#### Scenario: 钉钉加签兼容无查询串 URL

- **WHEN** 钉钉机器人渠道配置的 `webhook` 不包含 `?` 且设置了 `secret`
- **THEN** 签名参数以 `?timestamp=...&sign=...` 拼接；已包含 `?` 时以 `&timestamp=...&sign=...` 拼接

### Requirement: 通用 Webhook 自定义请求头与 HMAC 签名

通用 `webhook` 渠道 SHALL 支持可选 `headers`（键值对对象，跳过 CRLF 非法字符与保留头覆盖限制外正常透传）与可选 `secret`；配置 `secret` 时 SHALL 对最终 JSON 请求体字节计算 HMAC-SHA256 并附带 `X-Hummingbird-Signature: sha256=<hex>` 请求头。

#### Scenario: 通用 Webhook 附带自定义头与签名头

- **WHEN** `webhook` 渠道配置 `headers: {"X-Env": "prod"}` 与 `secret: "s1"` 并发起投递
- **THEN** 出站请求携带 `X-Env: prod` 与基于实际请求体计算的 `X-Hummingbird-Signature: sha256=<hex>`

### Requirement: 渠道高级可选参数与 SMTP Markdown HTML 邮件

渠道 SHALL 支持向后兼容的可选高级字段：Bark（`group`/`sound`/`level`/`icon`/`url`）、ntfy（`token`/`priority`/`tags`）、Telegram（`message_thread_id`/`disable_notification`）；SMTP 在 `format = "markdown"` 时 SHALL 发送含转义纯文本回退与简洁 HTML 的 `multipart/alternative` 邮件。

#### Scenario: SMTP Markdown 输出 multipart 邮件

- **WHEN** 使用 `format = "markdown"` 的模板向合法 SMTP 渠道投递含 `<script>` 文本的消息
- **THEN** 邮件同时包含 `text/plain` 与经过 HTML 转义的 `text/html` 正文，不出现未转义脚本标签

#### Scenario: 高级可选参数缺省时不改变既有载荷

- **WHEN** Bark、ntfy 或 Telegram 渠道未配置新增可选字段
- **THEN** 发送载荷保持原有字段结构，无多余空字段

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

### Requirement: 有界出站连接代理缓存与离线协议可验证性

出站 HTTP 代理客户端连接缓存 SHALL 具有固定容量上限（16 条，满容时淘汰最早条目），避免动态变更代理地址导致常驻进程内存无界增长。所有 13 种受支持渠道的脱敏/恢复规则与出站协议构建 SHALL 集中维护且可在不访问外网、不启动本地监听套接字的情况下完成离线验证（覆盖 12 种 HTTP 渠道请求 URL/头/签名/载荷与回执判定、`wecom_app` 多应用令牌缓存与轮换，以及 SMTP 报文 MIME 与 HTML 转义构建）。

#### Scenario: 动态代理配置下代理缓存保持有界

- **WHEN** 连续使用超过 16 个不同代理地址构建出站 HTTP 客户端
- **THEN** 进程内代理缓存条目数始终不超过 16，最早缓存项被淘汰

#### Scenario: 离线验证全渠道出站协议载荷与回执判定

- **WHEN** 运行离线单元测试通过内部传输替身验证 12 种 HTTP 渠道、`wecom_app` 令牌缓存与 SMTP 邮件构建
- **THEN** 无需真实网络请求或监听端口即可断言各渠道 URL、请求头、HMAC 签名、成功/失败回执判定、令牌缓存复用/隔离/过期刷新及 `multipart/alternative` HTML 转义正确性

### Requirement: 渠道列表返回近 7 日投递与最近成功统计

`GET /api/channels` SHALL 为每个渠道附带近 7 日 UTC 终态推送计数 `ok_7d`、`failed_7d` 以及最近一次成功时间 `last_ok_at`（无成功记录时为 `null`），均不得包含任何未脱敏敏感配置。

#### Scenario: 查询渠道列表获取近 7 日统计与最近成功时间

- **WHEN** 某渠道在近 7 日（UTC）内有 2 条成功与 1 条失败日志，管理员调用 `GET /api/channels`
- **THEN** 该渠道对象返回 `ok_7d: 2`、`failed_7d: 1` 及最近成功记录的 `last_ok_at`；无日志的渠道返回 `ok_7d: 0`、`failed_7d: 0`、`last_ok_at: null`
