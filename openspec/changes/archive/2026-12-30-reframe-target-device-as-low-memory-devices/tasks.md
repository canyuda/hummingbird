# Tasks

## 1. 口径源头（三处逐字一致 + 版本引用）

- [x] 1.1 `AGENTS.md` 首行：把"目标设备：树莓派 3B+（1 GB）。"替换为 design D2/D3 的定义句（"目标设备：任何小内存设备——内存总量很小、或只匀得出几十 MB 给常驻服务的机器（开发板、NAS、旧电脑、最低配 VPS 都算）；树莓派 3B+ 只是起点与首个实测样机。"）；验证：`grep -n "目标设备：任何小内存设备" AGENTS.md` 命中第 3 行，且 `grep -c "树莓派 3B+（1 GB）" AGENTS.md` 输出 0
- [x] 1.2 `openspec/project.md` 首行：替换为与 1.1 **逐字相同**的句子；验证：`diff <(sed -n '3p' AGENTS.md) <(sed -n '3p' openspec/project.md | sed 's/^> //')` 无输出（project.md 首行带 `> ` 引用前缀，比对前剥离）
- [x] 1.3 `docs/自研消息网关设计文档.md` 页眉：版本 `v0.17` → `v0.18`，目标设备改为短式"任何小内存设备（起点与首个实测样机：树莓派 3B+，1GB RAM，arm64/armv7）"，并在 v0.17 修订行之后追加一行 `> v0.18 修订（openspec \`reframe-target-device-as-low-memory-devices\`，零代码变更、零 Schema 迁移）：…`（内容见 proposal - What Changes 第三条）；验证：`grep -n "v0.18" docs/自研消息网关设计文档.md` 恰好命中页眉与新增修订行两处，`grep -c "目标设备：树莓派" docs/自研消息网关设计文档.md` 输出 0
- [x] 1.4 `AGENTS.md` 约定段中指向设计文档的版本引用"（v0.16，"改为"（v0.18，"（依赖 1.3）；验证：`grep -c "v0.16" AGENTS.md` 输出 0 且 `grep -n "v0.18" AGENTS.md` 命中约定段

## 2. README 中英同步

- [x] 2.1 `README.md` 四行：第 19 行"这样的小设备"→"这样的小内存设备"；第 49 行"**为小设备而生**"→"**为小内存设备而生**"；第 156 行"树莓派上一条命令"→"目标机上一条命令"；第 190 行"# 树莓派交叉编译（需先:"→"# 交叉编译到 ARM Linux（树莓派等；需先:"；验证：`grep -n -E "这样的小内存设备|为小内存设备而生|目标机上一条命令|交叉编译到 ARM Linux" README.md` 恰好命中 5 行（第 5 行为原有标题"为小内存设备而生"，第 19/49/156/190 行为本次改动），`grep -c "为小设备而生" README.md` 输出 0
- [x] 2.2 `README.en.md` 三行（第 19 行 "tiny boxes like a Raspberry Pi 3B+" 保留不动）：第 49 行"**Built for small devices**"→"**Built for low-memory devices**"；第 156 行"one command on the Pi"→"one command on the target host"；第 190 行"# Cross-compile for Raspberry Pi (requires:"→"# Cross-compile to ARM Linux (e.g. Raspberry Pi; requires:"；验证：`grep -n -E "Built for low-memory devices|on the target host|to ARM Linux \(e\.g\. Raspberry Pi" README.en.md` 恰好命中 3 行，`grep -c "Built for small devices" README.en.md` 输出 0，`grep -c "tiny boxes like a Raspberry Pi 3B+" README.en.md` 输出 1

## 3. 配套文档

- [x] 3.1 `docs/自研消息网关部署指南.md` 第 5 行改为"> 适用：任何小内存 Linux（arm64 或 armv7 系统）；首发样机为树莓派 3B+。"；验证：`grep -n "^> 适用：任何小内存 Linux" docs/自研消息网关部署指南.md` 命中第 5 行

## 4. 集成验证

- [x] 4.1 完成标准一：`git -c core.quotepath=false grep -n "目标设备：树莓派" -- AGENTS.md openspec/project.md docs README.md README.en.md CONTEXT.md` 零输出（限定在口径文件内——本变更自身的 proposal/design/tasks 会引用旧口径原话，入库后会把全仓 grep 污染成假阳性）
- [x] 4.2 完成标准二（剩余命中只落白名单）：`git -c core.quotepath=false grep -n -i -E "树莓|raspberry" -- AGENTS.md openspec/project.md docs/自研消息网关设计文档.md README.md README.en.md docs/自研消息网关部署指南.md` 的输出**恰好**是以下 11 行，多一行即停：`AGENTS.md:3`（起点与首个实测样机）、`openspec/project.md:3`（同）、设计文档第 3 行页眉（样机括号）与第 21 行 v0.18 修订行（样机降级说明）、`README.md` 第 19/49/190 行（样机例、实测可跑、"树莓派等"）、`README.en.md` 第 19/49/190 行（tiny boxes、verified on、e.g. Raspberry Pi）、部署指南第 5 行（首发样机）
- [x] 4.3 改动范围核对：`git diff --numstat` 恰好 6 行——`AGENTS.md` 2/2、`README.en.md` 3/3、`README.md` 4/4、设计文档 2/1、部署指南 1/1、`openspec/project.md` 1/1（新增 13、删除 12；设计文档的修订行为纯新增），即 `git diff --shortstat` 输出 "6 files changed, 13 insertions(+), 12 deletions(-)"；`git diff --stat -- crates web scripts .github` 零输出（代码零 diff，无需构建与测试）
- [x] 4.4 `openspec validate reframe-target-device-as-low-memory-devices` 通过：输出含 `skip_specs` 的 INFO（"zero deltas accepted"）而非 `Change must have at least one delta` 的 ERROR

## Workflow follow-up

- 提交：纯文档，仅提交、不打 tag、不发版；提交动作等用户明确要求后执行。
- 归档变更（`openspec archive`）：零 spec delta，无需 sync specs。
- 后续项不在本次范围，见 proposal - Impact：① CI 多目标 vs README:69 平台清单漂移；② 第二台非树莓派样机实测。
