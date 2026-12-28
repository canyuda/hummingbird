/* 蜂鸟原型 · 完整领域数据、13 类渠道规格、预设与全量 CRUD 状态机（纯内存，零后端依赖） */
(function () {
  'use strict';

  const pad2 = (n) => String(n).padStart(2, '0');
  const nowUtcStr = (offsetSec = 0) => {
    const d = new Date(Date.now() + offsetSec * 1000);
    return (
      d.getUTCFullYear() + '-' + pad2(d.getUTCMonth() + 1) + '-' + pad2(d.getUTCDate()) +
      ' ' + pad2(d.getUTCHours()) + ':' + pad2(d.getUTCMinutes()) + ':' + pad2(d.getUTCSeconds())
    );
  };
  const randHex = (len) => {
    let out = '';
    const chars = '0123456789abcdef';
    for (let i = 0; i < len; i++) out += chars[Math.floor(Math.random() * 16)];
    return out;
  };
  const escHtml = (str) =>
    String(str ?? '')
      .replace(/&/g, '&amp;')
      .replace(/</g, '&lt;')
      .replace(/>/g, '&gt;')
      .replace(/"/g, '&quot;')
      .replace(/'/g, '&#39;');
  const deepClone = (obj) => JSON.parse(JSON.stringify(obj));

  // 13 种渠道完整定义（与生产 ChannelsTab.vue 严格对齐）
  const CHANNEL_TYPES = [
    'dingtalk_bot', 'wecom_bot', 'wecom_app', 'feishu_bot',
    'telegram', 'bark', 'ntfy', 'webhook',
    'discord', 'slack', 'pushplus', 'serverchan', 'smtp',
  ];
  const CHANNEL_TYPE_LABELS = {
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
  };
  const CHANNEL_FIELDS = {
    dingtalk_bot: [['webhook', 'webhook 地址', 'https://oapi.dingtalk.com/robot/send?access_token=...'], ['secret', '加签 secret（可选）', 'SEC...']],
    wecom_bot: [['webhook', 'webhook 地址', 'https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key=...']],
    wecom_app: [['corpid', '企业 ID', 'ww...'], ['secret', '应用 secret', '***'], ['agentid', '应用 agentid（数字）', '1000004'], ['touser', '接收人（默认 @all）', '@all']],
    feishu_bot: [['webhook', 'webhook 地址', 'https://open.feishu.cn/open-apis/bot/v2/hook/...'], ['secret', '签名 secret（可选）', '***']],
    telegram: [['bot_token', 'Bot Token', '123456:ABC...'], ['chat_id', 'Chat ID', '-100...']],
    bark: [['key', '设备 Key', 'abc123'], ['server', '服务端（默认官方）', 'https://api.day.app']],
    ntfy: [['topic', '主题名', 'pi-ops'], ['server', '服务端（默认官方）', 'https://ntfy.sh']],
    webhook: [['url', '回调 URL', 'http://10.0.4.18:9090/hooks/hb'], ['secret', 'HMAC 签名 secret（可选）', 'sha256 密钥']],
    discord: [['webhook', 'Discord Webhook URL', 'https://discord.com/api/webhooks/...']],
    slack: [['webhook', 'Slack Incoming Webhook URL', 'https://hooks.slack.com/services/...']],
    pushplus: [['token', 'PushPlus Token', '***'], ['topic', '群组编码（可选）', 'ops'], ['channel', '渠道（可选，如 wechat）', 'wechat']],
    serverchan: [['sendkey', 'ServerChan SendKey', 'SCT...']],
    smtp: [
      ['host', 'SMTP 主机', 'smtp.example.org'], ['port', '端口（可选，默认 587/465/25）', '465'],
      ['tls', 'TLS 模式（starttls / smtps / none）', 'smtps'],
      ['username', '用户名（可选）', 'bot@example.org'], ['password', '密码/授权码（可选）', '***'],
      ['from', '发件人地址', 'bot@example.org'], ['to', '收件人（多个用逗号分隔）', 'oncall@infra.example'],
    ],
  };
  const CHANNEL_ADVANCED_FIELDS = {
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
  };

  // 3 套模板预设（与生产 TemplatesTab.vue 对齐）
  const TEMPLATE_PRESETS = [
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
  ];

  // 轻量 minijinja/Jinja2 兼容渲染器
  function lookupPath(ctx, expr) {
    const clean = String(expr || '').trim();
    if (!clean) return undefined;
    if ((clean.startsWith("'") && clean.endsWith("'")) || (clean.startsWith('"') && clean.endsWith('"'))) {
      return clean.slice(1, -1);
    }
    if (/^-?\d+(\.\d+)?$/.test(clean)) return Number(clean);
    if (clean === 'true' || clean === 'True') return true;
    if (clean === 'false' || clean === 'False') return false;
    const parts = clean.split('.');
    let cur = ctx;
    for (const p of parts) {
      if (cur == null || typeof cur !== 'object') return undefined;
      if (/^\d+$/.test(p) && Array.isArray(cur)) cur = cur[Number(p)];
      else cur = cur[p];
    }
    return cur;
  }
  function formatVal(v) {
    if (v === undefined || v === null) return '';
    if (typeof v === 'boolean') return v ? 'True' : 'False';
    if (typeof v === 'object') return JSON.stringify(v);
    return String(v);
  }
  function evalCond(expr, ctx) {
    const s = String(expr || '').trim();
    const eq = s.match(/^(.+?)\s*(==|!=)\s*(.+)$/);
    if (eq) {
      const lv = lookupPath(ctx, eq[1]);
      const rv = lookupPath(ctx, eq[3]);
      return eq[2] === '==' ? lv === rv : lv !== rv;
    }
    const v = lookupPath(ctx, s);
    return Array.isArray(v) ? v.length > 0 : Boolean(v);
  }
  function renderJinja(tpl, context) {
    let text = String(tpl ?? '');
    const ctx = context && typeof context === 'object' ? context : {};
    const forRe = /\{%-?\s*for\s+([a-zA-Z_]\w*)\s+in\s+([\w.]+)\s*-?%\}([\s\S]*?)\{%-?\s*endfor\s*-?%\}/g;
    let guard = 0;
    while (forRe.test(text) && guard++ < 8) {
      forRe.lastIndex = 0;
      text = text.replace(forRe, (_, varName, listExpr, body) => {
        const arr = lookupPath(ctx, listExpr);
        if (!Array.isArray(arr) || !arr.length) return '';
        return arr.map((item, idx) =>
          renderJinja(body, Object.assign({}, ctx, {
            [varName]: item,
            loop: { index: idx + 1, index0: idx, first: idx === 0, last: idx === arr.length - 1 },
          }))
        ).join('');
      });
    }
    const ifRe = /\{%-?\s*if\s+([^%]+?)\s*-?%\}([\s\S]*?)(?:\{%-?\s*else\s*-?%\}([\s\S]*?))?\{%-?\s*endif\s*-?%\}/g;
    guard = 0;
    while (ifRe.test(text) && guard++ < 8) {
      ifRe.lastIndex = 0;
      text = text.replace(ifRe, (_, cond, truthy, falsy) =>
        evalCond(cond, ctx) ? renderJinja(truthy, ctx) : renderJinja(falsy || '', ctx)
      );
    }
    return text.replace(/\{\{\s*([^}]+?)\s*\}\}/g, (_, expr) => formatVal(lookupPath(ctx, expr)));
  }

  function buildInitialState() {
    return {
      scenario: 'normal',
      auth: {
        loggedIn: true,
        username: 'admin',
        mustChangePassword: false,
      },
      site: {
        title: '蜂鸟 Hummingbird',
        slogan: '轻量多渠道消息推送网关',
        theme_color: '#10b981',
        host: 'pi-gw.local:8080',
        version: 'v0.3.2',
        schema: 'SQLite v2 (WAL)',
        log_retention_days: 90,
      },
      telemetry: {
        rss_mb: 7.4,
        rss_budget_mb: 16.0,
        binary_mb: 4.23,
        sqlite_kb: 196,
        uptime: '18d 06h 42m',
        concurrency: '2 / 64',
      },
      maintenance: {
        active: false,
        mode: 'off', // off | defer | drop
        until: '',
      },
      issuedSecret: null, // { kind: 'task'|'heartbeat', title, token, curl }
      lastImportResult: null,
      sessions: [
        { id: 104, is_current: true, ip: '192.168.1.24', user_agent: 'Chrome 131 / Windows 11', expires_at: '2027-01-02 05:14:20' },
        { id: 101, is_current: false, ip: '10.0.4.9', user_agent: 'Mobile Safari / iOS 18.2', expires_at: '2026-12-31 18:40:12' },
        { id: 98, is_current: false, ip: '192.168.1.50', user_agent: 'Firefox 133 / macOS 15', expires_at: '2026-12-29 09:05:44' },
      ],
      channels: [
        {
          id: 1, name: '运维钉钉群', type: 'dingtalk_bot', enabled: true, simulatedFail: false,
          proxy: '', rate_limit_per_min: 20, timeout_ms: 8000, avg_ms: 142,
          config: { webhook: 'https://oapi.dingtalk.com/robot/send?***', secret: '***' },
          headers: [], last_ok_at: '2026-12-26 05:11:42', sent7d: 184, fail7d: 2,
        },
        {
          id: 2, name: 'Telegram 核心告警', type: 'telegram', enabled: true, simulatedFail: false,
          proxy: 'socks5://127.0.0.1:7890', rate_limit_per_min: 0, timeout_ms: 10000, avg_ms: 486,
          config: { bot_token: '***', chat_id: '-100***4419', message_thread_id: '', disable_notification: false },
          headers: [], last_ok_at: '2026-12-26 04:58:10', sent7d: 96, fail7d: 7,
        },
        {
          id: 3, name: '企微应用直达', type: 'wecom_app', enabled: true, simulatedFail: false,
          proxy: '', rate_limit_per_min: 30, timeout_ms: 8000, avg_ms: 198,
          config: { corpid: 'ww***8812', secret: '***', agentid: '1000004', touser: '@all' },
          headers: [], last_ok_at: '2026-12-26 05:09:14', sent7d: 72, fail7d: 0,
        },
        {
          id: 4, name: '值班 iOS Bark', type: 'bark', enabled: true, simulatedFail: false,
          proxy: '', rate_limit_per_min: 0, timeout_ms: 6000, avg_ms: 215,
          config: { key: '***', server: 'https://api.day.app', group: 'ops-oncall', sound: 'alarm', level: 'timeSensitive' },
          headers: [], last_ok_at: '2026-12-26 04:41:09', sent7d: 41, fail7d: 1,
        },
        {
          id: 5, name: '运维兜底邮箱', type: 'smtp', enabled: true, simulatedFail: false,
          proxy: '', rate_limit_per_min: 10, timeout_ms: 12000, avg_ms: 820,
          config: { host: 'smtp.example.org', port: '465', tls: 'smtps', username: 'bot@example.org', password: '***', from: 'bot@example.org', to: 'oncall@infra.example' },
          headers: [], last_ok_at: '2026-12-25 19:22:03', sent7d: 14, fail7d: 0,
        },
        {
          id: 6, name: '审计 Webhook', type: 'webhook', enabled: true, simulatedFail: false,
          proxy: '', rate_limit_per_min: 0, timeout_ms: 5000, avg_ms: 64,
          config: { url: 'http://10.0.4.18:9090/hooks/hb', secret: '***' },
          headers: [{ key: 'X-Env', value: 'prod' }, { key: 'Authorization', value: '***' }],
          last_ok_at: '2026-12-26 05:10:02', sent7d: 128, fail7d: 0,
        },
        {
          id: 7, name: '夜间 ntfy 频道', type: 'ntfy', enabled: false, simulatedFail: false,
          proxy: '', rate_limit_per_min: 0, timeout_ms: 5000, avg_ms: 130,
          config: { topic: 'pi-ops-***', server: 'https://ntfy.sh', token: '***', priority: '3', tags: 'warning' },
          headers: [], last_ok_at: '2026-12-20 22:15:44', sent7d: 0, fail7d: 0,
        },
      ],
      templates: [
        {
          id: 1, name: 'Alertmanager 告警', format: 'markdown',
          title_tpl: '[{{ status }}] {{ commonLabels.alertname }}',
          body_tpl: '{% for a in alerts %}- **{{ a.labels.severity }}** `{{ a.labels.instance }}`：{{ a.annotations.summary }}\n{% endfor %}{% if externalURL %}来源：{{ externalURL }}{% endif %}',
          variables: [
            { key: 'status', desc: '告警状态', default: 'firing' },
            { key: 'commonLabels.alertname', desc: '告警名称', default: 'HighCPU' },
          ],
          sampleJson: JSON.stringify({
            status: 'firing',
            commonLabels: { alertname: 'HighCPU' },
            externalURL: 'http://prom.local:9093',
            alerts: [
              { labels: { severity: 'critical', instance: 'pi-01' }, annotations: { summary: 'CPU 持续 5m 超过 92%' } },
              { labels: { severity: 'warning', instance: 'nas-02' }, annotations: { summary: 'I/O 等待率偏高' } },
            ],
          }, null, 2),
        },
        {
          id: 2, name: '心跳失联通知', format: 'markdown',
          title_tpl: '[心跳 {{ status }}] {{ heartbeat }}',
          body_tpl: '任务：**{{ heartbeat }}**\n当前状态：{{ status }}\n上次上报：{{ last_ping_at }}\n检测时刻：{{ at }} UTC',
          variables: [
            { key: 'heartbeat', desc: '失联告警名称', default: 'nas-nightly-zfs-scrub' },
            { key: 'status', desc: 'down / recovered', default: 'recovered' },
            { key: 'last_ping_at', desc: '上次心跳时间', default: '2026-12-25 04:00:00' },
            { key: 'at', desc: '触发时间', default: '2026-12-26 05:14:20' },
          ],
          sampleJson: JSON.stringify({
            heartbeat: 'nas-nightly-zfs-scrub',
            status: 'down',
            last_ping_at: '2026-12-25 04:00:00',
            at: '2026-12-26 04:33:11',
          }, null, 2),
        },
        {
          id: 3, name: '每日巡检摘要', format: 'text',
          title_tpl: '宿主机巡检 · {{ host }} ({{ state }})',
          body_tpl: '主机：{{ host }}\n负载：{{ load }}\n内存：{{ mem_used }}\n磁盘：{{ disk_pct }}\n备注：{{ note }}',
          variables: [
            { key: 'host', desc: '主机名', default: 'pi-3b-edge' },
            { key: 'state', desc: '巡检状态', default: '正常' },
            { key: 'load', desc: '系统负载', default: '0.24 0.19 0.15' },
            { key: 'mem_used', desc: '内存占用', default: '214 / 927 MB' },
            { key: 'disk_pct', desc: '根分区使用率', default: '38%' },
            { key: 'note', desc: '附加说明', default: '温控 47.2°C' },
          ],
          sampleJson: JSON.stringify({
            host: 'pi-3b-edge', state: '正常', load: '0.24 0.19 0.15', mem_used: '214 / 927 MB', disk_pct: '38%', note: '温控 47.2°C',
          }, null, 2),
        },
        {
          id: 4, name: '发布流水线回执', format: 'markdown',
          title_tpl: '[CI {{ result }}] {{ repo }} @ {{ ref }}',
          body_tpl: '仓库：**{{ repo }}**\n分支/标签：`{{ ref }}`\n耗时：{{ duration }}\n{% if commit %}提交：{{ commit }}{% endif %}',
          variables: [
            { key: 'repo', desc: '仓库名', default: 'canyuda/hummingbird' },
            { key: 'ref', desc: '分支或标签', default: 'v0.3.2' },
            { key: 'result', desc: '构建结果', default: 'passed' },
            { key: 'duration', desc: '耗时', default: '1m 48s' },
            { key: 'commit', desc: '提交摘要', default: 'deepen core seams' },
          ],
          sampleJson: JSON.stringify({
            repo: 'canyuda/hummingbird', ref: 'v0.3.2', result: 'passed', duration: '1m 48s', commit: 'deepen core seams',
          }, null, 2),
        },
      ],
      tasks: [
        {
          id: 1, name: '基础设施告警', enabled: true, token_prefix: 'hb_tk_9f3a',
          token_last_used_at: '2026-12-26 05:11:42',
          bindings: [
            { template_id: 1, channel_ids: [1, 2], fallback_channel_ids: [4, 5] },
            { template_id: 2, channel_ids: [1, 3], fallback_channel_ids: [5] },
          ],
          retry: { enabled: true, max: 3, mode: 'async', base_ms: 1000 },
          policy: { cooldown_secs: 120, quiet_hours: null },
          stats7d: [28, 34, 22, 41, 38, 31, 45],
          ok_rate_7d: 96.4,
        },
        {
          id: 2, name: '树莓派宿主机巡检', enabled: true, token_prefix: 'hb_tk_4d1c',
          token_last_used_at: '2026-12-26 04:00:05',
          bindings: [
            { template_id: 3, channel_ids: [3], fallback_channel_ids: [6] },
          ],
          retry: { enabled: true, max: 2, mode: 'sync', base_ms: 500 },
          policy: { cooldown_secs: 0, quiet_hours: { start: '23:00', end: '07:00', tz_offset_min: 480, action: 'defer' } },
          stats7d: [24, 24, 24, 24, 24, 24, 18],
          ok_rate_7d: 100.0,
        },
        {
          id: 3, name: 'CI 构建流水线', enabled: true, token_prefix: 'hb_tk_b8e2',
          token_last_used_at: '2026-12-26 02:44:19',
          bindings: [
            { template_id: 4, channel_ids: [6, 1], fallback_channel_ids: [5] },
          ],
          retry: { enabled: false, max: 0, mode: 'sync', base_ms: 1000 },
          policy: { cooldown_secs: 30, quiet_hours: { start: '00:00', end: '08:00', tz_offset_min: 480, action: 'drop' } },
          stats7d: [12, 18, 9, 15, 21, 7, 11],
          ok_rate_7d: 98.9,
        },
      ],
      heartbeats: [
        { id: 1, name: 'nas-nightly-zfs-scrub', enabled: true, status: 'down', token_prefix: 'hb_hb_7a02', task_id: 1, template_id: 2, interval_secs: 3600, grace_secs: 300, last_ping_at: '2026-12-26 03:52:10', overdue_min: 41 },
        { id: 2, name: 'pi-backup-sqlite-sync', enabled: true, status: 'up', token_prefix: 'hb_hb_c19e', task_id: 2, template_id: 3, interval_secs: 1800, grace_secs: 180, last_ping_at: '2026-12-26 05:06:33', overdue_min: 0 },
        { id: 3, name: 'wireguard-peer-probe', enabled: true, status: 'up', token_prefix: 'hb_hb_55f1', task_id: 1, template_id: 2, interval_secs: 300, grace_secs: 60, last_ping_at: '2026-12-26 05:13:49', overdue_min: 0 },
        { id: 4, name: 'tls-cert-renew-cron', enabled: true, status: 'pending', token_prefix: 'hb_hb_e820', task_id: 2, template_id: 3, interval_secs: 86400, grace_secs: 1800, last_ping_at: null, overdue_min: 0 },
      ],
      queue: [
        { id: 904, kind: 'retry', task_id: 1, channel_id: 2, title: '[firing] DiskSpaceLow', content: '- **critical** `db-01`：/var 使用率达 94%', attempts: 2, max_retries: 3, next_retry_at: '2026-12-26 05:15:02', last_error: 'socks5://127.0.0.1:7890 连接超时 (10000ms)', frozen: false },
        { id: 905, kind: 'deferred', task_id: 2, channel_id: 3, title: '宿主机巡检 · pi-3b-edge (正常)', content: '主机：pi-3b-edge\n负载：0.21 0.17 0.14\n内存：211 / 927 MB', attempts: 0, max_retries: 2, next_retry_at: '2026-12-26 23:00:00', last_error: '命中静默时段 (23:00-07:00 +08:00 defer)', frozen: false },
        { id: 906, kind: 'deferred', task_id: 1, channel_id: 1, title: '[firing] NetworkJitter', content: '- **warning** `edge-03`：丢包率连续 3m 高于 2%', attempts: 0, max_retries: 3, next_retry_at: '2026-12-26 05:15:40', last_error: '触发渠道令牌桶限频 (20/min)，已延后排期', frozen: false },
      ],
      logs: [
        { id: 1084, batch_id: 'b_991', created_at: '2026-12-26 05:11:42', task_id: 1, channel_id: 1, title: '[firing] HighCPU', status: 'ok', retries: 0, cost_ms: 138, via_proxy: false, is_fallback: false, content: '- **critical** `pi-01`：CPU 持续 5m 超过 92%\n来源：http://prom.local:9093', error: '' },
        { id: 1083, batch_id: 'b_991', created_at: '2026-12-26 05:11:44', task_id: 1, channel_id: 2, title: '[firing] HighCPU', status: 'ok', retries: 1, cost_ms: 1520, via_proxy: true, is_fallback: false, content: '- **critical** `pi-01`：CPU 持续 5m 超过 92%\n来源：http://prom.local:9093', error: '' },
        { id: 1082, batch_id: 'b_990', created_at: '2026-12-26 05:10:02', task_id: 3, channel_id: 6, title: '[CI passed] canyuda/hummingbird @ v0.3.2', status: 'ok', retries: 0, cost_ms: 61, via_proxy: false, is_fallback: false, content: '仓库：**canyuda/hummingbird**\n分支/标签：`v0.3.2`\n耗时：1m 48s\n提交：deepen core seams', error: '' },
        { id: 1081, batch_id: 'b_989', created_at: '2026-12-26 04:33:11', task_id: 1, channel_id: 1, title: '[心跳 down] nas-nightly-zfs-scrub', status: 'ok', retries: 0, cost_ms: 149, via_proxy: false, is_fallback: false, content: '任务：**nas-nightly-zfs-scrub**\n当前状态：down\n上次上报：2026-12-26 03:52:10', error: '' },
        { id: 1080, batch_id: 'b_989', created_at: '2026-12-26 04:33:12', task_id: 1, channel_id: 3, title: '[心跳 down] nas-nightly-zfs-scrub', status: 'ok', retries: 0, cost_ms: 194, via_proxy: false, is_fallback: false, content: '任务：**nas-nightly-zfs-scrub**\n当前状态：down\n上次上报：2026-12-26 03:52:10', error: '' },
        { id: 1079, batch_id: 'b_988', created_at: '2026-12-26 04:18:27', task_id: 1, channel_id: 2, title: '[firing] DiskSpaceLow', status: 'failed', retries: 3, cost_ms: 10018, via_proxy: true, is_fallback: false, content: '- **critical** `db-01`：/var 使用率达 94%\n来源：http://prom.local:9093', error: 'HTTP 502 Bad Gateway（经 socks5://127.0.0.1:7890 重试 3 次后仍失败）' },
        { id: 1078, batch_id: 'b_988', created_at: '2026-12-26 04:18:29', task_id: 1, channel_id: 4, title: '[firing] DiskSpaceLow', status: 'ok', retries: 0, cost_ms: 211, via_proxy: false, is_fallback: true, content: '- **critical** `db-01`：/var 使用率达 94%\n来源：http://prom.local:9093', error: '' },
        { id: 1077, batch_id: 'b_987', created_at: '2026-12-26 04:00:05', task_id: 2, channel_id: 3, title: '宿主机巡检 · pi-3b-edge (正常)', status: 'ok', retries: 0, cost_ms: 203, via_proxy: false, is_fallback: false, content: '主机：pi-3b-edge\n负载：0.24 0.19 0.15\n内存：214 / 927 MB\n磁盘：38%', error: '' },
        { id: 1076, batch_id: 'b_986', created_at: '2026-12-26 02:44:19', task_id: 3, channel_id: 1, title: '[CI failed] canyuda/hummingbird @ armv7', status: 'failed', retries: 0, cost_ms: 8004, via_proxy: false, is_fallback: false, content: '仓库：**canyuda/hummingbird**\n分支/标签：`armv7`\n耗时：3m 12s', error: 'errcode 130101：钉钉机器人触发每分钟 20 条频率限制' },
        { id: 1075, batch_id: 'b_986', created_at: '2026-12-26 02:44:21', task_id: 3, channel_id: 5, title: '[CI failed] canyuda/hummingbird @ armv7', status: 'ok', retries: 0, cost_ms: 794, via_proxy: false, is_fallback: true, content: '仓库：**canyuda/hummingbird**\n分支/标签：`armv7`\n耗时：3m 12s', error: '' },
        { id: 1074, batch_id: 'b_985', created_at: '2026-12-25 22:18:55', task_id: 1, channel_id: 1, title: '[resolved] MemorySpike', status: 'ok', retries: 0, cost_ms: 132, via_proxy: false, is_fallback: false, content: '- **info** `pi-01`：空闲内存已恢复至 710 MB', error: '' },
        { id: 1073, batch_id: 'b_984', created_at: '2026-12-25 19:22:03', task_id: 1, channel_id: 5, title: '[firing] UpsOnBattery', status: 'ok', retries: 0, cost_ms: 842, via_proxy: false, is_fallback: true, content: '- **critical** `rack-ups`：市电中断，切换电池供电（剩余 78%）', error: '' },
        { id: 1072, batch_id: 'b_983', created_at: '2026-12-25 16:00:04', task_id: 2, channel_id: 3, title: '宿主机巡检 · pi-3b-edge (正常)', status: 'ok', retries: 0, cost_ms: 188, via_proxy: false, is_fallback: false, content: '主机：pi-3b-edge\n负载：0.18 0.14 0.12\n内存：208 / 927 MB', error: '' },
        { id: 1071, batch_id: 'b_982', created_at: '2026-12-25 12:31:09', task_id: 3, channel_id: 6, title: '[CI passed] canyuda/hummingbird @ main', status: 'ok', retries: 0, cost_ms: 58, via_proxy: false, is_fallback: false, content: '仓库：**canyuda/hummingbird**\n分支/标签：`main`\n耗时：1m 31s', error: '' },
        { id: 1070, batch_id: 'b_981', created_at: '2026-12-25 08:15:22', task_id: 1, channel_id: 2, title: '[firing] SslExpiringSoon', status: 'ok', retries: 0, cost_ms: 468, via_proxy: true, is_fallback: false, content: '- **warning** `gw-01`：TLS 证书将在 14 天内过期', error: '' },
        { id: 1069, batch_id: 'b_980', created_at: '2026-12-25 04:00:02', task_id: 2, channel_id: 3, title: '宿主机巡检 · pi-3b-edge (正常)', status: 'ok', retries: 0, cost_ms: 195, via_proxy: false, is_fallback: false, content: '主机：pi-3b-edge\n负载：0.16 0.13 0.10\n内存：205 / 927 MB', error: '' },
      ],
      days7: [
        { date: '2026-12-20', ok: 61, failed: 3 },
        { date: '2026-12-21', ok: 73, failed: 3 },
        { date: '2026-12-22', ok: 54, failed: 1 },
        { date: '2026-12-23', ok: 78, failed: 2 },
        { date: '2026-12-24', ok: 80, failed: 3 },
        { date: '2026-12-25', ok: 61, failed: 1 },
        { date: '2026-12-26', ok: 70, failed: 4 },
      ],
      nextIds: { ch: 8, tpl: 5, task: 4, hb: 5, log: 1085, queue: 907, session: 105 },
    };
  }

  let state = buildInitialState();
  const listeners = new Set();
  const toastListeners = new Set();

  function emit(reason) {
    listeners.forEach((fn) => fn(state, reason || 'update'));
  }
  function notify(msg, tone) {
    toastListeners.forEach((fn) => fn(msg, tone || 'info'));
  }
  function triggerDownload(filename, content, mime) {
    try {
      const blob = new Blob([content], { type: mime || 'application/octet-stream' });
      const url = URL.createObjectURL(blob);
      const a = document.createElement('a');
      a.href = url;
      a.download = filename;
      document.body.appendChild(a);
      a.click();
      a.remove();
      setTimeout(() => URL.revokeObjectURL(url), 1000);
    } catch {}
  }

  const getChannel = (id) => state.channels.find((c) => c.id === Number(id));
  const getTemplate = (id) => state.templates.find((t) => t.id === Number(id));
  const getTask = (id) => state.tasks.find((t) => t.id === Number(id));
  const getHeartbeat = (id) => state.heartbeats.find((h) => h.id === Number(id));

  function computeSummary() {
    const today = state.days7[state.days7.length - 1];
    const downCount = state.heartbeats.filter((h) => h.status === 'down').length;
    const channels7 = state.channels
      .filter((c) => c.sent7d > 0)
      .map((c) => ({ name: c.name, count: c.sent7d }))
      .sort((a, b) => b.count - a.count);
    return {
      todayTotal: today.ok + today.failed,
      todayOk: today.ok,
      todayFailed: today.failed,
      channelsCount: state.channels.length,
      tasksCount: state.tasks.length,
      downCount,
      heartbeatTotal: state.heartbeats.length,
      queueCount: state.queue.length,
      failedLogs: state.logs.filter((l) => l.status === 'failed').length,
      channels7,
    };
  }

  // ---- 渠道 CRUD ----
  function saveChannel(payload) {
    const name = String(payload.name || '').trim();
    if (!name) { notify('保存失败：渠道名称不能为空', 'error'); return null; }
    const cfg = deepClone(payload.config || {});
    const headers = (payload.headers || []).filter((h) => h.key && h.key.trim());
    const proxy = String(payload.proxy || '').trim();
    const rate = Number(payload.rate_limit_per_min) || 0;
    if (payload.id) {
      const ch = getChannel(payload.id);
      if (!ch) return null;
      ch.name = name;
      ch.config = cfg;
      ch.headers = headers;
      ch.proxy = proxy;
      ch.rate_limit_per_min = rate;
      ch.enabled = Boolean(payload.enabled);
      notify(`渠道「${name}」已更新`, 'ok');
      emit('channel-save');
      return ch;
    }
    const created = {
      id: state.nextIds.ch++,
      name,
      type: payload.type || 'webhook',
      enabled: payload.enabled !== false,
      simulatedFail: false,
      proxy,
      rate_limit_per_min: rate,
      timeout_ms: 8000,
      avg_ms: 120,
      config: cfg,
      headers,
      last_ok_at: '',
      sent7d: 0,
      fail7d: 0,
    };
    state.channels.push(created);
    notify(`渠道「${name}」已创建（可在列表点击「测试」验证连通）`, 'ok');
    emit('channel-save');
    return created;
  }
  function testChannel(id) {
    const ch = getChannel(id);
    if (!ch) return null;
    if (!ch.enabled) {
      notify(`测试失败：渠道「${ch.name}」已停用`, 'error');
      return { ok: false, error: '渠道已停用' };
    }
    if (ch.simulatedFail) {
      notify(`测试失败：${ch.name} — 模拟故障 HTTP 503`, 'error');
      return { ok: false, error: '模拟故障 HTTP 503' };
    }
    const cost = Math.max(45, ch.avg_ms + Math.round((Math.random() - 0.5) * 30));
    ch.last_ok_at = nowUtcStr();
    notify(`渠道正常（${cost}ms${ch.proxy ? '，经代理' : ''}）`, 'ok');
    emit('channel-test');
    return { ok: true, cost_ms: cost, via_proxy: Boolean(ch.proxy) };
  }
  function toggleChannelFailSim(id) {
    const ch = getChannel(id);
    if (!ch) return;
    ch.simulatedFail = !ch.simulatedFail;
    notify(ch.simulatedFail ? `已开启「${ch.name}」故障模拟（用于演示主备降级）` : `已恢复「${ch.name}」正常状态`, ch.simulatedFail ? 'warn' : 'ok');
    emit('channel-sim');
  }
  function deleteChannel(id) {
    const ch = getChannel(id);
    if (!ch) return false;
    const refs = state.tasks.filter((t) =>
      t.bindings.some((b) => b.channel_ids.includes(ch.id) || (b.fallback_channel_ids || []).includes(ch.id))
    );
    if (refs.length) {
      notify(`409 拒绝删除：渠道「${ch.name}」仍被任务「${refs.map((r) => r.name).join('、')}」引用，请先解绑`, 'error');
      return false;
    }
    state.channels = state.channels.filter((c) => c.id !== ch.id);
    notify(`渠道「${ch.name}」已删除`, 'ok');
    emit('channel-del');
    return true;
  }

  // ---- 模板 CRUD ----
  function saveTemplate(payload) {
    const name = String(payload.name || '').trim();
    const title_tpl = String(payload.title_tpl || '').trim();
    if (!name || !title_tpl) { notify('保存失败：模板名称和标题模板不能为空', 'error'); return null; }
    const variables = (payload.variables || [])
      .map((v) => ({ key: String(v.key || '').trim(), desc: String(v.desc || '').trim(), default: v.default ?? '' }))
      .filter((v) => v.key);
    const data = {
      name,
      format: payload.format === 'markdown' ? 'markdown' : 'text',
      title_tpl,
      body_tpl: String(payload.body_tpl || ''),
      variables,
      sampleJson: String(payload.sampleJson || '{}'),
    };
    if (payload.id) {
      const tpl = getTemplate(payload.id);
      if (!tpl) return null;
      Object.assign(tpl, data);
      notify(`模板「${name}」已更新`, 'ok');
      emit('tpl-save');
      return tpl;
    }
    const created = Object.assign({ id: state.nextIds.tpl++ }, data);
    state.templates.push(created);
    notify(`模板「${name}」已创建`, 'ok');
    emit('tpl-save');
    return created;
  }
  function deleteTemplate(id) {
    const tpl = getTemplate(id);
    if (!tpl) return false;
    const taskRefs = state.tasks.filter((t) => t.bindings.some((b) => b.template_id === tpl.id));
    const hbRefs = state.heartbeats.filter((h) => h.template_id === tpl.id);
    if (taskRefs.length || hbRefs.length) {
      notify(`409 拒绝删除：模板「${tpl.name}」正被任务或失联告警引用`, 'error');
      return false;
    }
    state.templates = state.templates.filter((t) => t.id !== tpl.id);
    notify(`模板「${tpl.name}」已删除`, 'ok');
    emit('tpl-del');
    return true;
  }

  // ---- 任务 CRUD & 测试 ----
  function issueTaskToken(task) {
    const prefix = 'hb_tk_' + randHex(4);
    const full = `${prefix}_${randHex(20)}`;
    task.token_prefix = prefix;
    state.issuedSecret = {
      kind: 'task',
      title: `任务 token · ${task.name}（只显示这一次）`,
      token: full,
      curl: `curl -X POST http://${state.site.host}/api/push \\\n  -H "Authorization: Bearer ${full}" \\\n  -H "Content-Type: application/json" \\\n  -d '{"template":"${getTemplate(task.bindings[0]?.template_id)?.name || '模板名'}","variables":{"key":"value"}}'`,
    };
  }
  function saveTask(payload) {
    const name = String(payload.name || '').trim();
    if (!name) { notify('保存失败：任务名不能为空', 'error'); return null; }
    const bindings = (payload.bindings || [])
      .filter((b) => Number(b.template_id) && (b.channel_ids || []).length)
      .map((b) => ({
        template_id: Number(b.template_id),
        channel_ids: b.channel_ids.map(Number),
        fallback_channel_ids: (b.fallback_channel_ids || []).map(Number),
      }));
    if (!bindings.length) { notify('至少需要一条有效绑定（模板 + 主渠道）', 'error'); return null; }
    const retry = {
      enabled: Boolean(payload.retry?.enabled),
      max: Math.max(0, Math.min(10, Number(payload.retry?.max) || 0)),
      mode: payload.retry?.mode === 'async' ? 'async' : 'sync',
      base_ms: Math.max(100, Math.min(60000, Number(payload.retry?.base_ms) || 1000)),
    };
    const policy = {
      cooldown_secs: Math.max(0, Math.min(86400, Number(payload.policy?.cooldown_secs) || 0)),
      quiet_hours: payload.policy?.quiet_hours
        ? {
            start: payload.policy.quiet_hours.start || '23:00',
            end: payload.policy.quiet_hours.end || '07:00',
            tz_offset_min: Number(payload.policy.quiet_hours.tz_offset_min ?? 480),
            action: payload.policy.quiet_hours.action === 'drop' ? 'drop' : 'defer',
          }
        : null,
    };
    if (payload.id) {
      const task = getTask(payload.id);
      if (!task) return null;
      task.name = name;
      task.bindings = bindings;
      task.retry = retry;
      task.policy = policy;
      notify(`任务「${name}」已更新`, 'ok');
      emit('task-save');
      return task;
    }
    const created = {
      id: state.nextIds.task++,
      name,
      enabled: true,
      token_prefix: '',
      token_last_used_at: '从未调用',
      bindings,
      retry,
      policy,
      stats7d: [0, 0, 0, 0, 0, 0, 0],
      ok_rate_7d: 100.0,
    };
    issueTaskToken(created);
    state.tasks.push(created);
    notify(`任务「${name}」已创建，请立即保存一次性 token`, 'ok');
    emit('task-save');
    return created;
  }
  function toggleTask(id) {
    const t = getTask(id);
    if (!t) return;
    t.enabled = !t.enabled;
    notify(`任务「${t.name}」已${t.enabled ? '启用' : '停用'}`);
    emit('task-toggle');
  }
  function regenTaskToken(id) {
    const t = getTask(id);
    if (!t) return;
    issueTaskToken(t);
    notify(`任务「${t.name}」的旧 token 已失效，新 token 仅显示这一次`, 'warn');
    emit('task-regen');
  }
  function deleteTask(id) {
    const t = getTask(id);
    if (!t) return false;
    const hbRefs = state.heartbeats.filter((h) => h.task_id === t.id);
    if (hbRefs.length) {
      notify(`409 拒绝删除：任务「${t.name}」正被失联告警「${hbRefs.map((h) => h.name).join('、')}」引用`, 'error');
      return false;
    }
    state.tasks = state.tasks.filter((x) => x.id !== t.id);
    notify(`任务「${t.name}」已删除`, 'ok');
    emit('task-del');
    return true;
  }
  function testTaskWithVars(taskId, templateId, vars) {
    const task = getTask(taskId);
    const tpl = getTemplate(templateId);
    if (!task || !tpl) return { ok: false, results: [] };
    const binding = task.bindings.find((b) => b.template_id === tpl.id);
    if (!binding) return { ok: false, results: [] };
    let baseCtx = {};
    try { baseCtx = JSON.parse(tpl.sampleJson || '{}'); } catch {}
    const ctx = Object.assign({}, baseCtx, vars || {});
    const title = renderJinja(tpl.title_tpl, ctx);
    const body = renderJinja(tpl.body_tpl, ctx);
    const now = nowUtcStr();
    const today = state.days7[state.days7.length - 1];
    const batchId = 'b_' + (992 + (state.nextIds.log - 1085));

    if (state.maintenance.active) {
      if (state.maintenance.mode === 'drop') {
        notify('当前处于全局维护模式（drop）：测试消息被丢弃', 'warn');
        return { ok: false, dropped: true, results: [], title, body };
      }
      state.queue.unshift({
        id: state.nextIds.queue++, kind: 'deferred', task_id: task.id,
        channel_id: binding.channel_ids[0], title, content: body,
        attempts: 0, max_retries: task.retry.max,
        next_retry_at: state.maintenance.until || '解除维护后',
        last_error: '全局维护模式 (defer) 已延后入队', frozen: true,
      });
      notify('当前处于全局维护模式（defer）：已延后入队', 'warn');
      emit('task-test');
      return { ok: true, deferred: true, results: [], title, body };
    }

    const results = [];
    let anyPrimaryOk = false;
    for (const cid of binding.channel_ids) {
      const ch = getChannel(cid);
      if (!ch) continue;
      const fail = !ch.enabled || ch.simulatedFail;
      const cost = fail ? 4120 : Math.max(45, ch.avg_ms + Math.round((Math.random() - 0.5) * 35));
      const err = !ch.enabled ? '渠道处于停用状态' : ch.simulatedFail ? '模拟故障：HTTP 503' : '';
      if (!fail) { anyPrimaryOk = true; ch.last_ok_at = now; }
      ch.sent7d += 1; if (fail) ch.fail7d += 1;
      state.logs.unshift({
        id: state.nextIds.log++, batch_id: batchId, created_at: now, task_id: task.id, channel_id: ch.id,
        title, status: fail ? 'failed' : 'ok', retries: fail && task.retry.enabled ? Math.min(2, task.retry.max) : 0,
        cost_ms: cost, via_proxy: Boolean(ch.proxy), is_fallback: false, content: body, error: err,
      });
      if (fail) today.failed += 1; else today.ok += 1;
      results.push({ channel: ch.name, role: 'primary', status: fail ? 'failed' : 'ok', cost_ms: cost, via_proxy: Boolean(ch.proxy), error: err });
    }
    if (!anyPrimaryOk && (binding.fallback_channel_ids || []).length) {
      for (const cid of binding.fallback_channel_ids) {
        const ch = getChannel(cid);
        if (!ch) continue;
        const fail = !ch.enabled || ch.simulatedFail;
        const cost = fail ? 3200 : Math.max(60, ch.avg_ms + Math.round((Math.random() - 0.5) * 35));
        const err = !ch.enabled ? '备用渠道已停用' : ch.simulatedFail ? '模拟故障：备用渠道同样不可达' : '';
        ch.sent7d += 1; if (fail) ch.fail7d += 1; else ch.last_ok_at = now;
        state.logs.unshift({
          id: state.nextIds.log++, batch_id: batchId, created_at: now, task_id: task.id, channel_id: ch.id,
          title, status: fail ? 'failed' : 'ok', retries: 0, cost_ms: cost, via_proxy: Boolean(ch.proxy), is_fallback: true, content: body, error: err,
        });
        if (fail) today.failed += 1; else today.ok += 1;
        results.push({ channel: ch.name, role: 'fallback', status: fail ? 'failed' : 'ok', cost_ms: cost, via_proxy: Boolean(ch.proxy), error: err });
        if (!fail) break;
      }
    }
    task.token_last_used_at = now;
    const allOk = results.every((r) => r.status === 'ok');
    notify(allOk ? '全部渠道正常' : '存在失败渠道（已记录主/备投递结果）', allOk ? 'ok' : 'warn');
    emit('task-test');
    return { ok: anyPrimaryOk || results.some((r) => r.role === 'fallback' && r.status === 'ok'), results, title, body };
  }

  // ---- 失联告警 CRUD ----
  function issueHbToken(hb) {
    const prefix = 'hb_hb_' + randHex(4);
    const full = `${prefix}_${randHex(20)}`;
    hb.token_prefix = prefix;
    state.issuedSecret = {
      kind: 'heartbeat',
      title: `心跳上报令牌 · ${hb.name}（只显示这一次）`,
      token: full,
      curl: `curl -fsS http://${state.site.host}/hb/${full}`,
    };
  }
  function saveHeartbeat(payload) {
    const name = String(payload.name || '').trim();
    const task_id = Number(payload.task_id);
    const template_id = Number(payload.template_id);
    if (!name || !task_id || !template_id) { notify('保存失败：请填写名称并选择关联任务与已绑定模板', 'error'); return null; }
    if (payload.id) {
      const h = getHeartbeat(payload.id);
      if (!h) return null;
      Object.assign(h, {
        name, task_id, template_id,
        interval_secs: Math.max(1, Number(payload.interval_secs) || 300),
        grace_secs: Math.max(0, Number(payload.grace_secs) || 60),
        enabled: Boolean(payload.enabled),
      });
      notify(`失联告警「${name}」已更新`, 'ok');
      emit('hb-save');
      return h;
    }
    const created = {
      id: state.nextIds.hb++, name, task_id, template_id,
      interval_secs: Math.max(1, Number(payload.interval_secs) || 300),
      grace_secs: Math.max(0, Number(payload.grace_secs) || 60),
      enabled: payload.enabled !== false, status: 'pending',
      token_prefix: '', last_ping_at: null, overdue_min: 0,
    };
    issueHbToken(created);
    state.heartbeats.push(created);
    notify(`失联告警「${name}」已创建，请立即保存上报令牌`, 'ok');
    emit('hb-save');
    return created;
  }
  function toggleHeartbeat(id) {
    const h = getHeartbeat(id);
    if (!h) return;
    h.enabled = !h.enabled;
    notify(`心跳「${h.name}」已${h.enabled ? '启用' : '停用'}`);
    emit('hb-toggle');
  }
  function regenHeartbeatToken(id) {
    const h = getHeartbeat(id);
    if (!h) return;
    issueHbToken(h);
    notify(`心跳「${h.name}」上报 URL 已重置`, 'warn');
    emit('hb-regen');
  }
  function pingHeartbeat(id) {
    const h = getHeartbeat(id);
    if (!h) return;
    const wasDown = h.status === 'down';
    const now = nowUtcStr();
    h.status = 'up'; h.overdue_min = 0; h.last_ping_at = now;
    if (wasDown) {
      const task = getTask(h.task_id);
      const chId = task?.bindings.find((b) => b.template_id === h.template_id)?.channel_ids[0] || 1;
      state.logs.unshift({
        id: state.nextIds.log++, batch_id: 'hb_rec_' + h.id, created_at: now, task_id: h.task_id, channel_id: chId,
        title: `[心跳 recovered] ${h.name}`, status: 'ok', retries: 0, cost_ms: 142, via_proxy: false, is_fallback: false,
        content: `任务：**${h.name}**\n当前状态：recovered\n上报时间：${now} UTC`, error: '',
      });
      state.days7[state.days7.length - 1].ok += 1;
      notify(`心跳「${h.name}」已恢复上报，已触发 recovered 通知`, 'ok');
    } else {
      notify(`已收到心跳「${h.name}」上报`, 'ok');
    }
    emit('hb-ping');
  }
  function deleteHeartbeat(id) {
    const h = getHeartbeat(id);
    if (!h) return;
    state.heartbeats = state.heartbeats.filter((x) => x.id !== h.id);
    notify(`已删除失联告警「${h.name}」`, 'ok');
    emit('hb-del');
  }

  // ---- 队列与日志 ----
  function drainQueue() {
    if (state.maintenance.active) {
      notify('全局维护激活中，队列条目保持冻结不发，请先关闭维护模式', 'warn');
      return 0;
    }
    if (!state.queue.length) { notify('当前没有待重试或延后条目'); return 0; }
    const items = state.queue.splice(0, state.queue.length);
    const now = nowUtcStr();
    const today = state.days7[state.days7.length - 1];
    items.forEach((q) => {
      const ch = getChannel(q.channel_id);
      const fail = ch ? (!ch.enabled || ch.simulatedFail) : false;
      state.logs.unshift({
        id: state.nextIds.log++, batch_id: 'drain_' + q.id, created_at: now, task_id: q.task_id, channel_id: q.channel_id,
        title: q.title, status: fail ? 'failed' : 'ok', retries: q.attempts,
        cost_ms: fail ? 3210 : Math.max(85, ch ? ch.avg_ms : 160), via_proxy: Boolean(ch && ch.proxy), is_fallback: false,
        content: q.content, error: fail ? 'Drain 投递失败：渠道仍不可达' : '',
      });
      if (fail) today.failed += 1; else today.ok += 1;
    });
    notify(`已唤醒定时线程执行队列处理：完成 ${items.length} 条`, 'ok');
    emit('drain');
    return items.length;
  }
  function cancelQueueItem(id) {
    const idx = state.queue.findIndex((q) => q.id === Number(id));
    if (idx < 0) return;
    const item = state.queue.splice(idx, 1)[0];
    notify(`已取消队列条目 #${item.id}`, 'ok');
    emit('queue-del');
  }
  function queryLogs(filter) {
    const f = filter || {};
    const q = String(f.q || '').trim().toLowerCase();
    const matched = state.logs.filter((l) => {
      if (f.task && String(l.task_id) !== String(f.task)) return false;
      if (f.channel && String(l.channel_id) !== String(f.channel)) return false;
      if (f.status && l.status !== f.status) return false;
      if (q) {
        const hay = `${l.title} ${l.content} ${l.error}`.toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });
    const pageSize = f.pageSize || 8;
    const totalPages = Math.max(1, Math.ceil(matched.length / pageSize));
    const page = Math.max(1, Math.min(totalPages, Number(f.page) || 1));
    const start = (page - 1) * pageSize;
    const okCount = matched.filter((l) => l.status === 'ok').length;
    const avgCost = matched.length ? Math.round(matched.reduce((a, b) => a + b.cost_ms, 0) / matched.length) : 0;
    return {
      rows: matched.slice(start, start + pageSize),
      total: matched.length,
      page,
      totalPages,
      okCount,
      failCount: matched.length - okCount,
      okRate: matched.length ? ((okCount / matched.length) * 100).toFixed(1) : '—',
      avgCost,
    };
  }
  function replayLog(id) {
    const src = state.logs.find((l) => l.id === Number(id));
    if (!src) return null;
    const ch = getChannel(src.channel_id);
    const fail = ch ? (!ch.enabled || ch.simulatedFail) : false;
    const cost = fail ? 4012 : Math.max(52, (ch ? ch.avg_ms : 180) + Math.round((Math.random() - 0.5) * 30));
    const entry = {
      id: state.nextIds.log++, batch_id: 'replay_' + src.id, created_at: nowUtcStr(),
      task_id: src.task_id, channel_id: src.channel_id, title: src.title,
      status: fail ? 'failed' : 'ok', retries: 0, cost_ms: cost, via_proxy: Boolean(ch && ch.proxy),
      is_fallback: false, content: src.content, error: fail ? '重发失败：目标渠道不可用或处于故障模拟态' : '',
    };
    state.logs.unshift(entry);
    const today = state.days7[state.days7.length - 1];
    if (fail) today.failed += 1; else today.ok += 1;
    notify(fail ? `重发失败：${entry.error}` : `重发成功（新日志 #${entry.id}，${cost}ms）`, fail ? 'error' : 'ok');
    emit('log-replay');
    return entry;
  }

  // ---- 站点与系统设置 / 会话 / 导入导出 / 热备份 / 认证 ----
  function saveSiteSettings(patch) {
    const days = Number(patch.log_retention_days);
    if (!Number.isFinite(days) || days < 1 || days > 3650) {
      notify('保存失败：日志保留天数须在 1–3650 之间', 'error');
      return false;
    }
    state.site.title = String(patch.site_title || '').trim() || '蜂鸟 Hummingbird';
    state.site.slogan = String(patch.site_slogan || '').trim();
    if (/^#[0-9a-fA-F]{6}$/.test(patch.theme_color || '')) {
      state.site.theme_color = patch.theme_color;
    }
    state.site.log_retention_days = Math.round(days);
    notify('站点与系统设置已保存', 'ok');
    emit('settings-save');
    return true;
  }
  function setMaintenance(mode, minsOrUntil) {
    if (mode === 'off') {
      state.maintenance = { active: false, mode: 'off', until: '' };
      state.queue.forEach((q) => { q.frozen = false; });
      notify('维护模式已关闭，延后队列正在唤醒投递', 'ok');
    } else {
      let until = '';
      if (typeof minsOrUntil === 'number' && minsOrUntil > 0) until = nowUtcStr(minsOrUntil * 60);
      else if (typeof minsOrUntil === 'string') until = minsOrUntil.trim();
      state.maintenance = { active: true, mode: mode === 'drop' ? 'drop' : 'defer', until };
      state.queue.forEach((q) => { q.frozen = true; });
      notify(`维护模式已更新（${state.maintenance.mode}）`, 'warn');
    }
    emit('maintenance');
  }
  function revokeSession(id) {
    const s = state.sessions.find((x) => x.id === Number(id));
    if (!s) return;
    if (s.is_current) { notify('400 禁止踢出当前正在使用的会话', 'error'); return; }
    state.sessions = state.sessions.filter((x) => x.id !== s.id);
    notify(`会话 #${s.id} 已踢出`, 'ok');
    emit('session');
  }
  function revokeOtherSessions() {
    const count = state.sessions.filter((x) => !x.is_current).length;
    state.sessions = state.sessions.filter((x) => x.is_current);
    notify(`已踢出其他 ${count} 个会话`, 'ok');
    emit('session');
  }
  function exportConfigJson(includeSecrets) {
    const payload = {
      version: 1,
      exported_at: nowUtcStr() + ' UTC',
      include_secrets: Boolean(includeSecrets),
      settings: {
        site_title: state.site.title,
        site_slogan: state.site.slogan,
        theme_color: state.site.theme_color,
        log_retention_days: String(state.site.log_retention_days),
      },
      channels: state.channels.map((c) => ({
        name: c.name, type: c.type, enabled: c.enabled,
        proxy: c.proxy || undefined, rate_limit_per_min: c.rate_limit_per_min || undefined,
        config: includeSecrets ? Object.assign({}, c.config, { _note: 'prototype_plaintext_sample' }) : c.config,
      })),
      templates: state.templates.map((t) => ({ name: t.name, format: t.format, title_tpl: t.title_tpl, body_tpl: t.body_tpl, variables: t.variables })),
      tasks: state.tasks.map((t) => ({ name: t.name, enabled: t.enabled, bindings: t.bindings, retry: t.retry, policy: t.policy })),
      heartbeats: state.heartbeats.map((h) => ({ name: h.name, interval_secs: h.interval_secs, grace_secs: h.grace_secs, enabled: h.enabled })),
    };
    const text = JSON.stringify(payload, null, 2);
    triggerDownload(`hummingbird-config-${includeSecrets ? 'full' : 'masked'}.json`, text, 'application/json');
    notify(includeSecrets ? '已导出含明文凭据的配置 JSON（演示文件）' : '已导出脱敏配置 JSON（演示文件）', 'ok');
    return text;
  }
  function importConfigJson(jsonText) {
    let payload;
    try { payload = JSON.parse(jsonText || '{}'); }
    catch (e) { notify('JSON 解析失败：' + e.message, 'error'); return null; }
    if (!payload || typeof payload !== 'object') { notify('导入失败：JSON 根节点须为对象', 'error'); return null; }
    const imported = { channels: 0, templates: 0, tasks: 0, heartbeats: 0, settings: payload.settings ? 1 : 0 };
    const skipped = { channels: 0, templates: 0, tasks: 0, heartbeats: 0 };
    (payload.channels || []).forEach((c) => {
      if (state.channels.some((x) => x.name === c.name)) skipped.channels++;
      else {
        state.channels.push({
          id: state.nextIds.ch++, name: c.name || '导入渠道', type: c.type || 'webhook',
          enabled: c.enabled !== false, simulatedFail: false, proxy: c.proxy || '',
          rate_limit_per_min: c.rate_limit_per_min || 0, timeout_ms: 8000, avg_ms: 150,
          config: c.config || {}, headers: [], last_ok_at: '', sent7d: 0, fail7d: 0,
        });
        imported.channels++;
      }
    });
    (payload.templates || []).forEach((t) => {
      if (state.templates.some((x) => x.name === t.name)) skipped.templates++;
      else {
        state.templates.push({
          id: state.nextIds.tpl++, name: t.name || '导入模板', format: t.format || 'text',
          title_tpl: t.title_tpl || '{{ title }}', body_tpl: t.body_tpl || '{{ body }}',
          variables: t.variables || [], sampleJson: '{}',
        });
        imported.templates++;
      }
    });
    skipped.tasks = (payload.tasks || []).length;
    skipped.heartbeats = (payload.heartbeats || []).length;
    state.lastImportResult = { imported, skipped };
    notify(`配置导入完成（新增渠道 ${imported.channels} / 模板 ${imported.templates}，跳过重复项）`, 'ok');
    emit('import');
    return state.lastImportResult;
  }
  function downloadHotBackup() {
    const stamp = nowUtcStr().replace(/[: ]/g, '-');
    const fn = `hummingbird-backup-${stamp}.db`;
    triggerDownload(fn, `HUMMINGBIRD PROTOTYPE SQLITE SNAPSHOT (${stamp} UTC)\n`, 'application/octet-stream');
    notify('备份下载完成（原型模拟快照）：' + fn, 'ok');
  }
  function changePassword(oldPw, newPw) {
    if (!oldPw || String(newPw || '').length < 8) {
      notify('修改失败：请输入旧密码且新密码至少 8 位', 'error');
      return false;
    }
    const revoked = state.sessions.filter((s) => !s.is_current).length;
    state.sessions = state.sessions.filter((s) => s.is_current);
    state.auth.mustChangePassword = false;
    notify(`密码已修改，并已原子清除其他 ${revoked} 个活跃会话`, 'ok');
    emit('auth');
    return true;
  }
  function logout() {
    state.auth.loggedIn = false;
    notify('已退出登录（点击「登 录」可随时返回原型）');
    emit('auth');
  }
  function login(username, password, previewForceChange) {
    if (!username || !password) { notify('请输入用户名与密码', 'error'); return false; }
    state.auth.username = username;
    state.auth.loggedIn = true;
    state.auth.mustChangePassword = Boolean(previewForceChange);
    notify(`欢迎回来，${username}`, 'ok');
    emit('auth');
    return true;
  }
  function dismissIssuedSecret() {
    state.issuedSecret = null;
    emit('secret-dismiss');
  }

  function applyScenario(key) {
    state = buildInitialState();
    state.scenario = key;
    if (key === 'failover') {
      const c1 = getChannel(1);
      const c2 = getChannel(2);
      if (c1) c1.simulatedFail = true;
      if (c2) c2.simulatedFail = true;
      notify('已切换「主渠故障」场景：钉钉与 Telegram 模拟故障，测试任务可观察自动切备', 'warn');
    } else if (key === 'maintenance') {
      state.maintenance = { active: true, mode: 'defer', until: nowUtcStr(3600) };
      state.queue.forEach((q) => { q.frozen = true; });
      notify('已切换「维护冻结」场景：全局维护 defer 已开启，横幅常驻且队列冻结', 'warn');
    } else {
      notify('已恢复「日常态」完整演示数据集');
    }
    emit('scenario');
  }

  window.HBProto = {
    CHANNEL_TYPES,
    CHANNEL_TYPE_LABELS,
    CHANNEL_FIELDS,
    CHANNEL_ADVANCED_FIELDS,
    TEMPLATE_PRESETS,
    NAV_ITEMS: [
      ['overview', '概览', 'overview'],
      ['channels', '渠道', 'channels'],
      ['templates', '模板', 'templates'],
      ['tasks', '任务', 'tasks'],
      ['heartbeats', '失联告警', 'heartbeat'],
      ['queue', '队列', 'queue'],
      ['logs', '推送日志', 'logs'],
      ['settings', '站点与系统设置', 'settings'],
    ],
    getState: () => state,
    subscribe: (fn) => { listeners.add(fn); return () => listeners.delete(fn); },
    onToast: (fn) => { toastListeners.add(fn); return () => toastListeners.delete(fn); },
    notify, escHtml, renderJinja, nowUtcStr, deepClone,
    getChannel, getTemplate, getTask, getHeartbeat, computeSummary,
    saveChannel, testChannel, toggleChannelFailSim, deleteChannel,
    saveTemplate, deleteTemplate,
    saveTask, toggleTask, regenTaskToken, deleteTask, testTaskWithVars,
    saveHeartbeat, toggleHeartbeat, regenHeartbeatToken, pingHeartbeat, deleteHeartbeat,
    drainQueue, cancelQueueItem, queryLogs, replayLog,
    saveSiteSettings, setMaintenance, revokeSession, revokeOtherSessions,
    exportConfigJson, importConfigJson, downloadHotBackup,
    changePassword, logout, login, dismissIssuedSecret, applyScenario,
    copyText: (text, okMsg) => {
      if (navigator.clipboard && navigator.clipboard.writeText) {
        navigator.clipboard.writeText(text).then(
          () => notify(okMsg || '已复制到剪贴板', 'ok'),
          () => notify('复制受限，请手动选中复制', 'warn')
        );
      } else {
        notify('当前环境不支持剪贴板 API，请手动复制', 'warn');
      }
    },
  };
})();
