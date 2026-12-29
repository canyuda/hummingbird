# Spec Delta

## ADDED Requirements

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
