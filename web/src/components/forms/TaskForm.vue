<!-- 共享任务编辑表单：主备绑定 + 重试策略 + 降噪冷却与静默时段 + 契约摘要 -->
<script setup>
import { reactive, ref, computed, watch } from 'vue'
import HbIcon from '../HbIcon.vue'
import { buildContractSummary } from '../../shared/constants'

const props = defineProps({
  initial: { type: Object, default: null },
  templates: { type: Array, required: true },
  channels: { type: Array, required: true },
  api: { type: Function, required: true },
  notify: { type: Function, required: true },
})
const emit = defineEmits(['saved', 'cancel', 'token-issued'])

const saving = ref(false)
const form = reactive({
  id: null,
  name: '',
  enabled: true,
  bindings: [],
  retry: { enabled: true, max: 3, mode: 'sync', base_ms: 1000 },
  cooldown_secs: 0,
  quiet_enabled: false,
  quiet_start: '23:00',
  quiet_end: '07:00',
  quiet_tz_offset_min: 480,
  quiet_action: 'defer',
})

const hydrate = (t) => {
  if (!t) {
    Object.assign(form, {
      id: null,
      name: '',
      enabled: true,
      bindings: props.templates.length
        ? [{ template_id: props.templates[0].id, channel_ids: [], fallback_channel_ids: [] }]
        : [],
      retry: { enabled: true, max: 3, mode: 'sync', base_ms: 1000 },
      cooldown_secs: 0,
      quiet_enabled: false,
      quiet_start: '23:00',
      quiet_end: '07:00',
      quiet_tz_offset_min: 480,
      quiet_action: 'defer',
    })
    return
  }
  const qh = t.policy?.quiet_hours
  Object.assign(form, {
    id: t.id,
    name: t.name || '',
    enabled: Boolean(t.enabled),
    bindings: (t.bindings || []).map((b) => {
      const primary = [...new Set(b.channel_ids || [])]
      const primarySet = new Set(primary)
      const fallback = [...new Set(b.fallback_channel_ids || [])].filter((id) => !primarySet.has(id))
      return {
        template_id: b.template_id,
        channel_ids: primary,
        fallback_channel_ids: fallback,
      }
    }),
    retry: {
      enabled: Boolean(t.retry?.enabled ?? true),
      max: Number(t.retry?.max ?? 3),
      mode: t.retry?.mode || 'sync',
      base_ms: Number(t.retry?.base_ms ?? 1000),
    },
    cooldown_secs: Number(t.policy?.cooldown_secs ?? 0),
    quiet_enabled: Boolean(qh),
    quiet_start: qh?.start || '23:00',
    quiet_end: qh?.end || '07:00',
    quiet_tz_offset_min: Number(qh?.tz_offset_min ?? 480),
    quiet_action: qh?.action || 'defer',
  })
}

watch(() => props.initial, hydrate, { immediate: true })

const addBinding = () => {
  const used = new Set(form.bindings.map((b) => Number(b.template_id)))
  const next = props.templates.find((t) => !used.has(t.id)) || props.templates[0]
  form.bindings.push({
    template_id: next?.id || '',
    channel_ids: [],
    fallback_channel_ids: [],
  })
}

const toggleChannel = (targetArr, otherArr, id) => {
  if (otherArr.includes(id)) return
  const idx = targetArr.indexOf(id)
  if (idx >= 0) targetArr.splice(idx, 1)
  else targetArr.push(id)
}

const contractText = computed(() =>
  buildContractSummary({
    bindings: form.bindings,
    retry: form.retry,
    policy: {
      cooldown_secs: form.cooldown_secs,
      quiet_hours: form.quiet_enabled
        ? { start: form.quiet_start, end: form.quiet_end, action: form.quiet_action }
        : null,
    },
  }),
)

const save = async () => {
  const body = {
    name: form.name,
    enabled: form.enabled,
    bindings: form.bindings.map((b) => ({
      template_id: Number(b.template_id),
      channel_ids: [...b.channel_ids],
      fallback_channel_ids: [...b.fallback_channel_ids],
    })),
    retry: {
      enabled: Boolean(form.retry.enabled),
      max: Number(form.retry.max),
      mode: form.retry.mode,
      base_ms: Number(form.retry.base_ms),
    },
    policy: {
      cooldown_secs: Number(form.cooldown_secs) || 0,
      quiet_hours: form.quiet_enabled
        ? {
            start: form.quiet_start,
            end: form.quiet_end,
            tz_offset_min: Number(form.quiet_tz_offset_min) || 0,
            action: form.quiet_action,
          }
        : null,
    },
  }
  saving.value = true
  try {
    if (form.id) {
      await props.api('PUT', `/api/tasks/${form.id}`, body)
      props.notify('任务已更新')
      emit('saved')
    } else {
      const r = await props.api('POST', '/api/tasks', body)
      props.notify('任务已创建，请保存一次性令牌')
      emit('saved')
      emit('token-issued', {
        title: `新任务令牌 · ${form.name}`,
        token: r.token,
        curl: `curl -X POST http://<host>:8080/api/push \\\n  -H "Authorization: Bearer ${r.token}" \\\n  -H "Content-Type: application/json" \\\n  -d '{"variables":{"host":"pi"}}'`,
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
      <label class="hb-field">
        <span>任务名称</span>
        <input v-model="form.name" class="hb-input" placeholder="如：生产告警分发" required />
      </label>
      <label class="hb-field">
        <span>运行状态</span>
        <div class="hb-color-row">
          <label class="hb-check">
            <input type="checkbox" v-model="form.enabled" />
            启用该任务
          </label>
        </div>
      </label>
    </div>

    <div class="hb-subbox">
      <div class="hb-spread">
        <span class="hb-muted">模板 → 主/备渠道组绑定（调用方仅传模板与变量，无法指定渠道）</span>
        <button type="button" class="hb-btn sm" :disabled="!templates.length" @click="addBinding">
          <HbIcon name="plus" :size="12" /> 绑定
        </button>
      </div>
      <div v-for="(b, idx) in form.bindings" :key="idx" class="hb-binding-card">
        <div class="hb-spread">
          <select v-model="b.template_id" class="hb-select" style="max-width: 260px">
            <option value="" disabled>选择模板</option>
            <option v-for="t in templates" :key="t.id" :value="t.id">{{ t.name }}（{{ t.format }}）</option>
          </select>
          <button type="button" class="hb-btn sm danger" @click="form.bindings.splice(idx, 1)">
            <HbIcon name="trash" :size="12" /> 移除
          </button>
        </div>
        <div>
          <div class="hb-muted" style="margin-bottom: 5px">主渠道（并发投递）</div>
          <div class="hb-chip-group">
            <button
              v-for="c in channels"
              :key="'p-' + c.id"
              type="button"
              class="hb-chip"
              :class="{ active: b.channel_ids.includes(c.id) }"
              :disabled="b.fallback_channel_ids.includes(c.id)"
              :title="b.fallback_channel_ids.includes(c.id) ? '已选为备用降级渠道，主备渠道互斥' : ''"
              @click="toggleChannel(b.channel_ids, b.fallback_channel_ids, c.id)"
            >
              {{ c.name }}
            </button>
            <span v-if="!channels.length" class="hb-muted">请先添加渠道</span>
          </div>
        </div>
        <div>
          <div class="hb-muted" style="margin-bottom: 5px">备用降级渠道（与主渠道互斥，仅全部主渠道终态失败后按序尝试）</div>
          <div class="hb-chip-group">
            <button
              v-for="c in channels"
              :key="'f-' + c.id"
              type="button"
              class="hb-chip fb"
              :class="{ active: b.fallback_channel_ids.includes(c.id) }"
              :disabled="b.channel_ids.includes(c.id)"
              :title="b.channel_ids.includes(c.id) ? '已选为主渠道，主备渠道互斥' : ''"
              @click="toggleChannel(b.fallback_channel_ids, b.channel_ids, c.id)"
            >
              {{ c.name }}
            </button>
          </div>
        </div>
      </div>
      <p v-if="!form.bindings.length" class="hb-muted" style="margin: 0">暂未添加模板绑定</p>
    </div>

    <div class="hb-subbox">
      <div class="hb-spread">
        <strong>失败重试策略</strong>
        <label class="hb-check">
          <input type="checkbox" v-model="form.retry.enabled" />
          开启重试
        </label>
      </div>
      <div class="hb-form-grid cols-3">
        <label class="hb-field">
          <span>模式</span>
          <select v-model="form.retry.mode" class="hb-select">
            <option value="sync">sync（同步退避）</option>
            <option value="async">async（异步入队）</option>
          </select>
        </label>
        <label class="hb-field">
          <span>最大重试次数（0–10）</span>
          <input v-model.number="form.retry.max" class="hb-input" type="number" min="0" max="10" />
        </label>
        <label class="hb-field">
          <span>退避基数 ms（100–60000）</span>
          <input v-model.number="form.retry.base_ms" class="hb-input" type="number" min="100" max="60000" />
        </label>
      </div>
    </div>

    <div class="hb-subbox">
      <div class="hb-spread">
        <strong>告警降噪策略</strong>
        <label class="hb-check">
          <input type="checkbox" v-model="form.quiet_enabled" />
          启用静默时段
        </label>
      </div>
      <div class="hb-form-grid">
        <label class="hb-field">
          <span>去重冷却秒数（0–86400）</span>
          <input v-model.number="form.cooldown_secs" class="hb-input" type="number" min="0" max="86400" />
        </label>
        <label v-if="form.quiet_enabled" class="hb-field">
          <span>静默动作</span>
          <select v-model="form.quiet_action" class="hb-select">
            <option value="defer">defer（延后投递）</option>
            <option value="drop">drop（丢弃，不消耗冷却）</option>
          </select>
        </label>
        <template v-if="form.quiet_enabled">
          <label class="hb-field">
            <span>开始时间（HH:MM）</span>
            <input v-model="form.quiet_start" class="hb-input hb-mono" placeholder="23:00" />
          </label>
          <label class="hb-field">
            <span>结束时间（HH:MM，支持跨午夜）</span>
            <input v-model="form.quiet_end" class="hb-input hb-mono" placeholder="07:00" />
          </label>
          <label class="hb-field full">
            <span>时区偏移分钟（UTC+8 填 480，范围 -720..=840）</span>
            <input v-model.number="form.quiet_tz_offset_min" class="hb-input" type="number" min="-720" max="840" />
          </label>
        </template>
      </div>
      <div class="hb-muted">契约摘要：{{ contractText }}</div>
    </div>

    <div class="hb-row" style="justify-content: flex-end">
      <button type="button" class="hb-btn" @click="emit('cancel')">取消</button>
      <button type="submit" class="hb-btn primary" :disabled="saving">
        {{ saving ? '保存中…' : '保存任务' }}
      </button>
    </div>
  </form>
</template>
