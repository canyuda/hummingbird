/* 蜂鸟共享领域常量、主题定义、WCAG 前景色计算与格式化工具 */

export const DEFAULT_UI_THEME = 'studio'

export const THEME_ACCENTS = {
  studio: '#10b981',
  hardware: '#1b6246',
  editorial: '#1d4ed8',
  matrix: '#1b60cc',
}

export const UI_THEMES = [
  {
    id: 'studio',
    name: '右抽屉流',
    en: 'Studio',
    code: 'A',
    accent: '#10b981',
    bg: '#101216',
    surface: '#171a20',
    ink: '#eceff4',
    desc: '深石墨左侧分组导航 + 清透列表 + 右侧滑出抽屉编辑，日常运维层次清晰。',
  },
  {
    id: 'hardware',
    name: '工业硬件电传台',
    en: 'Hardware',
    code: 'B',
    accent: '#1b6246',
    bg: '#f2efe9',
    surface: '#faf8f4',
    ink: '#171716',
    desc: '暖矿石纸感铭牌 + 12 格 RSS 电平条 + 三档维护拨杆，原位手风琴零弹窗展开。',
  },
  {
    id: 'editorial',
    name: '瑞士极简画册',
    en: 'Editorial',
    code: 'C',
    accent: '#1d4ed8',
    bg: '#fcfcfa',
    surface: '#f3f3ee',
    ink: '#111214',
    desc: '档案棉纸日光排印与细线表格，独占 Ctrl+K / ⌘K 全局命令面板快速跳转与维护切换。',
  },
  {
    id: 'matrix',
    name: '暗夜高密双屏矩阵',
    en: 'Matrix',
    code: 'D',
    accent: '#1b60cc',
    bg: '#0b0e11',
    surface: '#11161b',
    ink: '#e6edf3',
    desc: '1–8 快捷键顶栏 + 58/42 常驻双屏主从检视，窄屏自动切为单屏推入导航。',
  },
]

export const ALLOWED_THEME_IDS = UI_THEMES.map((t) => t.id)

export const normalizeThemeId = (raw) =>
  ALLOWED_THEME_IDS.includes(raw) ? raw : DEFAULT_UI_THEME

export const normalizeHexColor = (raw, fallback = '#10b981') => {
  if (typeof raw !== 'string') return fallback
  const s = raw.trim()
  if (/^#[0-9a-fA-F]{6}$/.test(s)) return s.toLowerCase()
  if (/^#[0-9a-fA-F]{3}$/.test(s)) {
    return (
      '#' +
      s[1] + s[1] +
      s[2] + s[2] +
      s[3] + s[3]
    ).toLowerCase()
  }
  return fallback
}

/* 按 WCAG sRGB 相对亮度公式为任意 --hb-accent 自动计算高对比度前景色 */
export const computeAccentFg = (hex) => {
  const norm = normalizeHexColor(hex, '#10b981')
  const r = parseInt(norm.slice(1, 3), 16) / 255
  const g = parseInt(norm.slice(3, 5), 16) / 255
  const b = parseInt(norm.slice(5, 7), 16) / 255
  const toLinear = (c) => (c <= 0.03928 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4))
  const lum = 0.2126 * toLinear(r) + 0.7152 * toLinear(g) + 0.0722 * toLinear(b)
  // 对比 #0b0e11 (lum≈0.0044) 与 #ffffff (lum=1.0)，选择对比度更高的一侧
  const cDark = (lum + 0.05) / (0.0044 + 0.05)
  const cLight = (1.0 + 0.05) / (lum + 0.05)
  return cDark >= cLight ? '#0b0e11' : '#ffffff'
}

export const applyThemeToDom = (themeId, themeColor) => {
  const id = normalizeThemeId(themeId)
  const color = normalizeHexColor(themeColor, THEME_ACCENTS[id])
  const fg = computeAccentFg(color)
  const root = document.documentElement
  root.dataset.hbTheme = id
  root.style.setProperty('--hb-accent', color)
  root.style.setProperty('--theme', color)
  root.style.setProperty('--hb-accent-fg', fg)
  return { themeId: id, themeColor: color, accentFg: fg }
}

export const saveThemeCache = (themeId, themeColor) => {
  try {
    localStorage.setItem('hb_ui_theme', normalizeThemeId(themeId))
    localStorage.setItem('hb_theme_color', normalizeHexColor(themeColor, THEME_ACCENTS[normalizeThemeId(themeId)]))
  } catch {
    /* 隐私模式忽略 */
  }
}

export const readThemeCache = () => {
  try {
    const id = normalizeThemeId(localStorage.getItem('hb_ui_theme') || DEFAULT_UI_THEME)
    const color = normalizeHexColor(localStorage.getItem('hb_theme_color') || '', THEME_ACCENTS[id])
    return { themeId: id, themeColor: color }
  } catch {
    return { themeId: DEFAULT_UI_THEME, themeColor: THEME_ACCENTS[DEFAULT_UI_THEME] }
  }
}

export const NAV_ITEMS = [
  { id: 'overview', code: '01', icon: 'overview', label: '概览', en: 'Overview' },
  { id: 'channels', code: '02', icon: 'channels', label: '渠道', en: 'Channels' },
  { id: 'templates', code: '03', icon: 'templates', label: '模板', en: 'Templates' },
  { id: 'tasks', code: '04', icon: 'tasks', label: '任务', en: 'Tasks' },
  { id: 'heartbeats', code: '05', icon: 'heartbeat', label: '失联告警', en: 'Heartbeats' },
  { id: 'queue', code: '06', icon: 'queue', label: '队列', en: 'Queue' },
  { id: 'logs', code: '07', icon: 'logs', label: '推送日志', en: 'Logs' },
  { id: 'settings', code: '08', icon: 'settings', label: '设置', en: 'Settings' },
]

export const CHANNEL_TYPES = [
  'dingtalk_bot', 'wecom_bot', 'wecom_app', 'feishu_bot',
  'telegram', 'bark', 'ntfy', 'webhook',
  'discord', 'slack', 'pushplus', 'serverchan', 'smtp',
]

export const CHANNEL_TYPE_LABELS = {
  dingtalk_bot: '钉钉机器人',
  wecom_bot: '企微机器人',
  wecom_app: '企微应用',
  feishu_bot: '飞书机器人',
  telegram: 'Telegram',
  bark: 'Bark',
  ntfy: 'ntfy',
  webhook: 'Webhook',
  discord: 'Discord',
  slack: 'Slack',
  pushplus: 'PushPlus',
  serverchan: 'ServerChan',
  smtp: 'SMTP 邮件',
}

export const CHANNEL_FIELDS = {
  dingtalk_bot: [['webhook', 'webhook 地址', 'https://oapi.dingtalk.com/robot/send?access_token=...'], ['secret', '加签 secret（可选）', 'SEC...']],
  wecom_bot: [['webhook', 'webhook 地址', 'https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=...']],
  wecom_app: [['corpid', '企业 ID', 'ww...'], ['secret', '应用 secret', '***'], ['agentid', '应用 agentid（数字）', '1000004'], ['touser', '接收人（默认 @all）', '@all']],
  feishu_bot: [['webhook', 'webhook 地址', 'https://open.feishu.cn/open-apis/bot/v2/hook/...'], ['secret', '签名 secret（可选）', '***']],
  telegram: [['bot_token', 'Bot Token', '123456:ABC...'], ['chat_id', 'Chat ID', '-100...']],
  bark: [['key', '设备 Key', 'abc123'], ['server', '服务端（默认官方）', 'https://api.day.app']],
  ntfy: [['topic', '主题名', 'pi-ops'], ['server', '服务端（默认官方）', 'https://ntfy.sh']],
  webhook: [['url', '回调 URL', 'http://10.0.4.18:9090/hooks/hb'], ['secret', 'HMAC 签名 secret（可选，输出 X-Hummingbird-Signature）', 'sha256 密钥']],
  discord: [['webhook', 'Discord Webhook URL', 'https://discord.com/api/webhooks/...']],
  slack: [['webhook', 'Slack Incoming Webhook URL', 'https://hooks.slack.com/services/...']],
  pushplus: [['token', 'PushPlus Token', '***'], ['topic', '群组编码（可选）', 'ops'], ['channel', '渠道（可选，如 wechat）', 'wechat']],
  serverchan: [['sendkey', 'ServerChan SendKey', 'SCT...']],
  smtp: [
    ['host', 'SMTP 主机', 'smtp.example.org'],
    ['port', '端口（可选，默认 587/465/25）', '465'],
    ['tls', 'TLS 模式（starttls / smtps / none）', 'smtps'],
    ['username', '用户名（可选）', 'bot@example.org'],
    ['password', '密码/授权码（可选）', '***'],
    ['from', '发件人地址', 'bot@example.org'],
    ['to', '收件人（多个用逗号分隔）', 'oncall@infra.example'],
  ],
}

export const CHANNEL_ADVANCED_FIELDS = {
  bark: [
    ['group', '分组（group，可选）', 'ops'],
    ['sound', '提示音（sound，可选）', 'alarm'],
    ['level', '级别（critical / timeSensitive）', 'timeSensitive'],
    ['icon', '图标 URL（icon，可选）', 'https://...'],
    ['url', '点击跳转 URL（url，可选）', 'https://...'],
  ],
  ntfy: [
    ['token', 'Bearer Token（可选）', 'tk_...'],
    ['priority', '优先级 1–5（可选）', '3'],
    ['tags', '标签（逗号分隔，如 warning,disk）', 'warning,disk'],
  ],
  telegram: [
    ['message_thread_id', '话题 ID（message_thread_id，整数可选）', '42'],
  ],
}

export const TEMPLATE_PRESETS = [
  {
    label: 'Alertmanager',
    name: 'Alertmanager 告警',
    format: 'markdown',
    title_tpl: '[{{ status }}] {{ commonLabels.alertname }}',
    body_tpl: '{% for a in alerts %}- **{{ a.labels.severity }}** {{ a.labels.instance }}：{{ a.annotations.summary }}\n{% endfor %}',
    variables: [{ key: 'status', desc: '告警状态', default: 'firing' }],
    sampleJson: JSON.stringify({
      status: 'firing',
      commonLabels: { alertname: 'HighCPU' },
      alerts: [{ labels: { severity: 'critical', instance: 'pi-01' }, annotations: { summary: 'CPU > 90%' } }],
    }, null, 2),
  },
  {
    label: 'Grafana',
    name: 'Grafana 告警',
    format: 'markdown',
    title_tpl: '[Grafana] {{ title }}',
    body_tpl: '状态：**{{ state }}**\n{% for a in alerts %}- {{ a.labels.alertname }}：{{ a.annotations.description }}\n{% endfor %}',
    variables: [{ key: 'title', desc: '面板告警标题', default: 'DiskSpaceLow' }],
    sampleJson: JSON.stringify({
      title: 'DiskSpaceLow',
      state: 'alerting',
      alerts: [{ labels: { alertname: 'DiskSpaceLow' }, annotations: { description: '/var 使用率 93%' } }],
    }, null, 2),
  },
  {
    label: 'Heartbeat',
    name: '心跳失联告警',
    format: 'markdown',
    title_tpl: '[心跳 {{ status }}] {{ heartbeat }}',
    body_tpl: '任务：**{{ heartbeat }}**\n状态：{{ status }}\n上次上报：{{ last_ping_at }}\n时间：{{ at }} UTC',
    variables: [{ key: 'heartbeat', desc: '心跳名称', default: 'nightly-backup' }],
    sampleJson: JSON.stringify({
      heartbeat: 'nightly-backup',
      status: 'down',
      last_ping_at: '2026-12-25 00:00:00',
      at: '2026-12-26 05:14:20',
    }, null, 2),
  },
]

export const fmtBytes = (bytes) => {
  const n = Number(bytes)
  if (!Number.isFinite(n) || n <= 0) return '0 B'
  if (n < 1024) return `${n} B`
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`
  return `${(n / (1024 * 1024)).toFixed(2)} MB`
}

export const fmtMb = (bytes) => {
  const n = Number(bytes)
  if (!Number.isFinite(n) || n < 0) return '—'
  return `${(n / (1024 * 1024)).toFixed(1)} MB`
}

export const fmtUptime = (secs) => {
  const s = Math.max(0, Math.floor(Number(secs) || 0))
  const d = Math.floor(s / 86400)
  const h = Math.floor((s % 86400) / 3600)
  const m = Math.floor((s % 3600) / 60)
  if (d > 0) return `${d}d ${h}h`
  if (h > 0) return `${h}h ${m}m`
  if (m > 0) return `${m}m ${s % 60}s`
  return `${s}s`
}

export const fmtDuration = (secs) => {
  const s = Math.max(0, Math.floor(Number(secs) || 0))
  if (s >= 86400) return `${Math.floor(s / 86400)} 天${s % 86400 >= 3600 ? ` ${Math.floor((s % 86400) / 3600)} 小时` : ''}`
  if (s >= 3600) return `${Math.floor(s / 3600)} 小时${s % 3600 >= 60 ? ` ${Math.floor((s % 3600) / 60)} 分` : ''}`
  if (s >= 60) return `${Math.floor(s / 60)} 分${s % 60 ? ` ${s % 60} 秒` : ''}`
  return `${s} 秒`
}

export const buildContractSummary = (task) => {
  const parts = []
  const r = task?.retry || {}
  if (r.enabled && Number(r.max) > 0) {
    parts.push(`${r.mode === 'async' ? '异步入队' : '同步退避'}重试 ${r.max} 次（基数 ${r.base_ms || 1000}ms）`)
  } else {
    parts.push('不自动重试')
  }
  const p = task?.policy || {}
  if (Number(p.cooldown_secs) > 0) parts.push(`去重冷却 ${p.cooldown_secs}s`)
  if (p.quiet_hours) {
    parts.push(`静默 ${p.quiet_hours.start}–${p.quiet_hours.end}（${p.quiet_hours.action === 'drop' ? '丢弃' : '延后'}）`)
  }
  const fbs = (task?.bindings || []).reduce((acc, b) => acc + (b.fallback_channel_ids?.length || 0), 0)
  if (fbs > 0) parts.push(`含 ${fbs} 路备用降级`)
  return parts.join(' · ')
}

export const runtimeChipText = (overview) => {
  const rt = overview?.runtime
  if (!rt) return '运行时遥测加载中'
  if (rt.rss_bytes != null && Number.isFinite(Number(rt.rss_bytes))) {
    const budget = rt.rss_budget_bytes || 16777216
    return `RSS ${fmtMb(rt.rss_bytes)} / ${fmtMb(budget)}`
  }
  const kb = Math.round((Number(rt.db_bytes) || 0) / 1024)
  return `SQLite ${kb}KB · 运行 ${fmtUptime(rt.uptime_secs)}`
}

export const DISPLAY_TZ_OPTIONS = [
  { value: '-720', label: 'UTC-12（国际日期变更线西）' },
  { value: '-480', label: 'UTC-8（洛杉矶冬令）' },
  { value: '-300', label: 'UTC-5（纽约冬令）' },
  { value: '0', label: 'UTC（协调世界时）' },
  { value: '60', label: 'UTC+1（柏林/巴黎冬令）' },
  { value: '330', label: 'UTC+5:30（印度标准时间）' },
  { value: '420', label: 'UTC+7（曼谷/雅加达）' },
  { value: '480', label: 'UTC+8（北京/上海/新加坡）' },
  { value: '540', label: 'UTC+9（东京/首尔）' },
  { value: '600', label: 'UTC+10（悉尼冬令）' },
  { value: '720', label: 'UTC+12（奥克兰冬令）' },
]

export const tzLabel = (offsetMin = 480) => {
  const m = Number(offsetMin ?? 480)
  if (!Number.isFinite(m) || m === 0) return 'UTC'
  const sign = m > 0 ? '+' : '-'
  const abs = Math.abs(Math.round(m))
  const h = Math.floor(abs / 60)
  const rem = abs % 60
  return rem === 0 ? `UTC${sign}${h}` : `UTC${sign}${h}:${String(rem).padStart(2, '0')}`
}

export const formatUtcByOffset = (utcStr, offsetMin = 480) => {
  if (!utcStr) return ''
  const s = String(utcStr).trim()
  const match = s.match(/^(\d{4})-(\d{2})-(\d{2}) (\d{2}):(\d{2}):(\d{2})$/)
  if (!match) return s
  const off = Number.isFinite(Number(offsetMin)) ? Math.round(Number(offsetMin)) : 480
  const utcMs = Date.UTC(
    Number(match[1]),
    Number(match[2]) - 1,
    Number(match[3]),
    Number(match[4]),
    Number(match[5]),
    Number(match[6]),
  )
  const shifted = new Date(utcMs + off * 60_000)
  const pad = (n) => String(n).padStart(2, '0')
  return `${shifted.getUTCFullYear()}-${pad(shifted.getUTCMonth() + 1)}-${pad(shifted.getUTCDate())} ${pad(shifted.getUTCHours())}:${pad(shifted.getUTCMinutes())}:${pad(shifted.getUTCSeconds())}`
}

export const formatHeartbeatRoute = (hb, channels) => {
  const map = new Map((channels || []).map((c) => [c.id, c.name]))
  const toNames = (ids) => (Array.isArray(ids) ? ids.map((id) => map.get(id) || `#${id}`).join('、') : '')
  const pri = toNames(hb?.channel_ids) || '未选渠道'
  const fb = toNames(hb?.fallback_channel_ids)
  return fb ? `${pri}（备：${fb}）` : pri
}
