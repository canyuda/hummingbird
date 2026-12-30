# Spec Delta

## ADDED Requirements

### Requirement: 全局显示时区偏移设置校验

`GET /api/settings` SHALL 返回 `display_tz_offset_min`（默认 `"480"`，对应 `UTC+8`，且不暴露于无会话 `GET /api/site`）；`PUT /api/settings` 与 `POST /api/settings/import` 在写入 `display_tz_offset_min` 时 SHALL 校验其为 `-720..=840` 范围内的有效整数（分钟偏移），非法值 SHALL 返回 `400` 且保持整个设置或导入事务原子回滚。

#### Scenario: 合法显示时区偏移保存并回显

- **WHEN** 已登录管理员携带 `X-Requested-With` 头调用 `PUT /api/settings` 传入 `{"display_tz_offset_min": "0"}` 或 `{"display_tz_offset_min": 540}`
- **THEN** 返回 `200`，`GET /api/settings` 返回对应偏移字符串，且无会话 `GET /api/site` 不包含 `display_tz_offset_min` 字段

#### Scenario: 非法显示时区偏移返回 400 且原子回滚

- **WHEN** 调用 `PUT /api/settings` 传入 `{"site_title": "ShouldNotStick", "display_tz_offset_min": "999"}` 或 `"abc"`
- **THEN** 返回 `400` 错误，且 `site_title` 与 `display_tz_offset_min` 均未被修改
