# Spec Delta

## MODIFIED Requirements

### Requirement: 敏感字段按渠道类型脱敏

`GET /api/channels` 返回的 `config` SHALL 按各渠道类型实际定义的敏感字段进行脱敏（覆盖钉钉/企微应用/飞书/通用 webhook 的 `secret`、Telegram 的 `bot_token`、Bark 的 `key`、ntfy 的 `token`、PushPlus 的 `token`、ServerChan 的 `sendkey`、SMTP 的 `password`、Discord/Slack 的 webhook URL 查询串或路径令牌，以及通用 webhook `headers` 中名称含 `auth`/`token`/`key`/`secret`/`cookie`/`pass` 的敏感头值），且不得泄露原始密钥明文。

#### Scenario: 读取不同渠道类型的脱敏结果

- **WHEN** 存在 `dingtalk_bot`（含 `secret`）、`telegram`（含 `bot_token`）与 `bark`（含 `key`）渠道并调用 `GET /api/channels`
- **THEN** 这些字段在响应中统一显示为 `"***"`，明文不出现在响应体中

#### Scenario: 新增渠道敏感凭据脱敏与对称还原

- **WHEN** 存在 `discord`、`slack`、`pushplus`（含 `token`）、`serverchan`（含 `sendkey`）与 `smtp`（含 `password`）渠道，先调用 `GET /api/channels` 再将脱敏配置原样 `PUT` 回写
- **THEN** 响应中敏感字段被脱敏（密钥类为 `"***"`，含查询串的 webhook URL 为 `?***`），回写后库中原始凭据完整保留；修改 webhook 基础路径残留 `?***` 时不得误回填旧 URL

#### Scenario: Webhook 自定义敏感头与 ntfy 令牌脱敏还原

- **WHEN** 通用 `webhook` 配置 `secret: "wh-sec"` 与 `headers: {"Authorization": "Bearer abc", "X-Env": "prod"}`，`ntfy` 配置 `token: "tk_123"`，先 `GET /api/channels` 再原样 `PUT` 回写
- **THEN** 响应中 `secret`、`Authorization` 与 `ntfy.token` 均为 `"***"`，`X-Env` 保持 `"prod"`，回写后库中全部原始凭据完整保留
