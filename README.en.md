<div align="center">

# 🐦 Hummingbird

**A multi-channel notification gateway that sips memory**

[![Release](https://img.shields.io/github/v/release/canyuda/hummingbird)](https://github.com/canyuda/hummingbird/releases/latest)
[![CI](https://github.com/canyuda/hummingbird/actions/workflows/build.yml/badge.svg)](https://github.com/canyuda/hummingbird/actions/workflows/build.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
![Idle RSS](https://img.shields.io/badge/idle%20RSS-7.5_MB-2ea44f)
![Single Binary](https://img.shields.io/badge/single%20binary-4.4_MB-blue)
[![Website](https://img.shields.io/badge/website-hummingbird.canyuda.top-2ea44f)](https://hummingbird.canyuda.top)

[中文](README.md) · **English** · 🌐 [Landing Page](https://hummingbird.canyuda.top)

</div>

---

Hummingbird is a self-hosted notification gateway: a **4.4 MB** (Windows x64 `v0.5.0` measured, with 4 embedded console themes and local fonts; macOS arm64 baseline 3.0 MB) single binary that idles around **7–10 MB** RSS (budget `< 16 MB`) and runs comfortably on tiny boxes like a Raspberry Pi 3B+ (1 GB). Your scripts, cron jobs and monitors call one HTTP endpoint — `minijinja` templating, alert noise control, global maintenance mode, dead-man's-switch Heartbeats, 13-channel fan-out (with Markdown / SMTP HTML / webhook HMAC signing & custom headers / rate limiting / fallback), proxying, queue management and log search are all handled for you.

## 📸 Screenshots (4 Built-in Switchable Themes)

The Web console ships with **4 distinct layout and interaction themes**. Click any card under **Settings → Interface Theme** to switch instantly and persist to SQLite `settings.ui_theme` (login & forced password change stay in sync via public `GET /api/site` and `localStorage` pre-paint; custom accents automatically compute high-contrast `--hb-accent-fg` foreground ink):

| A · Studio (`studio`, default) | B · Hardware (`hardware`) |
|---|---|
| ![Studio theme](docs/screenshots/theme-studio.png) | ![Hardware theme](docs/screenshots/theme-hardware.png) |
| **C · Editorial (`editorial`, exclusive `⌘K`)** | **D · Matrix (`matrix`, 58/42 split-pane)** |
| ![Editorial theme](docs/screenshots/theme-editorial.png) | ![Matrix theme](docs/screenshots/theme-matrix.png) |

<details>
<summary>More screenshots (login / password change / Settings theme picker / channels / channel test / channel drawer / templates / tasks / task drawer with retry / task token / task test drawer / logs — Studio theme)</summary>

| | |
|---|---|
| ![Login](docs/screenshots/01-登录页.png) | ![Forced password change](docs/screenshots/02-首登强制改密弹窗.png) |
| ![Settings (theme picker)](docs/screenshots/10-设置页.png) | ![Channels](docs/screenshots/04-渠道列表.png) |
| ![Channel test toast](docs/screenshots/05-渠道测试toast.png) | ![Channel edit drawer](docs/screenshots/11-渠道编辑弹窗.png) |
| ![Templates](docs/screenshots/06-模板页.png) | ![Tasks](docs/screenshots/07-任务页.png) |
| ![Task edit drawer (bindings + retry)](docs/screenshots/13-任务编辑弹窗-失败重试.png) | ![Task token](docs/screenshots/08-任务token弹窗.png) |
| ![Task test drawer](docs/screenshots/12-任务测试弹窗.png) | ![Push logs](docs/screenshots/09-推送日志.png) |

</details>

## ✨ Why Hummingbird

- 🧠 **Tiny memory footprint** — pure synchronous Rust stack (`tiny_http` + `ureq` + `rusqlite` + `minijinja` + sync `lettre`), at most **1** Condvar timer thread, zero `tokio`/async runtime
- 📦 **4.4 MB single binary** — embeds the 4-theme Vue 3 console plus 4 SIL OFL variable `.woff2` fonts (zero external CDNs); deploy by copying one file
- 🍓 **Built for low-memory devices** — verified on a Raspberry Pi 3B+ (1 GB), single-file SQLite (`v4`) storage with zero-dependency cross-platform `runtime.rss_bytes` telemetry, streaming online `VACUUM INTO` hot backup and JSON config export/import

| Metric | Target | Measured |
|---|---|---|
| Idle RSS | < 16 MB | **7.5 MB** (macOS arm64 baseline) / **7 MB** (Windows x64 `v0.4.1`, idle with no traffic) / **8.2–10.4 MB** (Windows x64 `v0.4.0`, console tour) |
| Binary size (frontend embedded) | < 20 MB (~7 MB practical target) | **4.42 MB** (4,637,184 bytes, Windows x64 `v0.5.0` release) |
| Unit tests | — | **106/106** passed (0 warnings) |
| Cross-platform HTTP E2E | — | **`tests/http_e2e.rs` 2/2** passed (incl. `503` concurrency cap) |

## 📮 Supported Channels (13)

DingTalk Bot · WeCom Bot · WeCom App (delivers straight into WeChat) · Feishu (Lark) Bot · Telegram · Bark · ntfy · generic webhook · Discord · Slack · PushPlus · ServerChan · SMTP Email (sync `lettre` + `rustls`)

- Supports template `format` (`text` | `markdown`): Markdown-capable channels send native rich text; text-only channels gracefully degrade to readable plain text; SMTP Markdown sends escaped safe-HTML `multipart/alternative` emails.
- Generic `webhook` supports custom `headers` and `secret` (`X-Hummingbird-Signature: sha256=<hex>`); Bark / ntfy / Telegram support common optional advanced fields; secrets and sensitive header names are symmetrically masked and restored.
- HTTP channels support an optional HTTP/SOCKS proxy (except SMTP email; e.g. Telegram via local [mihomo](https://github.com/MetaCubeX/mihomo)) and optional `rate_limit_per_min` token-bucket throttling (excess deliveries defer to the queue); deleting a channel referenced by any task primary/fallback binding returns `409`.
- Bindings support optional `fallback_channel_ids`: backup channels are tried sequentially only when **all** primary channels terminally fail.

## 🚀 Quick Start

**1. Build and run** (the repo ships prebuilt frontend assets, so building the backend is enough; prebuilt binaries are on the [Releases](https://github.com/canyuda/hummingbird/releases/latest) page: linux-amd64 / arm64 / armv7, windows-amd64; future releases no longer prebuild macOS arm64, so on macOS please build locally with the command below)

```bash
cargo build --release
./target/release/hummingbird
```

Or run with Docker Compose (pulls the 3-arch `linux/amd64` / `linux/arm64` / `linux/arm/v7` image by default; SQLite data persisted in `./data/hummingbird.db`):

```bash
docker compose -f docker/docker-compose.yml up -d
# Use GHCR instead (uncomment the two lines below; later pull/up commands must also export the same HB_IMAGE, or Compose switches back to Docker Hub):
# export HB_IMAGE=ghcr.io/canyuda/hummingbird:latest
# docker compose -f docker/docker-compose.yml up -d
docker compose -f docker/docker-compose.yml logs hummingbird                               # view initial admin password on first run
docker compose -f docker/docker-compose.yml exec hummingbird hummingbird reset-password    # reset admin password
```

Docker images are published when a new `v*` tag is pushed. If your current commit has no Docker-enabled release tag yet, run `cargo build --release` above, or uncomment the three `build:` lines in `docker/docker-compose.yml` and run `docker compose -f docker/docker-compose.yml up -d --build` to build the image locally.

On first start the initial admin password is printed to stdout (once). Open `http://<host>:8080`, sign in, and you'll be asked to change it.

**2. Configure in the Web console**: add channels → write templates (sync `minijinja` Jinja2 syntax + `text`/`markdown`) → create a task binding "template → primary/fallback channel groups" (with optional dedup cooldown, quiet hours and retry policy) and get its token.

**3. Push** — callers only send a template and its variables; which channels deliver it is decided by the task binding:

```bash
# Single message
curl -X POST http://<host>:8080/api/push \
  -H "Authorization: Bearer <task-token>" \
  -H "Content-Type: application/json" \
  -d '{"template": "inspection", "variables": {"host": "pi", "status": "ok"}}'

# Batch (up to 20 per call)
curl -X POST http://<host>:8080/api/push \
  -H "Authorization: Bearer <task-token>" \
  -H "Content-Type: application/json" \
  -d '{"messages": [
        {"template": "inspection", "variables": {"host": "pi"}},
        {"template": "alert", "variables": {"host": "db", "level": "high"}}
      ]}'

# One-liner (GET), handy for cron / scripts
curl "http://<host>:8080/push/<task-token>?template=inspection&host=pi&status=ok"

# Direct raw JSON webhook (POST, no Bearer header; query template/dedup_key overrides body)
curl -X POST "http://<host>:8080/push/<task-token>?template=alert&dedup_key=disk-1" \
  -H "Content-Type: application/json" \
  -d '{"status": "firing", "alerts": [{"labels": {"instance": "pi"}}]}'
```

> **Task model & noise control**: a task = a token (1:1) plus "template → primary/fallback channel group" bindings. Callers cannot choose channels, minimizing blast radius. When `variables` is omitted on single or batch items, the raw JSON object is passed as template variables (Alertmanager/Grafana friendly). Supports `dedup_key` + `cooldown_secs` deduplication and cross-midnight `quiet_hours` (`drop`/`defer`; `drop` does not consume cooldown).
>
> **v0.12 BREAKING changes**:
> 1. Template rendering uses `minijinja` (no filesystem loader). `{{host}}` and missing-key-as-empty stay compatible, while numbers and booleans render with full JSON types (`True`/`False` per Jinja2).
> 2. Session-guarded non-GET/HEAD `/api/*` admin endpoints require a non-empty `X-Requested-With` header (403 otherwise). External `/api/push`, `/push/*`, `/hb/*`, `/api/health`, `/metrics`, login and logout are unaffected.
>
> **Template default value types**: when a template default is exactly a JSON number or boolean literal (`0`, `1.5`, `true`), it is rendered with that real type so comparisons behave as expected (`{% if bad > 0 %}` is false with default `0`, and interpolated booleans render as `True`/`False` per Jinja2); anything else (`"007"`, `"1e3"`, …) stays a string. minijinja 2 orders values of different types by type rather than by numeric value, so use `|int` in the template when callers pass numbers as strings (including `GET /push/<token>?k=v` query parameters); edge patterns `{% if x == "0" %}` and `{% if flag == "true" %}` must become `{% if x == 0 %}` and `{% if flag %}`.

## 🔁 Automatic Retry on Push Failure

Configured per task in the web console (task form, editable any time): **retry count** (default 3, excluding the first attempt, 0-10), **mode** (sync/async), and **backoff base** (default 1000ms, exponential 1s/2s/4s…).

- **Sync** (default): exponential-backoff retries inside the channel thread; the HTTP response carries the final outcome and the `retries` count. Recommended for alerts — the caller learns the real delivery result. Worst-case per-channel latency ≈ 4 × channel timeout + 7s backoff, so keep caller timeouts generous.
- **Async**: a failed first attempt is queued immediately (response `status: "retrying"`), drained through `queue.rs` single-flight execution by the **single Condvar timer thread** (plus synchronous `POST /api/queue/drain` returning `processed`; active maintenance pauses existing queued items without sending or dropping), logging only at terminal state (no double counting). `retry` items expire after 1 hour; quiet-hours/rate-limit `deferred` items expire after 24 hours. Manage entries via the Queue page (`GET /api/queue`, `DELETE /api/queue/:id`, `POST /api/queue/drain`).

## 💓 Heartbeats, Observability & Hot Backup

- **Heartbeats (Dead Man's Switch)**: independent SHA-256 token endpoint `GET/POST /hb/<token>` decoupled from business tasks — pick **primary/fallback channels** directly and get clean built-in Markdown down/recovery cards out of the box (auto-degrades on plain-text channels; optional custom template receives 12 context variables). Fires `down` once per outage and `recovered` on return ping; re-enabling or rotating the token resets the timeout window without erasing `last_ping_at`; supports one-click `POST /api/heartbeats/:id/test`.
- **Global display timezone & maintenance mode**: `display_tz_offset_min` (default `480`, `UTC+8`) formats built-in alert cards, channel tests and console timestamp columns while keeping UTC in SQLite; `maintenance_mode` (`off`/`drop`/`defer`) with optional `maintenance_until` (switching back to `off` releases deferred items immediately); Templates page ships 3 alert presets and unsaved `POST /api/templates/preview`.
- **Full log details, search & replay**: `push_logs` stores `content_full` (legacy rows fall back to `content_brief`), exposed via `GET /api/messages?task=&channel=&status=&q=&page=`, `GET /api/messages/:id` and `POST /api/messages/:id/replay`.
- **Prometheus metrics & config portability**: `GET /metrics` serves OpenMetrics text (no message bodies or secrets); `GET /api/settings/export` (masked by default; `?include_secrets=1` opt-in) and atomic single-transaction `POST /api/settings/import` enable migration.
- **Streaming online hot backup**: download a consistent SQLite snapshot without stopping the server via Settings or `GET /api/settings/backup` (`VACUUM INTO`, streamed with `Content-Length`, temp file auto-cleaned).
- **Hardened ingress & active sessions**: returns `413` over 2 MB, `400` on invalid JSON for `/api/*` and `POST /push/*`, and `503` at `HB_MAX_CONCURRENCY`; Settings lists and revokes active sessions (self-revoke blocked with `400`).
- **Graceful shutdown**: on `SIGINT`/`SIGTERM`, stops accepting new requests, wakes and joins the timer thread, and drains in-flight deliveries.

Two semantics to know:

1. **At-least-once**: if a request times out but the receiver actually got it, a retry produces a duplicate message (usually acceptable for alerts).
2. Deterministic failures (channel rate limits, bad config) still fail honestly after retries — retry never masks real errors.

## ⚙️ Configuration

| Env var | Default | Description |
|---|---|---|
| `HB_PORT` | `8080` | HTTP listen port (`0.0.0.0`) |
| `HB_DB_PATH` | `./hummingbird.db` | SQLite database file path |
| `HB_METRICS_TOKEN` | empty (public read-only) | When set, `GET /metrics` requires `Authorization: Bearer <token>` |
| `HB_TRUST_PROXY` | `false` | Set `1`/`true` to read `X-Real-IP`/`X-Forwarded-For` first hop for lockout IP tracking |
| `HB_MAX_CONCURRENCY` | `64` | Max in-flight requests; excess returns `503` on accept thread (`< 1` falls back to default) |

```bash
HB_DB_PATH=/data/hb.db HB_PORT=9000 ./hummingbird   # run in foreground
./hummingbird reset-password                        # reset the admin password (printed to stdout)
```

Push logs are pruned automatically (lazy), no maintenance needed.

## 🔄 Upgrade / Backup / Uninstall

**Upgrade** — one command on the target host (detects the architecture → downloads → verifies sha256 → backs up the old binary as `hummingbird.bak` → replaces and restarts the service; data untouched):

```bash
curl -fsSL https://raw.githubusercontent.com/canyuda/hummingbird/main/scripts/upgrade.sh | sudo bash
# Pin a version: sudo bash upgrade.sh v0.1.4
# Faster in CN: curl -fsSL … | sudo env HB_GH_PROXY=https://ghproxy.net/ bash
```

**Backup** — every setting and log lives in a single SQLite file; copy it away (stop the service first):

```bash
sudo systemctl stop hummingbird
sudo cp /opt/hummingbird/hummingbird.db ~/backup/
sudo systemctl start hummingbird
```

**Uninstall**:

```bash
sudo systemctl disable --now hummingbird
sudo rm /etc/systemd/system/hummingbird.service && sudo systemctl daemon-reload
sudo rm -rf /opt/hummingbird     # removes data too — copy the .db out first if you want to keep it
```

See the [deployment guide](docs/自研消息网关部署指南.md) and [runtime defaults & autostart](docs/自研消息网关运行时默认与自启动.md) (Chinese) for full operations coverage.

## 📦 Build & Cross-Compilation

```bash
cargo build --release            # native binary at target/release/hummingbird

# Only needed when you change the frontend (assets get embedded into the binary)
cd web && npm install && npm run build && cd ..

# Cross-compile to ARM Linux (e.g. Raspberry Pi; requires: cargo install cargo-zigbuild && brew install zig)
rustup target add aarch64-unknown-linux-musl armv7-unknown-linux-musleabihf
cargo zigbuild --release --target aarch64-unknown-linux-musl      # 64-bit systems
cargo zigbuild --release --target armv7-unknown-linux-musleabihf  # 32-bit systems
```

## 🔐 Security

- argon2id password hashing (tuned to m=8MiB) + session cookies
- Two-dimensional brute-force lockout (per IP + per account)
- Task tokens stored as SHA-256 hashes only
- Channel secrets masked in API responses

## 🧪 Testing

```bash
cargo test            # unit tests + cross-platform HTTP E2E (tests/http_e2e.rs on Windows/macOS/Linux)
bash tests/e2e.sh     # macOS/Linux shell E2E (includes release idle RSS check)
```

## 📁 Project Layout

<details>
<summary>Expand</summary>

```
hummingbird/
├── Cargo.toml               # workspace + memory-frugal release profile
├── CONTEXT.md               # pure domain glossary
├── docker/                  # Docker deployment (Dockerfile / Dockerfile.release / docker-compose.yml / Dockerfile.dockerignore)
├── crates/server/           # backend (tiny_http + ureq + rusqlite + minijinja + lettre, sync stack)
│   ├── src/lib.rs           # AppState / routing dispatch / graceful shutdown
│   ├── src/main.rs          # thin binary entry point
│   ├── src/scheduler.rs     # single Condvar timer thread
│   ├── src/noise.rs         # in-memory DedupCache + cross-midnight QuietHours
│   ├── src/heartbeat.rs     # heartbeat CRUD + /hb/<token> + overdue scanner
│   ├── src/metrics.rs       # GET /metrics OpenMetrics exporter
│   ├── src/db.rs            # SQLite single connection + v4 migrations + VACUUM INTO
│   ├── src/auth.rs          # argon2 / tokens / brute-force lockout
│   ├── src/api_auth.rs      # login/logout/password APIs
│   ├── src/api_admin.rs     # admin APIs (channels/templates/tasks/queue/replay/settings/backup)
│   ├── src/channels.rs      # 13 channel implementations + Markdown degradation + masking
│   ├── src/delivery.rs      # lock-free delivery + token-bucket limiter + ChannelSender seam
│   ├── src/push.rs          # push pipeline (unified suppression gate / fallback / retry enqueue)
│   ├── src/queue.rs         # delivery queue (retry_queue SQL / single-flight drain / maint freeze)
│   ├── src/push_log.rs      # push logs (content_full + detail/replay + cleanup)
│   ├── src/retry.rs         # retry policy state machine & expiry rules
│   ├── src/task.rs          # task aggregate, binding resolution & token lifecycle
│   ├── src/tmpl.rs          # sync minijinja renderer & syntax validation
│   ├── src/http.rs          # HTTP helpers (incl. X-Requested-With check)
│   └── tests/http_e2e.rs    # cross-platform Rust HTTP integration tests
├── web/                     # Vue3 console (App.vue + src/components/*.vue, embedded web/dist)
├── docs/                    # design doc / deployment guide / screenshots (Chinese)
└── tests/e2e.sh             # macOS/Linux shell end-to-end tests
```

</details>

## 📚 Documentation (Chinese)

- [Design document](docs/自研消息网关设计文档.md) (v0.18)
- [Deployment guide](docs/自研消息网关部署指南.md)
- [Runtime defaults & autostart](docs/自研消息网关运行时默认与自启动.md)

## 📄 License

[MIT](LICENSE) © 2026 canyuda
