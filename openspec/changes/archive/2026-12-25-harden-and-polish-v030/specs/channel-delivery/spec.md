# Spec Delta

## ADDED Requirements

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

`PUT /api/channels/:id` SHALL 对不存在渠道返回 `404`、对空 `name` 返回 `400`，并忽略修改 `type`；`DELETE /api/channels/:id` 若该渠道仍被任意任务的主渠道或备用渠道引用，SHALL 返回 `409` 并拒绝删除。

#### Scenario: 更新不存在渠道或空名称被拒

- **WHEN** 调用 `PUT /api/channels/999` 或提交 `{"name": ""}`
- **THEN** 分别返回 `404` 与 `400`，数据库不被修改

#### Scenario: 删除仍被任务主备渠道引用的渠道返回 409

- **WHEN** 某渠道存在于任一任务的 `channel_ids` 或 `fallback_channel_ids` 中，调用 `DELETE /api/channels/:id`
- **THEN** 返回 `409`，渠道记录保持完整
