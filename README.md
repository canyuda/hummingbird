<div align="center">

# 🐦 蜂鸟 Hummingbird

**为小内存设备而生的多渠道消息推送网关**

[![Release](https://img.shields.io/github/v/release/canyuda/hummingbird)](https://github.com/canyuda/hummingbird/releases/latest)
[![CI](https://github.com/canyuda/hummingbird/actions/workflows/build.yml/badge.svg)](https://github.com/canyuda/hummingbird/actions/workflows/build.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
![Idle RSS](https://img.shields.io/badge/idle%20RSS-7.5_MB-2ea44f)
![Single Binary](https://img.shields.io/badge/single%20binary-4.4_MB-blue)
[![Website](https://img.shields.io/badge/website-hummingbird.canyuda.top-2ea44f)](https://hummingbird.canyuda.top)

**中文** · [English](README.en.md) · 🌐 [项目落地页](https://hummingbird.canyuda.top)

</div>

---

蜂鸟是一个自托管的消息推送网关：一个 **4.4 MB**（Windows x64 `v0.5.0` 实测，含四套主题前端与本地字体；macOS arm64 基线 3.0 MB）的单文件二进制，常驻内存基线约 **7–10 MB**（目标 `< 16 MB`），在树莓派 3B+（1 GB 内存）这样的小内存设备上稳跑。脚本、定时任务、监控系统只管调一个 HTTP 接口，模板渲染（`minijinja`）、告警降噪、全局维护模式、失联告警（Heartbeat）、13 渠道分发（含 Markdown / SMTP HTML / Webhook HMAC 签名与自定义头 / 限频 / 主备降级）、代理、队列与日志检索都交给它。

## 📸 界面预览（内置四套可切换主题）

Web 管理台内置 **4 套布局与交互范式迥异的主题**，可在「设置 → 界面主题风格」点击卡片即时切换并持久化到 SQLite `settings.ui_theme`（未登录与首登改密页经公开 `GET /api/site` 与 `localStorage` 无闪烁同步；支持任意强调色并按相对亮度自动计算 `--hb-accent-fg` 对比度）：

| A · 右抽屉流（`studio`，默认） | B · 工业硬件电传台（`hardware`） |
|---|---|
| ![Studio 主题](docs/screenshots/theme-studio.png) | ![Hardware 主题](docs/screenshots/theme-hardware.png) |
| **C · 瑞士极简画册（`editorial`，独占 `⌘K`）** | **D · 暗夜高密双屏矩阵（`matrix`，58/42 双屏）** |
| ![Editorial 主题](docs/screenshots/theme-editorial.png) | ![Matrix 主题](docs/screenshots/theme-matrix.png) |

<details>
<summary>更多截图（登录页 / 首登改密 / 设置页四主题选择器 / 渠道 / 渠道测试 / 渠道编辑抽屉 / 模板 / 任务 / 任务编辑抽屉（失败重试）/ 任务 token 弹窗 / 任务测试抽屉 / 日志，均为 Studio 主题）</summary>

| | |
|---|---|
| ![登录页](docs/screenshots/01-登录页.png) | ![首登强制改密](docs/screenshots/02-首登强制改密弹窗.png) |
| ![设置页（四主题选择器）](docs/screenshots/10-设置页.png) | ![渠道列表](docs/screenshots/04-渠道列表.png) |
| ![渠道测试 toast](docs/screenshots/05-渠道测试toast.png) | ![渠道编辑抽屉](docs/screenshots/11-渠道编辑弹窗.png) |
| ![模板页](docs/screenshots/06-模板页.png) | ![任务页](docs/screenshots/07-任务页.png) |
| ![任务编辑抽屉（主备绑定 + 失败重试）](docs/screenshots/13-任务编辑弹窗-失败重试.png) | ![任务 token 弹窗](docs/screenshots/08-任务token弹窗.png) |
| ![任务测试抽屉](docs/screenshots/12-任务测试弹窗.png) | ![推送日志](docs/screenshots/09-推送日志.png) |

</details>

## ✨ 为什么是蜂鸟

- 🧠 **超低常驻内存** —— 纯同步 Rust 栈（`tiny_http` + `ureq` + `rusqlite` + `minijinja` + 同步 `lettre`），仅维护 **1 条** Condvar 单定时线程，零 `tokio`/async 运行时
- 📦 **4.4 MB 单二进制** —— 内嵌四套主题 Vue 3 管理台与 4 款 SIL OFL 本地 `.woff2` 字体（零外链 CDN），`scp` 一个文件即完成部署
- 🍓 **为小内存设备而生** —— 树莓派 3B+（1 GB）实测可跑，SQLite 单文件存储（`v4`），支持全平台零新依赖 `runtime.rss_bytes` 遥测、`VACUUM INTO` 文件流式在线热备份与配置 JSON 导入导出

| 指标 | 目标 | 实测 |
|---|---|---|
| 常态空闲 RSS | < 16 MB | **7.5 MB**（macOS arm64 基线）/ **7 MB**（Windows x64 `v0.4.1` 空闲无流量）/ **8.2–10.4 MB**（Windows x64 `v0.4.0` 控制台巡检） |
| 二进制体积（含内嵌前端） | < 20 MB（实务目标 ~7 MB） | **4.42 MB**（4,637,184 bytes，Windows x64 `v0.5.0` release） |
| 单元测试 | — | **106/106** 通过（0 警告） |
| 跨平台 HTTP 集成测试 | — | **`tests/http_e2e.rs` 2/2** 通过（含并发 `503` 护栏） |

## 📮 支持的渠道（13 种）

钉钉机器人 · 企微机器人 · 企微应用（直达微信）· 飞书机器人 · Telegram · Bark · ntfy · 通用 webhook · Discord · Slack · PushPlus · ServerChan · SMTP 邮件（纯同步 `lettre` + `rustls`）

- 支持模板 `format`（`text` | `markdown`），原生支持渠道走富文本协议，不支持的渠道自动优雅降级为纯文本；SMTP Markdown 输出转义安全 HTML `multipart/alternative` 邮件。
- 通用 `webhook` 支持自定义 `headers` 与 `secret`（`X-Hummingbird-Signature: sha256=<hex>`），Bark / ntfy / Telegram 支持常用可选高级参数；敏感字段与敏感头名对称脱敏还原。
- 各 HTTP 渠道支持独立 HTTP/SOCKS 代理（SMTP 邮件渠道除外；如 Telegram 走本机 [mihomo](https://github.com/MetaCubeX/mihomo)）与可选 `rate_limit_per_min` 令牌桶限频（超额自动入队延迟投递）；被任务主/备渠道引用时拒绝删除（`409`）。
- 支持绑定级 `fallback_channel_ids` 主备降级：仅当全部主渠道均终态失败时才依次触发备用渠道。

## 🚀 快速开始

**1. 构建并运行**（仓库已带前端构建产物，直接编译后端即可；也可从 [Releases](https://github.com/canyuda/hummingbird/releases/latest) 下载预编译二进制：linux-amd64 / arm64 / armv7、windows-amd64；后续版本不再预构建 macOS arm64，macOS 用户请用下方命令本地编译）

```bash
cargo build --release
./target/release/hummingbird
```

或使用 Docker Compose 启动（默认拉取 `linux/amd64` / `linux/arm64` / `linux/arm/v7` 三架构预编译镜像，数据持久化在 `./data/hummingbird.db`）：

```bash
docker compose -f docker/docker-compose.yml up -d
# 改用 GHCR（取消下面两行注释；后续 pull/up 也须先 export 同一 HB_IMAGE，否则会切回 Docker Hub）：
# export HB_IMAGE=ghcr.io/canyuda/hummingbird:latest
# docker compose -f docker/docker-compose.yml up -d
docker compose -f docker/docker-compose.yml logs hummingbird                               # 查看首次生成的 admin 初始密码
docker compose -f docker/docker-compose.yml exec hummingbird hummingbird reset-password    # 重置 admin 密码
```

Docker 镜像随新的 `v*` tag 发布；若当前代码尚未发布带 Docker 镜像的新 tag，请先用上方 `cargo build --release` 运行，或取消 `docker/docker-compose.yml` 中 `build:` 三行注释后执行 `docker compose -f docker/docker-compose.yml up -d --build` 本地构建镜像。

首次启动会在 stdout 打印 admin 初始密码（仅一次），浏览器打开 `http://<host>:8080` 登录后强制改密。

**2. 在 Web 管理台完成配置**：添加渠道 → 编写模板（纯同步 `minijinja` Jinja2 语法 + `text`/`markdown`）→ 创建任务并绑定"模板 → 主/备渠道组"（可配去重冷却、静默时段、重试策略），拿到任务 token。

**3. 发起推送**——调用方只传模板和变量，发到哪些渠道由任务绑定决定：

```bash
# 单发
curl -X POST http://<host>:8080/api/push \
  -H "Authorization: Bearer <任务token>" \
  -H "Content-Type: application/json" \
  -d '{"template": "巡检", "variables": {"host": "pi", "status": "ok"}}'

# 批量（单次 ≤ 20 条）
curl -X POST http://<host>:8080/api/push \
  -H "Authorization: Bearer <任务token>" \
  -H "Content-Type: application/json" \
  -d '{"messages": [
        {"template": "巡检", "variables": {"host": "pi"}},
        {"template": "告警", "variables": {"host": "db", "level": "high"}}
      ]}'

# 一行流（GET），适合 cron / 脚本
curl "http://<host>:8080/push/<任务token>?template=巡检&host=pi&status=ok"

# 监控系统直连原始 JSON（POST，免 Bearer 头；query 的 template/dedup_key 优先覆盖 body）
curl -X POST "http://<host>:8080/push/<任务token>?template=告警&dedup_key=disk-1" \
  -H "Content-Type: application/json" \
  -d '{"status": "firing", "alerts": [{"labels": {"instance": "pi"}}]}'
```

> **任务模型与降噪**：任务 = token（1:1）+ 若干"模板 → 主/备渠道组"绑定。调用方无法指定渠道，token 泄露时爆炸半径最小。v0.12 起单发省略 `variables` 时直接将原始 JSON body 作为模板变量上下文（兼容 Alertmanager/Grafana）；支持 `dedup_key` + `cooldown_secs` 去重冷却、跨午夜 `quiet_hours`（`drop`/`defer`；`drop` 不消耗去重冷却）。
>
> **v0.12 破坏性变更提示**：
> 1. 模板引擎升级为 `minijinja`（禁用文件加载器），保留 `{{host}}` 与缺失键空串兼容，但不再将数字/布尔变量静默输出为空串（布尔按 Jinja2 输出 `True`/`False`）。
> 2. 受会话守卫的非 GET/HEAD `/api/*` 管理接口强制要求非空 `X-Requested-With` 头（缺失返回 403）；外部 `/api/push`、`/push/*`、`/hb/*`、`/api/health`、`/metrics` 及登录/登出不受影响。
>
> **模板默认值类型**：模板"默认值"填 `0`、`1.5`、`true` 这类恰为 JSON 数字/布尔字面量的内容时，渲染按真实类型参与比较（`{% if bad > 0 %}` 在默认值 `0` 下为假，布尔直接插值按 Jinja2 输出 `True`/`False`）；`"007"`、`"1e3"` 等保持字符串。minijinja 2 对不同类型按类型序比较、不做数值转换，调用方传字符串数字（含 `GET /push/<token>?k=v` 查询参数）请在模板中用 `|int`；边缘写法 `{% if x == "0" %}`、`{% if flag == "true" %}` 需改为 `{% if x == 0 %}`、`{% if flag %}`。

## 🔁 推送失败自动重试

任务级配置（管理台任务表单，创建/编辑随时改）：**重试次数**（默认 3，不含首发，0-10）、**重试方式**（同步/异步）、**退避基数**（默认 1000ms，指数退避 1s/2s/4s…）。

- **同步**（默认）：渠道线程内指数退避重试，HTTP 响应包含最终结果与 `retries` 次数。告警场景推荐——调用方拿到真实送达结果。注意最坏单渠道延迟 ≈ 4 × 渠道超时 + 7s 退避，调用方超时别设太短。
- **异步**：首发失败立即入队（首响 `status: "retrying"`），由 `queue.rs` single-flight drain 收口并由**唯一单定时线程**按 `next_retry_at` 准时驱动（支持同步 `POST /api/queue/drain` 立即触发并返回 `processed`；全局维护激活期间冻结既有队列条目不发、不误删），终态才写日志（不重复计数）；`retry` 条目滞留超 1 小时过期，静默/限频 `deferred` 条目滞留超 24 小时过期。管理台提供队列页支持查看、取消（`DELETE /api/queue/:id`）与手动触发。

## 💓 失联告警、可观测与热备份

- **失联告警（Heartbeat）**：独立 SHA-256 令牌上报端点 `GET/POST /hb/<token>`，与业务任务彻底解耦、**直选主/备渠道**，默认发送系统内置 Markdown 失联/恢复卡片（纯文本渠道自动降级，亦可按需选用自定义模板并注入 12 个上下文变量）。超时仅发一次 `down`，再次上报触发 `recovered`；停用重开或重置令牌自动重置起算窗口（防误报并保留 `last_ping_at`）；支持 `POST /api/heartbeats/:id/test` 一键单次测试通知。
- **全局显示时区与维护模式**：支持 `display_tz_offset_min`（默认 `480` 即 `UTC+8`）统一格式化内置通知卡片、渠道测试消息与管理台时间列（库内仍存纯 UTC）；支持 `maintenance_mode`（`off`/`drop`/`defer`）与可选 `maintenance_until`（关闭即刻唤醒延后队列）；模板页支持 3 套告警预设与免保存 `POST /api/templates/preview`。
- **日志详情、检索与一键重发**：`push_logs` 保存完整正文 `content_full`（旧记录回退 `content_brief`），支持 `GET /api/messages?task=&channel=&status=&q=&page=`、`GET /api/messages/:id` 与 `POST /api/messages/:id/replay`。
- **Prometheus 指标与配置迁移**：`GET /metrics` 输出 OpenMetrics 文本（不含消息正文与密钥）；`GET /api/settings/export`（默认脱敏，`?include_secrets=1` 可选）与单事务原子 `POST /api/settings/import` 支持跨机迁移。
- **流式在线热备份**：管理台设置页或 `GET /api/settings/backup` 通过 `VACUUM INTO` 文件句柄流式导出一致性 SQLite 快照（携带 `Content-Length`，自动清理临时文件）。
- **接入层加固与活跃会话**：请求体超 2 MB 返回 `413`、`/api/*` 与 `POST /push/*` 非法 JSON 返回 `400`、`HB_MAX_CONCURRENCY` 达上限快返 `503`；设置页支持查看并远程注销活跃会话（禁自踢 `400`）。
- **优雅退出**：捕获 `SIGINT`/`SIGTERM` 后停止接收新连接、唤醒并 `join` 定时线程、等待在途投递收口。

两点语义须知：

1. **at-least-once**：超时但对方实际已收到时，重试会产生重复消息（告警场景通常可接受）。
2. 渠道限速、配置错误等**确定性失败**重试后仍会如实失败返回——重试不会掩盖真实错误。

## ⚙️ 配置

| 环境变量 | 默认值 | 说明 |
|---|---|---|
| `HB_PORT` | `8080` | HTTP 监听端口（`0.0.0.0`） |
| `HB_DB_PATH` | `./hummingbird.db` | SQLite 数据库文件路径 |
| `HB_METRICS_TOKEN` | 空（公开只读） | 非空时 `GET /metrics` 校验 `Authorization: Bearer <token>` |
| `HB_TRUST_PROXY` | `false` | 设为 `1`/`true` 时解析 `X-Real-IP`/`X-Forwarded-For` 首段用于防爆破 IP 计数 |
| `HB_MAX_CONCURRENCY` | `64` | 在途请求并发上限，达到时在 accept 线程快返 `503`（`< 1` 回退默认） |

```bash
HB_DB_PATH=/data/hb.db HB_PORT=9000 ./hummingbird   # 前台运行
./hummingbird reset-password                        # 重置 admin 密码（打印到 stdout）
```

推送日志自动清理（懒触发），无需额外维护。

## 🔄 升级 / 备份 / 卸载

**升级**——目标机上一条命令（自动识别架构 → 下载 → sha256 校验 → 旧版备份为 `hummingbird.bak` → 替换并重启服务，数据不动）：

```bash
curl -fsSL https://raw.githubusercontent.com/canyuda/hummingbird/main/scripts/upgrade.sh | sudo bash
# 指定版本：sudo bash upgrade.sh v0.1.4
# 国内加速：curl -fsSL … | sudo env HB_GH_PROXY=https://ghproxy.net/ bash
```

**备份**——所有配置与日志都在单个 SQLite 文件里，拷走即备份（建议先停服务）：

```bash
sudo systemctl stop hummingbird
sudo cp /opt/hummingbird/hummingbird.db ~/backup/
sudo systemctl start hummingbird
```

**卸载**：

```bash
sudo systemctl disable --now hummingbird
sudo rm /etc/systemd/system/hummingbird.service && sudo systemctl daemon-reload
sudo rm -rf /opt/hummingbird     # 数据也一并删除，想保留先拷走 .db
```

完整运维细节（恢复、故障排查、systemd unit 模板）见[部署指南](docs/自研消息网关部署指南.md)与[运行时默认与自启动](docs/自研消息网关运行时默认与自启动.md)。

## 📦 构建与交叉编译

```bash
cargo build --release            # 本机可执行文件 target/release/hummingbird

# 修改前端时才需要重新构建（产物会内嵌进二进制）
cd web && npm install && npm run build && cd ..

# 交叉编译到 ARM Linux（树莓派等；需先: cargo install cargo-zigbuild && brew install zig）
rustup target add aarch64-unknown-linux-musl armv7-unknown-linux-musleabihf
cargo zigbuild --release --target aarch64-unknown-linux-musl      # 64 位系统
cargo zigbuild --release --target armv7-unknown-linux-musleabihf  # 32 位系统
```

## 🔐 安全

- argon2id 口令哈希（m=8MiB 调参）+ session cookie
- 防爆破双维度锁定（IP + 账号）
- 任务 token 仅存 SHA-256 哈希
- 渠道 secret 字段接口脱敏返回

## 🧪 测试

```bash
cargo test            # 单元测试 + 跨平台 HTTP 集成测试（tests/http_e2e.rs，Windows/macOS/Linux 通用）
bash tests/e2e.sh     # macOS/Linux Shell 端到端测试（含 release 空闲 RSS 测量）
```

## 📁 目录结构

<details>
<summary>展开</summary>

```
hummingbird/
├── Cargo.toml               # workspace + 极致省内存 release profile
├── CONTEXT.md               # 纯领域词汇表
├── docker/                  # Docker 部署文件（Dockerfile / Dockerfile.release / docker-compose.yml / Dockerfile.dockerignore）
├── crates/server/           # 后端（tiny_http + ureq + rusqlite + minijinja + lettre，同步栈）
│   ├── src/lib.rs           # AppState / 路由 dispatch / 优雅退出
│   ├── src/main.rs          # 薄二进制入口
│   ├── src/scheduler.rs     # 唯一 Condvar 单定时线程
│   ├── src/noise.rs         # 内存 DedupCache + 跨午夜 QuietHours
│   ├── src/heartbeat.rs     # 失联告警 CRUD + /hb/<token> + 扫描
│   ├── src/metrics.rs       # GET /metrics OpenMetrics 导出
│   ├── src/db.rs            # SQLite 单连接 + 版本化迁移（v4）+ VACUUM INTO
│   ├── src/auth.rs          # argon2 / token / 防爆破锁定
│   ├── src/api_auth.rs      # 登录/登出/改密 API
│   ├── src/api_admin.rs     # 管理 API（渠道/模板/任务/队列/日志重发/设置/热备份）
│   ├── src/channels.rs      # 13 渠道实现 + Markdown 降级 + 脱敏还原
│   ├── src/delivery.rs      # 锁外投递 + 内存令牌桶限频 + ChannelSender seam
│   ├── src/push.rs          # 推送编排（统一抑制门/主备降级/同步与异步入队）
│   ├── src/queue.rs         # 独立投递队列（retry_queue SQL/single-flight drain/维护冻结）
│   ├── src/push_log.rs      # 推送日志（content_full + 详情/重发来源 + 清理）
│   ├── src/retry.rs         # 重试策略状态机与过期规则
│   ├── src/task.rs          # 任务聚合、绑定解析与 token 生命周期
│   ├── src/tmpl.rs          # 纯同步 minijinja 渲染与语法校验
│   ├── src/http.rs          # HTTP 基础设施（含 X-Requested-With 提取）
│   └── tests/http_e2e.rs    # 跨平台 Rust HTTP 端到端集成测试
├── web/                     # Vue3 管理台（App.vue + src/components/*.vue，产物内嵌 web/dist）
├── docs/                    # 设计文档 / 部署指南 / 截图
└── tests/e2e.sh             # macOS/Linux Shell 端到端测试
```

</details>

## 📚 更多文档

- [设计文档](docs/自研消息网关设计文档.md)（v0.18）
- [部署指南](docs/自研消息网关部署指南.md)
- [运行时默认与自启动](docs/自研消息网关运行时默认与自启动.md)

## 📄 License

[MIT](LICENSE) © 2026 canyuda
