# Spec Delta

## ADDED Requirements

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
