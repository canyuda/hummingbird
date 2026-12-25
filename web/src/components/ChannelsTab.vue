<script setup>
import { ref, reactive, computed } from 'vue'

const props = defineProps({
  channels: { type: Array, required: true },
  api: { type: Function, required: true },
  notify: { type: Function, required: true },
  askConfirm: { type: Function, required: true },
})
const emit = defineEmits(['refresh'])

const CHANNEL_TYPES = [
  'dingtalk_bot', 'wecom_bot', 'wecom_app', 'feishu_bot',
  'telegram', 'bark', 'ntfy', 'webhook',
  'discord', 'slack', 'pushplus', 'serverchan', 'smtp',
]
const CHANNEL_FIELDS = {
  dingtalk_bot: [['webhook', 'webhook 地址'], ['secret', '加签 secret（可选）']],
  wecom_bot: [['webhook', 'webhook 地址']],
  wecom_app: [['corpid', '企业 ID'], ['secret', '应用 secret'], ['agentid', '应用 agentid（数字）'], ['touser', '接收人（默认 @all）']],
  feishu_bot: [['webhook', 'webhook 地址'], ['secret', '签名 secret（可选）']],
  telegram: [['bot_token', 'Bot Token'], ['chat_id', 'Chat ID']],
  bark: [['key', '设备 Key'], ['server', '服务端（默认官方）']],
  ntfy: [['topic', '主题名'], ['server', '服务端（默认官方）']],
  webhook: [['url', '回调 URL']],
  discord: [['webhook', 'Discord Webhook URL']],
  slack: [['webhook', 'Slack Incoming Webhook URL']],
  pushplus: [['token', 'PushPlus Token'], ['topic', '群组编码（可选）'], ['channel', '渠道（可选，如 wechat）']],
  serverchan: [['sendkey', 'ServerChan SendKey']],
  smtp: [
    ['host', 'SMTP 主机'], ['port', '端口（可选，默认 587/465/25）'],
    ['tls', 'TLS 模式（starttls / smtps / none）'],
    ['username', '用户名（可选）'], ['password', '密码/授权码（可选）'],
    ['from', '发件人地址'], ['to', '收件人（多个用逗号分隔）'],
  ],
}
const CHANNEL_TYPE_LABELS = {
  dingtalk_bot: '钉钉机器人', wecom_bot: '企微机器人', wecom_app: '企微应用',
  feishu_bot: '飞书机器人', telegram: 'Telegram', bark: 'Bark', ntfy: 'ntfy', webhook: 'Webhook',
  discord: 'Discord', slack: 'Slack', pushplus: 'PushPlus', serverchan: 'ServerChan', smtp: 'SMTP 邮件',
}

const showModal = ref(false)
const chForm = reactive({ id: null, type: 'webhook', name: '', config: {}, proxy: '', rate_limit_per_min: '', enabled: true })
const chFields = computed(() => CHANNEL_FIELDS[chForm.type] || [])

const openNew = () => {
  Object.assign(chForm, { id: null, type: 'webhook', name: '', config: {}, proxy: '', rate_limit_per_min: '', enabled: true })
  showModal.value = true
}
const edit = (c) => {
  const cfg = { ...(c.config || {}) }
  const proxy = cfg.proxy || ''
  const rate = cfg.rate_limit_per_min ?? ''
  delete cfg.proxy
  delete cfg.rate_limit_per_min
  Object.assign(chForm, { id: c.id, type: c.type, name: c.name, config: cfg, proxy, rate_limit_per_min: rate, enabled: c.enabled })
  showModal.value = true
}
const save = async () => {
  const cfg = { ...chForm.config }
  if (chForm.type === 'smtp' && cfg.port !== undefined && cfg.port !== '') cfg.port = Number(cfg.port)
  if (chForm.type === 'wecom_app' && cfg.agentid !== undefined && cfg.agentid !== '') cfg.agentid = Number(cfg.agentid)
  if (chForm.proxy) cfg.proxy = chForm.proxy
  if (chForm.rate_limit_per_min !== '' && Number(chForm.rate_limit_per_min) > 0) {
    cfg.rate_limit_per_min = Number(chForm.rate_limit_per_min)
  }
  const body = { type: chForm.type, name: chForm.name, config: cfg, enabled: chForm.enabled }
  try {
    if (chForm.id) await props.api('PUT', `/api/channels/${chForm.id}`, body)
    else await props.api('POST', '/api/channels', body)
    props.notify('渠道已保存')
    showModal.value = false
    emit('refresh')
  } catch (e) { props.notify('保存失败：' + e.message) }
}
const test = async (c) => {
  props.notify('测试发送中…')
  try {
    const r = await props.api('POST', `/api/channels/${c.id}/test`)
    props.notify(r.ok ? `✅ 渠道正常（${r.cost_ms}ms${r.via_proxy ? '，经代理' : ''}）` : `❌ ${r.error}`)
  } catch (e) { props.notify('❌ ' + e.message) }
}
const del = (c) => props.askConfirm(
  '删除渠道',
  `确定删除渠道「${c.name}」？已绑定它的任务推送时会失败。`,
  async () => { await props.api('DELETE', `/api/channels/${c.id}`); props.notify('已删除'); emit('refresh') },
)
</script>

<template>
  <div class="page-head">
    <h2>渠道 <span class="muted">共 {{ channels.length }} 个</span></h2>
    <button @click="openNew">＋ 新增渠道</button>
  </div>
  <div class="card">
    <table>
      <thead><tr><th>名称</th><th>类型</th><th>限频</th><th>代理</th><th>状态</th><th style="text-align:right">操作</th></tr></thead>
      <tbody>
        <tr v-for="c in channels" :key="c.id">
          <td style="font-weight:500">{{ c.name }}</td>
          <td><span class="tag gray">{{ CHANNEL_TYPE_LABELS[c.type] || c.type }}</span></td>
          <td class="muted">{{ c.config?.rate_limit_per_min ? c.config.rate_limit_per_min + '/min' : '—' }}</td>
          <td>{{ c.config?.proxy ? '✅ 经代理' : '—' }}</td>
          <td><span class="tag" v-if="c.enabled">启用</span><span class="tag gray" v-else>停用</span></td>
          <td>
            <div class="row" style="justify-content:flex-end">
              <button class="ghost" @click="test(c)">测试</button>
              <button class="ghost" @click="edit(c)">编辑</button>
              <button class="danger" @click="del(c)">删除</button>
            </div>
          </td>
        </tr>
        <tr v-if="!channels.length"><td colspan="6" class="muted" style="text-align:center;padding:30px 0">暂无渠道，点右上角「新增渠道」开始</td></tr>
      </tbody>
    </table>
  </div>

  <div v-if="showModal" class="overlay" @click.self="showModal = false">
    <div class="modal wide">
      <div class="modal-head">
        <h3>{{ chForm.id ? '编辑渠道 · ' + chForm.name : '新增渠道' }}</h3>
        <button class="modal-x" @click="showModal = false">✕</button>
      </div>
      <div class="modal-body">
        <div class="form-grid">
          <label class="field">类型
            <select v-model="chForm.type">
              <option v-for="t in CHANNEL_TYPES" :key="t" :value="t">{{ CHANNEL_TYPE_LABELS[t] }}（{{ t }}）</option>
            </select>
          </label>
          <label class="field">名称 <input v-model="chForm.name" placeholder="如：运维钉钉群" /></label>
          <label class="field" v-for="[k, label] in chFields" :key="k">{{ label }}
            <input v-model="chForm.config[k]" :placeholder="k" />
          </label>
          <label class="field">每分钟限频上限（可选，超额自动入队延后）
            <input type="number" min="0" v-model="chForm.rate_limit_per_min" placeholder="留空表示不限频" />
          </label>
          <label class="field full">代理（可选，Telegram 等境外渠道需要；SMTP 不走 HTTP 代理）
            <input v-model="chForm.proxy" placeholder="http://127.0.0.1:7890 或 socks5://…" />
          </label>
          <p v-if="chForm.id" class="muted full" style="margin:0;font-size:12px">
            保留 <code>***</code>、<code>?***</code>、<code>/***</code> 或 <code>scheme://***@host</code> 将维持原凭据（修改 URL 基础路径时不会误回填旧密钥）。
          </p>
          <div class="field full spread" style="flex-direction:row;align-items:center">
            <span style="font-size:13px;color:var(--text)">启用该渠道</span>
            <label class="switch"><input type="checkbox" v-model="chForm.enabled"><i></i></label>
          </div>
        </div>
      </div>
      <div class="modal-foot">
        <button class="ghost" @click="showModal = false">取消</button>
        <button @click="save">保存</button>
      </div>
    </div>
  </div>
</template>
