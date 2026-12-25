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
