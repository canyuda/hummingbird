## MODIFIED Requirements

### Requirement: 渠道更新校验与引用删除保护

渠道创建、更新与配置导入 SHALL 共用同一领域写校验规则：`name` 去除首尾空白后不得为空（空或纯空白返回 `400`），`config` 缺省为空对象 `{}` 且若提供则必须为 JSON 对象（非对象返回 `400`）。`PUT /api/channels/:id` SHALL 对不存在渠道返回 `404`、对空或纯空白 `name` 返回 `400`，并忽略修改 `type`；`DELETE /api/channels/:id` 若该渠道仍被任意任务的主渠道或备用渠道引用，SHALL 返回 `409` 并拒绝删除。

#### Scenario: 更新不存在渠道或空名称被拒

- **WHEN** 调用 `PUT /api/channels/999` 或提交 `{"name": ""}`
- **THEN** 分别返回 `404` 与 `400`，数据库不被修改

#### Scenario: 删除仍被任务主备渠道引用的渠道返回 409

- **WHEN** 某渠道存在于任一任务的 `channel_ids` 或 `fallback_channel_ids` 中，调用 `DELETE /api/channels/:id`
- **THEN** 返回 `409`，渠道记录保持完整

#### Scenario: 创建或导入渠道统一校验空白名称与非对象配置

- **WHEN** 通过 `POST /api/channels` 或 `POST /api/settings/import` 提交 `name: "   "` 或 `config: "not-an-object"`
- **THEN** 两者均返回 `400`，不写入脏渠道记录

## ADDED Requirements

### Requirement: 有界出站连接代理缓存与离线协议可验证性

出站 HTTP 代理客户端连接缓存 SHALL 具有固定容量上限（16 条，满容时淘汰最早条目），避免动态变更代理地址导致常驻进程内存无界增长。所有 13 种受支持渠道的脱敏/恢复规则与出站协议构建 SHALL 集中维护且可在不访问外网、不启动本地监听套接字的情况下完成离线验证（覆盖 12 种 HTTP 渠道请求 URL/头/签名/载荷与回执判定、`wecom_app` 多应用令牌缓存与轮换，以及 SMTP 报文 MIME 与 HTML 转义构建）。

#### Scenario: 动态代理配置下代理缓存保持有界

- **WHEN** 连续使用超过 16 个不同代理地址构建出站 HTTP 客户端
- **THEN** 进程内代理缓存条目数始终不超过 16，最早缓存项被淘汰

#### Scenario: 离线验证全渠道出站协议载荷与回执判定

- **WHEN** 运行离线单元测试通过内部传输替身验证 12 种 HTTP 渠道、`wecom_app` 令牌缓存与 SMTP 邮件构建
- **THEN** 无需真实网络请求或监听端口即可断言各渠道 URL、请求头、HMAC 签名、成功/失败回执判定、令牌缓存复用/隔离/过期刷新及 `multipart/alternative` HTML 转义正确性
