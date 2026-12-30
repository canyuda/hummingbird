# Proposal

## Why

仓库三处口径源头（`AGENTS.md` 首行、`openspec/project.md` 首行、设计文档页眉）都把目标设备写成"树莓派 3B+（1 GB）"，而树莓派只是项目起步的诱因，不是产品边界——这句定位会持续把后续文档、变更论证与读者预期收窄到一款设备。本次把口径改为"任何小内存设备"，树莓派 3B+ 降为起点与首个实测样机，让定位与"极致省内存"的本质对齐。

## What Changes

- **术语定为「小内存设备 / low-memory devices」**：不是新造词——README 标题（"为小内存设备而生"）、部署指南（"任何小内存 Linux"）与主规格 `admin-security-hardening`（"保护小内存设备免受并发洪峰"）已在用，本次让其余位置向它对齐。
- **三处口径源头改写**（`AGENTS.md` 首行与 `openspec/project.md` 首行逐字相同；设计文档页眉）："目标设备：树莓派 3B+（1 GB）" → "目标设备：任何小内存设备——内存总量很小、或只匀得出几十 MB 给常驻服务的机器（开发板、NAS、旧电脑、最低配 VPS 都算）；树莓派 3B+ 只是起点与首个实测样机。"
- **设计文档升 v0.18**：页眉版本号更新并新增一行修订记录（零代码变更、零 Schema 迁移）；`AGENTS.md` 中指向设计文档的版本引用由 v0.16 同步为 v0.18。
- **README 中英双语措辞统一**（两份同步）：特性标签"为小设备而生 / Built for small devices" → "为小内存设备而生 / Built for low-memory devices"；简介句"这样的小设备" → "这样的小内存设备"；升级段"树莓派上一条命令 / one command on the Pi" → "目标机上一条命令 / one command on the target host"（`scripts/upgrade.sh` 本就按 aarch64 / armv7l / x86_64 三架构通用）；交叉编译注释"树莓派交叉编译 / Cross-compile for Raspberry Pi" → "交叉编译到 ARM Linux（树莓派等）/ Cross-compile to ARM Linux (e.g. Raspberry Pi)"。树莓派 3B+ 作为样机的"实测可跑"事实与英文简介的 "tiny boxes like a Raspberry Pi 3B+" 保留。
- **部署指南"适用"行**：类前置、样机后置——"适用：任何小内存 Linux（arm64 或 armv7 系统）；首发样机为树莓派 3B+。"

## Capabilities

### New Capabilities

（无）

### Modified Capabilities

（无——本次为纯文档措辞变更，系统行为零变化，已在 `.openspec.yaml` 声明 `skip_specs: true`。11 个主规格均不含目标设备要求；`admin-security-hardening` 中的"小内存设备"仅作为并发上限要求的理由文本出现，无需改动。）

## Impact

- **代码**：零改动。`crates/`、`web/src`、`web/dist`、`scripts/`、`.github/workflows/` 均不动；无需构建、测试或发版（纯文档，仅提交）。
- **文档**（6 个文件、13 行）：`AGENTS.md`（首行 + 版本引用）、`openspec/project.md`（首行）、`docs/自研消息网关设计文档.md`（页眉 + 新增 v0.18 修订行）、`README.md`（4 行）、`README.en.md`（3 行）、`docs/自研消息网关部署指南.md`（适用行）。
- **非目标（明确不动——均为既有问题或真实环境事实，与设备口径无关）**：验收清单"Pi 3B+ / Linux 实测 RSS 与耗时"（真实待办）；技术选型表"Pi 上零依赖直接跑"；CI 目标注释；"树莓派 OS 的 journal 是易失的"；`examples/raspberrypi/`；`docs/树莓派状态上报任务记录.md`；`db.rs` v3→v4 迁移测试夹具与 `push.rs` 文档注释里的 `host=pi`；Web 管理台示例主机名（`pi-01`、`pi-test`、ntfy 占位 `pi-ops`）与 README curl 示例的 `"host": "pi"`（中英各 4 行）；`openspec/changes/archive/`；`openspec/project.md` 其余陈旧处（`main.rs`→`lib.rs`、"尚未抽取基线"）；`openspec/config.yaml` 的设计文档版本引用；部署指南页眉的"v0.8 / 先于软件编写"声明；`upgrade.sh` 的"Pi Zero/1（armv6）不在发布目标内"提示语；未跟踪的 `原型/` 四套落地页（hero 文案以树莓派为中心，待哪套被采纳时再套用术语）；`AGENTS.md` 首行的"Agent 教学项目"定位线（尚未拍板）。
- **后续项（记录，本次不做）**：① README:69 声称 Releases 提供 linux-amd64 / arm64 / armv7、windows-amd64、macos-arm64 五平台预编译包，而 CI 当前只构建 `linux-arm64`（其余目标临时注释）——口径放宽后此漂移更显眼，需单独决定"恢复 CI 多目标"或"修正 README 平台清单"；② 目前仅树莓派 3B+ 一台真实样机（推送跑通，RSS 未在 Pi 上实测），"任何小内存设备"宜补第二台非树莓派样机（NAS / 小主机）作为见证。
