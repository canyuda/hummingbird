<!-- 共享失联告警（Heartbeat）表单：独立直选主/备渠道 + 默认内置失联/恢复卡片（自定义模板可选） -->
<script setup>
import { reactive, ref, watch } from 'vue'

const props = defineProps({
  initial: { type: Object, default: null },
  channels: { type: Array, required: true },
  templates: { type: Array, required: true },
  api: { type: Function, required: true },
  notify: { type: Function, required: true },
})
const emit = defineEmits(['saved', 'cancel', 'token-issued'])

const saving = ref(false)
const form = reactive({
  id: null,
  name: '',
  channel_ids: [],
  fallback_channel_ids: [],
  template_id: '',
  interval_secs: 300,
  grace_secs: 60,
  enabled: true,
})

const hydrate = (h) => {
  if (!h) {
    Object.assign(form, {
      id: null,
      name: '',
      channel_ids: props.channels.length ? [props.channels[0].id] : [],
      fallback_channel_ids: [],
      template_id: '',
      interval_secs: 300,
      grace_secs: 60,
      enabled: true,
    })
    return
  }
  const primary = Array.isArray(h.channel_ids) ? [...new Set(h.channel_ids)] : []
  const primarySet = new Set(primary)
  const fallback = Array.isArray(h.fallback_channel_ids)
    ? [...new Set(h.fallback_channel_ids)].filter((id) => !primarySet.has(id))
    : []
  Object.assign(form, {
    id: h.id,
    name: h.name || '',
    channel_ids: primary,
    fallback_channel_ids: fallback,
    template_id: h.template_id == null ? '' : String(h.template_id),
    interval_secs: Number(h.interval_secs ?? 300),
    grace_secs: Number(h.grace_secs ?? 60),
    enabled: Boolean(h.enabled),
  })
}

watch(
  () => props.initial?.id ?? null,
  () => hydrate(props.initial),
  { immediate: true },
)

const toggleChannel = (targetArr, otherArr, id) => {
  if (otherArr.includes(id)) return
  const idx = targetArr.indexOf(id)
  if (idx >= 0) targetArr.splice(idx, 1)
  else targetArr.push(id)
}

const save = async () => {
  if (!form.channel_ids.length) {
    props.notify('请至少选择一个主渠道')
    return
  }
  const body = {
    name: form.name,
    channel_ids: [...form.channel_ids],
    fallback_channel_ids: [...form.fallback_channel_ids],
    template_id: form.template_id === '' ? null : Number(form.template_id),
    interval_secs: Number(form.interval_secs),
    grace_secs: Number(form.grace_secs),
    enabled: form.enabled,
  }
  saving.value = true
  try {
    if (form.id) {
      await props.api('PUT', `/api/heartbeats/${form.id}`, body)
      props.notify('失联告警已更新')
      emit('saved')
    } else {
      const r = await props.api('POST', '/api/heartbeats', body)
      props.notify('心跳已创建，请保存上报令牌')
      emit('saved')
      emit('token-issued', {
        title: `新心跳上报令牌 · ${form.name}`,
        token: r.token,
        curl: `curl -fsS http://<host>:8080/hb/${r.token}`,
      })
    }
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
      <label class="hb-field full">
        <span>名称</span>
        <input v-model="form.name" class="hb-input" placeholder="如：每晚数据库备份" required />
      </label>
      <label class="hb-field">
        <span>期望间隔（秒）</span>
        <input v-model.number="form.interval_secs" class="hb-input" type="number" min="1" max="2592000" required />
      </label>
      <label class="hb-field">
        <span>宽限秒数（grace_secs）</span>
        <input v-model.number="form.grace_secs" class="hb-input" type="number" min="0" max="86400" required />
      </label>
      <label class="hb-field full">
        <span>通知方式</span>
        <select v-model="form.template_id" class="hb-select">
          <option value="">系统内置失联/恢复卡片（推荐，免配模板）</option>
          <option v-for="t in templates" :key="t.id" :value="String(t.id)">
            自定义模板：{{ t.name }}（{{ t.format || 'text' }}）
          </option>
        </select>
      </label>
    </div>

    <div class="hb-subbox">
      <div>
        <div class="hb-muted" style="margin-bottom: 5px">主渠道（必填，并发投递，默认同步重试 3 次）</div>
        <div class="hb-chip-group">
          <button
            v-for="c in channels"
            :key="'hp-' + c.id"
            type="button"
            class="hb-chip"
            :class="{ active: form.channel_ids.includes(c.id) }"
            :disabled="form.fallback_channel_ids.includes(c.id)"
            :title="form.fallback_channel_ids.includes(c.id) ? '已选为备用降级渠道，主备渠道互斥' : ''"
            @click="toggleChannel(form.channel_ids, form.fallback_channel_ids, c.id)"
          >
            {{ c.name }}
          </button>
          <span v-if="!channels.length" class="hb-muted">请先添加渠道</span>
        </div>
      </div>
      <div>
        <div class="hb-muted" style="margin-bottom: 5px">备用降级渠道（可选，与主渠道互斥，仅主渠道全部终态失败后按序尝试）</div>
        <div class="hb-chip-group">
          <button
            v-for="c in channels"
            :key="'hf-' + c.id"
            type="button"
            class="hb-chip fb"
            :class="{ active: form.fallback_channel_ids.includes(c.id) }"
            :disabled="form.channel_ids.includes(c.id)"
            :title="form.channel_ids.includes(c.id) ? '已选为主渠道，主备渠道互斥' : ''"
            @click="toggleChannel(form.fallback_channel_ids, form.channel_ids, c.id)"
          >
            {{ c.name }}
          </button>
        </div>
      </div>
    </div>

    <p v-if="form.template_id === ''" class="hb-muted" style="margin: 0">
      内置通知会按全局显示时区自动生成清晰的失联/恢复 Markdown 卡片（含监控对象、周期+宽限、超期/失联时长与上次心跳，纯文本渠道自动降级）。
    </p>
    <p v-else class="hb-muted" style="margin: 0" v-pre>
      自定义模板将注入 12 个变量：<code>heartbeat</code>、<code>status</code>（<code>down</code> / <code>recovered</code>）、<code>event</code>、<code>interval_secs</code>、<code>grace_secs</code>、<code>overdue_secs</code>、<code>downtime_secs</code>、<code>last_ping_at</code>（UTC）、<code>at</code>（UTC）、<code>last_ping_at_local</code>、<code>at_local</code>、<code>tz_label</code>。
    </p>

    <div class="hb-spread">
      <label class="hb-check">
        <input type="checkbox" v-model="form.enabled" />
        启用监控（停用后重新启用将重置超时起算窗口）
      </label>
      <div class="hb-row">
        <button type="button" class="hb-btn" @click="emit('cancel')">取消</button>
        <button type="submit" class="hb-btn primary" :disabled="saving">
          {{ saving ? '保存中…' : '保存心跳' }}
        </button>
      </div>
    </div>
  </form>
</template>
