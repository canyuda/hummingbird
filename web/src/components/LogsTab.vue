<script setup>
import { ref, computed } from 'vue'

const props = defineProps({
  logs: { type: Array, required: true },
  tasks: { type: Array, default: () => [] },
  channels: { type: Array, default: () => [] },
  logTotal: { type: Number, default: 0 },
  logFilter: { type: Object, required: true },
  api: { type: Function, required: true },
  notify: { type: Function, required: true },
})
const emit = defineEmits(['refresh'])

const detail = ref(null)
const replaying = ref(false)
const totalPages = computed(() => Math.max(1, Math.ceil((props.logTotal || 0) / 50)))

const applyFilter = () => {
  props.logFilter.page = 1
  emit('refresh')
}
const gotoPage = (p) => {
  if (p < 1 || p > totalPages.value || p === props.logFilter.page) return
  props.logFilter.page = p
  emit('refresh')
}

const openDetail = async (row) => {
  try {
    const r = await props.api('GET', `/api/messages/${row.id}`)
    detail.value = r.message
  } catch (e) { props.notify('加载详情失败：' + e.message) }
}
const replay = async (id) => {
  replaying.value = true
  try {
    const r = await props.api('POST', `/api/messages/${id}/replay`)
    props.notify(r.ok ? `✅ 重发成功（新日志 #${r.log_id}，${r.cost_ms}ms）` : `❌ 重发失败：${r.error}`)
    detail.value = null
    emit('refresh')
  } catch (e) { props.notify('重发失败：' + e.message) }
  replaying.value = false
}
</script>

<template>
  <div class="page-head">
    <h2>推送日志 <span class="muted">共 {{ logTotal }} 条</span></h2>
    <div class="row">
      <select v-model="logFilter.task" @change="applyFilter" style="width:auto;max-width:160px">
        <option value="">全部任务</option>
        <option v-for="t in tasks" :key="t.id" :value="String(t.id)">{{ t.name }}</option>
      </select>
      <select v-model="logFilter.channel" @change="applyFilter" style="width:auto;max-width:160px">
        <option value="">全部渠道</option>
        <option v-for="c in channels" :key="c.id" :value="String(c.id)">{{ c.name }}</option>
      </select>
      <select v-model="logFilter.status" @change="applyFilter" style="width:auto">
        <option value="">全部状态</option><option value="ok">成功</option><option value="failed">失败</option>
      </select>
      <input v-model="logFilter.q" placeholder="搜索标题/摘要/错误" @keyup.enter="applyFilter" style="width:190px" />
      <button class="ghost" @click="applyFilter">查询</button>
    </div>
  </div>
  <div class="card">
    <table>
      <thead><tr><th>时间</th><th>任务</th><th>渠道</th><th>标题</th><th>状态</th><th>耗时</th><th>错误</th><th style="text-align:right">操作</th></tr></thead>
      <tbody>
        <tr v-for="l in logs" :key="l.id">
          <td class="muted" style="white-space:nowrap">{{ l.created_at }}</td>
          <td>{{ l.task }}</td>
          <td>{{ l.channel }}</td>
          <td>{{ l.title }}</td>
          <td>
            <span class="tag" v-if="l.status === 'ok'">ok</span><span class="tag red" v-else>failed</span>
            <span v-if="l.retries" class="tag gray" style="margin-left:4px" :title="'共尝试 ' + (l.retries + 1) + ' 次后终态'">重试{{ l.retries }}次</span>
          </td>
          <td>{{ l.cost_ms }}ms</td>
          <td class="muted" style="max-width:180px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap" :title="l.error">{{ l.error }}</td>
          <td style="text-align:right;white-space:nowrap">
            <button class="ghost" @click="openDetail(l)">详情</button>
          </td>
        </tr>
        <tr v-if="!logs.length"><td colspan="8" class="muted" style="text-align:center;padding:30px 0">暂无日志</td></tr>
      </tbody>
    </table>
    <div class="spread" style="margin-top:14px;padding-top:10px;border-top:1px solid var(--border)">
      <span class="muted">第 {{ logFilter.page }} / {{ totalPages }} 页（共 {{ logTotal }} 条）</span>
      <div class="row">
        <button class="ghost" :disabled="logFilter.page <= 1" @click="gotoPage(logFilter.page - 1)">上一页</button>
        <button class="ghost" :disabled="logFilter.page >= totalPages" @click="gotoPage(logFilter.page + 1)">下一页</button>
      </div>
    </div>
  </div>

  <div v-if="detail" class="overlay" @click.self="detail = null">
    <div class="modal wide">
      <div class="modal-head">
        <h3>日志详情 · #{{ detail.id }}</h3>
        <button class="modal-x" @click="detail = null">✕</button>
      </div>
      <div class="modal-body">
        <div class="form-grid" style="margin-bottom:12px">
          <div class="muted">任务：<b>{{ detail.task || '#' + (detail.task_id ?? '-') }}</b></div>
          <div class="muted">渠道：<b>{{ detail.channel || '#' + (detail.channel_id ?? '-') }}</b></div>
          <div class="muted">状态：<b>{{ detail.status }}</b>（重试 {{ detail.retries }} 次，耗时 {{ detail.cost_ms }}ms）</div>
          <div class="muted">时间：{{ detail.created_at }}</div>
        </div>
        <div style="margin-bottom:10px">
          <span class="muted">标题</span>
          <div style="margin-top:4px;font-weight:600">{{ detail.title }}</div>
        </div>
        <div style="margin-bottom:10px">
          <span class="muted">完整正文（升级前旧日志自动回退摘要）</span>
          <pre style="margin:6px 0 0;white-space:pre-wrap;word-break:break-word;background:var(--bg);padding:12px;border-radius:8px;max-height:280px;overflow:auto">{{ detail.content }}</pre>
        </div>
        <div v-if="detail.error">
          <span class="muted">错误信息</span>
          <pre style="margin:6px 0 0;white-space:pre-wrap;word-break:break-word;background:#fef2f2;color:var(--danger);padding:10px;border-radius:8px">{{ detail.error }}</pre>
        </div>
      </div>
      <div class="modal-foot">
        <button class="ghost" @click="detail = null">关闭</button>
        <button :disabled="replaying || !detail.channel_id" @click="replay(detail.id)">{{ replaying ? '重发中…' : '一键重发' }}</button>
      </div>
    </div>
  </div>
</template>
