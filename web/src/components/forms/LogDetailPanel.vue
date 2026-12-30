<!-- 日志详情与一键重发面板（展示 is_fallback 降级徽标、完整正文与错误信息） -->
<script setup>
import { ref } from 'vue'
import HbIcon from '../HbIcon.vue'
import { formatUtcByOffset, tzLabel } from '../../shared/constants'

const props = defineProps({
  detail: { type: Object, required: true },
  tzOffsetMin: { type: [Number, String], default: 480 },
  api: { type: Function, required: true },
  notify: { type: Function, required: true },
})
const emit = defineEmits(['replayed', 'close'])

const replaying = ref(false)

const replay = async () => {
  replaying.value = true
  try {
    const r = await props.api('POST', `/api/messages/${props.detail.id}/replay`)
    props.notify(
      r.ok ? `重发成功（新日志 #${r.log_id}，${r.cost_ms}ms）` : `重发失败：${r.error}`,
    )
    emit('replayed')
  } catch (e) {
    props.notify('重发失败：' + e.message)
  } finally {
    replaying.value = false
  }
}
</script>

<template>
  <div class="hb-form">
    <div class="hb-row">
      <span class="hb-tag" :class="detail.status === 'ok' ? 'ok' : 'err'">{{ detail.status }}</span>
      <span v-if="detail.is_fallback" class="hb-tag fb">备 · 降级投递</span>
      <span v-if="detail.via_proxy" class="hb-tag gray">经代理</span>
      <span v-if="detail.retries" class="hb-tag gray">重试 {{ detail.retries }} 次</span>
      <span class="hb-muted hb-tabular">批次 #{{ detail.batch_id ?? '—' }} · {{ detail.cost_ms }}ms</span>
    </div>

    <div class="hb-form-grid">
      <div class="hb-muted">来源/任务：<strong>{{ detail.task || (detail.task_id ? '#' + detail.task_id : '失联告警') }}</strong></div>
      <div class="hb-muted">渠道：<strong>{{ detail.channel || '#' + (detail.channel_id ?? '-') }}</strong></div>
      <div class="hb-muted">时间 ({{ tzLabel(tzOffsetMin) }})：<strong>{{ formatUtcByOffset(detail.created_at, tzOffsetMin) }}</strong></div>
      <div class="hb-muted">记录 ID：<strong>#{{ detail.id }}</strong></div>
    </div>

    <div>
      <div class="hb-muted" style="margin-bottom: 4px">标题</div>
      <div style="font-weight: 600">{{ detail.title || '（无标题）' }}</div>
    </div>

    <div>
      <div class="hb-muted" style="margin-bottom: 4px">完整正文（升级前旧日志自动回退摘要）</div>
      <pre class="hb-pre">{{ detail.content }}</pre>
    </div>

    <div v-if="detail.error">
      <div class="hb-muted" style="margin-bottom: 4px">错误信息</div>
      <pre class="hb-pre hb-err">{{ detail.error }}</pre>
    </div>

    <div class="hb-row" style="justify-content: flex-end">
      <button v-if="emit" type="button" class="hb-btn" @click="emit('close')">关闭</button>
      <button type="button" class="hb-btn primary" :disabled="replaying || !detail.channel_id" @click="replay">
        <HbIcon name="refresh" :size="13" /> {{ replaying ? '重发中…' : '一键重发' }}
      </button>
    </div>
  </div>
</template>
