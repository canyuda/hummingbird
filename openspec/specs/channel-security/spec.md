# channel-security Specification

## Purpose

保证所有渠道敏感凭据（密钥、带查询参数的回调 URL 及含认证信息的代理地址）在管理接口响应中被一致脱敏，并在编辑回写时安全地还原未修改的凭据而不会误覆盖或误回填。

## Requirements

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

### Requirement: URL 查询串与代理凭据脱敏

`GET /api/channels` SHALL 对包含查询参数的 `webhook`（钉钉/企微机器人/飞书）及通用 webhook `url` 保留基础路径并将查询串脱敏为 `?***`；对包含认证信息的 `proxy` URL（如 `http://user:pass@host:port`）SHALL 将凭据部分脱敏为 `scheme://***@host:port`。

#### Scenario: 通用 webhook url 与带认证 proxy 脱敏

- **WHEN** 通用 webhook 渠道的 `url` 为 `https://example.com/hook?token=xyz` 且 `proxy` 为 `http://alice:s3cr3t@127.0.0.1:7890`
- **THEN** `GET /api/channels` 返回 `url: "https://example.com/hook?***"` 和 `proxy: "http://***@127.0.0.1:7890"`

#### Scenario: 无查询串 URL 与无认证 proxy 保持原样

- **WHEN** 渠道 `url` 为 `http://127.0.0.1:18981/hook` 且 `proxy` 为 `http://127.0.0.1:7890`
- **THEN** `GET /api/channels` 原样返回 `url` 与 `proxy`

### Requirement: 对称且校验基础地址的凭据还原

`PUT /api/channels/:id` 回写配置时，纯密钥占位符 `"***"` SHALL 还原库中原值；URL 占位符 `?***` SHALL **仅在基础路径（`?` 之前部分）与库中原值一致时**还原原查询串；代理凭据占位符 `scheme://***@host` SHALL **仅在 `scheme` 与 `@` 之后地址与库中原值一致时**还原原凭据，否则保留用户新输入值。

#### Scenario: 原样保存脱敏配置不覆盖真实凭据

- **WHEN** 管理员把 `GET /api/channels` 返回的含 `"***"`、`?***` 与 `scheme://***@host` 的 `config` 原样 `PUT` 回去
- **THEN** 库中原始密钥、完整查询串与代理认证凭据全部保留

#### Scenario: 修改基础路径但残留 ?*** 不得误回填旧 URL

- **WHEN** 原 `webhook` 为 `https://old.example/hook?key=abc`，管理员提交 `https://new.example/hook?***`
- **THEN** 系统不得将旧 URL 回填覆盖新地址

#### Scenario: 修改代理主机但残留 *** 凭据不得误回填旧代理

- **WHEN** 原 `proxy` 为 `http://alice:s3cr3t@127.0.0.1:7890`，管理员提交 `http://***@10.0.0.2:7890`
- **THEN** 系统不得将旧代理凭据回填到新主机地址
