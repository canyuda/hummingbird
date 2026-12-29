<!-- 共享失联告警（Heartbeat）表单 -->
<script setup>
import { reactive, ref, computed, watch } from 'vue'

const props = defineProps({
  initial: { type: Object, default: null },
  tasks: { type: Array, required: true },
  api: { type: Function, required: true },
  notify: { type: Function, required: true },
})
const emit = defineEmits(['saved', 'cancel', 'token-issued'])

const saving = ref(false)
const form = reactive({
  id: null,
  name: '',
  task_id: '',
  template_id: '',
  interval_secs: 300,
  grace_secs: 60,
  enabled: true,
})

const selectedTask = computed(() => props.tasks.find((t) => t.id === Number(form.task_id)))
const boundTemplates = computed(() => selectedTask.value?.bindings || [])

const hydrate = (h) => {
  if (!h) {
    const first = props.tasks[0]
    Object.assign(form, {
      id: null,
      name: '',
      task_id: first?.id ?? '',
      template_id: first?.bindings?.[0]?.template_id ?? '',
      interval_secs: 300,
      grace_secs: 60,
      enabled: true,
    })
    return
  }
  Object.assign(form, {
    id: h.id,
    name: h.name || '',
    task_id: h.task_id,
    template_id: h.template_id,
    interval_secs: Number(h.interval_secs ?? 300),
    grace_secs: Number(h.grace_secs ?? 60),
    enabled: Boolean(h.enabled),
  })
}

watch(() => props.initial, hydrate, { immediate: true })

const onTaskChange = () => {
  form.template_id = boundTemplates.value[0]?.template_id ?? ''
}

const save = async () => {
  const body = {
    name: form.name,
    task_id: Number(form.task_id),
    template_id: Number(form.template_id),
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
        <span>关联任务</span>
        <select v-model="form.task_id" class="hb-select" required @change="onTaskChange">
          <option value="" disabled>选择任务</option>
          <option v-for="t in tasks" :key="t.id" :value="t.id">{{ t.name }}</option>
        </select>
      </label>
      <label class="hb-field">
        <span>已绑定模板</span>
        <select v-model="form.template_id" class="hb-select" required>
          <option value="" disabled>选择模板</option>
          <option v-for="b in boundTemplates" :key="b.template_id" :value="b.template_id">{{ b.template_name }}</option>
        </select>
      </label>
      <label class="hb-field">
        <span>期望间隔（秒）</span>
        <input v-model.number="form.interval_secs" class="hb-input" type="number" min="1" max="2592000" required />
      </label>
      <label class="hb-field">
        <span>宽限秒数（grace_secs）</span>
        <input v-model.number="form.grace_secs" class="hb-input" type="number" min="0" max="86400" required />
      </label>
    </div>

    <p class="hb-muted" style="margin: 0" v-pre>
      失联或恢复时将复用关联任务与模板投递变量：<code>heartbeat</code>、<code>status</code>（<code>down</code> / <code>recovered</code>）、<code>last_ping_at</code>、<code>at</code>（UTC）。
    </p>

    <div class="hb-spread">
      <label class="hb-check">
        <input type="checkbox" v-model="form.enabled" />
        启用监控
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
