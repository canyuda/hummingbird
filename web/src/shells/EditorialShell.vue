<!-- 主题 C · EditorialShell（瑞士极简画册 + 独占 Ctrl+K / ⌘K 全局命令面板 + 专页编排视图） -->
<script setup>
import { ref, computed, onMounted, onUnmounted, nextTick } from 'vue'
import HbIcon from '../components/HbIcon.vue'
import OverviewCharts from '../components/forms/OverviewCharts.vue'
import ChannelForm from '../components/forms/ChannelForm.vue'
import TemplateForm from '../components/forms/TemplateForm.vue'
import TaskForm from '../components/forms/TaskForm.vue'
import TaskTestPanel from '../components/forms/TaskTestPanel.vue'
import HeartbeatForm from '../components/forms/HeartbeatForm.vue'
import LogDetailPanel from '../components/forms/LogDetailPanel.vue'
import SettingsPanel from '../components/forms/SettingsPanel.vue'
import {
  NAV_ITEMS,
  UI_THEMES,
  runtimeChipText,
  fmtDuration,
  buildContractSummary,
  formatUtcByOffset,
  formatHeartbeatRoute,
  tzLabel,
} from '../shared/constants'
import {
  useConsoleActions,
  channelTypeLabel,
  channelSummary,
  taskSummary,
} from '../shared/consoleActions'

const props = defineProps({
  tab: { type: String, required: true },
  settings: { type: Object, required: true },
  maintState: { type: Object, required: true },
  overview: { type: Object, required: true },
  channels: { type: Array, required: true },
  templates: { type: Array, required: true },
  tasks: { type: Array, required: true },
  heartbeats: { type: Array, required: true },
  queue: { type: Array, required: true },
  queuePaused: { type: Boolean, default: false },
  logs: { type: Array, required: true },
  logTotal: { type: Number, default: 0 },
  logOkCount: { type: Number, default: 0 },
  logAvgCostMs: { type: Number, default: 0 },
  logFilter: { type: Object, required: true },
  api: { type: Function, required: true },
  notify: { type: Function, required: true },
  askConfirm: { type: Function, required: true },
  selectTheme: { type: Function, required: true },
})
const emit = defineEmits(['switch-tab', 'refresh', 'refresh-queue', 'refresh-logs', 'logout', 'token-issued'])
const act = useConsoleActions(props, emit)

const sheet = ref(null) // 专页编排态 { kind, title, payload }
const cmdkOpen = ref(false)
const cmdkQuery = ref('')
const cmdkInput = ref(null)

const currentNav = computed(() => NAV_ITEMS.find((n) => n.id === props.tab) || NAV_ITEMS[0])
const totalPages = computed(() => Math.max(1, Math.ceil((props.logTotal || 0) / 50)))
const downCount = computed(() => Number(props.overview?.heartbeats_down || 0))
const runtimeChip = computed(() => runtimeChipText(props.overview))

const openSheet = (kind, title, payload = null) => { sheet.value = { kind, title, payload } }
const closeSheet = () => { sheet.value = null }
const switchTo = (id) => {
  closeSheet()
  emit('switch-tab', id)
}
const onSaved = () => {
  closeSheet()
  emit('refresh')
}
const openLog = async (row) => {
  const d = await act.fetchLogDetail(row)
  if (d) openSheet('log-detail', `日志详情 · #${d.id}`, d)
}

/* ⌘K / Ctrl+K 命令面板严格仅在 EditorialShell 挂载监听，卸载即清理 */
const openCmdk = async () => {
  cmdkOpen.value = true
  cmdkQuery.value = ''
  await nextTick()
  cmdkInput.value?.focus()
}
const onKeydown = (e) => {
  if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'k') {
    e.preventDefault()
    if (cmdkOpen.value) cmdkOpen.value = false
    else openCmdk()
  } else if (e.key === 'Escape' && cmdkOpen.value) {
    cmdkOpen.value = false
  }
}
onMounted(() => window.addEventListener('keydown', onKeydown))
onUnmounted(() => window.removeEventListener('keydown', onKeydown))

const cmdkItems = computed(() => {
  const q = cmdkQuery.value.trim().toLowerCase()
  const base = [
    ...NAV_ITEMS.map((n) => ({ id: `nav-${n.id}`, group: '跳转', label: `${n.code} · ${n.label} (${n.en})`, run: () => switchTo(n.id) })),
    { id: 'new-ch', group: '新建', label: '新增渠道', run: () => { switchTo('channels'); openSheet('channel', '新增渠道') } },
    { id: 'new-tpl', group: '新建', label: '新增模板', run: () => { switchTo('templates'); openSheet('template', '新增模板') } },
    { id: 'new-task', group: '新建', label: '新增任务', run: () => { switchTo('tasks'); openSheet('task', '新增任务') } },
    { id: 'new-hb', group: '新建', label: '新增失联告警', run: () => { switchTo('heartbeats'); openSheet('heartbeat', '新增失联告警') } },
    { id: 'm-off', group: '维护', label: '关闭全局维护模式（恢复投递）', run: () => act.setQuickMaintenance('off') },
    { id: 'm-defer', group: '维护', label: '开启维护模式：延后投递 defer', run: () => act.setQuickMaintenance('defer') },
    { id: 'm-drop', group: '维护', label: '开启维护模式：丢弃推送 drop', run: () => act.setQuickMaintenance('drop') },
    ...UI_THEMES.map((t) => ({ id: `th-${t.id}`, group: '主题', label: `切换主题：${t.name} (${t.en})`, run: () => props.selectTheme(t.id) })),
  ]
  if (!q) return base
  return base.filter((it) => it.label.toLowerCase().includes(q) || it.group.toLowerCase().includes(q))
})

const runCmd = (item) => {
  cmdkOpen.value = false
  item.run()
}
</script>

<template>
  <div>
    <header class="ed-head">
      <div class="ed-head-inner">
        <div class="ed-brand">
          <HbIcon name="bird" :size="18" />
          <span>{{ settings.site_title || '蜂鸟' }}</span>
        </div>

        <nav class="ed-nav" aria-label="主导航">
          <button
            v-for="item in NAV_ITEMS"
            :key="item.id"
            type="button"
            class="ed-nav-link"
            :class="{ active: tab === item.id }"
            :data-nav="item.id"
            @click="switchTo(item.id)"
          >
            <span>{{ item.label }}</span>
            <span v-if="item.id === 'heartbeats' && downCount > 0" class="hb-err">({{ downCount }})</span>
          </button>
        </nav>

        <div class="hb-row" style="gap: 8px; flex-wrap: nowrap">
          <button type="button" class="ed-kbd-btn" data-testid="cmdk-trigger" @click="openCmdk">
            <HbIcon name="search" :size="13" />
            <span>命令</span>
            <span class="ed-kbd">⌘K</span>
          </button>
          <button type="button" class="hb-btn sm ghost" @click="emit('logout')" aria-label="退出登录">
            <HbIcon name="logOut" :size="15" />
          </button>
        </div>
      </div>
    </header>

    <main class="ed-container">
      <div v-if="maintState.active" class="hb-maint-banner" role="alert">
        <span class="hb-maint-text">
          <HbIcon name="alert" :size="15" />
          维护模式生效中（{{ maintState.mode }}）<span v-if="maintState.until">，至 {{ maintState.until }} UTC</span>
        </span>
        <button class="hb-btn sm" @click="act.setQuickMaintenance('off')">立即关闭</button>
      </div>

      <!-- 专页编排视图 -->
      <section v-if="sheet" class="ed-sheet">
        <div class="hb-spread" style="margin-bottom: 16px; padding-bottom: 12px; border-bottom: 1px solid var(--hb-border)">
          <div class="hb-row">
            <button type="button" class="hb-btn sm" @click="closeSheet">
              <HbIcon name="arrowLeft" :size="14" /> 返回列表
            </button>
            <h2 style="margin: 0; font-size: 18px">{{ sheet.title }}</h2>
          </div>
        </div>
        <ChannelForm v-if="sheet.kind === 'channel'" :initial="sheet.payload" :api="api" :notify="notify" @saved="onSaved" @cancel="closeSheet" />
        <TemplateForm v-else-if="sheet.kind === 'template'" :initial="sheet.payload" :api="api" :notify="notify" @saved="onSaved" @cancel="closeSheet" />
        <TaskForm v-else-if="sheet.kind === 'task'" :initial="sheet.payload" :templates="templates" :channels="channels" :api="api" :notify="notify" @saved="onSaved" @cancel="closeSheet" @token-issued="emit('token-issued', $event)" />
        <TaskTestPanel v-else-if="sheet.kind === 'task-test'" :task="sheet.payload" :api="api" :notify="notify" @close="closeSheet" />
        <HeartbeatForm v-else-if="sheet.kind === 'heartbeat'" :initial="sheet.payload" :channels="channels" :templates="templates" :api="api" :notify="notify" @saved="onSaved" @cancel="closeSheet" @token-issued="emit('token-issued', $event)" />
        <LogDetailPanel v-else-if="sheet.kind === 'log-detail'" :detail="sheet.payload" :tz-offset-min="settings.display_tz_offset_min" :api="api" :notify="notify" @replayed="onSaved" @close="closeSheet" />
      </section>

      <!-- 主视图 -->
      <template v-else>
        <div class="ed-masthead">
          <div>
            <span class="ed-kicker">SECTION {{ currentNav.code }} / {{ currentNav.en.toUpperCase() }}</span>
            <h1>{{ currentNav.label }}</h1>
          </div>
          <div class="hb-row">
            <span class="hb-muted hb-tabular" data-testid="runtime-chip">{{ runtimeChip }}</span>
            <button v-if="tab === 'channels'" class="hb-btn primary" @click="openSheet('channel', '新增渠道')">
              <HbIcon name="plus" :size="14" /> 新增渠道
            </button>
            <button v-if="tab === 'templates'" class="hb-btn primary" @click="openSheet('template', '新增模板')">
              <HbIcon name="plus" :size="14" /> 新增模板
            </button>
            <button v-if="tab === 'tasks'" class="hb-btn primary" @click="openSheet('task', '新增任务')">
              <HbIcon name="plus" :size="14" /> 新增任务
            </button>
            <button v-if="tab === 'heartbeats'" class="hb-btn primary" @click="openSheet('heartbeat', '新增失联告警')">
              <HbIcon name="plus" :size="14" /> 新增心跳
            </button>
            <template v-if="tab === 'queue'">
              <span v-if="queuePaused" class="hb-tag warn">已暂停</span>
              <button class="hb-btn" @click="emit('refresh-queue')">刷新</button>
              <button class="hb-btn primary" :disabled="queuePaused" @click="act.drainQueue">立即触发投递</button>
            </template>
          </div>
        </div>

        <template v-if="tab === 'overview'">
          <div class="ed-kpi-strip">
            <div class="ed-kpi"><span>今日推送</span><b>{{ overview.today_total ?? 0 }}</b></div>
            <div class="ed-kpi"><span>今日成功</span><b class="hb-ok">{{ overview.today_ok ?? 0 }}</b></div>
            <div class="ed-kpi"><span>今日失败</span><b class="hb-err">{{ overview.today_failed ?? 0 }}</b></div>
            <div class="ed-kpi"><span>渠道 / 模板</span><b>{{ overview.channels ?? 0 }} / {{ overview.templates ?? 0 }}</b></div>
            <div class="ed-kpi"><span>任务</span><b>{{ overview.tasks ?? 0 }}</b></div>
            <div class="ed-kpi"><span>失联告警</span><b :class="downCount > 0 ? 'hb-err' : 'hb-ok'">{{ downCount }}/{{ overview.heartbeats_total ?? 0 }}</b></div>
            <div class="ed-kpi"><span>队列 / 日志</span><b>{{ overview.pending_retries ?? 0 }} / {{ overview.logs_total ?? 0 }}</b></div>
          </div>
          <OverviewCharts :overview="overview" :accent="settings.theme_color || '#1d4ed8'" />
        </template>

        <div v-else-if="tab === 'channels'" class="ed-sheet hb-table-wrap">
          <table class="hb-table">
            <thead><tr><th>名称</th><th>类型</th><th>近 7 日</th><th>最近成功</th><th>状态</th><th style="text-align: right">操作</th></tr></thead>
            <tbody>
              <tr v-for="c in channels" :key="c.id">
                <td style="font-weight: 600">{{ c.name }}</td>
                <td><span class="hb-tag gray">{{ channelTypeLabel(c.type) }}</span></td>
                <td class="hb-tabular"><span class="hb-ok">{{ channelSummary(c).ok }}</span> / <span class="hb-err">{{ channelSummary(c).fail }}</span></td>
                <td class="hb-muted hb-tabular">{{ channelSummary(c).lastOk }}</td>
                <td><label class="hb-switch"><input type="checkbox" :checked="c.enabled" @change="act.toggleChannel(c)" /><i /></label></td>
                <td style="text-align: right; white-space: nowrap">
                  <button class="hb-btn sm ghost" @click="act.testChannel(c)">测试</button>
                  <button class="hb-btn sm ghost" @click="openSheet('channel', `编辑渠道 · ${c.name}`, c)">编辑</button>
                  <button class="hb-btn sm danger ghost" @click="act.deleteChannel(c)">删除</button>
                </td>
              </tr>
              <tr v-if="!channels.length"><td colspan="6" class="hb-muted" style="text-align: center; padding: 28px">暂无渠道</td></tr>
            </tbody>
          </table>
        </div>

        <div v-else-if="tab === 'templates'" class="ed-sheet hb-table-wrap">
          <table class="hb-table">
            <thead><tr><th>名称</th><th>格式</th><th>标题模板</th><th>变量数</th><th style="text-align: right">操作</th></tr></thead>
            <tbody>
              <tr v-for="t in templates" :key="t.id">
                <td style="font-weight: 600">{{ t.name }}</td>
                <td><span class="hb-tag gray">{{ t.format || 'text' }}</span></td>
                <td class="hb-mono hb-muted">{{ t.title_tpl }}</td>
                <td class="hb-tabular">{{ t.variables?.length || 0 }}</td>
                <td style="text-align: right; white-space: nowrap">
                  <button class="hb-btn sm ghost" @click="openSheet('template', `编辑模板 · ${t.name}`, t)">编辑</button>
                  <button class="hb-btn sm danger ghost" @click="act.deleteTemplate(t)">删除</button>
                </td>
              </tr>
              <tr v-if="!templates.length"><td colspan="5" class="hb-muted" style="text-align: center; padding: 28px">暂无模板</td></tr>
            </tbody>
          </table>
        </div>

        <div v-else-if="tab === 'tasks'" class="ed-sheet hb-table-wrap">
          <table class="hb-table">
            <thead><tr><th>任务</th><th>前缀</th><th>策略</th><th>近 7 日</th><th style="text-align: right">操作</th></tr></thead>
            <tbody>
              <tr v-for="t in tasks" :key="t.id">
                <td style="font-weight: 600">{{ t.name }}</td>
                <td><code>{{ t.token_prefix }}…</code></td>
                <td class="hb-muted">{{ buildContractSummary(t) }}</td>
                <td class="hb-tabular">{{ taskSummary(t).ok }} / {{ taskSummary(t).total }}</td>
                <td style="text-align: right; white-space: nowrap">
                  <button class="hb-btn sm ghost" @click="openSheet('task-test', `测试任务 · ${t.name}`, t)">测试</button>
                  <button class="hb-btn sm ghost" @click="act.regenTaskToken(t)">重置令牌</button>
                  <button class="hb-btn sm ghost" @click="openSheet('task', `编辑任务 · ${t.name}`, t)">编辑</button>
                  <button class="hb-btn sm danger ghost" @click="act.deleteTask(t)">删除</button>
                </td>
              </tr>
              <tr v-if="!tasks.length"><td colspan="5" class="hb-muted" style="text-align: center; padding: 28px">暂无任务</td></tr>
            </tbody>
          </table>
        </div>

        <div v-else-if="tab === 'heartbeats'" class="ed-sheet hb-table-wrap">
          <table class="hb-table">
            <thead><tr><th>名称</th><th>状态</th><th>渠道 / 通知方式</th><th>周期 / 宽限</th><th>最近上报</th><th style="text-align: right">操作</th></tr></thead>
            <tbody>
              <tr v-for="h in heartbeats" :key="h.id">
                <td style="font-weight: 600">{{ h.name }}</td>
                <td>
                  <span class="hb-tag" :class="h.status === 'up' ? 'ok' : h.status === 'down' ? 'err' : 'gray'">{{ h.status }}</span>
                  <span v-if="h.status === 'down' && h.overdue_secs != null" class="hb-err hb-tabular" style="margin-left: 5px; font-size: 12px">超时 {{ fmtDuration(h.overdue_secs) }}</span>
                </td>
                <td class="hb-muted">{{ formatHeartbeatRoute(h, channels) }} · {{ h.template_name || '内置通知' }}</td>
                <td class="hb-muted hb-tabular">{{ h.interval_secs }}s + {{ h.grace_secs }}s</td>
                <td class="hb-muted hb-tabular">{{ h.last_ping_at ? formatUtcByOffset(h.last_ping_at, settings.display_tz_offset_min) : '从未上报' }}</td>
                <td style="text-align: right; white-space: nowrap">
                  <button class="hb-btn sm ghost" @click="act.testHeartbeat(h)">测试</button>
                  <button class="hb-btn sm ghost" @click="act.regenHeartbeatToken(h)">重置令牌</button>
                  <button class="hb-btn sm ghost" @click="openSheet('heartbeat', `编辑心跳 · ${h.name}`, h)">编辑</button>
                  <button class="hb-btn sm danger ghost" @click="act.deleteHeartbeat(h)">删除</button>
                </td>
              </tr>
              <tr v-if="!heartbeats.length"><td colspan="6" class="hb-muted" style="text-align: center; padding: 28px">暂无失联告警</td></tr>
            </tbody>
          </table>
        </div>

        <div v-else-if="tab === 'queue'" class="ed-sheet hb-table-wrap">
          <table class="hb-table">
            <thead><tr><th>ID</th><th>类型</th><th>标题与正文</th><th>尝试</th><th>下次执行 ({{ tzLabel(settings.display_tz_offset_min) }})</th><th style="text-align: right">操作</th></tr></thead>
            <tbody>
              <tr v-for="q in queue" :key="q.id">
                <td class="hb-tabular">#{{ q.id }}</td>
                <td><span class="hb-tag" :class="q.kind === 'deferred' ? 'warn' : 'gray'">{{ q.kind }}</span> <span v-if="q.is_fallback" class="hb-tag fb">备</span></td>
                <td><div style="font-weight: 500">{{ q.title }}</div><div class="hb-muted">{{ q.task_name || (q.task_id ? '#' + q.task_id : '失联告警') }} · {{ q.body }}</div></td>
                <td class="hb-tabular">{{ q.attempts }}/{{ q.max_retries }}</td>
                <td class="hb-muted hb-tabular">{{ formatUtcByOffset(q.next_retry_at, settings.display_tz_offset_min) }}</td>
                <td style="text-align: right"><button class="hb-btn sm danger ghost" @click="act.cancelQueueItem(q)">取消</button></td>
              </tr>
              <tr v-if="!queue.length"><td colspan="6" class="hb-muted" style="text-align: center; padding: 28px">队列为空</td></tr>
            </tbody>
          </table>
        </div>

        <template v-else-if="tab === 'logs'">
          <div class="hb-spread" style="margin-bottom: 12px">
            <div class="hb-row">
              <select v-model="logFilter.task" class="hb-select" style="width: auto" @change="act.applyLogFilter">
                <option value="">全部任务</option>
                <option v-for="t in tasks" :key="t.id" :value="String(t.id)">{{ t.name }}</option>
              </select>
              <select v-model="logFilter.channel" class="hb-select" style="width: auto" @change="act.applyLogFilter">
                <option value="">全部渠道</option>
                <option v-for="c in channels" :key="c.id" :value="String(c.id)">{{ c.name }}</option>
              </select>
              <select v-model="logFilter.status" class="hb-select" style="width: auto" @change="act.applyLogFilter">
                <option value="">全部状态</option><option value="ok">成功</option><option value="failed">失败</option>
              </select>
              <input v-model="logFilter.q" class="hb-input" style="width: 190px" placeholder="搜索标题/摘要/错误" @keyup.enter="act.applyLogFilter" />
              <button class="hb-btn" @click="act.applyLogFilter">查询</button>
            </div>
            <span class="hb-muted hb-tabular">共 {{ logTotal }} · 成功 {{ logOkCount }} · 均耗 {{ logAvgCostMs }}ms</span>
          </div>
          <div class="ed-sheet hb-table-wrap">
            <table class="hb-table">
              <thead><tr><th>时间 ({{ tzLabel(settings.display_tz_offset_min) }})</th><th>来源 / 渠道</th><th>标题</th><th>状态</th><th>耗时</th><th style="text-align: right">操作</th></tr></thead>
              <tbody>
                <tr v-for="l in logs" :key="l.id">
                  <td class="hb-muted hb-tabular" style="white-space: nowrap">{{ formatUtcByOffset(l.created_at, settings.display_tz_offset_min) }}</td>
                  <td>{{ l.task || (l.task_id ? '#' + l.task_id : '失联告警') }} → {{ l.channel }}</td>
                  <td>{{ l.title }}</td>
                  <td><span class="hb-tag" :class="l.status === 'ok' ? 'ok' : 'err'">{{ l.status }}</span> <span v-if="l.is_fallback" class="hb-tag fb">备</span></td>
                  <td class="hb-tabular">{{ l.cost_ms }}ms</td>
                  <td style="text-align: right"><button class="hb-btn sm ghost" @click="openLog(l)">详情</button></td>
                </tr>
                <tr v-if="!logs.length"><td colspan="6" class="hb-muted" style="text-align: center; padding: 28px">暂无日志</td></tr>
              </tbody>
            </table>
            <div class="hb-spread" style="margin-top: 12px; padding-top: 10px; border-top: 1px solid var(--hb-border)">
              <span class="hb-muted hb-tabular">第 {{ logFilter.page }} / {{ totalPages }} 页</span>
              <div class="hb-row">
                <button class="hb-btn sm" :disabled="logFilter.page <= 1" @click="act.gotoLogPage(logFilter.page - 1, totalPages)">上一页</button>
                <button class="hb-btn sm" :disabled="logFilter.page >= totalPages" @click="act.gotoLogPage(logFilter.page + 1, totalPages)">下一页</button>
              </div>
            </div>
          </div>
        </template>

        <SettingsPanel
          v-else-if="tab === 'settings'"
          :settings="settings"
          :maintenance-active="maintState.active"
          :api="api"
          :notify="notify"
          :select-theme="selectTheme"
          @saved="emit('refresh')"
          @imported="emit('refresh')"
          @token-issued="emit('token-issued', $event)"
        />
      </template>
    </main>

    <!-- Editorial 专属 ⌘K 命令面板 -->
    <div v-if="cmdkOpen" class="ed-cmdk-mask" data-testid="cmdk-dialog" @click.self="cmdkOpen = false">
      <div class="ed-cmdk" role="dialog" aria-modal="true" aria-label="全局命令面板">
        <input ref="cmdkInput" v-model="cmdkQuery" class="ed-cmdk-input" placeholder="输入跳转页面、新建资源、维护模式或切换主题…" />
        <div class="ed-cmdk-list">
          <button v-for="it in cmdkItems" :key="it.id" type="button" class="ed-cmdk-item" @click="runCmd(it)">
            <span>{{ it.label }}</span>
            <span class="hb-muted" style="font-size: 11px">{{ it.group }}</span>
          </button>
          <p v-if="!cmdkItems.length" class="hb-muted" style="padding: 16px; text-align: center; margin: 0">无匹配命令</p>
        </div>
      </div>
    </div>
  </div>
</template>
