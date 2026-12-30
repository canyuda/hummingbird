<!-- 共享设置面板（7 张卡片）：界面主题风格 / 站点品牌与保留策略 / 全局维护模式 / 修改管理员密码 / 活跃会话 / 配置导入导出 / 在线 SQLite 热备份 -->
<script setup>
import { ref, reactive, computed, onMounted } from 'vue'
import HbIcon from '../HbIcon.vue'
import { UI_THEMES, THEME_ACCENTS, DISPLAY_TZ_OPTIONS, tzLabel, normalizeThemeId } from '../../shared/constants'

const props = defineProps({
  settings: { type: Object, required: true },
  maintenanceActive: { type: Boolean, default: false },
  api: { type: Function, required: true },
  notify: { type: Function, required: true },
  selectTheme: { type: Function, required: true },
})
const emit = defineEmits(['saved', 'imported', 'token-issued'])

const backingUp = ref(false)
const sessions = ref([])
const includeSecrets = ref(false)
const importText = ref('')
const importing = ref(false)
const savingSite = ref(false)
const savingMaint = ref(false)
const savingPw = ref(false)
const pwForm = reactive({ old_password: '', new_password: '' })

const fmtUtc = (ms) => new Date(ms).toISOString().slice(0, 19).replace('T', ' ')
const setMaintPreset = (mins) => {
  props.settings.maintenance_until = mins ? fmtUtc(Date.now() + mins * 60_000) : ''
}

const restoreThemeAccent = async () => {
  const tid = normalizeThemeId(props.settings.ui_theme)
  const accent = THEME_ACCENTS[tid]
  const prev = props.settings.theme_color
  props.settings.theme_color = accent
  try {
    await props.api('PUT', '/api/settings', { theme_color: accent })
    props.notify(`已恢复并保存 ${tid} 主题代表色 ${accent}`)
    emit('saved')
  } catch (e) {
    props.settings.theme_color = prev
    props.notify('恢复主题代表色失败：' + e.message)
  }
}

const hasCustomTzOption = computed(() => {
  const cur = String(props.settings.display_tz_offset_min ?? '480')
  return !DISPLAY_TZ_OPTIONS.some((o) => o.value === cur)
})

const saveSite = async () => {
  savingSite.value = true
  try {
    await props.api('PUT', '/api/settings', {
      site_title: props.settings.site_title,
      site_slogan: props.settings.site_slogan,
      site_icon: props.settings.site_icon ?? '',
      theme_color: props.settings.theme_color,
      log_retention_days: String(props.settings.log_retention_days ?? ''),
      display_tz_offset_min: String(props.settings.display_tz_offset_min ?? '480'),
    })
    props.notify('站点与保留策略已保存')
    emit('saved')
  } catch (e) {
    props.notify('保存失败：' + e.message)
  } finally {
    savingSite.value = false
  }
}

const saveMaintenance = async () => {
  savingMaint.value = true
  try {
    await props.api('PUT', '/api/settings', {
      maintenance_mode: props.settings.maintenance_mode || 'off',
      maintenance_until: (props.settings.maintenance_until || '').trim(),
    })
    props.notify(props.settings.maintenance_mode === 'off' ? '维护模式已关闭' : '维护模式已更新')
    emit('saved')
  } catch (e) {
    props.notify('维护设置失败：' + e.message)
  } finally {
    savingMaint.value = false
  }
}

const changePassword = async () => {
  if (!pwForm.old_password || !pwForm.new_password) {
    props.notify('请填写当前密码与新密码')
    return
  }
  savingPw.value = true
  try {
    await props.api('PUT', '/api/auth/password', {
      old_password: pwForm.old_password,
      new_password: pwForm.new_password,
    })
    pwForm.old_password = ''
    pwForm.new_password = ''
    props.notify('管理员密码已更新，其他设备会话已注销')
    await loadSessions()
  } catch (e) {
    props.notify('修改密码失败：' + e.message)
  } finally {
    savingPw.value = false
  }
}

const loadSessions = async () => {
  try {
    const r = await props.api('GET', '/api/auth/sessions')
    sessions.value = r.sessions || []
  } catch (e) {
    props.notify('加载会话失败：' + e.message)
  }
}
const revokeSession = async (id) => {
  try {
    await props.api('DELETE', `/api/auth/sessions/${id}`)
    props.notify('会话已踢出')
    await loadSessions()
  } catch (e) {
    props.notify('踢出失败：' + e.message)
  }
}
const revokeOthers = async () => {
  try {
    const r = await props.api('DELETE', '/api/auth/sessions/others')
    props.notify(`已踢出其他 ${r.revoked ?? 0} 个会话`)
    await loadSessions()
  } catch (e) {
    props.notify('操作失败：' + e.message)
  }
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
  } catch (e) {
    props.notify('导出失败：' + e.message)
  }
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
    const imp = r.imported || {}
    const sk = r.skipped || {}
    props.notify(
      `导入完成：新增 渠道${imp.channels ?? 0}/模板${imp.templates ?? 0}/任务${imp.tasks ?? 0}/心跳${imp.heartbeats ?? 0}，跳过 渠道${sk.channels ?? 0}/模板${sk.templates ?? 0}`,
    )
    importText.value = ''
    emit('imported')
    const hasTaskToks = r.tokens?.tasks && Object.keys(r.tokens.tasks).length > 0
    const hasHbToks = r.tokens?.heartbeats && Object.keys(r.tokens.heartbeats).length > 0
    if (hasTaskToks || hasHbToks) {
      emit('token-issued', {
        title: '配置导入生成的一次性令牌',
        batch: r.tokens,
      })
    }
  } catch (e) {
    props.notify('导入失败（已整批回滚）：' + e.message)
  } finally {
    importing.value = false
  }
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
  } catch (e) {
    props.notify('备份失败：' + e.message)
  } finally {
    backingUp.value = false
  }
}

onMounted(loadSessions)
</script>

<template>
  <div class="hb-settings-stack">
    <!-- 1. 界面主题风格（点击即切换并落库，联动主题代表色） -->
    <section class="hb-settings-card" data-testid="card-ui-theme">
      <h3>界面主题风格</h3>
      <p class="hb-muted">
        点击卡片立即切换整站布局与交互范式并持久化至数据库（同步应用该主题代表强调色，失败自动回滚）。
      </p>
      <div class="hb-theme-grid">
        <button
          v-for="t in UI_THEMES"
          :key="t.id"
          type="button"
          class="hb-theme-card"
          :class="{ active: normalizeThemeId(settings.ui_theme) === t.id }"
          :data-theme-option="t.id"
          @click="selectTheme(t.id)"
        >
          <div class="hb-theme-mini" :style="{ background: t.bg }">
            <div v-if="t.id !== 'hardware' && t.id !== 'editorial'" class="m-rail" :style="{ background: t.id === 'matrix' ? '#070a0e' : t.surface }" />
            <div class="m-main">
              <div class="m-bar" :style="{ background: t.id === 'hardware' ? '#252623' : t.accent }" />
              <div class="m-body">
                <div class="m-pane" :style="{ background: t.surface }" />
                <div v-if="t.id === 'matrix'" class="m-pane" :style="{ background: '#10161e', flex: 0.72 }" />
              </div>
            </div>
          </div>
          <div class="hb-theme-meta">
            <span class="hb-row" style="gap: 6px">
              <span class="hb-theme-swatch" :style="{ background: t.accent }" />
              <strong>{{ t.code }} · {{ t.name }}</strong>
              <span class="hb-muted">{{ t.en }}</span>
            </span>
            <span v-if="normalizeThemeId(settings.ui_theme) === t.id" class="hb-tag">当前</span>
          </div>
          <span class="hb-muted" style="line-height: 1.4">{{ t.desc }}</span>
        </button>
      </div>
    </section>

    <!-- 2. 站点品牌与保留策略（无 site_icon 上传框，统一使用内置线性蜂鸟 SVG） -->
    <section class="hb-settings-card" data-testid="card-site">
      <h3>站点品牌与保留策略</h3>
      <p class="hb-muted">站点图标统一采用内置单色线性蜂鸟 SVG；自定义强调色会自动计算按钮前景色以保证可读性。</p>
      <div class="hb-form-grid">
        <label class="hb-field">
          <span>站点标题</span>
          <input v-model="settings.site_title" class="hb-input" />
        </label>
        <label class="hb-field">
          <span>站点标语</span>
          <input v-model="settings.site_slogan" class="hb-input" />
        </label>
        <label class="hb-field">
          <span>主题强调色</span>
          <div class="hb-color-row">
            <input
              type="color"
              class="hb-color-picker"
              :value="settings.theme_color || '#10b981'"
              @input="settings.theme_color = $event.target.value"
            />
            <input v-model="settings.theme_color" class="hb-input hb-mono" placeholder="#10b981" style="flex: 1" />
            <button type="button" class="hb-btn sm" @click="restoreThemeAccent">恢复主题代表色</button>
          </div>
        </label>
        <label class="hb-field">
          <span>日志保留天数（1–3650）</span>
          <input v-model="settings.log_retention_days" class="hb-input" type="number" min="1" max="3650" />
        </label>
        <label class="hb-field">
          <span>全局显示时区（内置通知卡片与管理台时间）</span>
          <select v-model="settings.display_tz_offset_min" class="hb-select">
            <option v-if="hasCustomTzOption" :value="String(settings.display_tz_offset_min)">
              {{ tzLabel(settings.display_tz_offset_min) }}（自定义偏移 {{ settings.display_tz_offset_min }} 分钟）
            </option>
            <option v-for="o in DISPLAY_TZ_OPTIONS" :key="o.value" :value="o.value">
              {{ o.label }}
            </option>
          </select>
        </label>
      </div>
      <div class="hb-row" style="margin-top: 14px">
        <button type="button" class="hb-btn primary" :disabled="savingSite" @click="saveSite">
          {{ savingSite ? '保存中…' : '保存设置' }}
        </button>
      </div>
    </section>

    <!-- 3. 全局维护模式 -->
    <section class="hb-settings-card" data-testid="card-maintenance">
      <div class="hb-spread" style="margin-bottom: 6px">
        <h3 style="margin: 0">全局维护模式</h3>
        <span class="hb-tag" :class="maintenanceActive ? 'warn' : 'ok'">
          {{ maintenanceActive ? '维护生效中' : '正常运行' }}
        </span>
      </div>
      <p class="hb-muted">
        维护期内所有推送按策略丢弃（<code>drop</code>，不消耗冷却）或延后入队（<code>defer</code>）；切回关闭立即唤醒延后队列。
      </p>
      <div class="hb-form-grid">
        <label class="hb-field">
          <span>模式</span>
          <select v-model="settings.maintenance_mode" class="hb-select" data-align-group="maint">
            <option value="off">关闭（off）</option>
            <option value="drop">丢弃（drop）</option>
            <option value="defer">延后投递（defer）</option>
          </select>
        </label>
        <label class="hb-field">
          <span>自动结束时间（UTC，留空手动关闭）</span>
          <input v-model="settings.maintenance_until" class="hb-input hb-mono" data-align-group="maint" placeholder="YYYY-MM-DD HH:MM:SS" />
        </label>
      </div>
      <div class="hb-row" style="margin-top: 12px">
        <button type="button" class="hb-btn sm" @click="setMaintPreset(30)">+30 分钟</button>
        <button type="button" class="hb-btn sm" @click="setMaintPreset(60)">+1 小时</button>
        <button type="button" class="hb-btn sm" @click="setMaintPreset(0)">清空时间</button>
        <button type="button" class="hb-btn primary" style="margin-left: auto" :disabled="savingMaint" @click="saveMaintenance">
          {{ savingMaint ? '应用中…' : '应用维护设置' }}
        </button>
      </div>
    </section>

    <!-- 4. 修改管理员密码 -->
    <section class="hb-settings-card" data-testid="card-password">
      <h3>修改管理员密码</h3>
      <p class="hb-muted">调用 <code>PUT /api/auth/password</code> 单事务原子更新密码并自动注销其他设备会话。</p>
      <form @submit.prevent="changePassword">
        <div class="hb-form-grid">
          <label class="hb-field">
            <span>当前密码</span>
            <input v-model="pwForm.old_password" class="hb-input" data-align-group="pw" type="password" autocomplete="current-password" placeholder="输入当前密码" />
          </label>
          <label class="hb-field">
            <span>新密码（至少 8 位）</span>
            <input v-model="pwForm.new_password" class="hb-input" data-align-group="pw" type="password" autocomplete="new-password" placeholder="输入新密码" />
          </label>
        </div>
        <div class="hb-row" style="margin-top: 12px">
          <button type="submit" class="hb-btn primary" :disabled="savingPw">
            {{ savingPw ? '更新中…' : '更新管理员密码' }}
          </button>
        </div>
      </form>
    </section>

    <!-- 5. 活跃会话管理 -->
    <section class="hb-settings-card" data-testid="card-sessions">
      <div class="hb-spread" style="margin-bottom: 10px">
        <h3 style="margin: 0">活跃会话管理</h3>
        <div class="hb-row">
          <button type="button" class="hb-btn sm" @click="loadSessions">
            <HbIcon name="refresh" :size="13" /> 刷新
          </button>
          <button type="button" class="hb-btn sm danger" @click="revokeOthers">踢出其他全部</button>
        </div>
      </div>
      <div class="hb-table-wrap">
        <table class="hb-table">
          <thead>
            <tr><th>ID</th><th>IP</th><th>客户端</th><th>过期时间 (UTC)</th><th style="text-align: right">操作</th></tr>
          </thead>
          <tbody>
            <tr v-for="s in sessions" :key="s.id">
              <td class="hb-tabular">#{{ s.id }} <span v-if="s.is_current" class="hb-tag">当前</span></td>
              <td><code>{{ s.ip || '—' }}</code></td>
              <td class="hb-muted" style="max-width: 240px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap" :title="s.user_agent">{{ s.user_agent || '—' }}</td>
              <td class="hb-muted hb-tabular" style="white-space: nowrap">{{ s.expires_at }}</td>
              <td style="text-align: right">
                <button type="button" class="hb-btn sm danger" :disabled="s.is_current" @click="revokeSession(s.id)">踢出</button>
              </td>
            </tr>
            <tr v-if="!sessions.length">
              <td colspan="5" class="hb-muted" style="text-align: center; padding: 18px 0">暂无活跃会话</td>
            </tr>
          </tbody>
        </table>
      </div>
    </section>

    <!-- 6. 配置 JSON 导出 / 导入 -->
    <section class="hb-settings-card" data-testid="card-export-import">
      <h3>配置 JSON 导出 / 导入</h3>
      <p class="hb-muted">
        导出包含 <code>ui_theme</code> 等站点设置、渠道、模板、任务与心跳；不含用户、会话、日志与令牌哈希。导入采用单事务 <code>skip</code> 模式，任一项非法整批 400 回滚。
      </p>
      <div class="hb-row" style="margin-bottom: 12px">
        <label class="hb-check">
          <input type="checkbox" v-model="includeSecrets" />
          包含明文凭据（<code>include_secrets=1</code>）
        </label>
        <button type="button" class="hb-btn sm" style="margin-left: auto" @click="exportJson">
          <HbIcon name="download" :size="13" /> 导出配置 JSON
        </button>
      </div>
      <label class="hb-field">
        <span class="hb-spread">
          <span>导入 JSON（粘贴内容或选择文件）</span>
          <label class="hb-btn sm" style="cursor: pointer">
            <HbIcon name="upload" :size="13" /> 选择 .json 文件
            <input type="file" accept=".json,application/json" style="display: none" @change="onImportFile" />
          </label>
        </span>
        <textarea v-model="importText" class="hb-textarea" rows="5" placeholder='{"version":1,"settings":{...},"channels":[...]}' />
      </label>
      <div class="hb-row" style="margin-top: 10px">
        <button type="button" class="hb-btn primary" :disabled="importing || !importText.trim()" @click="runImport">
          {{ importing ? '导入中…' : '导入配置（skip 模式）' }}
        </button>
      </div>
    </section>

    <!-- 7. 在线 SQLite 热备份 -->
    <section class="hb-settings-card" data-testid="card-backup">
      <h3>在线 SQLite 热备份</h3>
      <p class="hb-muted">
        通过 <code>VACUUM INTO</code> 在不停机状态下流式导出一致性数据库快照（自动清理服务端临时文件）。
      </p>
      <button type="button" class="hb-btn" :disabled="backingUp" @click="downloadBackup">
        <HbIcon name="download" :size="14" /> {{ backingUp ? '正在生成快照…' : '下载 SQLite 热备份 (.db)' }}
      </button>
    </section>
  </div>
</template>
