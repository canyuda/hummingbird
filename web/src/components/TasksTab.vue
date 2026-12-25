<script setup>
import { ref, reactive, computed } from 'vue'

const props = defineProps({
  tasks: { type: Array, required: true },
  templates: { type: Array, required: true },
  channels: { type: Array, required: true },
  api: { type: Function, required: true },
  notify: { type: Function, required: true },
  askConfirm: { type: Function, required: true },
})
const emit = defineEmits(['refresh'])

const RETRY_DEFAULT = { enabled: true, max: 3, mode: 'sync', base_ms: 1000 }
const showModal = ref(false)
const showTestModal = ref(false)
const newTaskToken = ref('')

const taskForm = reactive({
  id: null, name: '', bindings: [],
  retry: { ...RETRY_DEFAULT },
  cooldown_secs: 0,
  quiet_enabled: false,
  quiet: { start: '23:00', end: '07:00', tz_offset_min: 480, action: 'defer' },
})

const chName = (id) => props.channels.find((c) => c.id === id)?.name || `#${id}`

const openNew = () => {
  Object.assign(taskForm, {
    id: null, name: '',
    bindings: [{ template_id: '', channel_ids: [], fallback_channel_ids: [] }],
    retry: { ...RETRY_DEFAULT },
    cooldown_secs: 0,
    quiet_enabled: false,
    quiet: { start: '23:00', end: '07:00', tz_offset_min: 480, action: 'defer' },
  })
  showModal.value = true
}
const edit = (t) => {
  const qh = t.policy?.quiet_hours
  Object.assign(taskForm, {
    id: t.id, name: t.name,
    bindings: t.bindings.map((b) => ({
      template_id: b.template_id,
      channel_ids: [...(b.channel_ids || [])],
      fallback_channel_ids: [...(b.fallback_channel_ids || [])],
    })),
    retry: { ...t.retry },
    cooldown_secs: t.policy?.cooldown_secs || 0,
    quiet_enabled: !!qh,
    quiet: qh ? { ...qh } : { start: '23:00', end: '07:00', tz_offset_min: 480, action: 'defer' },
  })
  showModal.value = true
}
const addBinding = () => taskForm.bindings.push({ template_id: '', channel_ids: [], fallback_channel_ids: [] })
const toggleId = (arr, id) => {
  const i = arr.indexOf(id)
  if (i >= 0) arr.splice(i, 1)
  else arr.push(id)
}

const save = async () => {
  const bindings = taskForm.bindings
    .filter((b) => b.template_id && b.channel_ids.length)
    .map((b) => ({
      template_id: Number(b.template_id),
      channel_ids: b.channel_ids.map(Number),
      fallback_channel_ids: (b.fallback_channel_ids || []).map(Number),
    }))
  if (!bindings.length) return props.notify('至少需要一条有效绑定（模板 + 主渠道）')
  const retry = { ...taskForm.retry, max: Number(taskForm.retry.max), base_ms: Number(taskForm.retry.base_ms) }
  const policy = {
    cooldown_secs: Number(taskForm.cooldown_secs) || 0,
    quiet_hours: taskForm.quiet_enabled ? {
      start: taskForm.quiet.start,
      end: taskForm.quiet.end,
      tz_offset_min: Number(taskForm.quiet.tz_offset_min),
      action: taskForm.quiet.action,
    } : null,
  }
  try {
    if (taskForm.id) {
      await props.api('PUT', `/api/tasks/${taskForm.id}`, { name: taskForm.name, bindings, retry, policy })
      props.notify('任务已更新')
    } else {
      const r = await props.api('POST', '/api/tasks', { name: taskForm.name, bindings, retry, policy })
      newTaskToken.value = r.token
    }
    showModal.value = false
    emit('refresh')
  } catch (e) { props.notify('保存失败：' + e.message) }
}

const regenToken = (t) => props.askConfirm(
  '重置 token',
  `任务「${t.name}」的旧 token 将立即失效，使用它的脚本会开始收到 401。确定重置？`,
  async () => {
    const r = await props.api('POST', `/api/tasks/${t.id}/token/regenerate`)
    newTaskToken.value = r.token
    emit('refresh')
  },
)
const toggleTask = async (t) => {
  try { await props.api('PUT', `/api/tasks/${t.id}`, { enabled: !t.enabled }); emit('refresh') }
  catch (e) { props.notify('操作失败：' + e.message) }
}
const del = (t) => props.askConfirm(
  '删除任务',
  `确定删除任务「${t.name}」？其 token 将立即失效。`,
  async () => { await props.api('DELETE', `/api/tasks/${t.id}`); props.notify('已删除'); emit('refresh') },
)

const testModal = reactive({ task: null, template_id: null, vars: {}, results: null, sending: false })
const testTplDef = computed(() => props.templates.find((x) => x.id === testModal.template_id))
const resetTestVars = () => {
  const v = {}
  for (const item of testTplDef.value?.variables || []) v[item.key] = item.default ?? ''
  testModal.vars = v
}
const openTest = (t) => {
  Object.assign(testModal, { task: t, template_id: t.bindings[0]?.template_id || null, vars: {}, results: null, sending: false })
  resetTestVars()
  showTestModal.value = true
}
const sendTest = async () => {
  if (!testModal.template_id) return props.notify('请选择模板')
  const variables = {}
  for (const [k, v] of Object.entries(testModal.vars)) if (v !== '') variables[k] = v
  testModal.sending = true
  testModal.results = null
  try {
    const r = await props.api('POST', `/api/tasks/${testModal.task.id}/test`, { template_id: testModal.template_id, variables })
    testModal.results = r.results
    props.notify(r.results.every((x) => x.status === 'ok') ? '✅ 全部渠道正常' : '❌ 存在失败渠道，见弹窗结果')
  } catch (e) { props.notify('❌ ' + e.message) }
  testModal.sending = false
}

const curlExample = computed(() => newTaskToken.value
  ? `curl -H "Authorization: Bearer ${newTaskToken.value}" \\\n  http://<host>:8080/api/push \\\n  -d '{"template":"模板名","variables":{"key":"value"}}'`
  : '')
const copyToken = async () => {
  try { await navigator.clipboard.writeText(newTaskToken.value); props.notify('已复制到剪贴板') }
  catch { props.notify('复制失败，请手动选择复制') }
}
</script>

<template>
  <div class="page-head">
    <h2>任务 <span class="muted">共 {{ tasks.length }} 个</span></h2>
    <button @click="openNew">＋ 新增任务</button>
  </div>
  <div class="card">
    <table>
      <thead><tr><th>任务</th><th>启用</th><th>token 前缀</th><th>绑定（主 / 备）</th><th>降噪</th><th style="text-align:right">操作</th></tr></thead>
      <tbody>
        <tr v-for="t in tasks" :key="t.id">
          <td style="font-weight:500">{{ t.name }}</td>
          <td><label class="switch"><input type="checkbox" :checked="t.enabled" @change="toggleTask(t)"><i></i></label></td>
          <td><code>{{ t.token_prefix }}…</code></td>
          <td>
            <div v-for="b in t.bindings" :key="b.template_id" class="muted" style="line-height:1.8">
              {{ b.template_name }} → {{ (b.channel_ids || []).map(chName).join('、') }}
              <span v-if="b.fallback_channel_ids?.length">（备：{{ b.fallback_channel_ids.map(chName).join('、') }}）</span>
            </div>
          </td>
          <td class="muted" style="font-size:12px">
            <span v-if="t.policy?.cooldown_secs">冷却 {{ t.policy.cooldown_secs }}s </span>
            <span v-if="t.policy?.quiet_hours">{{ t.policy.quiet_hours.start }}-{{ t.policy.quiet_hours.end }} {{ t.policy.quiet_hours.action }}</span>
            <span v-if="!t.policy?.cooldown_secs && !t.policy?.quiet_hours">—</span>
          </td>
          <td>
            <div class="row" style="justify-content:flex-end">
              <button class="ghost" @click="openTest(t)">测试</button>
              <button class="ghost" @click="regenToken(t)">重置 token</button>
              <button class="ghost" @click="edit(t)">编辑</button>
              <button class="danger" @click="del(t)">删除</button>
            </div>
          </td>
        </tr>
        <tr v-if="!tasks.length"><td colspan="6" class="muted" style="text-align:center;padding:30px 0">暂无任务</td></tr>
      </tbody>
    </table>
  </div>

  <!-- 任务弹窗 -->
  <div v-if="showModal" class="overlay" @click.self="showModal = false">
    <div class="modal wide">
      <div class="modal-head">
        <h3>{{ taskForm.id ? '编辑任务 · ' + taskForm.name : '新增任务' }}</h3>
        <button class="modal-x" @click="showModal = false">✕</button>
      </div>
      <div class="modal-body">
        <label class="field">任务名 <input v-model="taskForm.name" placeholder="如：运维通知" style="max-width:280px" /></label>
        <div style="margin-top:14px">
          <div class="spread" style="margin-bottom:8px">
            <span class="muted">绑定（模板 → 主渠道组 + 可选备用渠道）</span>
            <button class="ghost" style="padding:4px 12px" @click="addBinding">＋ 绑定</button>
          </div>
          <div v-for="(b, i) in taskForm.bindings" :key="i" class="binding">
            <div class="binding-head">
              <select v-model="b.template_id">
                <option value="" disabled>选择模板</option>
                <option v-for="t in templates" :key="t.id" :value="t.id">{{ t.name }}</option>
              </select>
              <span class="badge" v-if="b.channel_ids.length">主 {{ b.channel_ids.length }}</span>
              <span class="badge" v-if="b.fallback_channel_ids?.length">备 {{ b.fallback_channel_ids.length }}</span>
              <button class="modal-x" style="margin-left:auto" @click="taskForm.bindings.splice(i, 1)">✕</button>
            </div>
            <div class="muted" style="margin-bottom:4px;font-size:12px">主渠道</div>
            <div class="chips">
              <span v-for="c in channels" :key="'p'+c.id" class="chip"
                    :class="{ on: b.channel_ids.includes(c.id) }" @click="toggleId(b.channel_ids, c.id)">{{ c.name }}</span>
            </div>
            <div class="muted" style="margin:8px 0 4px;font-size:12px">备用渠道（仅在全部主渠道终态失败后依次触发）</div>
            <div class="chips">
              <span v-for="c in channels" :key="'f'+c.id" class="chip"
                    :class="{ on: (b.fallback_channel_ids || []).includes(c.id) }"
                    @click="toggleId(b.fallback_channel_ids, c.id)">{{ c.name }}</span>
            </div>
          </div>
        </div>

        <div class="binding" style="margin-top:14px">
          <div class="spread">
            <span class="muted">告警降噪（去重冷却 + 静默时段）</span>
          </div>
          <div class="form-grid" style="margin-top:10px">
            <label class="field">去重冷却秒数（0 关闭，最大 86400）
              <input type="number" min="0" max="86400" v-model.number="taskForm.cooldown_secs" />
            </label>
            <div class="field spread" style="flex-direction:row;align-items:center;align-self:end">
              <span style="font-size:13px;color:var(--text)">启用静默时段</span>
              <label class="switch"><input type="checkbox" v-model="taskForm.quiet_enabled"><i></i></label>
            </div>
          </div>
          <div v-if="taskForm.quiet_enabled" class="form-grid" style="margin-top:10px">
            <label class="field">开始时间（HH:MM）<input v-model="taskForm.quiet.start" placeholder="23:00" /></label>
            <label class="field">结束时间（HH:MM）<input v-model="taskForm.quiet.end" placeholder="07:00" /></label>
            <label class="field">时区偏移分钟（+480 为东八区）<input type="number" min="-720" max="840" v-model.number="taskForm.quiet.tz_offset_min" /></label>
            <label class="field">窗口内动作
              <select v-model="taskForm.quiet.action">
                <option value="defer">defer —— 延后至结束时刻投递</option>
                <option value="drop">drop —— 直接静默丢弃</option>
              </select>
            </label>
          </div>
        </div>

        <div class="binding" style="margin-top:14px">
          <div class="spread">
            <span class="muted">失败重试（指数退避：1s / 2s / 4s…）</span>
            <label class="switch"><input type="checkbox" v-model="taskForm.retry.enabled"><i></i></label>
          </div>
          <div v-if="taskForm.retry.enabled" class="form-grid" style="margin-top:10px">
            <label class="field">重试次数（0-10）<input type="number" min="0" max="10" v-model.number="taskForm.retry.max" /></label>
            <label class="field">重试方式
              <select v-model="taskForm.retry.mode">
                <option value="sync">同步 —— 响应等待最终结果</option>
                <option value="async">异步 —— 落库后台定时重试</option>
              </select>
            </label>
            <label class="field full">退避基数（毫秒，100-60000）
              <input type="number" min="100" max="60000" step="100" v-model.number="taskForm.retry.base_ms" />
            </label>
          </div>
        </div>
      </div>
      <div class="modal-foot">
        <button class="ghost" @click="showModal = false">取消</button>
        <button @click="save">{{ taskForm.id ? '保存修改' : '创建任务' }}</button>
      </div>
    </div>
  </div>

  <!-- 新 token 弹窗 -->
  <div v-if="newTaskToken" class="overlay" @click.self="newTaskToken = ''">
    <div class="modal">
      <div class="modal-head"><h3>🔑 任务 token（只显示这一次）</h3><button class="modal-x" @click="newTaskToken = ''">✕</button></div>
      <div class="modal-body">
        <p class="muted">请立即保存到脚本/密码管理器，关闭后无法再次查看：</p>
        <p><code style="user-select:all;display:block;padding:10px;word-break:break-all">{{ newTaskToken }}</code></p>
        <pre class="muted" style="white-space:pre-wrap;background:var(--bg);padding:10px;border-radius:8px">{{ curlExample }}</pre>
      </div>
      <div class="modal-foot">
        <button class="ghost" @click="copyToken">复制 token</button>
        <button @click="newTaskToken = ''">我已保存，关闭</button>
      </div>
    </div>
  </div>

  <!-- 测试弹窗 -->
  <div v-if="showTestModal" class="overlay" @click.self="showTestModal = false">
    <div class="modal">
      <div class="modal-head"><h3>🧪 测试任务 · {{ testModal.task?.name }}</h3><button class="modal-x" @click="showTestModal = false">✕</button></div>
      <div class="modal-body">
        <label class="field">模板
          <select v-model="testModal.template_id" @change="resetTestVars" style="max-width:280px">
            <option v-for="b in testModal.task?.bindings" :key="b.template_id" :value="b.template_id">{{ b.template_name }}</option>
          </select>
        </label>
        <div v-if="testTplDef?.variables?.length" style="margin-top:12px">
          <span class="muted">测试变量（留空用模板默认值）</span>
          <div class="form-grid" style="margin-top:8px">
            <label v-for="v in testTplDef.variables" :key="v.key" class="field">
              {{ v.key }}{{ v.desc ? '（' + v.desc + '）' : '' }}
              <input v-model="testModal.vars[v.key]" :placeholder="v.default ? '默认 ' + v.default : ''" />
            </label>
          </div>
        </div>
        <div v-if="testModal.results" style="margin-top:14px">
          <div v-for="(r, i) in testModal.results" :key="i" class="binding" style="margin-top:8px">
            <div class="row">
              <b>{{ r.channel }}</b>
              <span class="tag" v-if="r.status === 'ok'">ok</span><span class="tag red" v-else>failed</span>
              <span class="muted" style="margin-left:auto">{{ r.cost_ms }}ms{{ r.via_proxy ? ' · 经代理' : '' }}</span>
            </div>
            <p v-if="r.error" class="muted" style="margin:6px 0 0;word-break:break-all">{{ r.error }}</p>
          </div>
        </div>
      </div>
      <div class="modal-foot">
        <button class="ghost" @click="showTestModal = false">关闭</button>
        <button :disabled="testModal.sending" @click="sendTest">{{ testModal.sending ? '发送中…' : '发送测试' }}</button>
      </div>
    </div>
  </div>
</template>
