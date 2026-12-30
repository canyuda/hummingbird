<!-- 主题 A · StudioShell（深石墨左导航 + 右侧滑出抽屉流） -->
<script setup>
import { ref, computed } from 'vue'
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

const mobileNavOpen = ref(false)
const drawer = ref(null) // { kind, title, payload }

const navGroups = [
  { label: '监控与运行', ids: ['overview', 'queue', 'logs'] },
  { label: '路由编排', ids: ['channels', 'templates', 'tasks', 'heartbeats'] },
  { label: '系统', ids: ['settings'] },
]
const navItem = (id) => NAV_ITEMS.find((n) => n.id === id)
const currentNav = computed(() => navItem(props.tab) || NAV_ITEMS[0])
const totalPages = computed(() => Math.max(1, Math.ceil((props.logTotal || 0) / 50)))
const downCount = computed(() => Number(props.overview?.heartbeats_down || 0))
const runtimeChip = computed(() => runtimeChipText(props.overview))

const badgeFor = (id) => {
  if (id === 'channels') return { text: props.channels.length }
  if (id === 'templates') return { text: props.templates.length }
  if (id === 'tasks') return { text: props.tasks.length }
  if (id === 'heartbeats') return { text: downCount.value ? `${downCount.value} 失联` : props.heartbeats.length, err: downCount.value > 0 }
  if (id === 'queue') {
    return { text: props.tab === 'queue' ? props.queue.length : Number(props.overview?.pending_retries ?? props.queue.length) }
  }
  return null
}

const openDrawer = (kind, title, payload = null) => {
  drawer.value = { kind, title, payload }
}
const closeDrawer = () => {
  drawer.value = null
}
const openLog = async (row) => {
  const detail = await act.fetchLogDetail(row)
  if (detail) openDrawer('log-detail', `日志详情 · #${detail.id}`, detail)
}
const switchTo = (id) => {
  mobileNavOpen.value = false
  emit('switch-tab', id)
}
const onSaved = () => {
  closeDrawer()
  emit('refresh')
}
</script>

<template>
  <div class="st-shell">
    <div class="st-mobile-bar">
      <button class="hb-btn sm ghost" @click="mobileNavOpen = !mobileNavOpen" aria-label="菜单">
        <HbIcon name="menu" :size="18" />
      </button>
      <strong>{{ settings.site_title || '蜂鸟 Hummingbird' }}</strong>
      <span class="hb-muted hb-tabular" style="font-size: 11px">{{ settings.ui_theme }}</span>
    </div>

    <aside class="st-sidebar" :class="{ open: mobileNavOpen }">
      <div class="st-brand">
        <div class="st-brand-mark"><HbIcon name="bird" :size="18" /></div>
        <div style="min-width: 0">
          <div style="font-weight: 700; font-size: 14px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap">
            {{ settings.site_title || '蜂鸟' }}
          </div>
          <div class="hb-muted" style="font-size: 11px">v{{ overview?.runtime?.version || '0.5.0' }}</div>
        </div>
      </div>

      <div v-for="g in navGroups" :key="g.label" class="st-nav-group">
        <div class="st-nav-label">{{ g.label }}</div>
        <button
          v-for="id in g.ids"
          :key="id"
          type="button"
          class="st-nav-btn"
          :class="{ active: tab === id }"
          :data-nav="id"
          @click="switchTo(id)"
        >
          <HbIcon :name="navItem(id).icon" :size="15" />
          <span>{{ navItem(id).label }}</span>
          <span v-if="badgeFor(id)" class="st-nav-badge" :class="{ err: badgeFor(id).err }">
            {{ badgeFor(id).text }}
          </span>
        </button>
      </div>

      <div class="st-foot">
        <div class="hb-muted hb-tabular" data-testid="runtime-chip" style="font-size: 11.5px; padding: 0 4px">
          {{ runtimeChip }}
        </div>
        <button type="button" class="st-nav-btn" @click="emit('logout')">
          <HbIcon name="logOut" :size="15" />
          <span>退出登录</span>
        </button>
      </div>
    </aside>

    <main class="st-main">
      <div v-if="maintState.active" class="hb-maint-banner" role="alert">
        <span class="hb-maint-text">
          <HbIcon name="alert" :size="15" />
          当前处于全局维护模式（<strong>{{ maintState.mode === 'drop' ? '丢弃 drop' : '延后 defer' }}</strong>）
          <span v-if="maintState.until">，至 {{ maintState.until }} UTC</span>
        </span>
        <button type="button" class="hb-btn sm" @click="act.setQuickMaintenance('off')">关闭维护模式</button>
      </div>

      <div class="st-topbar">
        <div>
          <h1>{{ currentNav.label }}</h1>
          <div class="hb-muted">{{ settings.site_slogan || '轻量多渠道消息推送网关' }}</div>
        </div>
        <div class="hb-row">
          <button v-if="tab === 'channels'" class="hb-btn primary" @click="openDrawer('channel', '新增渠道')">
            <HbIcon name="plus" :size="14" /> 新增渠道
          </button>
          <button v-if="tab === 'templates'" class="hb-btn primary" @click="openDrawer('template', '新增模板')">
            <HbIcon name="plus" :size="14" /> 新增模板
          </button>
          <button v-if="tab === 'tasks'" class="hb-btn primary" @click="openDrawer('task', '新增任务')">
            <HbIcon name="plus" :size="14" /> 新增任务
          </button>
          <button v-if="tab === 'heartbeats'" class="hb-btn primary" @click="openDrawer('heartbeat', '新增失联告警')">
            <HbIcon name="plus" :size="14" /> 新增心跳
          </button>
          <template v-if="tab === 'queue'">
            <span v-if="queuePaused" class="hb-tag warn">维护期冻结</span>
            <button class="hb-btn" @click="emit('refresh-queue')">
              <HbIcon name="refresh" :size="14" /> 刷新
            </button>
            <button class="hb-btn primary" :disabled="queuePaused" @click="act.drainQueue">立即触发投递</button>
          </template>
        </div>
      </div>

      <!-- 概览 -->
      <template v-if="tab === 'overview'">
        <div class="st-stat-grid">
          <div class="st-stat"><span>今日推送</span><b>{{ overview.today_total ?? 0 }}</b></div>
          <div class="st-stat"><span>今日成功</span><b class="hb-ok">{{ overview.today_ok ?? 0 }}</b></div>
          <div class="st-stat"><span>今日失败</span><b class="hb-err">{{ overview.today_failed ?? 0 }}</b></div>
          <div class="st-stat"><span>渠道 / 模板</span><b>{{ overview.channels ?? 0 }} / {{ overview.templates ?? 0 }}</b></div>
          <div class="st-stat"><span>任务数</span><b>{{ overview.tasks ?? 0 }}</b></div>
          <div class="st-stat"><span>失联告警</span><b :class="downCount > 0 ? 'hb-err' : 'hb-ok'">{{ downCount }} / {{ overview.heartbeats_total ?? 0 }}</b></div>
          <div class="st-stat"><span>待处理队列</span><b>{{ overview.pending_retries ?? 0 }}</b></div>
          <div class="st-stat"><span>累计日志</span><b>{{ overview.logs_total ?? 0 }}</b></div>
        </div>
        <OverviewCharts :overview="overview" :accent="settings.theme_color || '#10b981'" />
        <div class="st-card" style="margin-top: 16px; padding: 16px">
          <div class="hb-spread" style="margin-bottom: 10px">
            <strong>快速开始</strong>
            <span class="hb-muted hb-tabular">{{ runtimeChip }} · DB v{{ overview?.runtime?.schema_version ?? 4 }}</span>
          </div>
          <div class="hb-row">
            <button class="hb-btn" @click="switchTo('channels'); openDrawer('channel', '新增渠道')">1. 添加渠道</button>
            <button class="hb-btn" @click="switchTo('templates'); openDrawer('template', '新增模板')">2. 编写模板</button>
            <button class="hb-btn" @click="switchTo('tasks'); openDrawer('task', '新增任务')">3. 创建任务</button>
            <button class="hb-btn" @click="act.copyDemoCurl">4. 复制 curl 示例</button>
          </div>
        </div>
      </template>

      <!-- 渠道 -->
      <div v-else-if="tab === 'channels'" class="st-card hb-table-wrap">
        <table class="hb-table">
          <thead>
            <tr><th>名称</th><th>类型</th><th>近 7 日（成功/失败）</th><th>最近成功</th><th>限频 / 代理</th><th>状态</th><th style="text-align: right">操作</th></tr>
          </thead>
          <tbody>
            <tr v-for="c in channels" :key="c.id">
              <td style="font-weight: 600">{{ c.name }}</td>
              <td><span class="hb-tag gray">{{ channelTypeLabel(c.type) }}</span></td>
              <td class="hb-tabular">
                <span class="hb-ok">{{ channelSummary(c).ok }}</span> /
                <span :class="channelSummary(c).fail > 0 ? 'hb-err' : 'hb-muted'">{{ channelSummary(c).fail }}</span>
              </td>
              <td class="hb-muted hb-tabular" style="white-space: nowrap">{{ channelSummary(c).lastOk }}</td>
              <td class="hb-muted">
                {{ c.config?.rate_limit_per_min ? `${c.config.rate_limit_per_min}/min` : '不限频' }}
                <span v-if="c.config?.proxy"> · 经代理</span>
              </td>
              <td>
                <label class="hb-switch"><input type="checkbox" :checked="c.enabled" @change="act.toggleChannel(c)" /><i /></label>
              </td>
              <td style="text-align: right; white-space: nowrap">
                <div class="hb-row" style="justify-content: flex-end; flex-wrap: nowrap">
                  <button class="hb-btn sm" @click="act.testChannel(c)">测试</button>
                  <button class="hb-btn sm" @click="openDrawer('channel', `编辑渠道 · ${c.name}`, c)">编辑</button>
                  <button class="hb-btn sm danger" @click="act.deleteChannel(c)">删除</button>
                </div>
              </td>
            </tr>
            <tr v-if="!channels.length">
              <td colspan="7" class="hb-muted" style="text-align: center; padding: 30px 0">暂无渠道，点右上角「新增渠道」开始</td>
            </tr>
          </tbody>
        </table>
      </div>

      <!-- 模板 -->
      <div v-else-if="tab === 'templates'" class="st-card hb-table-wrap">
        <table class="hb-table">
          <thead>
            <tr><th>名称</th><th>格式</th><th>标题模板</th><th>变量数</th><th style="text-align: right">操作</th></tr>
          </thead>
          <tbody>
            <tr v-for="t in templates" :key="t.id">
              <td style="font-weight: 600">{{ t.name }}</td>
              <td><span class="hb-tag gray">{{ t.format || 'text' }}</span></td>
              <td class="hb-mono hb-muted" style="max-width: 280px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap">{{ t.title_tpl }}</td>
              <td class="hb-tabular">{{ t.variables?.length || 0 }}</td>
              <td style="text-align: right; white-space: nowrap">
                <div class="hb-row" style="justify-content: flex-end; flex-wrap: nowrap">
                  <button class="hb-btn sm" @click="openDrawer('template', `编辑模板 · ${t.name}`, t)">编辑</button>
                  <button class="hb-btn sm danger" @click="act.deleteTemplate(t)">删除</button>
                </div>
              </td>
            </tr>
            <tr v-if="!templates.length">
              <td colspan="5" class="hb-muted" style="text-align: center; padding: 30px 0">暂无模板，支持 minijinja 语法与草稿预览</td>
            </tr>
          </tbody>
        </table>
      </div>

      <!-- 任务 -->
      <div v-else-if="tab === 'tasks'" class="st-card hb-table-wrap">
        <table class="hb-table">
          <thead>
            <tr><th>任务</th><th>启用</th><th>令牌前缀</th><th>绑定 / 策略</th><th>近 7 日</th><th style="text-align: right">操作</th></tr>
          </thead>
          <tbody>
            <tr v-for="t in tasks" :key="t.id">
              <td style="font-weight: 600">{{ t.name }}</td>
              <td>
                <label class="hb-switch"><input type="checkbox" :checked="t.enabled" @change="act.toggleTask(t)" /><i /></label>
              </td>
              <td><code>{{ t.token_prefix }}…</code></td>
              <td class="hb-muted" style="max-width: 300px">
                <div>{{ t.bindings?.length || 0 }} 个模板绑定</div>
                <div style="font-size: 11.5px">{{ buildContractSummary(t) }}</div>
              </td>
              <td class="hb-tabular">{{ taskSummary(t).ok }} / {{ taskSummary(t).total }}</td>
              <td style="text-align: right; white-space: nowrap">
                <div class="hb-row" style="justify-content: flex-end; flex-wrap: nowrap">
                  <button class="hb-btn sm" @click="openDrawer('task-test', `测试任务 · ${t.name}`, t)">测试</button>
                  <button class="hb-btn sm" @click="act.regenTaskToken(t)">重置令牌</button>
                  <button class="hb-btn sm" @click="openDrawer('task', `编辑任务 · ${t.name}`, t)">编辑</button>
                  <button class="hb-btn sm danger" @click="act.deleteTask(t)">删除</button>
                </div>
              </td>
            </tr>
            <tr v-if="!tasks.length">
              <td colspan="6" class="hb-muted" style="text-align: center; padding: 30px 0">暂无任务，请先创建渠道和模板后绑定任务</td>
            </tr>
          </tbody>
        </table>
      </div>

      <!-- 失联告警 -->
      <div v-else-if="tab === 'heartbeats'" class="st-card hb-table-wrap">
        <table class="hb-table">
          <thead>
            <tr><th>名称</th><th>启用</th><th>状态</th><th>令牌前缀</th><th>渠道 / 通知方式</th><th>周期 / 宽限</th><th>最近上报</th><th style="text-align: right">操作</th></tr>
          </thead>
          <tbody>
            <tr v-for="h in heartbeats" :key="h.id">
              <td style="font-weight: 600">{{ h.name }}</td>
              <td>
                <label class="hb-switch"><input type="checkbox" :checked="h.enabled" @change="act.toggleHeartbeat(h)" /><i /></label>
              </td>
              <td>
                <span class="hb-tag" :class="h.status === 'up' ? 'ok' : h.status === 'down' ? 'err' : 'gray'">{{ h.status }}</span>
                <span v-if="h.status === 'down' && h.overdue_secs != null" class="hb-err hb-tabular" style="font-size: 11.5px; margin-left: 5px">
                  超时 {{ fmtDuration(h.overdue_secs) }}
                </span>
              </td>
              <td><code>{{ h.token_prefix }}…</code></td>
              <td class="hb-muted">{{ formatHeartbeatRoute(h, channels) }} · {{ h.template_name || '内置通知' }}</td>
              <td class="hb-muted hb-tabular">{{ h.interval_secs }}s + {{ h.grace_secs }}s</td>
              <td class="hb-muted hb-tabular" style="white-space: nowrap">{{ h.last_ping_at ? formatUtcByOffset(h.last_ping_at, settings.display_tz_offset_min) : '从未上报' }}</td>
              <td style="text-align: right; white-space: nowrap">
                <div class="hb-row" style="justify-content: flex-end; flex-wrap: nowrap">
                  <button class="hb-btn sm" @click="act.testHeartbeat(h)">测试</button>
                  <button class="hb-btn sm" @click="act.regenHeartbeatToken(h)">重置令牌</button>
                  <button class="hb-btn sm" @click="openDrawer('heartbeat', `编辑心跳 · ${h.name}`, h)">编辑</button>
                  <button class="hb-btn sm danger" @click="act.deleteHeartbeat(h)">删除</button>
                </div>
              </td>
            </tr>
            <tr v-if="!heartbeats.length">
              <td colspan="8" class="hb-muted" style="text-align: center; padding: 30px 0">暂无失联告警</td>
            </tr>
          </tbody>
        </table>
      </div>

      <!-- 队列 -->
      <div v-else-if="tab === 'queue'" class="st-card hb-table-wrap">
        <table class="hb-table">
          <thead>
            <tr><th>ID</th><th>类型</th><th>来源 / 渠道</th><th>标题与正文</th><th>尝试</th><th>下次执行 ({{ tzLabel(settings.display_tz_offset_min) }})</th><th style="text-align: right">操作</th></tr>
          </thead>
          <tbody>
            <tr v-for="q in queue" :key="q.id">
              <td class="hb-tabular">#{{ q.id }}</td>
              <td>
                <span class="hb-tag" :class="q.kind === 'deferred' ? 'warn' : 'gray'">{{ q.kind }}</span>
                <span v-if="q.is_fallback" class="hb-tag fb" style="margin-left: 4px">备</span>
              </td>
              <td>{{ q.task_name || (q.task_id ? '#' + q.task_id : '失联告警') }} / {{ q.channel_name || '#' + q.channel_id }}</td>
              <td style="max-width: 280px">
                <div style="font-weight: 500">{{ q.title }}</div>
                <div class="hb-muted" style="overflow: hidden; text-overflow: ellipsis; white-space: nowrap">{{ q.body }}</div>
              </td>
              <td class="hb-tabular">{{ q.attempts }} / {{ q.max_retries }}</td>
              <td class="hb-muted hb-tabular" style="white-space: nowrap">{{ formatUtcByOffset(q.next_retry_at, settings.display_tz_offset_min) }}</td>
              <td style="text-align: right">
                <button class="hb-btn sm danger" @click="act.cancelQueueItem(q)">取消</button>
              </td>
            </tr>
            <tr v-if="!queue.length">
              <td colspan="7" class="hb-muted" style="text-align: center; padding: 30px 0">当前无待处理重试或延迟条目</td>
            </tr>
          </tbody>
        </table>
      </div>

      <!-- 推送日志 -->
      <template v-else-if="tab === 'logs'">
        <div class="st-card" style="padding: 12px 14px; margin-bottom: 12px">
          <div class="hb-spread">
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
                <option value="">全部状态</option>
                <option value="ok">成功</option>
                <option value="failed">失败</option>
              </select>
              <input v-model="logFilter.q" class="hb-input" style="width: 190px" placeholder="搜索标题/摘要/错误" @keyup.enter="act.applyLogFilter" />
              <button class="hb-btn" @click="act.applyLogFilter">查询</button>
            </div>
            <div class="hb-muted hb-tabular">
              共 {{ logTotal }} 条 · 成功 {{ logOkCount }} · 平均耗时 {{ logAvgCostMs }}ms
            </div>
          </div>
        </div>
        <div class="st-card hb-table-wrap">
          <table class="hb-table">
            <thead>
              <tr><th>时间 ({{ tzLabel(settings.display_tz_offset_min) }})</th><th>来源/任务</th><th>渠道</th><th>标题</th><th>状态</th><th>耗时</th><th style="text-align: right">操作</th></tr>
            </thead>
            <tbody>
              <tr v-for="l in logs" :key="l.id">
                <td class="hb-muted hb-tabular" style="white-space: nowrap">{{ formatUtcByOffset(l.created_at, settings.display_tz_offset_min) }}</td>
                <td>{{ l.task || (l.task_id ? '#' + l.task_id : '失联告警') }}</td>
                <td>{{ l.channel || '#' + (l.channel_id ?? '-') }}</td>
                <td>{{ l.title }}</td>
                <td style="white-space: nowrap">
                  <span class="hb-tag" :class="l.status === 'ok' ? 'ok' : 'err'">{{ l.status }}</span>
                  <span v-if="l.is_fallback" class="hb-tag fb" style="margin-left: 4px">备</span>
                  <span v-if="l.retries" class="hb-tag gray" style="margin-left: 4px">重试{{ l.retries }}次</span>
                </td>
                <td class="hb-tabular">{{ l.cost_ms }}ms</td>
                <td style="text-align: right">
                  <button class="hb-btn sm" @click="openLog(l)">详情</button>
                </td>
              </tr>
              <tr v-if="!logs.length">
                <td colspan="7" class="hb-muted" style="text-align: center; padding: 30px 0">暂无日志</td>
              </tr>
            </tbody>
          </table>
          <div class="hb-spread" style="padding: 10px 14px; border-top: 1px solid var(--hb-border)">
            <span class="hb-muted hb-tabular">第 {{ logFilter.page }} / {{ totalPages }} 页</span>
            <div class="hb-row">
              <button class="hb-btn sm" :disabled="logFilter.page <= 1" @click="act.gotoLogPage(logFilter.page - 1, totalPages)">上一页</button>
              <button class="hb-btn sm" :disabled="logFilter.page >= totalPages" @click="act.gotoLogPage(logFilter.page + 1, totalPages)">下一页</button>
            </div>
          </div>
        </div>
      </template>

      <!-- 设置 -->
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
    </main>

    <!-- 右侧滑出抽屉 -->
    <div v-if="drawer" class="st-drawer-mask">
      <div class="st-drawer" role="dialog" aria-modal="true">
        <div class="st-drawer-head">
          <h3>{{ drawer.title }}</h3>
          <button class="hb-btn sm ghost" @click="closeDrawer" aria-label="关闭">
            <HbIcon name="close" :size="16" />
          </button>
        </div>
        <div class="st-drawer-body">
          <ChannelForm v-if="drawer.kind === 'channel'" :initial="drawer.payload" :api="api" :notify="notify" @saved="onSaved" @cancel="closeDrawer" />
          <TemplateForm v-else-if="drawer.kind === 'template'" :initial="drawer.payload" :api="api" :notify="notify" @saved="onSaved" @cancel="closeDrawer" />
          <TaskForm
            v-else-if="drawer.kind === 'task'"
            :initial="drawer.payload"
            :templates="templates"
            :channels="channels"
            :api="api"
            :notify="notify"
            @saved="onSaved"
            @cancel="closeDrawer"
            @token-issued="emit('token-issued', $event)"
          />
          <TaskTestPanel v-else-if="drawer.kind === 'task-test'" :task="drawer.payload" :api="api" :notify="notify" @close="closeDrawer" />
          <HeartbeatForm
            v-else-if="drawer.kind === 'heartbeat'"
            :initial="drawer.payload"
            :channels="channels"
            :templates="templates"
            :api="api"
            :notify="notify"
            @saved="onSaved"
            @cancel="closeDrawer"
            @token-issued="emit('token-issued', $event)"
          />
          <LogDetailPanel v-else-if="drawer.kind === 'log-detail'" :detail="drawer.payload" :tz-offset-min="settings.display_tz_offset_min" :api="api" :notify="notify" @replayed="onSaved" @close="closeDrawer" />
        </div>
      </div>
    </div>
  </div>
</template>
