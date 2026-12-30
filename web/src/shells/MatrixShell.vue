<!-- 主题 D · MatrixShell（1–8 快捷键 Switchboard + 58/42 常驻双屏矩阵 + <900px 单屏推入导航） -->
<script setup>
import { ref, computed, watch, onMounted, onUnmounted } from 'vue'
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

const detail = ref(null) // { mode: 'view'|'new'|'edit'|'test', item }
const renderedTpl = ref(null)
const tplRendering = ref(false)
const logDetailObj = ref(null)

const detailOpen = computed(() => detail.value != null)
const totalPages = computed(() => Math.max(1, Math.ceil((props.logTotal || 0) / 50)))
const downCount = computed(() => Number(props.overview?.heartbeats_down || 0))
const runtimeChip = computed(() => runtimeChipText(props.overview))

const clearDetail = () => {
  detail.value = null
  renderedTpl.value = null
  logDetailObj.value = null
}

watch(() => props.tab, () => {
  clearDetail()
})

const liveDetailItem = computed(() => {
  const d = detail.value
  if (!d?.item || d.mode !== 'view') return d?.item ?? null
  const id = d.item.id
  if (props.tab === 'heartbeats') return props.heartbeats.find((x) => x.id === id) || d.item
  if (props.tab === 'queue') return props.queue.find((x) => x.id === id) || d.item
  return d.item
})

watch(
  () => props.queue,
  (list) => {
    if (props.tab === 'queue' && detail.value?.mode === 'view' && detail.value.item) {
      if (!list.some((x) => x.id === detail.value.item.id)) clearDetail()
    }
  },
)

const selectRow = async (item) => {
  detail.value = { mode: 'view', item }
  if (props.tab === 'templates') {
    tplRendering.value = true
    renderedTpl.value = null
    renderedTpl.value = await act.renderTemplateSample(item, {})
    tplRendering.value = false
  } else if (props.tab === 'logs') {
    logDetailObj.value = null
    logDetailObj.value = await act.fetchLogDetail(item)
  }
}

const openNew = () => { detail.value = { mode: 'new', item: null } }
const openEdit = (item) => { detail.value = { mode: 'edit', item } }
const openTest = (item) => { detail.value = { mode: 'test', item } }

const onSaved = () => {
  clearDetail()
  emit('refresh')
}

/* 1–8 快捷键切换（输入框聚焦时不拦截；不绑定 Ctrl+K / ⌘K，保留 Editorial 专属） */
const onKeydown = (e) => {
  if (e.metaKey || e.ctrlKey || e.altKey) return
  const tag = (e.target?.tagName || '').toLowerCase()
  if (tag === 'input' || tag === 'textarea' || tag === 'select' || e.target?.isContentEditable) return
  const n = Number(e.key)
  if (n >= 1 && n <= 8 && NAV_ITEMS[n - 1]) {
    emit('switch-tab', NAV_ITEMS[n - 1].id)
  }
}
onMounted(() => window.addEventListener('keydown', onKeydown))
onUnmounted(() => window.removeEventListener('keydown', onKeydown))

const toggleQuickMaint = () => {
  act.setQuickMaintenance(props.maintState.active ? 'off' : 'defer')
}
</script>

<template>
  <div style="min-height: 100vh; display: flex; flex-direction: column">
    <header class="mx-bar">
      <div class="mx-bar-left">
        <div class="mx-brand">
          <HbIcon name="bird" :size="16" />
          <span>{{ settings.site_title || '蜂鸟' }}</span>
        </div>
        <nav class="mx-tabs" aria-label="矩阵导航">
          <button
            v-for="(item, idx) in NAV_ITEMS"
            :key="item.id"
            type="button"
            class="mx-tab"
            :class="{ active: tab === item.id }"
            :data-nav="item.id"
            @click="emit('switch-tab', item.id)"
          >
            <span class="mx-key">{{ idx + 1 }}</span>
            <span>{{ item.label }}</span>
            <span v-if="item.id === 'heartbeats' && downCount > 0" class="hb-err">{{ downCount }}</span>
          </button>
        </nav>
      </div>

      <div class="hb-row" style="gap: 6px">
        <span class="hb-muted hb-tabular" data-testid="runtime-chip" style="font-size: 11.5px">{{ runtimeChip }}</span>
        <button type="button" class="hb-btn sm" :class="maintState.active ? 'danger' : ''" @click="toggleQuickMaint">
          {{ maintState.active ? `关闭维护(${maintState.mode})` : '维护 defer' }}
        </button>
        <button type="button" class="hb-btn sm ghost" @click="emit('logout')" aria-label="退出登录">
          <HbIcon name="logOut" :size="14" />
        </button>
      </div>
    </header>

    <main class="mx-body">
      <div v-if="maintState.active" class="hb-maint-banner" role="alert">
        <span class="hb-maint-text">
          <HbIcon name="alert" :size="14" />
          维护模式生效中（<strong>{{ maintState.mode }}</strong>）
        </span>
        <button class="hb-btn sm" @click="act.setQuickMaintenance('off')">立即关闭</button>
      </div>

      <!-- 概览 -->
      <template v-if="tab === 'overview'">
        <div class="mx-stat-strip">
          <div class="mx-stat"><span>今日推送</span><b>{{ overview.today_total ?? 0 }}</b></div>
          <div class="mx-stat"><span>今日成功</span><b class="hb-ok">{{ overview.today_ok ?? 0 }}</b></div>
          <div class="mx-stat"><span>今日失败</span><b class="hb-err">{{ overview.today_failed ?? 0 }}</b></div>
          <div class="mx-stat"><span>渠道 / 模板</span><b>{{ overview.channels ?? 0 }} / {{ overview.templates ?? 0 }}</b></div>
          <div class="mx-stat"><span>任务</span><b>{{ overview.tasks ?? 0 }}</b></div>
          <div class="mx-stat"><span>失联</span><b :class="downCount > 0 ? 'hb-err' : 'hb-ok'">{{ downCount }}/{{ overview.heartbeats_total ?? 0 }}</b></div>
          <div class="mx-stat"><span>队列</span><b>{{ overview.pending_retries ?? 0 }}</b></div>
          <div class="mx-stat"><span>累计日志</span><b>{{ overview.logs_total ?? 0 }}</b></div>
        </div>
        <OverviewCharts :overview="overview" :accent="settings.theme_color || '#1b60cc'" />
      </template>

      <!-- 设置（全宽） -->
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

      <!-- 58/42 常驻双屏主从检视（<900px 单屏推入） -->
      <div v-else class="mx-split" :class="{ 'detail-open': detailOpen }">
        <!-- 左屏：列表 -->
        <section class="mx-pane mx-list-pane">
          <div class="mx-pane-head">
            <div class="hb-row">
              <strong>{{ NAV_ITEMS.find((n) => n.id === tab)?.label }}</strong>
              <span v-if="tab === 'logs'" class="hb-muted hb-tabular">共 {{ logTotal }} · 成功 {{ logOkCount }} · 均耗 {{ logAvgCostMs }}ms</span>
              <span v-if="tab === 'queue' && queuePaused" class="hb-tag warn">已暂停</span>
            </div>
            <div class="hb-row">
              <button v-if="tab === 'channels'" class="hb-btn primary sm" @click="openNew"><HbIcon name="plus" :size="12" /> 新建</button>
              <button v-if="tab === 'templates'" class="hb-btn primary sm" @click="openNew"><HbIcon name="plus" :size="12" /> 新建</button>
              <button v-if="tab === 'tasks'" class="hb-btn primary sm" @click="openNew"><HbIcon name="plus" :size="12" /> 新建</button>
              <button v-if="tab === 'heartbeats'" class="hb-btn primary sm" @click="openNew"><HbIcon name="plus" :size="12" /> 新建</button>
              <template v-if="tab === 'queue'">
                <button class="hb-btn sm" @click="emit('refresh-queue')">刷新</button>
                <button class="hb-btn primary sm" :disabled="queuePaused" @click="act.drainQueue">触发</button>
              </template>
            </div>
          </div>

          <div v-if="tab === 'logs'" class="mx-pane-body" style="border-bottom: 1px solid var(--hb-border-strong)">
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
                <option value="">状态</option><option value="ok">ok</option><option value="failed">failed</option>
              </select>
              <input v-model="logFilter.q" class="hb-input" style="flex: 1; min-width: 120px" placeholder="检索…" @keyup.enter="act.applyLogFilter" />
              <button class="hb-btn sm" @click="act.applyLogFilter">查</button>
            </div>
          </div>

          <div class="hb-table-wrap">
            <!-- 渠道列表 -->
            <table v-if="tab === 'channels'" class="hb-table">
              <thead><tr><th>名称</th><th>类型</th><th>7日</th><th>状态</th></tr></thead>
              <tbody>
                <tr v-for="c in channels" :key="c.id" class="mx-tr" :class="{ selected: detail?.item?.id === c.id }" @click="selectRow(c)">
                  <td style="font-weight: 600">{{ c.name }}</td>
                  <td><span class="hb-tag gray">{{ channelTypeLabel(c.type) }}</span></td>
                  <td class="hb-tabular"><span class="hb-ok">{{ channelSummary(c).ok }}</span>/<span class="hb-err">{{ channelSummary(c).fail }}</span></td>
                  <td><span class="hb-tag" :class="c.enabled ? 'ok' : 'gray'">{{ c.enabled ? '启用' : '停用' }}</span></td>
                </tr>
                <tr v-if="!channels.length"><td colspan="4" class="hb-muted" style="text-align: center; padding: 24px">暂无渠道</td></tr>
              </tbody>
            </table>

            <!-- 模板列表 -->
            <table v-else-if="tab === 'templates'" class="hb-table">
              <thead><tr><th>名称</th><th>格式</th><th>标题模板</th></tr></thead>
              <tbody>
                <tr v-for="t in templates" :key="t.id" class="mx-tr" :class="{ selected: detail?.item?.id === t.id }" @click="selectRow(t)">
                  <td style="font-weight: 600">{{ t.name }}</td>
                  <td><span class="hb-tag gray">{{ t.format || 'text' }}</span></td>
                  <td class="hb-mono hb-muted">{{ t.title_tpl }}</td>
                </tr>
                <tr v-if="!templates.length"><td colspan="3" class="hb-muted" style="text-align: center; padding: 24px">暂无模板</td></tr>
              </tbody>
            </table>

            <!-- 任务列表 -->
            <table v-else-if="tab === 'tasks'" class="hb-table">
              <thead><tr><th>任务</th><th>前缀</th><th>绑定</th><th>7日</th></tr></thead>
              <tbody>
                <tr v-for="t in tasks" :key="t.id" class="mx-tr" :class="{ selected: detail?.item?.id === t.id }" @click="selectRow(t)">
                  <td style="font-weight: 600">{{ t.name }}</td>
                  <td><code>{{ t.token_prefix }}…</code></td>
                  <td class="hb-tabular">{{ t.bindings?.length || 0 }}</td>
                  <td class="hb-tabular">{{ taskSummary(t).ok }}/{{ taskSummary(t).total }}</td>
                </tr>
                <tr v-if="!tasks.length"><td colspan="4" class="hb-muted" style="text-align: center; padding: 24px">暂无任务</td></tr>
              </tbody>
            </table>

            <!-- 心跳列表 -->
            <table v-else-if="tab === 'heartbeats'" class="hb-table">
              <thead><tr><th>名称</th><th>状态</th><th>渠道/通知</th><th>最近上报</th></tr></thead>
              <tbody>
                <tr v-for="h in heartbeats" :key="h.id" class="mx-tr" :class="{ selected: detail?.item?.id === h.id }" @click="selectRow(h)">
                  <td style="font-weight: 600">{{ h.name }}</td>
                  <td><span class="hb-tag" :class="h.status === 'up' ? 'ok' : h.status === 'down' ? 'err' : 'gray'">{{ h.status }}</span></td>
                  <td class="hb-muted">{{ formatHeartbeatRoute(h, channels) }} · {{ h.template_name || '内置通知' }}</td>
                  <td class="hb-muted hb-tabular">{{ h.last_ping_at ? formatUtcByOffset(h.last_ping_at, settings.display_tz_offset_min) : '从未' }}</td>
                </tr>
                <tr v-if="!heartbeats.length"><td colspan="4" class="hb-muted" style="text-align: center; padding: 24px">暂无失联告警</td></tr>
              </tbody>
            </table>

            <!-- 队列列表 -->
            <table v-else-if="tab === 'queue'" class="hb-table">
              <thead><tr><th>#</th><th>类型</th><th>标题</th><th>尝试</th><th>执行 ({{ tzLabel(settings.display_tz_offset_min) }})</th></tr></thead>
              <tbody>
                <tr v-for="q in queue" :key="q.id" class="mx-tr" :class="{ selected: detail?.item?.id === q.id }" @click="selectRow(q)">
                  <td class="hb-tabular">{{ q.id }}</td>
                  <td><span class="hb-tag" :class="q.kind === 'deferred' ? 'warn' : 'gray'">{{ q.kind }}</span> <span v-if="q.is_fallback" class="hb-tag fb">备</span></td>
                  <td>{{ q.title }}</td>
                  <td class="hb-tabular">{{ q.attempts }}/{{ q.max_retries }}</td>
                  <td class="hb-muted hb-tabular">{{ formatUtcByOffset(q.next_retry_at, settings.display_tz_offset_min) }}</td>
                </tr>
                <tr v-if="!queue.length"><td colspan="5" class="hb-muted" style="text-align: center; padding: 24px">队列为空</td></tr>
              </tbody>
            </table>

            <!-- 日志列表 -->
            <table v-else-if="tab === 'logs'" class="hb-table">
              <thead><tr><th>时间 ({{ tzLabel(settings.display_tz_offset_min) }})</th><th>渠道</th><th>标题</th><th>状态</th><th>ms</th></tr></thead>
              <tbody>
                <tr v-for="l in logs" :key="l.id" class="mx-tr" :class="{ selected: detail?.item?.id === l.id }" @click="selectRow(l)">
                  <td class="hb-muted hb-tabular" style="white-space: nowrap">{{ formatUtcByOffset(l.created_at, settings.display_tz_offset_min) }}</td>
                  <td>{{ l.channel }}</td>
                  <td>{{ l.title }}</td>
                  <td style="white-space: nowrap"><span class="hb-tag" :class="l.status === 'ok' ? 'ok' : 'err'">{{ l.status }}</span> <span v-if="l.is_fallback" class="hb-tag fb">备</span></td>
                  <td class="hb-tabular">{{ l.cost_ms }}</td>
                </tr>
                <tr v-if="!logs.length"><td colspan="5" class="hb-muted" style="text-align: center; padding: 24px">暂无日志</td></tr>
              </tbody>
            </table>
          </div>

          <div v-if="tab === 'logs'" class="mx-pane-head" style="border-top: 1px solid var(--hb-border-strong); border-bottom: none">
            <span class="hb-muted hb-tabular">{{ logFilter.page }}/{{ totalPages }} 页</span>
            <div class="hb-row">
              <button class="hb-btn sm" :disabled="logFilter.page <= 1" @click="act.gotoLogPage(logFilter.page - 1, totalPages)">上一页</button>
              <button class="hb-btn sm" :disabled="logFilter.page >= totalPages" @click="act.gotoLogPage(logFilter.page + 1, totalPages)">下一页</button>
            </div>
          </div>
        </section>

        <!-- 右屏：详情 / 表单 / 实时渲染 -->
        <section class="mx-pane mx-detail-pane">
          <div class="mx-pane-head">
            <div class="hb-row">
              <button type="button" class="hb-btn sm mx-back-btn" data-testid="matrix-back" @click="clearDetail">
                <HbIcon name="arrowLeft" :size="13" /> ← 返回列表
              </button>
              <strong>{{ detail ? (detail.mode === 'new' ? '新建' : detail.mode === 'edit' ? '编辑' : detail.mode === 'test' ? '测试' : '检视详情') : '检视面板' }}</strong>
            </div>
          </div>

          <div class="mx-pane-body">
            <p v-if="!detail" class="hb-muted" style="margin: 28px 0; text-align: center">从左侧选择一条记录检视详情，或点击「新建」。</p>

            <!-- 新建 / 编辑 / 测试 -->
            <template v-else-if="detail.mode === 'new' || detail.mode === 'edit'">
              <ChannelForm v-if="tab === 'channels'" :initial="detail.item" :api="api" :notify="notify" @saved="onSaved" @cancel="clearDetail" />
              <TemplateForm v-else-if="tab === 'templates'" :initial="detail.item" :api="api" :notify="notify" @saved="onSaved" @cancel="clearDetail" />
              <TaskForm v-else-if="tab === 'tasks'" :initial="detail.item" :templates="templates" :channels="channels" :api="api" :notify="notify" @saved="onSaved" @cancel="clearDetail" @token-issued="emit('token-issued', $event)" />
              <HeartbeatForm v-else-if="tab === 'heartbeats'" :initial="detail.item" :channels="channels" :templates="templates" :api="api" :notify="notify" @saved="onSaved" @cancel="clearDetail" @token-issued="emit('token-issued', $event)" />
            </template>

            <TaskTestPanel v-else-if="detail.mode === 'test' && tab === 'tasks'" :task="detail.item" :api="api" :notify="notify" @close="clearDetail" />

            <!-- 查看态：渠道 -->
            <div v-else-if="tab === 'channels'" class="hb-form">
              <div class="hb-spread">
                <strong style="font-size: 16px">{{ detail.item.name }}</strong>
                <span class="hb-tag gray">{{ channelTypeLabel(detail.item.type) }}</span>
              </div>
              <div class="hb-muted hb-tabular">近 7 日：成功 {{ channelSummary(detail.item).ok }} / 失败 {{ channelSummary(detail.item).fail }} · 最近成功：{{ channelSummary(detail.item).lastOk }}</div>
              <pre class="hb-pre">{{ JSON.stringify(detail.item.config, null, 2) }}</pre>
              <div class="hb-row">
                <button class="hb-btn sm" @click="act.testChannel(detail.item)">测试连通</button>
                <button class="hb-btn sm" @click="act.toggleChannel(detail.item)">{{ detail.item.enabled ? '停用' : '启用' }}</button>
                <button class="hb-btn primary sm" @click="openEdit(detail.item)">编辑</button>
                <button class="hb-btn danger sm" @click="act.deleteChannel(detail.item, clearDetail)">删除</button>
              </div>
            </div>

            <!-- 查看态：模板（真实调用 POST /api/templates/:id/render） -->
            <div v-else-if="tab === 'templates'" class="hb-form">
              <div class="hb-spread">
                <strong style="font-size: 16px">{{ detail.item.name }}</strong>
                <span class="hb-tag gray">{{ detail.item.format || 'text' }}</span>
              </div>
              <pre class="hb-pre">{{ detail.item.title_tpl }}\n---\n{{ detail.item.body_tpl }}</pre>
              <div class="hb-subbox">
                <span class="hb-muted">服务端示例渲染结果（POST /api/templates/{{ detail.item.id }}/render）</span>
                <div v-if="tplRendering" class="hb-muted">渲染中…</div>
                <div v-else-if="renderedTpl?.error" class="hb-err">{{ renderedTpl.error }}</div>
                <template v-else-if="renderedTpl">
                  <div style="font-weight: 600">{{ renderedTpl.title }}</div>
                  <pre class="hb-pre">{{ renderedTpl.body }}</pre>
                </template>
              </div>
              <div class="hb-row">
                <button class="hb-btn primary sm" @click="openEdit(detail.item)">编辑</button>
                <button class="hb-btn danger sm" @click="act.deleteTemplate(detail.item, clearDetail)">删除</button>
              </div>
            </div>

            <!-- 查看态：任务 -->
            <div v-else-if="tab === 'tasks'" class="hb-form">
              <div class="hb-spread">
                <strong style="font-size: 16px">{{ detail.item.name }}</strong>
                <code>{{ detail.item.token_prefix }}…</code>
              </div>
              <div class="hb-muted">{{ buildContractSummary(detail.item) }}</div>
              <div class="hb-muted hb-tabular">近 7 日：成功 {{ taskSummary(detail.item).ok }} / 总计 {{ taskSummary(detail.item).total }}</div>
              <div class="hb-row">
                <button class="hb-btn primary sm" @click="openTest(detail.item)">测试发送</button>
                <button class="hb-btn sm" @click="act.regenTaskToken(detail.item)">重置令牌</button>
                <button class="hb-btn sm" @click="openEdit(detail.item)">编辑</button>
                <button class="hb-btn danger sm" @click="act.deleteTask(detail.item, clearDetail)">删除</button>
              </div>
            </div>

            <!-- 查看态：心跳 -->
            <div v-else-if="tab === 'heartbeats'" class="hb-form">
              <div class="hb-spread">
                <strong style="font-size: 16px">{{ liveDetailItem.name }}</strong>
                <span class="hb-tag" :class="liveDetailItem.status === 'up' ? 'ok' : liveDetailItem.status === 'down' ? 'err' : 'gray'">{{ liveDetailItem.status }}</span>
              </div>
              <div v-if="liveDetailItem.status === 'down' && liveDetailItem.overdue_secs != null" class="hb-err hb-tabular">
                当前已超时 {{ fmtDuration(liveDetailItem.overdue_secs) }}
              </div>
              <div class="hb-muted">{{ formatHeartbeatRoute(liveDetailItem, channels) }} · {{ liveDetailItem.template_name || '内置通知' }} · {{ liveDetailItem.interval_secs }}s + {{ liveDetailItem.grace_secs }}s</div>
              <div class="hb-row">
                <button class="hb-btn sm" @click="act.testHeartbeat(liveDetailItem)">测试</button>
                <button class="hb-btn sm" @click="act.regenHeartbeatToken(liveDetailItem)">重置令牌</button>
                <button class="hb-btn primary sm" @click="openEdit(liveDetailItem)">编辑</button>
                <button class="hb-btn danger sm" @click="act.deleteHeartbeat(liveDetailItem, clearDetail)">删除</button>
              </div>
            </div>

            <!-- 查看态：队列 -->
            <div v-else-if="tab === 'queue'" class="hb-form">
              <div class="hb-row">
                <span class="hb-tabular"><strong>#{{ liveDetailItem.id }}</strong></span>
                <span class="hb-tag" :class="liveDetailItem.kind === 'deferred' ? 'warn' : 'gray'">{{ liveDetailItem.kind }}</span>
                <span v-if="liveDetailItem.is_fallback" class="hb-tag fb">备</span>
                <span class="hb-muted">{{ liveDetailItem.task_name || (liveDetailItem.task_id ? '#' + liveDetailItem.task_id : '失联告警') }}</span>
              </div>
              <div style="font-weight: 600">{{ liveDetailItem.title }}</div>
              <pre class="hb-pre">{{ liveDetailItem.body }}</pre>
              <div v-if="liveDetailItem.last_error" class="hb-err" style="font-size: 12px">{{ liveDetailItem.last_error }}</div>
              <button class="hb-btn danger sm" @click="act.cancelQueueItem(liveDetailItem, clearDetail)">取消该队列条目</button>
            </div>

            <!-- 查看态：日志 -->
            <template v-else-if="tab === 'logs'">
              <div v-if="!logDetailObj" class="hb-muted">加载完整正文…</div>
              <LogDetailPanel v-else :detail="logDetailObj" :tz-offset-min="settings.display_tz_offset_min" :api="api" :notify="notify" @replayed="onSaved" @close="clearDetail" />
            </template>
          </div>
        </section>
      </div>
    </main>
  </div>
</template>
