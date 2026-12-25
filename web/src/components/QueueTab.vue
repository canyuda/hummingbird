<script setup>
const props = defineProps({
  queue: { type: Array, required: true },
  api: { type: Function, required: true },
  notify: { type: Function, required: true },
  askConfirm: { type: Function, required: true },
})
const emit = defineEmits(['refresh'])

const triggerDrain = async () => {
  try {
    await props.api('POST', '/api/queue/drain')
    props.notify('已唤醒定时线程执行队列处理')
    setTimeout(() => emit('refresh'), 400)
  } catch (e) { props.notify('触发失败：' + e.message) }
}
const cancelItem = (item) => props.askConfirm(
  '取消队列条目',
  `确定取消「${item.title}」（#${item.id}）？取消后将不再投递。`,
  async () => {
    try {
      await props.api('DELETE', `/api/queue/${item.id}`)
      props.notify('已取消')
      emit('refresh')
    } catch (e) { props.notify('取消失败：' + e.message) }
  },
)
</script>

<template>
  <div class="page-head">
    <h2>待处理队列 <span class="muted">共 {{ queue.length }} 条</span></h2>
    <div class="row">
      <button class="ghost" @click="emit('refresh')">刷新</button>
      <button @click="triggerDrain">立即触发 Drain</button>
    </div>
  </div>
  <div class="card">
    <table>
      <thead><tr><th>ID</th><th>类型</th><th>任务</th><th>渠道</th><th>标题</th><th>尝试次数</th><th>下次触发（UTC）</th><th>最近原因</th><th style="text-align:right">操作</th></tr></thead>
      <tbody>
        <tr v-for="q in queue" :key="q.id">
          <td class="muted">#{{ q.id }}</td>
          <td>
            <span class="tag gray" v-if="q.kind === 'deferred'">deferred</span>
            <span class="tag" v-else>retry</span>
          </td>
          <td>{{ q.task_name || '#' + q.task_id }}</td>
          <td>{{ q.channel_name || '#' + q.channel_id }}</td>
          <td>{{ q.title }}</td>
          <td class="muted">{{ q.attempts }} / {{ q.max_retries }}</td>
          <td class="muted" style="white-space:nowrap">{{ q.next_retry_at }}</td>
          <td class="muted" style="max-width:180px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap" :title="q.last_error">{{ q.last_error }}</td>
          <td style="text-align:right">
            <button class="danger" @click="cancelItem(q)">取消</button>
          </td>
        </tr>
        <tr v-if="!queue.length"><td colspan="9" class="muted" style="text-align:center;padding:30px 0">当前没有待重试或延迟投递条目</td></tr>
      </tbody>
    </table>
  </div>
</template>
