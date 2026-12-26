<!-- 蜂鸟管理台：外壳、会话/CSRF 请求封装与页面切换（纯 JS Vue3，无 router/pinia） -->
<script setup>
import { ref, reactive, computed, onMounted } from 'vue'
import OverviewTab from './components/OverviewTab.vue'
import ChannelsTab from './components/ChannelsTab.vue'
import TemplatesTab from './components/TemplatesTab.vue'
import TasksTab from './components/TasksTab.vue'
import HeartbeatsTab from './components/HeartbeatsTab.vue'
import QueueTab from './components/QueueTab.vue'
import LogsTab from './components/LogsTab.vue'
import SettingsTab from './components/SettingsTab.vue'

const me = ref(undefined)
const tab = ref('overview')
const toast = ref('')
const settings = reactive({
  site_title: '', site_slogan: '', site_icon: '', theme_color: '',
  log_retention_days: '90', maintenance_mode: 'off', maintenance_until: '',
})
const maintState = reactive({ active: false, mode: 'off', until: '' })

const overview = ref({})
const channels = ref([])
const templates = ref([])
const tasks = ref([])
const heartbeats = ref([])
const queue = ref([])
const logs = ref([])
const logTotal = ref(0)
const logFilter = reactive({ status: '', task: '', channel: '', q: '', page: 1 })

const isMaintenanceActive = computed(() => maintState.active)
const disableMaintenance = async () => {
  try {
    await api('PUT', '/api/settings', { maintenance_mode: 'off', maintenance_until: '' })
    await Promise.all([loadSettings(), loadQueue(), loadOverview()])
    notify('维护模式已关闭，延后队列正在唤醒投递')
  } catch (e) { notify('关闭失败：' + e.message) }
}

const confirmState = reactive({ show: false, title: '', message: '', onOk: null })
const notify = (msg) => { toast.value = msg; setTimeout(() => (toast.value = ''), 2800) }
const askConfirm = (title, message, onOk) => Object.assign(confirmState, { show: true, title, message, onOk })
const runConfirm = async () => { const f = confirmState.onOk; confirmState.show = false; await f?.() }
const onKeydown = (e) => { if (e.key === 'Escape') confirmState.show = false }

/* 统一 API 封装：所有请求默认携带 X-Requested-With 以通过服务端 CSRF 校验 */
const api = async (method, path, body) => {
  const opt = {
    method,
    headers: { 'X-Requested-With': 'XMLHttpRequest' },
  }
  if (body !== undefined) {
    opt.headers['Content-Type'] = 'application/json'
    opt.body = JSON.stringify(body)
  }
  const r = await fetch(path, opt)
  const data = await r.json().catch(() => ({}))
  if (r.status === 401 && me.value) me.value = null
  if (!r.ok && data.error) throw new Error(data.error)
  return data
}

const loginForm = reactive({ username: 'admin', password: '' })
const pwForm = reactive({ old_password: '', new_password: '' })
const showForceChange = ref(false)

const doLogin = async () => {
  try {
    const r = await api('POST', '/api/auth/login', { ...loginForm })
    me.value = { username: r.username, must_change_password: r.must_change_password }
    showForceChange.value = r.must_change_password
    if (!r.must_change_password) await loadAll()
  } catch (e) { notify('登录失败：' + e.message) }
}
const doChangePw = async () => {
  try {
    await api('PUT', '/api/auth/password', { ...pwForm })
    me.value.must_change_password = false
    showForceChange.value = false
    notify('密码已修改')
    await loadAll()
  } catch (e) { notify('修改失败：' + e.message) }
}
const doLogout = async () => {
  await api('POST', '/api/auth/logout')
  me.value = null
}

const loadOverview = () => api('GET', '/api/overview').then((r) => (overview.value = r))
const loadChannels = () => api('GET', '/api/channels').then((r) => (channels.value = r.channels))
const loadTemplates = () => api('GET', '/api/templates').then((r) => (templates.value = r.templates))
const loadTasks = () => api('GET', '/api/tasks').then((r) => (tasks.value = r.tasks))
const loadHeartbeats = () => api('GET', '/api/heartbeats').then((r) => (heartbeats.value = r.heartbeats))
const loadQueue = () => api('GET', '/api/queue').then((r) => (queue.value = r.items))
const loadLogs = () => {
  const q = new URLSearchParams()
  if (logFilter.status) q.set('status', logFilter.status)
  if (logFilter.task) q.set('task', logFilter.task)
  if (logFilter.channel) q.set('channel', logFilter.channel)
  if (logFilter.q && logFilter.q.trim()) q.set('q', logFilter.q.trim())
  q.set('page', String(logFilter.page || 1))
  return api('GET', '/api/messages?' + q).then((r) => {
    logs.value = r.messages || []
    logTotal.value = r.total ?? 0
  })
}
const loadSettings = async () => {
  const r = await api('GET', '/api/settings')
  Object.assign(settings, r.settings)
  maintState.active = Boolean(r.maintenance_active)
  maintState.mode = r.settings?.maintenance_mode || 'off'
  maintState.until = r.settings?.maintenance_until || ''
  document.title = settings.site_title || '蜂鸟'
  document.documentElement.style.setProperty('--theme', settings.theme_color || '#10b981')
}

const NAV = [
  ['overview', '📊', '概览'],
  ['channels', '📡', '渠道'],
  ['templates', '📝', '模板'],
  ['tasks', '🔗', '任务'],
  ['heartbeats', '💓', '失联告警'],
  ['queue', '⏳', '队列'],
  ['logs', '🧾', '推送日志'],
  ['settings', '⚙️', '设置'],
]

const loadAll = async () => {
  await Promise.all([
    loadOverview(), loadChannels(), loadTemplates(), loadTasks(),
    loadHeartbeats(), loadQueue(), loadLogs(), loadSettings(),
  ])
}
const switchTab = async (t) => {
  tab.value = t
  if (t === 'overview') await Promise.all([loadOverview(), loadSettings()])
  if (t === 'queue') await loadQueue()
  if (t === 'heartbeats') await loadHeartbeats()
  if (t === 'logs') await loadLogs()
  if (t === 'settings') await loadSettings()
}

onMounted(async () => {
  window.addEventListener('keydown', onKeydown)
  try {
    const r = await api('GET', '/api/auth/me')
    me.value = r
    showForceChange.value = r.must_change_password
    if (!r.must_change_password) await loadAll()
  } catch { me.value = null }
})
</script>

<template>
  <div v-if="me && showForceChange" class="login-wrap">
    <div class="card login-box">
      <h1>修改初始密码</h1>
      <p class="muted">首次登录必须修改初始密码后才能使用</p>
      <label class="field">旧密码 <input type="password" v-model="pwForm.old_password" /></label>
      <label class="field" style="margin-top:10px">新密码（≥8位） <input type="password" v-model="pwForm.new_password" @keyup.enter="doChangePw" /></label>
      <button style="margin-top:16px" @click="doChangePw">确认修改</button>
    </div>
  </div>

  <div v-else-if="me === null" class="login-wrap">
    <div class="card login-box">
      <h1>🐦 {{ settings.site_title || '蜂鸟 Hummingbird' }}</h1>
      <p class="muted">{{ settings.site_slogan || '轻量多渠道消息推送网关' }}</p>
      <label class="field">用户名 <input v-model="loginForm.username" @keyup.enter="doLogin" /></label>
      <label class="field" style="margin-top:10px">密码 <input type="password" v-model="loginForm.password" @keyup.enter="doLogin" /></label>
      <button style="margin-top:16px" @click="doLogin">登 录</button>
    </div>
  </div>

  <div v-else-if="me" class="layout">
    <aside class="sidebar">
      <div class="brand">🐦 {{ settings.site_title || '蜂鸟' }}<small>{{ settings.site_slogan }}</small></div>
      <div v-for="[id, icon, label] in NAV" :key="id"
           class="nav-item" :class="{ active: tab === id }" @click="switchTab(id)">
        {{ icon }} {{ label }}
      </div>
      <div class="nav-item" style="margin-top:auto" @click="doLogout">🚪 退出登录</div>
    </aside>

    <main class="main">
      <div v-if="isMaintenanceActive" class="maint-banner">
        <span>
          ⚠️ 当前处于全局维护模式（<strong>{{ maintState.mode === 'drop' ? '丢弃推送 drop' : '延后投递 defer' }}</strong>）<span v-if="maintState.until">，预计至 {{ maintState.until }} UTC</span>
        </span>
        <button class="ghost" style="background:#fff;border-color:#f59e0b;color:#92400e;padding:4px 12px" @click="disableMaintenance">关闭维护模式</button>
      </div>
      <OverviewTab v-if="tab === 'overview'" :overview="overview" />
      <ChannelsTab v-else-if="tab === 'channels'" :channels="channels" :api="api" :notify="notify" :askConfirm="askConfirm" @refresh="loadChannels" />
      <TemplatesTab v-else-if="tab === 'templates'" :templates="templates" :api="api" :notify="notify" :askConfirm="askConfirm" @refresh="loadTemplates" />
      <TasksTab v-else-if="tab === 'tasks'" :tasks="tasks" :templates="templates" :channels="channels" :api="api" :notify="notify" :askConfirm="askConfirm" @refresh="loadTasks" />
      <HeartbeatsTab v-else-if="tab === 'heartbeats'" :heartbeats="heartbeats" :tasks="tasks" :api="api" :notify="notify" :askConfirm="askConfirm" @refresh="loadHeartbeats" />
      <QueueTab v-else-if="tab === 'queue'" :queue="queue" :api="api" :notify="notify" :askConfirm="askConfirm" @refresh="loadQueue" />
      <LogsTab v-else-if="tab === 'logs'" :logs="logs" :tasks="tasks" :channels="channels" :logTotal="logTotal" :logFilter="logFilter" :api="api" :notify="notify" @refresh="loadLogs" />
      <SettingsTab v-else-if="tab === 'settings'" :settings="settings" :api="api" :notify="notify" @saved="() => { loadSettings(); loadQueue(); loadOverview() }" @imported="loadAll" />
    </main>
  </div>

  <div v-else class="login-wrap"><div class="splash">🐦</div></div>

  <div v-if="confirmState.show" class="overlay" @click.self="confirmState.show = false">
    <div class="modal" style="width:400px">
      <div class="modal-head"><h3>{{ confirmState.title }}</h3>
        <button class="modal-x" @click="confirmState.show = false">✕</button></div>
      <div class="modal-body"><p style="margin:0;line-height:1.8">{{ confirmState.message }}</p></div>
      <div class="modal-foot">
        <button class="ghost" @click="confirmState.show = false">取消</button>
        <button class="danger" style="background:var(--danger);border-color:var(--danger);color:#fff" @click="runConfirm">确认</button>
      </div>
    </div>
  </div>

  <div v-if="toast" class="toast">{{ toast }}</div>
</template>
