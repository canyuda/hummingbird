<script setup>
import { ref, reactive, computed } from 'vue'

const props = defineProps({
  heartbeats: { type: Array, required: true },
  tasks: { type: Array, required: true },
  api: { type: Function, required: true },
  notify: { type: Function, required: true },
  askConfirm: { type: Function, required: true },
})
const emit = defineEmits(['refresh'])

const showModal = ref(false)
const newHbToken = ref('')
const form = reactive({
  id: null, name: '', task_id: '', template_id: '',
  interval_secs: 300, grace_secs: 60, enabled: true,
})

const selectedTask = computed(() => props.tasks.find((t) => t.id === Number(form.task_id)))
const boundTemplates = computed(() => selectedTask.value?.bindings || [])

const openNew = () => {
  const firstTask = props.tasks[0]
  Object.assign(form, {
    id: null, name: '',
    task_id: firstTask?.id || '',
    template_id: firstTask?.bindings?.[0]?.template_id || '',
    interval_secs: 300, grace_secs: 60, enabled: true,
  })
  showModal.value = true
}
const edit = (h) => {
  Object.assign(form, {
    id: h.id, name: h.name, task_id: h.task_id, template_id: h.template_id,
    interval_secs: h.interval_secs, grace_secs: h.grace_secs, enabled: h.enabled,
  })
  showModal.value = true
}
const onTaskChange = () => {
  const first = boundTemplates.value[0]
  form.template_id = first ? first.template_id : ''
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
  try {
    if (form.id) {
      await props.api('PUT', `/api/heartbeats/${form.id}`, body)
      props.notify('失联告警已更新')
    } else {
      const r = await props.api('POST', '/api/heartbeats', body)
      newHbToken.value = r.token
    }
    showModal.value = false
    emit('refresh')
  } catch (e) { props.notify('保存失败：' + e.message) }
}
const regen = (h) => props.askConfirm(
  '重置心跳令牌',
  `「${h.name}」的旧上报 URL 将立即失效。确定重置？`,
  async () => {
    const r = await props.api('POST', `/api/heartbeats/${h.id}/token/regenerate`)
    newHbToken.value = r.token
    emit('refresh')
  },
)
const toggle = async (h) => {
  try { await props.api('PUT', `/api/heartbeats/${h.id}`, { enabled: !h.enabled }); emit('refresh') }
  catch (e) { props.notify('操作失败：' + e.message) }
}
const del = (h) => props.askConfirm(
  '删除失联告警',
  `确定删除「${h.name}」？`,
  async () => { await props.api('DELETE', `/api/heartbeats/${h.id}`); props.notify('已删除'); emit('refresh') },
)
const curlSnippet = computed(() => newHbToken.value
  ? `curl -fsS http://<host>:8080/hb/${newHbToken.value}`
  : '')
const copyToken = async () => {
  try { await navigator.clipboard.writeText(newHbToken.value); props.notify('已复制到剪贴板') }
  catch { props.notify('复制失败，请手动复制') }
}
</script>

<template>
  <div class="page-head">
    <h2>失联告警 <span class="muted">共 {{ heartbeats.length }} 个</span></h2>
    <button @click="openNew">＋ 新增心跳</button>
  </div>
  <div class="card">
    <table>
      <thead><tr><th>名称</th><th>启用</th><th>状态</th><th>令牌前缀</th><th>任务 / 模板</th><th>周期 / 宽限</th><th>最近上报</th><th style="text-align:right">操作</th></tr></thead>
      <tbody>
        <tr v-for="h in heartbeats" :key="h.id">
          <td style="font-weight:500">{{ h.name }}</td>
          <td><label class="switch"><input type="checkbox" :checked="h.enabled" @change="toggle(h)"><i></i></label></td>
          <td>
            <span class="tag" v-if="h.status === 'up'">up</span>
            <span class="tag red" v-else-if="h.status === 'down'">down</span>
            <span class="tag gray" v-else>pending</span>
          </td>
          <td><code>{{ h.token_prefix }}…</code></td>
          <td class="muted">{{ h.task_name || '#' + h.task_id }} / {{ h.template_name || '#' + h.template_id }}</td>
          <td class="muted">{{ h.interval_secs }}s + {{ h.grace_secs }}s</td>
          <td class="muted" style="white-space:nowrap">{{ h.last_ping_at || '从未上报' }}</td>
          <td>
            <div class="row" style="justify-content:flex-end">
              <button class="ghost" @click="regen(h)">重置令牌</button>
              <button class="ghost" @click="edit(h)">编辑</button>
              <button class="danger" @click="del(h)">删除</button>
            </div>
          </td>
        </tr>
        <tr v-if="!heartbeats.length"><td colspan="8" class="muted" style="text-align:center;padding:30px 0">暂无失联告警，适合监控备份脚本/定时任务是否按期执行</td></tr>
      </tbody>
    </table>
  </div>

  <div v-if="showModal" class="overlay" @click.self="showModal = false">
    <div class="modal">
      <div class="modal-head">
        <h3>{{ form.id ? '编辑心跳 · ' + form.name : '新增失联告警' }}</h3>
        <button class="modal-x" @click="showModal = false">✕</button>
      </div>
      <div class="modal-body">
        <div class="form-grid">
          <label class="field full">名称 <input v-model="form.name" placeholder="如：每晚备份脚本" /></label>
          <label class="field">关联任务
            <select v-model="form.task_id" @change="onTaskChange">
              <option value="" disabled>选择任务</option>
              <option v-for="t in tasks" :key="t.id" :value="t.id">{{ t.name }}</option>
            </select>
          </label>
          <label class="field">已绑定模板
            <select v-model="form.template_id">
              <option value="" disabled>选择模板</option>
              <option v-for="b in boundTemplates" :key="b.template_id" :value="b.template_id">{{ b.template_name }}</option>
            </select>
          </label>
          <label class="field">期望间隔（秒）<input type="number" min="1" v-model.number="form.interval_secs" /></label>
          <label class="field">宽限秒数（grace_secs）<input type="number" min="0" v-model.number="form.grace_secs" /></label>
        </div>
        <p class="muted" style="margin:10px 0 0;font-size:12px" v-pre>
          失联或恢复时会自动复用该任务与模板投递变量：<code>heartbeat</code>、<code>status</code>（<code>down</code> / <code>recovered</code>）、<code>last_ping_at</code>。
        </p>
      </div>
      <div class="modal-foot">
        <button class="ghost" @click="showModal = false">取消</button>
        <button @click="save">保存</button>
      </div>
    </div>
  </div>

  <div v-if="newHbToken" class="overlay" @click.self="newHbToken = ''">
    <div class="modal">
      <div class="modal-head"><h3>🔑 心跳上报令牌（只显示这一次）</h3><button class="modal-x" @click="newHbToken = ''">✕</button></div>
      <div class="modal-body">
        <p class="muted">请加到定时任务末尾（支持 GET / POST，无需管理会话）：</p>
        <p><code style="user-select:all;display:block;padding:10px;word-break:break-all">{{ newHbToken }}</code></p>
        <pre class="muted" style="white-space:pre-wrap;background:var(--bg);padding:10px;border-radius:8px">{{ curlSnippet }}</pre>
      </div>
      <div class="modal-foot">
        <button class="ghost" @click="copyToken">复制 token</button>
        <button @click="newHbToken = ''">我已保存，关闭</button>
      </div>
    </div>
  </div>
</template>
