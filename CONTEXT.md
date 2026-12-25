# Hummingbird（蜂鸟消息推送网关）

自托管的多渠道消息推送网关，围绕任务授权、模板渲染与多渠道出站投递组织核心领域语言。

## Language

**Channel（渠道）**:
一条配置好的外部消息接收通道（如钉钉机器人、企微应用、飞书机器人、Telegram、Bark、ntfy 或通用 webhook），可独立配置出站代理与超时时间。
_Avoid_: Provider, Target, Endpoint

**Template（模板）**:
一份可复用的消息标题与正文样式，以及其声明的变量与默认值集合。
_Avoid_: Layout, Format, MessageType

**Task（任务）**:
推送授权与路由的聚合对象：与调用令牌一一对应，持有一组绑定与一条重试策略；本身不负责定时触发。
_Avoid_: Job, Cron, Scheduler, App, Caller

**Binding（绑定）**:
任务内部的一条映射关系，将一个模板关联到一组目标渠道；调用方只能触发已绑定的模板，不能自行指定渠道。
_Avoid_: Route, Rule, Mapping

**Delivery（投递）**:
将渲染完成的消息向单个目标渠道执行出站发送（含渠道可用性检查、可选的同步重试或单次发送）的过程及其结果。
_Avoid_: Dispatch, Request, Notification

**RetryPolicy（重试策略）**:
任务级的失败重试规则，由启停开关、最大重试次数、执行模式（同步或异步）与退避基数共同构成。
_Avoid_: BackoffConfig, RetrySetting

**PushLog（推送日志）**:
每条消息在单个渠道进入终态后落盘的一条结果记录，归属于某一次推送批次并记录实际重试次数与耗时。
_Avoid_: AuditLog, History, Record

**Heartbeat（失联告警）**:
针对外部周期性作业设立的存活监测对象：在预期周期与宽限期内未收到心跳信号时视为失联并触发一次告警，再次收到信号后触发恢复通知。
_Avoid_: Cron, HealthCheck, PingJob

**QuietHours（静默时段）**:
任务级的免打扰时间窗口，定义起止时刻、时区偏移与窗口内消息处置方式（直接丢弃或延后投递）。
_Avoid_: MuteWindow, DndSchedule, SleepTime

**DedupPolicy（去重冷却）**:
任务级的短时抑制规则，在冷却窗口内对重复标识或相同内容的消息仅放行首次、跳过后续重复推送。
_Avoid_: Throttle, RateLimit, AntiSpam
