<!-- 主题 B · HardwareShell（Dieter Rams 暖矿石铭牌 + 12 格 RSS 电平条 + 三档维护拨杆 + 原位手风琴展开） -->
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
  fmtBytes,
  fmtUptime,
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

const expanded = ref(null) // { kind, id }
const logDetails = ref({})

const isOpen = (kind, id) => expanded.value?.kind === kind && expanded.value?.id === id
const toggleOpen = (kind, id) => {
  expanded.value = isOpen(kind, id) ? null : { kind, id }
}
const closeOpen = () => { expanded.value = null }
const onSaved = () => {
  closeOpen()
  emit('refresh')
}

const toggleLogDetail = async (row) => {
  if (isOpen('log', row.id)) {
    closeOpen()
    return
  }
  const d = await act.fetchLogDetail(row)
  if (d) {
    logDetails.value = { ...logDetails.value, [row.id]: d }
    expanded.value = { kind: 'log', id: row.id }
  }
}

const totalPages = computed(() => Math.max(1, Math.ceil((props.logTotal || 0) / 50)))
const downCount = computed(() => Number(props.overview?.heartbeats_down || 0))
const runtimeChip = computed(() => runtimeChipText(props.overview))
const rssRatio = computed(() => {
  const rt = props.overview?.runtime
  if (!rt || rt.rss_bytes == null) return 0
  return Math.min(1, Number(rt.rss_bytes) / Number(rt.rss_budget_bytes || 16777216))
})
const activeBars = computed(() => Math.max(props.overview?.runtime?.rss_bytes != null ? 1 : 0, Math.round(rssRatio.value * 12)))
const activeLever = computed(() => (props.maintState.active ? props.maintState.mode : 'off'))
</script>

<template>
  <div>
    <header class="hw-plate">
      <div class="hw-wrap">
        <div class="hw-plate-top">
          <div class="hw-id">
            <div class="hw-emblem"><HbIcon name="bird" :size="20" /></div>
            <div>
              <div class="hw-title">{{ settings.site_title || '蜂鸟 Hummingbird' }}</div>
              <div class="hw-sub">
                v{{ overview?.runtime?.version || '0.5.0' }} · DB v{{ overview?.runtime?.schema_version ?? 4 }} ·
                SQLite {{ fmtBytes(overview?.runtime?.db_bytes) }} · 运行 {{ fmtUptime(overview?.runtime?.uptime_secs) }}
              </div>
            </div>
          </div>

          <div class="hw-gauges">
            <div class="hw-gauge" data-testid="runtime-chip">
              <div class="hw-gauge-top">
                <span>MEM</span>
                <strong>{{ runtimeChip }}</strong>
              </div>
              <div class="hw-meter">
                <i
                  v-for="i in 12"
                  :key="i"
                  :class="{ on: i <= activeBars && activeBars <= 9, warn: i <= activeBars && activeBars > 9 }"
                />
              </div>
            </div>

            <div class="hb-row" style="gap: 8px">
              <span class="hb-muted" style="font-size: 11.5px; font-weight: 600">维护拨杆</span>
              <div class="hw-lever" role="group" aria-label="全局维护模式">
                <button type="button" :class="{ active: activeLever === 'off' }" @click="act.setQuickMaintenance('off')">OFF</button>
                <button type="button" class="defer" :class="{ active: activeLever === 'defer' }" @click="act.setQuickMaintenance('defer')">DEFER</button>
                <button type="button" class="drop" :class="{ active: activeLever === 'drop' }" @click="act.setQuickMaintenance('drop')">DROP</button>
              </div>
              <button type="button" class="hb-btn sm" @click="emit('logout')" aria-label="退出登录">
                <HbIcon name="logOut" :size="14" />
              </button>
            </div>
          </div>
        </div>

        <nav class="hw-tabs" aria-label="模块导航">
          <button
            v-for="item in NAV_ITEMS"
            :key="item.id"
            type="button"
            class="hw-tab"
            :class="{ active: tab === item.id }"
            :data-nav="item.id"
            @click="closeOpen(); emit('switch-tab', item.id)"
          >
            <HbIcon :name="item.icon" :size="14" />
            <span>{{ item.label }}</span>
            <span v-if="item.id === 'heartbeats' && downCount > 0" class="hw-led err" />
          </button>
        </nav>
      </div>
    </header>

    <main class="hw-main">
      <div class="hw-wrap">
        <div v-if="maintState.active" class="hb-maint-banner" role="alert">
          <span class="hb-maint-text">
            <HbIcon name="alert" :size="15" />
            电传台处于全局维护态（<strong>{{ maintState.mode }}</strong>），快捷开启持续生效直至拨回 OFF。
          </span>
          <button class="hb-btn sm" @click="act.setQuickMaintenance('off')">拨回 OFF</button>
        </div>

        <div class="hb-spread" style="margin-bottom: 12px">
          <h2 style="margin: 0; font-size: 18px">{{ NAV_ITEMS.find((n) => n.id === tab)?.label }}</h2>
          <div class="hb-row">
            <button v-if="tab === 'channels'" class="hb-btn primary sm" @click="toggleOpen('channel', 'new')">
              <HbIcon name="plus" :size="13" /> 新增渠道
            </button>
            <button v-if="tab === 'templates'" class="hb-btn primary sm" @click="toggleOpen('template', 'new')">
              <HbIcon name="plus" :size="13" /> 新增模板
            </button>
            <button v-if="tab === 'tasks'" class="hb-btn primary sm" @click="toggleOpen('task', 'new')">
              <HbIcon name="plus" :size="13" /> 新增任务
            </button>
            <button v-if="tab === 'heartbeats'" class="hb-btn primary sm" @click="toggleOpen('heartbeat', 'new')">
              <HbIcon name="plus" :size="13" /> 新增心跳
            </button>
            <template v-if="tab === 'queue'">
              <span v-if="queuePaused" class="hb-tag warn">冻结中</span>
              <button class="hb-btn sm" @click="emit('refresh-queue')">刷新</button>
              <button class="hb-btn primary sm" :disabled="queuePaused" @click="act.drainQueue">立即触发投递</button>
            </template>
          </div>
        </div>

        <!-- 概览 -->
        <template v-if="tab === 'overview'">
          <div class="hw-regs">
            <div class="hw-reg"><span>今日推送</span><b>{{ overview.today_total ?? 0 }}</b></div>
            <div class="hw-reg"><span>今日成功</span><b class="hb-ok">{{ overview.today_ok ?? 0 }}</b></div>
            <div class="hw-reg"><span>今日失败</span><b class="hb-err">{{ overview.today_failed ?? 0 }}</b></div>
            <div class="hw-reg"><span>渠道</span><b>{{ overview.channels ?? 0 }}</b></div>
            <div class="hw-reg"><span>模板</span><b>{{ overview.templates ?? 0 }}</b></div>
            <div class="hw-reg"><span>任务</span><b>{{ overview.tasks ?? 0 }}</b></div>
            <div class="hw-reg"><span>失联告警</span><b :class="downCount > 0 ? 'hb-err' : 'hb-ok'">{{ downCount }}/{{ overview.heartbeats_total ?? 0 }}</b></div>
            <div class="hw-reg"><span>待处理队列</span><b>{{ overview.pending_retries ?? 0 }}</b></div>
          </div>
          <OverviewCharts :overview="overview" :accent="settings.theme_color || '#1b6246'" />
          <div class="hw-panel" style="margin-top: 14px">
            <div class="hb-spread">
              <div class="hb-muted hb-tabular">二进制 {{ fmtBytes(overview?.runtime?.binary_bytes) }} · 累计日志 {{ overview.logs_total ?? 0 }}</div>
              <button class="hb-btn sm" @click="act.copyDemoCurl">复制 curl /api/push 示例</button>
            </div>
          </div>
        </template>

        <!-- 渠道（原位手风琴展开） -->
        <template v-else-if="tab === 'channels'">
          <div v-if="isOpen('channel', 'new')" class="hw-panel">
            <h3 style="margin: 0 0 10px; font-size: 14px">新建渠道槽位</h3>
            <ChannelForm :api="api" :notify="notify" @saved="onSaved" @cancel="closeOpen" />
          </div>
          <div v-for="c in channels" :key="c.id" class="hw-panel">
            <div class="hb-spread">
              <div class="hb-row">
                <span class="hw-led" :class="c.enabled ? 'ok' : ''" />
                <strong>{{ c.name }}</strong>
                <span class="hb-tag gray">{{ channelTypeLabel(c.type) }}</span>
                <span class="hb-muted hb-tabular">7日 {{ channelSummary(c).ok }}成功 / {{ channelSummary(c).fail }}失败</span>
                <span class="hb-muted hb-tabular">最近成功：{{ channelSummary(c).lastOk }}</span>
              </div>
              <div class="hb-row">
                <button class="hb-btn sm" @click="act.testChannel(c)">测试</button>
                <button class="hb-btn sm" @click="toggleOpen('channel', c.id)">{{ isOpen('channel', c.id) ? '收起' : '展开编辑' }}</button>
                <button class="hb-btn sm danger" @click="act.deleteChannel(c)">删除</button>
              </div>
            </div>
            <div v-if="isOpen('channel', c.id)" class="hw-accordion-body">
              <ChannelForm :initial="c" :api="api" :notify="notify" @saved="onSaved" @cancel="closeOpen" />
            </div>
          </div>
          <div v-if="!channels.length && !isOpen('channel', 'new')" class="hw-panel hb-muted" style="text-align: center; padding: 26px">暂无渠道</div>
        </template>

        <!-- 模板 -->
        <template v-else-if="tab === 'templates'">
          <div v-if="isOpen('template', 'new')" class="hw-panel">
            <h3 style="margin: 0 0 10px; font-size: 14px">新建模板</h3>
            <TemplateForm :api="api" :notify="notify" @saved="onSaved" @cancel="closeOpen" />
          </div>
          <div v-for="t in templates" :key="t.id" class="hw-panel">
            <div class="hb-spread">
              <div class="hb-row">
                <strong>{{ t.name }}</strong>
                <span class="hb-tag gray">{{ t.format || 'text' }}</span>
                <code class="hb-muted">{{ t.title_tpl }}</code>
              </div>
              <div class="hb-row">
                <button class="hb-btn sm" @click="toggleOpen('template', t.id)">{{ isOpen('template', t.id) ? '收起' : '展开编辑' }}</button>
                <button class="hb-btn sm danger" @click="act.deleteTemplate(t)">删除</button>
              </div>
            </div>
            <div v-if="isOpen('template', t.id)" class="hw-accordion-body">
              <TemplateForm :initial="t" :api="api" :notify="notify" @saved="onSaved" @cancel="closeOpen" />
            </div>
          </div>
          <div v-if="!templates.length && !isOpen('template', 'new')" class="hw-panel hb-muted" style="text-align: center; padding: 26px">暂无模板</div>
        </template>

        <!-- 任务 -->
        <template v-else-if="tab === 'tasks'">
          <div v-if="isOpen('task', 'new')" class="hw-panel">
            <h3 style="margin: 0 0 10px; font-size: 14px">新建任务</h3>
            <TaskForm :templates="templates" :channels="channels" :api="api" :notify="notify" @saved="onSaved" @cancel="closeOpen" @token-issued="emit('token-issued', $event)" />
          </div>
          <div v-for="t in tasks" :key="t.id" class="hw-panel">
            <div class="hb-spread">
              <div class="hb-row">
                <span class="hw-led" :class="t.enabled ? 'ok' : ''" />
                <strong>{{ t.name }}</strong>
                <code>{{ t.token_prefix }}…</code>
                <span class="hb-muted hb-tabular">7日 {{ taskSummary(t).ok }}/{{ taskSummary(t).total }}</span>
                <span class="hb-muted">{{ buildContractSummary(t) }}</span>
              </div>
              <div class="hb-row">
                <button class="hb-btn sm" @click="toggleOpen('task-test', t.id)">{{ isOpen('task-test', t.id) ? '收起测试' : '测试' }}</button>
                <button class="hb-btn sm" @click="act.regenTaskToken(t)">重置令牌</button>
                <button class="hb-btn sm" @click="toggleOpen('task', t.id)">{{ isOpen('task', t.id) ? '收起' : '展开编辑' }}</button>
                <button class="hb-btn sm danger" @click="act.deleteTask(t)">删除</button>
              </div>
            </div>
            <div v-if="isOpen('task', t.id)" class="hw-accordion-body">
              <TaskForm :initial="t" :templates="templates" :channels="channels" :api="api" :notify="notify" @saved="onSaved" @cancel="closeOpen" @token-issued="emit('token-issued', $event)" />
            </div>
            <div v-if="isOpen('task-test', t.id)" class="hw-accordion-body">
              <TaskTestPanel :task="t" :api="api" :notify="notify" @close="closeOpen" />
            </div>
          </div>
          <div v-if="!tasks.length && !isOpen('task', 'new')" class="hw-panel hb-muted" style="text-align: center; padding: 26px">暂无任务</div>
        </template>

        <!-- 失联告警 -->
        <template v-else-if="tab === 'heartbeats'">
          <div v-if="isOpen('heartbeat', 'new')" class="hw-panel">
            <HeartbeatForm :channels="channels" :templates="templates" :api="api" :notify="notify" @saved="onSaved" @cancel="closeOpen" @token-issued="emit('token-issued', $event)" />
          </div>
          <div v-for="h in heartbeats" :key="h.id" class="hw-panel">
            <div class="hb-spread">
              <div class="hb-row">
                <span class="hw-led" :class="h.status === 'up' ? 'ok' : h.status === 'down' ? 'err' : 'warn'" />
                <strong>{{ h.name }}</strong>
                <span class="hb-tag" :class="h.status === 'up' ? 'ok' : h.status === 'down' ? 'err' : 'gray'">{{ h.status }}</span>
                <span v-if="h.status === 'down' && h.overdue_secs != null" class="hb-err hb-tabular">超时 {{ fmtDuration(h.overdue_secs) }}</span>
                <span class="hb-muted">{{ formatHeartbeatRoute(h, channels) }} · {{ h.template_name || '内置通知' }} · {{ h.interval_secs }}s+{{ h.grace_secs }}s · {{ h.last_ping_at ? formatUtcByOffset(h.last_ping_at, settings.display_tz_offset_min) : '从未上报' }}</span>
              </div>
              <div class="hb-row">
                <button class="hb-btn sm" @click="act.testHeartbeat(h)">测试</button>
                <button class="hb-btn sm" @click="act.regenHeartbeatToken(h)">重置令牌</button>
                <button class="hb-btn sm" @click="toggleOpen('heartbeat', h.id)">{{ isOpen('heartbeat', h.id) ? '收起' : '编辑' }}</button>
                <button class="hb-btn sm danger" @click="act.deleteHeartbeat(h)">删除</button>
              </div>
            </div>
            <div v-if="isOpen('heartbeat', h.id)" class="hw-accordion-body">
              <HeartbeatForm :initial="h" :channels="channels" :templates="templates" :api="api" :notify="notify" @saved="onSaved" @cancel="closeOpen" @token-issued="emit('token-issued', $event)" />
            </div>
          </div>
          <div v-if="!heartbeats.length && !isOpen('heartbeat', 'new')" class="hw-panel hb-muted" style="text-align: center; padding: 26px">暂无失联告警</div>
        </template>

        <!-- 队列 -->
        <template v-else-if="tab === 'queue'">
          <div v-for="q in queue" :key="q.id" class="hw-panel">
            <div class="hb-spread">
              <div class="hb-row">
                <span class="hb-tabular"><strong>#{{ q.id }}</strong></span>
                <span class="hb-tag" :class="q.kind === 'deferred' ? 'warn' : 'gray'">{{ q.kind }}</span>
                <span v-if="q.is_fallback" class="hb-tag fb">备</span>
                <span>{{ q.title }}</span>
                <span class="hb-muted hb-tabular">{{ q.task_name || (q.task_id ? '#' + q.task_id : '失联告警') }} · 尝试 {{ q.attempts }}/{{ q.max_retries }} · {{ formatUtcByOffset(q.next_retry_at, settings.display_tz_offset_min) }} {{ tzLabel(settings.display_tz_offset_min) }}</span>
              </div>
              <button class="hb-btn sm danger" @click="act.cancelQueueItem(q)">取消</button>
            </div>
            <pre class="hb-pre" style="margin-top: 8px; max-height: 120px">{{ q.body }}</pre>
          </div>
          <div v-if="!queue.length" class="hw-panel hb-muted" style="text-align: center; padding: 26px">队列为空</div>
        </template>

        <!-- 推送日志 -->
        <template v-else-if="tab === 'logs'">
          <div class="hw-panel">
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
                <button class="hb-btn sm" @click="act.applyLogFilter">查询</button>
              </div>
              <span class="hb-muted hb-tabular">共 {{ logTotal }} · 成功 {{ logOkCount }} · 均耗 {{ logAvgCostMs }}ms</span>
            </div>
          </div>
          <div v-for="l in logs" :key="l.id" class="hw-panel">
            <div class="hb-spread">
              <div class="hb-row">
                <span class="hw-led" :class="l.status === 'ok' ? 'ok' : 'err'" />
                <strong>{{ l.title || '（无标题）' }}</strong>
                <span v-if="l.is_fallback" class="hb-tag fb">备</span>
                <span class="hb-muted">{{ l.task || (l.task_id ? '#' + l.task_id : '失联告警') }} → {{ l.channel }} · {{ l.cost_ms }}ms · {{ formatUtcByOffset(l.created_at, settings.display_tz_offset_min) }}</span>
              </div>
              <button class="hb-btn sm" @click="toggleLogDetail(l)">{{ isOpen('log', l.id) ? '收起' : '详情/重发' }}</button>
            </div>
            <div v-if="isOpen('log', l.id) && logDetails[l.id]" class="hw-accordion-body">
              <LogDetailPanel :detail="logDetails[l.id]" :tz-offset-min="settings.display_tz_offset_min" :api="api" :notify="notify" @replayed="onSaved" @close="closeOpen" />
            </div>
          </div>
          <div v-if="!logs.length" class="hw-panel hb-muted" style="text-align: center; padding: 26px">暂无日志</div>
          <div class="hb-spread">
            <span class="hb-muted hb-tabular">第 {{ logFilter.page }} / {{ totalPages }} 页</span>
            <div class="hb-row">
              <button class="hb-btn sm" :disabled="logFilter.page <= 1" @click="act.gotoLogPage(logFilter.page - 1, totalPages)">上一页</button>
              <button class="hb-btn sm" :disabled="logFilter.page >= totalPages" @click="act.gotoLogPage(logFilter.page + 1, totalPages)">下一页</button>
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
      </div>
    </main>
  </div>
</template>
