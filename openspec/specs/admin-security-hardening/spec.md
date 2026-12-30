# admin-security-hardening Specification

## Purpose

强化管理接口与配置写入的安全防护，包括非 GET 管理请求的 CSRF 头校验、日志保留天数输入边界验证，以及认证防爆破锁定和跨平台 HTTP 端到端回归测试。

## Requirements

### Requirement: 非 GET 管理接口 CSRF 头校验

除公开端点、任务 token 推送端点与心跳上报端点外，所有受会话守卫的非 GET `/api/*` 管理接口 SHALL 校验请求包含非空的 `X-Requested-With` 头；缺失时 SHALL 返回 403，且不影响 `POST /api/push`、`GET/POST /hb/<token>` 与公开登录端点。

#### Scenario: 缺失 X-Requested-With 的写请求被拒

- **WHEN** 已登录会话向 `POST /api/channels` 或 `PUT /api/settings` 发起请求且未携带 `X-Requested-With` 头
- **THEN** 返回 403 且数据不被修改

#### Scenario: 外部推送与心跳不受影响

- **WHEN** 调用方不带 `X-Requested-With` 调用 `POST /api/push` 或 `POST /hb/<token>`
- **THEN** 正常通过任务/心跳令牌校验并执行

### Requirement: 日志保留天数设置校验

`PUT /api/settings` 在写入 `log_retention_days` 时 SHALL 校验其为 `1..=3650` 范围内的有效整数；非法值 SHALL 返回 400 且保持整个设置更新事务原子回滚（不部分写入其他设置项）。

#### Scenario: 非法保留天数被拒

- **WHEN** 调用 `PUT /api/settings` 传入 `{"site_title": "X", "log_retention_days": "abc"}` 或 `{"log_retention_days": "0"}` 或 `{"log_retention_days": "9999"}`
- **THEN** 返回 400 错误，且 `site_title` 未被部分写入

### Requirement: 认证锁定与跨平台 HTTP 集成验证

防爆破锁定 SHALL 在同一用户名或 IP 连续失败 5 次后锁定 15 分钟并在成功登录后重置；项目 SHALL 提供可在 Windows、macOS 与 Linux 上直接通过 `cargo test` 执行的本地 HTTP 集成测试，覆盖登录、CSRF、渠道/模板/任务、推送、重试、降噪、心跳、队列、重发、指标与热备份主链路。

#### Scenario: 跨平台运行真实 HTTP 集成测试

- **WHEN** 在 Windows、macOS 或 Linux 上运行 `cargo test`
- **THEN** 集成测试启动本地随机端口服务与模拟接收器并验证完整端到端断言通过，无需外部 `lsof` 或 `/tmp`

### Requirement: 请求体上限与 JSON 语法显式拦截

除空请求体与公开心跳上报 `/hb/<token>` 外，请求体超过 2 MB SHALL 返回 `413`；`/api/*` 收到非空但非法 JSON 请求体时 SHALL 返回 `400`，不得静默回退为空对象继续执行。

#### Scenario: 超大请求体返回 413 且非法 JSON 返回 400

- **WHEN** 向 `POST /api/push` 发送超过 2 MB 的载荷或向 `POST /api/channels` 发送 `{bad json`
- **THEN** 分别返回 `413` 与 `400` 且数据不被写入

### Requirement: 防爆破表定时清扫与可选可信反代 IP

防爆破内存表 SHALL 由单定时线程每小时清扫已过期的锁定与失败计数条目；当环境变量 `HB_TRUST_PROXY=1` 时，系统 SHALL 读取 `X-Real-IP` 或 `X-Forwarded-For` 首个 IP 作为客户端地址，默认关闭以防直接暴露时被伪造头绕过锁定。

#### Scenario: 未开启信任反代时忽略伪造转发头

- **WHEN** 未设置 `HB_TRUST_PROXY` 且请求携带伪造 `X-Forwarded-For` 头连续失败 5 次
- **THEN** 锁定按真实连接 IP 生效而非伪造 IP

#### Scenario: 开启信任反代时按转发 IP 隔离

- **WHEN** 设置 `HB_TRUST_PROXY=1` 且来自同一反代地址的两个请求分别携带不同 `X-Real-IP`
- **THEN** 系统按各自 `X-Real-IP` 独立计数与锁定

### Requirement: 活跃会话查询与远程注销

系统 SHALL 复用现有 `sessions` 表提供无长连接的会话管理端点：`GET /api/auth/sessions` 返回未过期会话（含 `id`、`ip`、`user_agent`、`expires_at`、`is_current`，绝不返回 `token_hash`）；`DELETE /api/auth/sessions/:id` 注销指定会话（禁止踢出当前会话，返回 400）；`DELETE /api/auth/sessions/others` 注销除当前外全部会话。

#### Scenario: 踢出其他设备后旧会话立即失效

- **WHEN** 存在设备 A 与设备 B 两个有效会话，设备 A 调用 `DELETE /api/auth/sessions/:id` 踢出设备 B
- **THEN** 设备 B 下次请求 `/api/*` 返回 401，而设备 A 尝试删除自身会话返回 400

### Requirement: 并发请求上限保护

服务 SHALL 支持环境变量 `HB_MAX_CONCURRENCY`（默认 `64`）限制同时在途请求数；达到上限时 SHALL 在 accept 主线程立即返回 `503` 而不继续派生处理线程，保护小内存设备免受并发洪峰耗尽线程栈。

#### Scenario: 在途请求达到上限时快返 503

- **WHEN** 在途请求数已达 `HB_MAX_CONCURRENCY` 时有新请求到达
- **THEN** 新请求立即收到 `503`，不派生新线程且已有请求不受影响

### Requirement: 界面主题设置枚举校验

`PUT /api/settings` 在写入 `ui_theme` 时 SHALL 校验其为属于 `{"studio", "hardware", "editorial", "matrix"}` 的字符串；非法值或非字符串类型 SHALL 返回 `400` 且保持整个设置更新事务原子回滚（不部分写入其他设置项）。

#### Scenario: 合法主题枚举值保存成功

- **WHEN** 已登录管理员携带 `X-Requested-With` 头调用 `PUT /api/settings` 传入 `{"ui_theme": "matrix"}`
- **THEN** 返回 `200`，且数据库 `settings` 表 `key = 'ui_theme'` 更新为 `'matrix'`

#### Scenario: 非法主题值返回 400 且原子回滚

- **WHEN** 调用 `PUT /api/settings` 传入 `{"site_title": "ShouldNotStick", "ui_theme": "neon"}` 或 `{"ui_theme": 123}`
- **THEN** 返回 `400` 错误，且 `site_title` 与 `ui_theme` 均未被修改

### Requirement: 常态管理员会话修改密码

已通过会话鉴权且携带非空 `X-Requested-With` 头的管理员（无论 `must_change_password` 为 `true` 或 `false`）调用 `PUT /api/auth/password` 时，系统 SHALL 校验旧密码正确性与新密码长度（≥ 8 位），并在同一事务内更新密码哈希与吊销其他会话。

#### Scenario: 常态已登录会话在设置页修改密码

- **WHEN** 已完成首次改密（`must_change_password = false`）的管理员携带 `X-Requested-With` 调用 `PUT /api/auth/password` 并传入正确旧密码与 ≥ 8 位新密码
- **THEN** 返回 `200`，密码更新生效，当前会话保持有效且其他设备会话被吊销

#### Scenario: 缺失 CSRF 头被拒绝

- **WHEN** 常态已登录管理员不携带 `X-Requested-With` 头调用 `PUT /api/auth/password`
- **THEN** 返回 `403`，密码与现有会话均不被修改

### Requirement: 全局显示时区偏移设置校验

`GET /api/settings` SHALL 返回 `display_tz_offset_min`（默认 `"480"`，对应 `UTC+8`，且不暴露于无会话 `GET /api/site`）；`PUT /api/settings` 与 `POST /api/settings/import` 在写入 `display_tz_offset_min` 时 SHALL 校验其为 `-720..=840` 范围内的有效整数（分钟偏移），非法值 SHALL 返回 `400` 且保持整个设置或导入事务原子回滚。

#### Scenario: 合法显示时区偏移保存并回显

- **WHEN** 已登录管理员携带 `X-Requested-With` 头调用 `PUT /api/settings` 传入 `{"display_tz_offset_min": "0"}` 或 `{"display_tz_offset_min": 540}`
- **THEN** 返回 `200`，`GET /api/settings` 返回对应偏移字符串，且无会话 `GET /api/site` 不包含 `display_tz_offset_min` 字段

#### Scenario: 非法显示时区偏移返回 400 且原子回滚

- **WHEN** 调用 `PUT /api/settings` 传入 `{"site_title": "ShouldNotStick", "display_tz_offset_min": "999"}` 或 `"abc"`
- **THEN** 返回 `400` 错误，且 `site_title` 与 `display_tz_offset_min` 均未被修改
