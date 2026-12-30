<!-- 蜂鸟管理台根外壳：首屏预涂、并行拉取 /api/site 与 /api/auth/me、会话/CSRF 封装、四主题调度与失败回滚 -->
<script setup>
import { ref, reactive, computed, watch, onMounted, onUnmounted } from 'vue'
import HbIcon from './components/HbIcon.vue'
import TokenRevealModal from './components/forms/TokenRevealModal.vue'
import StudioShell from './shells/StudioShell.vue'
import HardwareShell from './shells/HardwareShell.vue'
import EditorialShell from './shells/EditorialShell.vue'
import MatrixShell from './shells/MatrixShell.vue'
import {
  DEFAULT_UI_THEME,
  THEME_ACCENTS,
  normalizeThemeId,
  normalizeHexColor,
  applyThemeToDom,
  saveThemeCache,
  readThemeCache,
} from './shared/constants'

const cached = readThemeCache()
const me = ref(undefined)
const tab = ref('overview')
const toast = ref('')
let toastTimer = null

const settings = reactive({
  site_title: '蜂鸟 Hummingbird',
  site_slogan: '轻量多渠道消息推送网关',
  site_icon: '',
  theme_color: cached.themeColor,
  ui_theme: cached.themeId,
  log_retention_days: '90',
  display_tz_offset_min: '480',
  maintenance_mode: 'off',
  maintenance_until: '',
})
const maintState = reactive({ active: false, mode: 'off', until: '' })

const overview = ref({})
const channels = ref([])
const templates = ref([])
const tasks = ref([])
const heartbeats = ref([])
const queue = ref([])
const queuePaused = ref(false)
const logs = ref([])
const logTotal = ref(0)
const logOkCount = ref(0)
const logAvgCostMs = ref(0)
const logFilter = reactive({ status: '', task: '', channel: '', q: '', page: 1 })

const issuedSecret = ref(null)
const confirmState = reactive({ show: false, title: '', message: '', onOk: null })

const notify = (msg) => {
  toast.value = msg
  clearTimeout(toastTimer)
  toastTimer = setTimeout(() => { toast.value = '' }, 3200)
}
const askConfirm = (title, message, onOk) => Object.assign(confirmState, { show: true, title, message, onOk })
const runConfirm = async () => {
  const f = confirmState.onOk
  confirmState.show = false
  await f?.()
}
const onGlobalKeydown = (e) => {
  if (e.key === 'Escape') {
    if (confirmState.show) confirmState.show = false
    else if (issuedSecret.value) issuedSecret.value = null
  }
}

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
  if (!r.ok) throw new Error(`HTTP ${r.status}`)
  return data
}

const syncDomTheme = (themeId, themeColor) => {
  const applied = applyThemeToDom(themeId, themeColor)
  saveThemeCache(applied.themeId, applied.themeColor)
  return applied
}

watch(
  () => [settings.ui_theme, settings.theme_color],
  ([tid, col]) => {
    applyThemeToDom(tid, col)
    document.title = settings.site_title || '蜂鸟 Hummingbird'
  },
)

/* 切换主题：乐观更新 UI + 缓存，立即落库 { ui_theme, theme_color }；失败自动回滚 */
const selectTheme = async (nextIdRaw) => {
  const nextId = normalizeThemeId(nextIdRaw)
  const prevId = normalizeThemeId(settings.ui_theme)
  const prevColor = settings.theme_color
  const nextColor = THEME_ACCENTS[nextId]

  settings.ui_theme = nextId
  settings.theme_color = nextColor
  syncDomTheme(nextId, nextColor)

  if (!me.value || me.value.must_change_password) return
  try {
    await api('PUT', '/api/settings', { ui_theme: nextId, theme_color: nextColor })
    notify(`已切换至「${nextId}」主题并持久化`)
  } catch (e) {
    settings.ui_theme = prevId
    settings.theme_color = prevColor
    syncDomTheme(prevId, prevColor)
    notify('切换主题失败，已回滚：' + e.message)
  }
}

const activeShell = computed(() => {
  switch (normalizeThemeId(settings.ui_theme)) {
    case 'hardware': return HardwareShell
    case 'editorial': return EditorialShell
    case 'matrix': return MatrixShell
    default: return StudioShell
  }
})

const loadSite = async () => {
  try {
    const r = await api('GET', '/api/site')
    const tid = normalizeThemeId(r.ui_theme || DEFAULT_UI_THEME)
    const color = normalizeHexColor(r.theme_color, THEME_ACCENTS[tid])
    settings.site_title = r.site_title || settings.site_title
    settings.site_slogan = r.site_slogan ?? settings.site_slogan
    settings.site_icon = r.site_icon ?? ''
    settings.ui_theme = tid
    settings.theme_color = color
    document.title = settings.site_title || '蜂鸟 Hummingbird'
    syncDomTheme(tid, color)
  } catch {
    /* 网络暂不可用时维持 localStorage 预涂 */
  }
}

const loadOverview = () => api('GET', '/api/overview').then((r) => { overview.value = r || {} })
const loadChannels = () => api('GET', '/api/channels').then((r) => { channels.value = r.channels || [] })
const loadTemplates = () => api('GET', '/api/templates').then((r) => { templates.value = r.templates || [] })
const loadTasks = () => api('GET', '/api/tasks').then((r) => { tasks.value = r.tasks || [] })
const loadHeartbeats = () =>
  api('GET', '/api/heartbeats').then((r) => {
    const list = r.heartbeats || []
    heartbeats.value = list
    if (overview.value && typeof overview.value === 'object') {
      const enabledList = list.filter((h) => h.enabled)
      overview.value = {
        ...overview.value,
        heartbeats_total: enabledList.length,
        heartbeats_down: enabledList.filter((h) => h.status === 'down').length,
      }
    }
  })
const loadQueue = () =>
  api('GET', '/api/queue').then((r) => {
    const items = r.items || []
    queue.value = items
    queuePaused.value = Boolean(r.paused)
    if (overview.value && typeof overview.value === 'object') {
      overview.value = {
        ...overview.value,
        pending_retries: items.length,
      }
    }
  })
const loadLogs = () => {
  const q = new URLSearchParams()
  if (logFilter.status) q.set('status', logFilter.status)
  if (logFilter.task) q.set('task', logFilter.task)
  if (logFilter.channel) q.set('channel', logFilter.channel)
  if (logFilter.q && logFilter.q.trim()) q.set('q', logFilter.q.trim())
  q.set('page', String(logFilter.page || 1))
  return api('GET', '/api/messages?' + q).then((r) => {
    logs.value = r.messages || []
    logTotal.value = Number(r.total ?? 0)
    logOkCount.value = Number(r.ok_count ?? 0)
    logAvgCostMs.value = Number(r.avg_cost_ms ?? 0)
  })
}
const loadSettings = async () => {
  const r = await api('GET', '/api/settings')
  Object.assign(settings, r.settings || {})
  settings.ui_theme = normalizeThemeId(settings.ui_theme)
  settings.theme_color = normalizeHexColor(settings.theme_color, THEME_ACCENTS[settings.ui_theme])
  maintState.active = Boolean(r.maintenance_active)
  maintState.mode = r.settings?.maintenance_mode || 'off'
  maintState.until = r.settings?.maintenance_until || ''
  document.title = settings.site_title || '蜂鸟 Hummingbird'
  syncDomTheme(settings.ui_theme, settings.theme_color)
}

const loadAll = async () => {
  await Promise.all([
    loadOverview(), loadChannels(), loadTemplates(), loadTasks(),
    loadHeartbeats(), loadQueue(), loadLogs(), loadSettings(),
  ])
  lastPollAt = Date.now()
}

const switchTab = async (t) => {
  tab.value = t
  if (t === 'overview') await Promise.all([loadOverview(), loadSettings()])
  if (t === 'channels') await loadChannels()
  if (t === 'templates') await loadTemplates()
  if (t === 'tasks') await loadTasks()
  if (t === 'heartbeats') await loadHeartbeats()
  if (t === 'queue') await loadQueue()
  if (t === 'logs') await loadLogs()
  if (t === 'settings') await loadSettings()
}

const loginForm = reactive({ username: 'admin', password: '' })
const pwForm = reactive({ old_password: '', new_password: '' })
const showForceChange = ref(false)

const doLogin = async () => {
  try {
    const r = await api('POST', '/api/auth/login', { ...loginForm })
    loginForm.password = ''
    me.value = { username: r.username, must_change_password: r.must_change_password }
    showForceChange.value = Boolean(r.must_change_password)
    if (!r.must_change_password) await loadAll()
  } catch (e) {
    notify('登录失败：' + e.message)
  }
}

const doChangePw = async () => {
  try {
    await api('PUT', '/api/auth/password', { ...pwForm })
    pwForm.old_password = ''
    pwForm.new_password = ''
    me.value.must_change_password = false
    showForceChange.value = false
    notify('密码已修改')
    await loadAll()
  } catch (e) {
    notify('修改失败：' + e.message)
  }
}

const doLogout = async () => {
  try {
    await api('POST', '/api/auth/logout')
  } finally {
    me.value = null
    showForceChange.value = false
    await loadSite()
  }
}

/* 可见性感知的分级静默轮询：后台零请求，前台 5s 刷新当前动态页、15s 刷新心跳角标与运行时遥测 */
const POLL_INTERVAL_MS = 5000
let pollTimer = null
let pollTick = 0
let pollInFlight = false
let lastPollAt = 0

const runSilentPoll = async (forceSlow = false) => {
  if (!me.value || showForceChange.value) return
  if (typeof document !== 'undefined' && document.visibilityState !== 'visible') return
  if (pollInFlight) return
  pollInFlight = true
  lastPollAt = Date.now()
  pollTick += 1
  const includeSlow = forceSlow || pollTick % 3 === 0
  try {
    const jobs = []
    if (tab.value === 'heartbeats') {
      jobs.push(loadHeartbeats())
      if (includeSlow) jobs.push(loadOverview())
    } else if (tab.value === 'overview') {
      jobs.push(loadOverview())
      if (includeSlow) jobs.push(loadHeartbeats())
    } else if (tab.value === 'queue') {
      jobs.push(loadQueue())
      if (includeSlow) jobs.push(loadHeartbeats(), loadOverview())
    } else if (includeSlow) {
      jobs.push(loadHeartbeats(), loadOverview())
    }
    if (jobs.length) await Promise.allSettled(jobs)
  } finally {
    pollInFlight = false
  }
}

const onVisibilityChange = () => {
  if (document.visibilityState === 'visible' && Date.now() - lastPollAt >= 2000) {
    runSilentPoll(true)
  }
}

onMounted(async () => {
  window.addEventListener('keydown', onGlobalKeydown)
  document.addEventListener('visibilitychange', onVisibilityChange)
  pollTimer = setInterval(() => { runSilentPoll(false) }, POLL_INTERVAL_MS)
  const sitePromise = loadSite()
  const mePromise = api('GET', '/api/auth/me')
    .then(async (r) => {
      me.value = r
      showForceChange.value = Boolean(r.must_change_password)
      if (!r.must_change_password) await loadAll()
    })
    .catch(() => {
      me.value = null
    })
  await Promise.allSettled([sitePromise, mePromise])
})

onUnmounted(() => {
  window.removeEventListener('keydown', onGlobalKeydown)
  document.removeEventListener('visibilitychange', onVisibilityChange)
  clearInterval(pollTimer)
  clearTimeout(toastTimer)
})
</script>

<template>
  <!-- 首次登录强制改密 -->
  <div v-if="me && showForceChange" class="hb-auth-wrap">
    <form class="hb-auth-card" @submit.prevent="doChangePw">
      <div class="hb-auth-brand">
        <span class="hb-auth-mark"><HbIcon name="bird" :size="18" /></span>
        <div>
          <h1>修改初始密码</h1>
          <div class="hb-muted">{{ settings.site_title || '蜂鸟 Hummingbird' }}</div>
        </div>
      </div>
      <p class="hb-muted" style="margin: 0">首次登录必须修改初始密码后才能进入管理台。</p>
      <label class="hb-field">
        <span>旧密码</span>
        <input v-model="pwForm.old_password" class="hb-input" type="password" autocomplete="current-password" required />
      </label>
      <label class="hb-field">
        <span>新密码（至少 8 位）</span>
        <input v-model="pwForm.new_password" class="hb-input" type="password" autocomplete="new-password" required />
      </label>
      <button type="submit" class="hb-btn primary">保存并进入管理台</button>
    </form>
  </div>

  <!-- 登录页（未登录时严格匹配 GET /api/site 公开主题与强调色） -->
  <div v-else-if="me === null" class="hb-auth-wrap">
    <form class="hb-auth-card" @submit.prevent="doLogin">
      <div class="hb-auth-brand">
        <span class="hb-auth-mark"><HbIcon name="bird" :size="18" /></span>
        <div>
          <h1>{{ settings.site_title || '蜂鸟 Hummingbird' }}</h1>
          <div class="hb-muted">{{ settings.site_slogan || '轻量多渠道消息推送网关' }}</div>
        </div>
      </div>
      <label class="hb-field">
        <span>用户名</span>
        <input v-model="loginForm.username" class="hb-input" autocomplete="username" required />
      </label>
      <label class="hb-field">
        <span>密码</span>
        <input v-model="loginForm.password" class="hb-input" type="password" autocomplete="current-password" required />
      </label>
      <button type="submit" class="hb-btn primary">登录管理台</button>
    </form>
  </div>

  <!-- 加载探测态 -->
  <div v-else-if="me === undefined" class="hb-auth-wrap">
    <div class="hb-muted">正在加载管理台…</div>
  </div>

  <!-- 四套独立主题外壳 -->
  <component
    :is="activeShell"
    v-else
    :tab="tab"
    :settings="settings"
    :maint-state="maintState"
    :overview="overview"
    :channels="channels"
    :templates="templates"
    :tasks="tasks"
    :heartbeats="heartbeats"
    :queue="queue"
    :queue-paused="queuePaused"
    :logs="logs"
    :log-total="logTotal"
    :log-ok-count="logOkCount"
    :log-avg-cost-ms="logAvgCostMs"
    :log-filter="logFilter"
    :api="api"
    :notify="notify"
    :ask-confirm="askConfirm"
    :select-theme="selectTheme"
    @switch-tab="switchTab"
    @refresh="loadAll"
    @refresh-queue="loadQueue"
    @refresh-logs="loadLogs"
    @logout="doLogout"
    @token-issued="issuedSecret = $event"
  />

  <!-- 一次性令牌展示弹窗 -->
  <TokenRevealModal v-if="issuedSecret" :secret="issuedSecret" :notify="notify" @close="issuedSecret = null" />

  <!-- 通用确认弹窗 -->
  <div v-if="confirmState.show" class="hb-overlay" @click.self="confirmState.show = false">
    <div class="hb-modal sm" role="dialog" aria-modal="true">
      <div class="hb-modal-head">
        <h3>{{ confirmState.title }}</h3>
        <button class="hb-btn sm ghost" @click="confirmState.show = false" aria-label="关闭">
          <HbIcon name="close" :size="15" />
        </button>
      </div>
      <div class="hb-modal-body">
        <p style="margin: 0">{{ confirmState.message }}</p>
      </div>
      <div class="hb-modal-foot">
        <button type="button" class="hb-btn" @click="confirmState.show = false">取消</button>
        <button type="button" class="hb-btn primary" @click="runConfirm">确定</button>
      </div>
    </div>
  </div>

  <!-- Toast -->
  <div v-if="toast" class="hb-toast" role="status">{{ toast }}</div>
</template>
