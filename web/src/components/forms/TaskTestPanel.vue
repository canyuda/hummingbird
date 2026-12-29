<!-- 任务测试面板：直调 POST /api/tasks/:id/test（绕过维护/静默/去重且不写 push_logs，展示 [主]/[备] 与渲染标题） -->
<script setup>
import { ref, watch } from 'vue'
import HbIcon from '../HbIcon.vue'

const props = defineProps({
  task: { type: Object, required: true },
  api: { type: Function, required: true },
  notify: { type: Function, required: true },
})
const emit = defineEmits(['close'])

const templateId = ref('')
const varsJson = ref('{\n  "host": "pi-test",\n  "status": "ok"\n}')
const running = ref(false)
const results = ref([])

watch(
  () => props.task,
  (t) => {
    templateId.value = t?.bindings?.[0]?.template_id ?? ''
    results.value = []
  },
  { immediate: true },
)

const run = async () => {
  let variables = {}
  try {
    variables = JSON.parse(varsJson.value || '{}')
  } catch (e) {
    props.notify('变量 JSON 解析失败：' + e.message)
    return
  }
  running.value = true
  try {
    const body = { variables }
    if (templateId.value !== '') body.template_id = Number(templateId.value)
    const r = await props.api('POST', `/api/tasks/${props.task.id}/test`, body)
    results.value = r.results || []
    props.notify(`测试完成，共 ${results.value.length} 条回执（不写入 push_logs）`)
  } catch (e) {
    props.notify('测试失败：' + e.message)
  } finally {
    running.value = false
  }
}
</script>

<template>
  <div class="hb-form">
    <p class="hb-muted" style="margin: 0">
      任务测试绕过全局维护、静默时段与去重冷却拦截且<strong>不写入推送日志</strong>；当某绑定下主渠道全部失败时，将按序单次测试备用渠道（任一成功即停）。
    </p>
    <div class="hb-form-grid">
      <label class="hb-field full">
        <span>测试模板（留空表示全部绑定）</span>
        <select v-model="templateId" class="hb-select">
          <option value="">全部已绑定模板</option>
          <option v-for="b in task.bindings" :key="b.template_id" :value="b.template_id">
            {{ b.template_name }}（主 {{ b.channel_ids?.length || 0 }} / 备 {{ b.fallback_channel_ids?.length || 0 }}）
          </option>
        </select>
      </label>
      <label class="hb-field full">
        <span>测试变量 JSON</span>
        <textarea v-model="varsJson" class="hb-textarea" rows="4" />
      </label>
    </div>

    <div v-if="results.length" class="hb-subbox">
      <strong>测试回执</strong>
      <div v-for="(r, i) in results" :key="i" class="hb-spread" style="padding: 6px 0; border-bottom: 1px solid var(--hb-border)">
        <div class="hb-row">
          <span class="hb-tag" :class="r.fallback ? 'fb' : 'gray'">{{ r.fallback ? '备' : '主' }}</span>
          <span class="hb-tag" :class="r.status === 'ok' ? 'ok' : 'err'">{{ r.status }}</span>
          <strong>{{ r.channel }}</strong>
          <span class="hb-muted">{{ r.template }} · {{ r.title }}</span>
        </div>
        <div class="hb-muted hb-tabular">
          <span v-if="r.via_proxy">经代理 · </span>
          <span v-if="r.cost_ms != null">{{ r.cost_ms }}ms</span>
          <span v-if="r.error" class="hb-err"> · {{ r.error }}</span>
        </div>
      </div>
    </div>

    <div class="hb-row" style="justify-content: flex-end">
      <button type="button" class="hb-btn" @click="emit('close')">关闭</button>
      <button type="button" class="hb-btn primary" :disabled="running" @click="run">
        <HbIcon name="play" :size="13" /> {{ running ? '发送中…' : '立即测试' }}
      </button>
    </div>
  </div>
</template>
