#!/usr/bin/env bash
# 蜂鸟（Hummingbird）树莓派状态上报脚本
#
# 采集本机 CPU / 内存 / 磁盘 / 温度 / 网络 / IO / 负载 / 运行时长，以及配置文件里列出的
# 各服务的 systemctl 状态，渲染成 JSON 后通过任务 token 推送到 Hummingbird。
#
# 用法：
#   ./rpi-status.sh <配置文件>            # 例如 ./rpi-status.sh rpi-3bplus.conf
#   配置文件为 shell 语法，需定义：
#     HB_URL     Hummingbird 地址，如 http://192.168.1.10:8080
#     HB_TOKEN   任务 token（管理台 → 任务 → 创建时显示，仅一次）
#     HB_HOST    （可选）覆盖主机名；默认取 $(hostname)
#     SERVICES   服务清单，格式 "显示名:systemd单元名" 用空格分隔
#                显示名中的下划线会转成空格（如 sd卡备份、nginx服务），单元名不含 .service 后缀也可
#     HB_ONLY_ALERT=1（可选）只在异常时推送，正常状态静默
#   环境变量 HB_DRY_RUN=1 只打印 JSON 不发送
#
# 依赖：bash、curl、systemctl（树莓派 OS 自带）；温度用 vcgencmd（不存在则读取 /sys/class/thermal）
# 设计 §4：调用方只能传模板和变量，不能指定渠道；模板渲染与渠道主备在网关内完成

set -u

CONF="${1:-}"
if [[ -z "$CONF" || ! -f "$CONF" ]]; then
  echo "用法: $0 <配置文件>" >&2
  exit 2
fi
# shellcheck source=/dev/null
source "$CONF"

: "${HB_URL:?配置文件缺少 HB_URL}"
: "${HB_TOKEN:?配置文件缺少 HB_TOKEN}"
: "${SERVICES:?配置文件缺少 SERVICES}"

# ---------- 工具函数 ----------

# JSON 字符串转义：反斜杠、双引号、控制字符
json_str() {
  local s="$1"
  s="${s//\\/\\\\}"
  s="${s//\"/\\\"}"
  s="${s//$'\n'/\\n}"
  s="${s//$'\r'/}"
  s="${s//$'\t'/\\t}"
  printf '"%s"' "$s"
}

# 树莓派型号：从 /proc/device-tree/model 读取（如 "Raspberry Pi 3 Model B Plus Rev 1.3"）
rpi_model() {
  local raw=""
  if [[ -r /proc/device-tree/model ]]; then
    raw="$(tr -d '\0' </proc/device-tree/model)"
  fi
  case "$raw" in
    *"3 Model B Plus"*|*"3B+"*) echo "树莓派 3B+" ;;
    *"4 Model B"*|*"4B"*)      echo "树莓派 4B" ;;
    *"5 Model B"*)             echo "树莓派 5" ;;
    *"Zero 2 W"*)              echo "树莓派 Zero 2 W" ;;
    *) echo "${raw:-Unknown}" ;;
  esac
}

# 温度（℃）：优先 vcgencmd，退回 /sys/class/thermal；取不到则输出空串
cpu_temp() {
  if command -v vcgencmd >/dev/null 2>&1; then
    vcgencmd measure_temp 2>/dev/null | sed -E "s/temp=([0-9.]+)'C/\1/"
  elif [[ -r /sys/class/thermal/thermal_zone0/temp ]]; then
    awk '{ printf "%.1f", $1 / 1000 }' /sys/class/thermal/thermal_zone0/temp
  else
    echo ""
  fi
}

# CPU 使用率（%）：1 - idle 时间占比（采样 1 秒）
cpu_usage() {
  read -r _ user nice system idle iowait irq softirq steal _ _ </proc/stat
  local idle1=$((idle + iowait))
  local total1=$((user + nice + system + idle + iowait + irq + softirq + steal))
  sleep 1
  read -r _ user nice system idle iowait irq softirq steal _ _ </proc/stat
  local idle2=$((idle + iowait))
  local total2=$((user + nice + system + idle + iowait + irq + softirq + steal))
  local dt=$((total2 - total1))
  local di=$((idle2 - idle1))
  if (( dt <= 0 )); then echo "0.0"; return; fi
  awk -v a="$dt" -v b="$di" 'BEGIN { printf "%.1f", (1 - b / a) * 100 }'
}

# 内存：已用/总量（不含 swap），来自 /proc/meminfo（不依赖 free 的输出格式）
mem_info() {
  awk '
    /^MemTotal:/ { t = $2 }
    /^MemAvailable:/ { a = $2 }
    END {
      if (t > 0) {
        u = t - a
        printf "%dMB / %dMB (%.0f%%)", u / 1024, t / 1024, u * 100 / t
      } else { print "n/a" }
    }' /proc/meminfo
}

# 根分区磁盘用量（--output 指定列，避免长设备名换行导致列错位；不支持时退回普通 df）
disk_info() {
  local out
  out="$(df -h --output=used,size,pcent / 2>/dev/null | awk 'NR==2 { gsub(/ /, "", $3); printf "%s / %s (%s)", $1, $2, $3 }')"
  if [[ -z "$out" ]]; then
    out="$(df -h / 2>/dev/null | awk 'NR==2 { printf "%s / %s (%s)", $3, $2, $5 }')"
  fi
  echo "$out"
}

# 系统负载（1/5/15 分钟）
load_info() {
  awk '{ printf "%.2f / %.2f / %.2f", $1, $2, $3 }' /proc/loadavg
}

# 运行时长（天 时:分）
uptime_info() {
  awk '{ printf "%d天 %02d:%02d", $1 / 86400, ($1 % 86400) / 3600, ($1 % 3600) / 60 }' /proc/uptime
}

# 网络：默认路由接口 + 内网 IP + 外网连通性（ping 网关 1 次，1 秒超时）
net_info() {
  local ifname ip online="不通"
  ifname="$(ip -4 route show default 2>/dev/null | awk '{ for (i = 1; i < NF; i++) if ($i == "dev") { print $(i + 1); break } }')"
  if [[ -n "$ifname" ]]; then
    ip="$(ip -4 addr show "$ifname" 2>/dev/null | awk '/inet / { sub(/\/.*/, "", $2); print $2; exit }')"
  fi
  local gw
  gw="$(ip -4 route show default 2>/dev/null | awk '{ print $3; exit }')"
  if [[ -n "$gw" ]] && ping -c 1 -W 1 "$gw" >/dev/null 2>&1; then online="通"; fi
  echo "${ifname:-无} ${ip:-} 网关${online}"
}

# IO：/proc/diskstats 中根分区所在设备（取第一个 mmcblk/sd/nvme 设备）的读写累计量
io_info() {
  awk '
    $3 ~ /^(mmcblk[0-9]|sd[a-z]|nvme[0-9]n[0-9])$/ {
      # 第 6 列 = 读扇区数，第 10 列 = 写扇区数（扇区 512B）
      printf "读%.1fGB 写%.1fGB", $6 * 512 / 1073741824, $10 * 512 / 1073741824
      exit
    }' /proc/diskstats 2>/dev/null
}

# 服务状态：遍历 SERVICES，输出 JSON 数组并统计异常
services_json() {
  local total=0 bad=0 out="[" first=1 entry name unit state detail
  for entry in $SERVICES; do
    name="${entry%%:*}"
    name="${name//_/ }"          # 显示名里的下划线转回空格
    unit="${entry#*:}"
    [[ "$unit" == *.service ]] || unit="$unit.service"
    total=$((total + 1))
    if systemctl cat "$unit" >/dev/null 2>&1; then
      state="$(systemctl is-active "$unit" 2>/dev/null || true)"
    else
      state="not-found"
    fi
    case "$state" in
      active)   detail="运行中" ;;
      inactive) detail="已停止" ;;
      failed)   detail="启动失败" ;;
      activating) detail="启动中" ;;
      *)        detail="单元不存在" ;;
    esac
    if [[ "$state" != "active" ]]; then bad=$((bad + 1)); fi
    [[ $first -eq 1 ]] || out+=","
    first=0
    out+="{\"name\":$(json_str "$name"),\"status\":\"$state\",\"detail\":$(json_str "$detail")}"
  done
  out+="]"
  SERVICES_TOTAL="$total"
  SERVICES_BAD="$bad"
  SERVICES_JSON="$out"
}

# ---------- 采集 ----------
MODEL="$(rpi_model)"
HOST="${HB_HOST:-$(hostname)}"
NOW="$(date '+%Y-%m-%d %H:%M:%S')"
CPU="$(cpu_usage)"
MEM="$(mem_info)"
DISK="$(disk_info)"
TEMP="$(cpu_temp)"
[[ -n "$TEMP" ]] && TEMP="${TEMP}℃"
NET="$(net_info)"
IO="$(io_info)"
LOAD="$(load_info)"
UPTIME="$(uptime_info)"
services_json

STATUS="正常"
[[ "$SERVICES_BAD" -gt 0 ]] && STATUS="异常"

# 设备状态：阈值告警（温度 ≥ 70℃ / 根分区使用率 ≥ 85% / 内存使用率 ≥ 90%）
WARN=""
TEMP_INT="${TEMP%.*}"
if [[ "$TEMP_INT" =~ ^[0-9]+$ ]] && (( TEMP_INT >= 70 )); then WARN+="温度偏高 "; STATUS="异常"; fi
DISK_PCT="${DISK##*(}"
DISK_PCT="${DISK_PCT%%\)*}"
if [[ "$DISK_PCT" =~ ^[0-9]+$ ]] && (( DISK_PCT >= 85 )); then WARN+="磁盘空间不足 "; STATUS="异常"; fi
MEM_PCT="${MEM##*(}"
MEM_PCT="${MEM_PCT%\%*}"
if [[ "$MEM_PCT" =~ ^[0-9]+$ ]] && (( MEM_PCT >= 90 )); then WARN+="内存紧张 "; STATUS="异常"; fi
[[ -n "$WARN" ]] && WARN="⚠️ ${WARN% }"

# ---------- 组装并推送 ----------
# 两条消息一次请求（/api/push 支持 messages 数组）：设备状态 + 服务状态
BODY=$(cat <<EOF
{"messages":[
  {"template":"树莓派设备状态","variables":{"model":$(json_str "$MODEL"),"status":"$STATUS","hostname":$(json_str "$HOST"),"time":"$NOW","cpu":"${CPU}%","mem":$(json_str "$MEM"),"disk":$(json_str "$DISK"),"temp":$(json_str "$TEMP"),"net":$(json_str "$NET"),"io":$(json_str "$IO"),"load":"$LOAD","uptime":$(json_str "$UPTIME"),"warn":$(json_str "$WARN")}},
  {"template":"树莓派服务状态","variables":{"model":$(json_str "$MODEL"),"hostname":$(json_str "$HOST"),"time":"$NOW","bad":$SERVICES_BAD,"total":$SERVICES_TOTAL,"services":$SERVICES_JSON}}
]}
EOF
)

if [[ "${HB_DRY_RUN:-0}" == "1" ]]; then
  echo "$BODY"
  exit 0
fi

# 只在异常时推送（配置文件设 HB_ONLY_ALERT=1）：正常状态静默退出
if [[ "${HB_ONLY_ALERT:-0}" == "1" && "$STATUS" == "正常" && "$SERVICES_BAD" -eq 0 ]]; then
  exit 0
fi

RESP="$(curl -sS -m 20 -w '\n%{http_code}' -X POST "$HB_URL/api/push" \
  -H "Authorization: Bearer $HB_TOKEN" -H 'Content-Type: application/json' \
  --data-binary "$BODY" 2>&1)"
CODE="${RESP##*$'\n'}"
if [[ "$CODE" == "200" ]]; then
  exit 0
fi
echo "[$(date '+%F %T')] 推送失败 HTTP $CODE: ${RESP%$'\n'*}" >&2
exit 1
