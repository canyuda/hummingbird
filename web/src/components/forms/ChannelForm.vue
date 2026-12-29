<!-- 共享渠道编辑表单（13 协议 + 高级参数 + Webhook 自定义头 + 脱敏占位符提示） -->
<script setup>
import { reactive, ref, computed, watch } from 'vue'
import HbIcon from '../HbIcon.vue'
import {
  CHANNEL_TYPES,
  CHANNEL_TYPE_LABELS,
  CHANNEL_FIELDS,
  CHANNEL_ADVANCED_FIELDS,
} from '../../shared/constants'

const props = defineProps({
  initial: { type: Object, default: null },
  api: { type: Function, required: true },
  notify: { type: Function, required: true },
})
const emit = defineEmits(['saved', 'cancel'])

const saving = ref(false)
const headerRows = ref([])
const form = reactive({
  id: null,
  type: 'webhook',
  name: '',
  config: {},
  proxy: '',
  rate_limit_per_min: '',
  enabled: true,
})

const hydrate = (c) => {
  if (!c) {
    Object.assign(form, {
      id: null, type: 'webhook', name: '', config: {},
      proxy: '', rate_limit_per_min: '', enabled: true,
    })
    headerRows.value = []
    return
  }
  const cfg = { ...(c.config || {}) }
  const proxy = cfg.proxy || ''
  const rate = cfg.rate_limit_per_min ?? ''
  const headersObj = cfg.headers && typeof cfg.headers === 'object' ? cfg.headers : {}
  headerRows.value = Object.entries(headersObj).map(([k, v]) => ({ key: k, value: String(v ?? '') }))
  delete cfg.proxy
  delete cfg.rate_limit_per_min
  delete cfg.headers
  Object.assign(form, {
    id: c.id,
    type: c.type,
    name: c.name || '',
    config: cfg,
    proxy,
    rate_limit_per_min: rate,
    enabled: Boolean(c.enabled),
  })
}

watch(() => props.initial, hydrate, { immediate: true })

const fields = computed(() => CHANNEL_FIELDS[form.type] || [])
const advFields = computed(() => CHANNEL_ADVANCED_FIELDS[form.type] || [])

const onTypeChange = () => {
  form.config = {}
  headerRows.value = []
}

const addHeader = () => headerRows.value.push({ key: '', value: '' })

const save = async () => {
  const cfg = { ...form.config }
  if (form.type === 'smtp' && cfg.port !== undefined && cfg.port !== '') cfg.port = Number(cfg.port)
  if (form.type === 'wecom_app' && cfg.agentid !== undefined && cfg.agentid !== '') cfg.agentid = Number(cfg.agentid)
  if (form.type === 'ntfy') {
    if (cfg.priority === '' || cfg.priority === undefined) delete cfg.priority
    else cfg.priority = Number(cfg.priority)
    if (cfg.token === '') delete cfg.token
    if (cfg.tags === '') delete cfg.tags
  }
  if (form.type === 'telegram') {
    if (cfg.message_thread_id === '' || cfg.message_thread_id === undefined) delete cfg.message_thread_id
    else cfg.message_thread_id = Number(cfg.message_thread_id)
    if (!cfg.disable_notification) delete cfg.disable_notification
  }
  if (form.type === 'bark') {
    for (const k of ['group', 'sound', 'level', 'icon', 'url']) {
      if (cfg[k] === '') delete cfg[k]
    }
  }
  if (form.type === 'webhook') {
    if (cfg.secret === '') delete cfg.secret
    const headers = {}
    for (const row of headerRows.value) {
      const k = row.key.trim()
      if (k) headers[k] = row.value
    }
    if (Object.keys(headers).length) cfg.headers = headers
    else delete cfg.headers
  }
  if (form.proxy) cfg.proxy = form.proxy.trim()
  if (form.rate_limit_per_min !== '' && Number(form.rate_limit_per_min) > 0) {
    cfg.rate_limit_per_min = Number(form.rate_limit_per_min)
  }

  const body = form.id
    ? { name: form.name, config: cfg, enabled: form.enabled }
    : { type: form.type, name: form.name, config: cfg, enabled: form.enabled }

  saving.value = true
  try {
    if (form.id) await props.api('PUT', `/api/channels/${form.id}`, body)
    else await props.api('POST', '/api/channels', body)
    props.notify('渠道已保存')
    emit('saved')
  } catch (e) {
    props.notify('保存失败：' + e.message)
  } finally {
    saving.value = false
  }
}
</script>

<template>
  <form class="hb-form" @submit.prevent="save">
    <div class="hb-form-grid">
      <label class="hb-field">
        <span>类型</span>
        <select v-model="form.type" class="hb-select" :disabled="!!form.id" @change="onTypeChange">
          <option v-for="t in CHANNEL_TYPES" :key="t" :value="t">
            {{ CHANNEL_TYPE_LABELS[t] }}（{{ t }}）
          </option>
        </select>
      </label>
      <label class="hb-field">
        <span>名称</span>
        <input v-model="form.name" class="hb-input" placeholder="如：运维钉钉群" required />
      </label>
      <label v-for="[k, label, ph] in fields" :key="k" class="hb-field">
        <span>{{ label }}</span>
        <input v-model="form.config[k]" class="hb-input" :placeholder="ph" />
      </label>
      <label class="hb-field">
        <span>每分钟限频上限（可选，超额入队延后）</span>
        <input v-model="form.rate_limit_per_min" class="hb-input" type="number" min="0" placeholder="留空不限频" />
      </label>
      <label class="hb-field full">
        <span>出站代理（可选，SMTP 不走 HTTP 代理）</span>
        <input v-model="form.proxy" class="hb-input" placeholder="http://127.0.0.1:7890 或 socks5://127.0.0.1:7891" />
      </label>
    </div>

    <details v-if="advFields.length || form.type === 'telegram'" class="hb-details">
      <summary>高级可选参数</summary>
      <div class="hb-form-grid">
        <label v-for="[k, label, ph] in advFields" :key="k" class="hb-field">
          <span>{{ label }}</span>
          <input
            v-model="form.config[k]"
            class="hb-input"
            :type="k === 'priority' || k === 'message_thread_id' ? 'number' : 'text'"
            :placeholder="ph"
          />
        </label>
        <label v-if="form.type === 'telegram'" class="hb-check full">
          <input type="checkbox" v-model="form.config.disable_notification" />
          静默发送（disable_notification）
        </label>
      </div>
    </details>

    <div v-if="form.type === 'webhook'" class="hb-subbox">
      <div class="hb-spread">
        <span class="hb-muted">自定义请求头（Authorization / X-Api-Key 等敏感头名自动脱敏）</span>
        <button type="button" class="hb-btn sm" @click="addHeader">
          <HbIcon name="plus" :size="12" /> 请求头
        </button>
      </div>
      <div v-for="(h, i) in headerRows" :key="i" class="hb-header-row">
        <input v-model="h.key" class="hb-input" placeholder="Header 名，如 X-Env" />
        <input v-model="h.value" class="hb-input" placeholder="Header 值" />
        <button type="button" class="hb-btn sm" @click="headerRows.splice(i, 1)">
          <HbIcon name="close" :size="12" />
        </button>
      </div>
      <p v-if="!headerRows.length" class="hb-muted" style="margin: 0">未设置自定义请求头</p>
    </div>

    <p v-if="form.id" class="hb-muted" style="margin: 0">
      编辑时类型不可更改；保留 <code>***</code>、<code>?***</code>、<code>/***</code> 或 <code>scheme://***@host</code> 将维持原凭据与敏感请求头值。
    </p>

    <div class="hb-spread">
      <label class="hb-check">
        <input type="checkbox" v-model="form.enabled" />
        启用该渠道
      </label>
      <div class="hb-row">
        <button type="button" class="hb-btn" @click="emit('cancel')">取消</button>
        <button type="submit" class="hb-btn primary" :disabled="saving">
          {{ saving ? '保存中…' : '保存渠道' }}
        </button>
      </div>
    </div>
  </form>
</template>
