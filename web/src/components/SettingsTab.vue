<script setup>
import { ref, onMounted } from 'vue'

const props = defineProps({
  settings: { type: Object, required: true },
  api: { type: Function, required: true },
  notify: { type: Function, required: true },
})
const emit = defineEmits(['saved', 'imported'])

const backingUp = ref(false)
const sessions = ref([])
const includeSecrets = ref(false)
const importText = ref('')
const importing = ref(false)
const importResult = ref(null)

const fmtUtc = (ms) => new Date(ms).toISOString().slice(0, 19).replace('T', ' ')
const setMaintPreset = (mins) => {
  props.settings.maintenance_until = mins ? fmtUtc(Date.now() + mins * 60_000) : ''
}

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

const saveMaintenance = async () => {
  try {
    await props.api('PUT', '/api/settings', {
      maintenance_mode: props.settings.maintenance_mode || 'off',
      maintenance_until: (props.settings.maintenance_until || '').trim(),
    })
    props.notify(props.settings.maintenance_mode === 'off' ? '维护模式已关闭' : '维护模式已更新')
    emit('saved')
  } catch (e) { props.notify('维护设置失败：' + e.message) }
}

const loadSessions = async () => {
  try {
    const r = await props.api('GET', '/api/auth/sessions')
    sessions.value = r.sessions || []
  } catch (e) { props.notify('加载会话失败：' + e.message) }
}
const revokeSession = async (id) => {
  try {
    await props.api('DELETE', `/api/auth/sessions/${id}`)
    props.notify('会话已踢出')
    await loadSessions()
  } catch (e) { props.notify('踢出失败：' + e.message) }
}
const revokeOthers = async () => {
  try {
    const r = await props.api('DELETE', '/api/auth/sessions/others')
    props.notify(`已踢出其他 ${r.revoked ?? 0} 个会话`)
    await loadSessions()
  } catch (e) { props.notify('操作失败：' + e.message) }
}

const exportJson = async () => {
  try {
    const q = includeSecrets.value ? '?include_secrets=1' : ''
    const data = await props.api('GET', '/api/settings/export' + q)
    const blob = new Blob([JSON.stringify(data, null, 2)], { type: 'application/json' })
    const url = URL.createObjectURL(blob)
    const a = document.createElement('a')
    a.href = url
    a.download = `hummingbird-config-${includeSecrets.value ? 'full' : 'masked'}.json`
    document.body.appendChild(a)
    a.click()
    a.remove()
    URL.revokeObjectURL(url)
    props.notify(includeSecrets.value ? '已导出含明文凭据的配置 JSON' : '已导出脱敏配置 JSON')
  } catch (e) { props.notify('导出失败：' + e.message) }
}

const onImportFile = async (e) => {
  const f = e.target.files?.[0]
  if (!f) return
  importText.value = await f.text()
  e.target.value = ''
}

const runImport = async () => {
  let payload
  try {
    payload = JSON.parse(importText.value || '{}')
  } catch (e) {
    props.notify('JSON 解析失败：' + e.message)
    return
  }
  payload.mode = 'skip'
  importing.value = true
  try {
    const r = await props.api('POST', '/api/settings/import', payload)
    importResult.value = r
    props.notify('配置导入完成')
    emit('imported')
  } catch (e) { props.notify('导入失败（已整批回滚）：' + e.message) }
  importing.value = false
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

onMounted(loadSessions)
</script>

<template>
  <div class="page-head"><h2>站点与系统设置</h2></div>
  <div class="card" style="max-width:720px">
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

  <div class="card" style="max-width:720px;margin-top:16px">
    <h3 style="font-size:14.5px;margin-bottom:8px">全局维护模式</h3>
    <p class="muted" style="margin:0 0 12px">
      维护期内所有推送按策略丢弃（<code>drop</code>，不消耗去重冷却）或延后入队（<code>defer</code>）；切回关闭时立即唤醒定时线程重投。
    </p>
    <div class="form-grid">
      <label class="field">模式
        <select v-model="settings.maintenance_mode">
          <option value="off">关闭（off）</option>
          <option value="drop">丢弃（drop）</option>
          <option value="defer">延后投递（defer）</option>
        </select>
      </label>
      <label class="field">自动结束时间（UTC，留空手动关闭）
        <input v-model="settings.maintenance_until" placeholder="YYYY-MM-DD HH:MM:SS" />
      </label>
    </div>
    <div class="row" style="margin-top:12px">
      <button class="ghost" @click="setMaintPreset(30)">+30 分钟</button>
      <button class="ghost" @click="setMaintPreset(60)">+1 小时</button>
      <button class="ghost" @click="setMaintPreset(0)">清空时间</button>
      <button style="margin-left:auto" @click="saveMaintenance">应用维护设置</button>
    </div>
  </div>

  <div class="card" style="max-width:720px;margin-top:16px">
    <div class="spread" style="margin-bottom:10px">
      <h3 style="font-size:14.5px">活跃会话管理</h3>
      <div class="row">
        <button class="ghost" @click="loadSessions">刷新</button>
        <button class="danger" @click="revokeOthers">踢出其他全部</button>
      </div>
    </div>
    <table>
      <thead><tr><th>ID</th><th>IP</th><th>客户端</th><th>过期时间 (UTC)</th><th style="text-align:right">操作</th></tr></thead>
      <tbody>
        <tr v-for="s in sessions" :key="s.id">
          <td>#{{ s.id }} <span v-if="s.is_current" class="tag" style="margin-left:4px">当前</span></td>
          <td><code>{{ s.ip || '—' }}</code></td>
          <td class="muted" style="max-width:220px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap" :title="s.user_agent">{{ s.user_agent || '—' }}</td>
          <td class="muted" style="white-space:nowrap">{{ s.expires_at }}</td>
          <td style="text-align:right">
            <button class="danger" :disabled="s.is_current" @click="revokeSession(s.id)">踢出</button>
          </td>
        </tr>
        <tr v-if="!sessions.length"><td colspan="5" class="muted" style="text-align:center;padding:20px 0">暂无活跃会话</td></tr>
      </tbody>
    </table>
  </div>

  <div class="card" style="max-width:720px;margin-top:16px">
    <h3 style="font-size:14.5px;margin-bottom:8px">配置 JSON 导出 / 导入</h3>
    <p class="muted" style="margin:0 0 12px">
      导出不含用户、会话、日志与令牌哈希；脱敏导出仅适合备份结构/分享，跨机迁移请勾选「包含明文凭据」。导入采用单事务 <code>skip</code> 模式，任一项非法整批 400 回滚。
    </p>
    <div class="row" style="margin-bottom:14px">
      <label class="row" style="gap:6px;cursor:pointer;font-size:13px">
        <input type="checkbox" v-model="includeSecrets" style="width:auto" />
        包含明文凭据（<code>include_secrets=1</code>）
      </label>
      <button class="ghost" style="margin-left:auto" @click="exportJson">⬇ 导出配置 JSON</button>
    </div>
    <label class="field">
      <span class="spread">
        <span>导入 JSON（粘贴内容或选择文件）</span>
        <label class="chip mini" style="cursor:pointer">
          选择 .json 文件
          <input type="file" accept=".json,application/json" style="display:none" @change="onImportFile" />
        </label>
      </span>
      <textarea v-model="importText" rows="5" style="font-family:monospace" placeholder='{"version":1,"channels":[...],"templates":[...],"tasks":[...],"heartbeats":[...]}'></textarea>
    </label>
    <div class="row" style="margin-top:10px">
      <button :disabled="importing || !importText.trim()" @click="runImport">{{ importing ? '导入中…' : '导入配置（skip 模式）' }}</button>
    </div>
  </div>

  <div class="card" style="max-width:720px;margin-top:16px">
    <h3 style="font-size:14.5px;margin-bottom:8px">在线热备份</h3>
    <p class="muted" style="margin:0 0 14px">
      通过 SQLite <code>VACUUM INTO</code> 在不停机状态下导出一致性数据库快照（文件流式传输，自动清理服务端临时文件）。
    </p>
    <button class="ghost" :disabled="backingUp" @click="downloadBackup">
      {{ backingUp ? '正在生成快照…' : '⬇ 下载 SQLite 热备份 (.db)' }}
    </button>
  </div>

  <div v-if="importResult" class="overlay" @click.self="importResult = null">
    <div class="modal wide">
      <div class="modal-head">
        <h3>配置导入结果</h3>
        <button class="modal-x" @click="importResult = null">✕</button>
      </div>
      <div class="modal-body">
        <p style="margin-top:0">
          新增：渠道 {{ importResult.imported.channels }} / 模板 {{ importResult.imported.templates }} / 任务 {{ importResult.imported.tasks }} / 心跳 {{ importResult.imported.heartbeats }} / 设置 {{ importResult.imported.settings }}<br>
          跳过：渠道 {{ importResult.skipped.channels }} / 模板 {{ importResult.skipped.templates }} / 任务 {{ importResult.skipped.tasks }} / 心跳 {{ importResult.skipped.heartbeats }}
        </p>
        <div v-if="Object.keys(importResult.tokens?.tasks || {}).length || Object.keys(importResult.tokens?.heartbeats || {}).length">
          <div class="hint" style="margin-bottom:10px">以下新建令牌仅显示这一次，请立即保存：</div>
          <div v-if="Object.keys(importResult.tokens?.tasks || {}).length" style="margin-bottom:10px">
            <div class="muted">任务 Token</div>
            <pre style="margin:4px 0 0;background:var(--bg);padding:10px;border-radius:8px;overflow:auto">{{ JSON.stringify(importResult.tokens.tasks, null, 2) }}</pre>
          </div>
          <div v-if="Object.keys(importResult.tokens?.heartbeats || {}).length">
            <div class="muted">心跳 Token</div>
            <pre style="margin:4px 0 0;background:var(--bg);padding:10px;border-radius:8px;overflow:auto">{{ JSON.stringify(importResult.tokens.heartbeats, null, 2) }}</pre>
          </div>
        </div>
      </div>
      <div class="modal-foot">
        <button @click="importResult = null">我已保存</button>
      </div>
    </div>
  </div>
</template>
