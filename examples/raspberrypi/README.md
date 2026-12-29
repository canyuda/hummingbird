# 树莓派状态上报示例

两台树莓派（3B+ 与 4B）定时把设备状态与服务状态推送到蜂鸟网关，由网关渲染模板并经飞书机器人（灿Bot / 盘Bot，互为主备）送达。

## 文件

| 文件 | 说明 |
| --- | --- |
| `rpi-status.sh` | 通用采集 + 推送脚本，两台机器共用，自动识别树莓派型号 |
| `rpi-3bplus.conf` | 3B+ 配置：Hummingbird 地址、任务 token、服务清单 |
| `rpi-4b.conf` | 4B 配置 |

脚本依赖仅 bash、curl、systemctl（树莓派 OS 自带），温度优先用 `vcgencmd`。

## 网关侧前置条件

管理台里需要已经存在（本文档配套的"造数据"已完成）：

- 模板 `树莓派设备状态`、`树莓派服务状态`（markdown 格式）
- 任务 `树莓派3B+状态上报`、`树莓派4B状态上报`，各自绑定上面两个模板；3B+ 任务主渠道灿Bot 备用盘Bot，4B 任务主渠道盘Bot 备用灿Bot

token 只在创建任务时显示一次；丢了到 **任务 → 重新生成 token** 拿新的。

## 安装（每台机器各做一次）

```bash
# 1. 拷贝到树莓派（在本机执行；<pi> 换成树莓派地址）
scp rpi-status.sh rpi-3bplus.conf pi@<pi>:/opt/hb-status/     # 4B 用 rpi-4b.conf
# 没建目录就先 ssh pi@<pi> mkdir -p /opt/hb-status

# 2. 在树莓派上编辑配置：填 Hummingbird 地址与任务 token，核对 SERVICES 里的 systemd 单元名
vim /opt/hb-status/rpi-3bplus.conf
chmod +x /opt/hb-status/rpi-status.sh

# 3. 试跑：先只看 JSON，再真实推送一次
HB_DRY_RUN=1 /opt/hb-status/rpi-status.sh /opt/hb-status/rpi-3bplus.conf
/opt/hb-status/rpi-status.sh /opt/hb-status/rpi-3bplus.conf && echo OK
```

真实推送成功后，管理台 **消息** 页应出现两条记录（设备状态、服务状态），标题形如 `【树莓派 3B+】设备状态 · 正常`。

## crontab

```bash
crontab -e
```

**3B+：**

```cron
# 树莓派 3B+ 状态上报：每 10 分钟一次；失败时 stderr 会进 cron 邮件（或 /var/log/syslog）
*/10 * * * * /opt/hb-status/rpi-status.sh /opt/hb-status/rpi-3bplus.conf >> /var/log/hb-status.log 2>&1
```

**4B：**

```cron
*/10 * * * * /opt/hb-status/rpi-status.sh /opt/hb-status/rpi-4b.conf >> /var/log/hb-status.log 2>&1
```

建议两台错开几分钟，避免同时刷屏：

```cron
# 3B+ 在第 0/10/20…分钟
*/10 * * * * /opt/hb-status/rpi-status.sh /opt/hb-status/rpi-3bplus.conf >> /var/log/hb-status.log 2>&1
# 4B 在第 5/15/25…分钟
5-59/10 * * * * /opt/hb-status/rpi-status.sh /opt/hb-status/rpi-4b.conf >> /var/log/hb-status.log 2>&1
```

> cron 环境下 `PATH` 很精简，脚本只用到系统命令，无需额外设置。如果 Hummingbird 在同一台机器上，`HB_URL` 填 `http://127.0.0.1:8080` 即可。

## 想改成"只在异常时推送"？

在配置文件末尾加一行，脚本就只会在有服务异常或资源告警时发送：

```bash
HB_ONLY_ALERT=1
```

## 采集项

| 项 | 来源 | 备注 |
| --- | --- | --- |
| 型号 | `/proc/device-tree/model` | 映射为 3B+ / 4B / 5 / Zero 2 W |
| CPU | `/proc/stat` 两次采样 | 1 秒采样间隔 |
| 内存 | `/proc/meminfo` | 已用 / 总量（不含 swap） |
| 磁盘 | `df -h /` | 根分区 |
| 温度 | `vcgencmd measure_temp` | 退回 `/sys/class/thermal` |
| 网络 | `ip route` + `ping 网关` | 接口、内网 IP、网关是否可达 |
| IO | `/proc/diskstats` | 累计读 / 写量 |
| 负载 | `/proc/loadavg` | 1 / 5 / 15 分钟 |
| 运行时长 | `/proc/uptime` | |
| 服务 | `systemctl is-active` | 单元不存在会标 `not-found` |

告警阈值：温度 ≥ 70℃、根分区 ≥ 85%、内存 ≥ 90%、任一服务非 active → 标题状态变为 `异常`。
