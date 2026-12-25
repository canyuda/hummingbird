<script setup>
import { ref } from 'vue'

const props = defineProps({
  settings: { type: Object, required: true },
  api: { type: Function, required: true },
  notify: { type: Function, required: true },
})
const emit = defineEmits(['saved'])

const backingUp = ref(false)

const save = async () => {
  try {
    await props.api('PUT', '/api/settings', {
      site_title: props.settings.site_title,
      site_slogan: props.settings.site_slogan,
      site_icon: props.settings.site_icon,
      theme_color: props.settings.theme_color,
      log_retention_days: String(props.settings.log_retention_days ?? ''),
    })
    props.notify('设置已保存')
    emit('saved')
  } catch (e) { props.notify('保存失败：' + e.message) }
}

const downloadBackup = async () => {
  backingUp.value = true
  try {
    const r = await fetch('/api/settings/backup', { method: 'GET' })
    if (!r.ok) {
      const err = await r.json().catch(() => ({}))
      throw new Error(err.error || `HTTP ${r.status}`)
    }
    const blob = await r.blob()
    const disp = r.headers.get('Content-Disposition') || ''
    const match = disp.match(/filename="([^"]+)"/)
    const filename = match ? match[1] : 'hummingbird-backup.db'
    const url = URL.createObjectURL(blob)
    const a = document.createElement('a')
    a.href = url
    a.download = filename
    document.body.appendChild(a)
    a.click()
    a.remove()
    URL.revokeObjectURL(url)
    props.notify('备份下载完成：' + filename)
  } catch (e) { props.notify('备份失败：' + e.message) }
  backingUp.value = false
}
</script>

<template>
  <div class="page-head"><h2>站点与系统设置</h2></div>
  <div class="card" style="max-width:580px">
    <div class="form-grid">
      <label class="field">站点标题 <input v-model="settings.site_title" /></label>
      <label class="field">标语 <input v-model="settings.site_slogan" /></label>
      <label class="field">主题色
        <div class="row">
          <input type="color" :value="settings.theme_color || '#10b981'"
                 @input="settings.theme_color = $event.target.value" style="width:46px;padding:2px" />
          <input v-model="settings.theme_color" placeholder="#10b981" style="flex:1" />
        </div>
      </label>
      <label class="field">日志保留天数（1–3650）
        <input v-model="settings.log_retention_days" type="number" min="1" max="3650" />
      </label>
    </div>
    <button style="margin-top:16px" @click="save">保存设置</button>
  </div>

  <div class="card" style="max-width:580px;margin-top:16px">
    <h3 style="font-size:14.5px;margin-bottom:8px">在线热备份</h3>
    <p class="muted" style="margin:0 0 14px">
      通过 SQLite <code>VACUUM INTO</code> 在不停机状态下导出一致性数据库快照（自动清理服务端临时文件）。
    </p>
    <button class="ghost" :disabled="backingUp" @click="downloadBackup">
      {{ backingUp ? '正在生成快照…' : '⬇ 下载 SQLite 热备份 (.db)' }}
    </button>
  </div>
</template>
