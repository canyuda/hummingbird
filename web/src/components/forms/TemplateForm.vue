<!-- 共享模板编辑表单：3 套预设 + 变量默认值 + 真实 POST /api/templates/preview 草稿预览 -->
<script setup>
import { reactive, ref, watch } from 'vue'
import HbIcon from '../HbIcon.vue'
import { TEMPLATE_PRESETS } from '../../shared/constants'

const props = defineProps({
  initial: { type: Object, default: null },
  api: { type: Function, required: true },
  notify: { type: Function, required: true },
})
const emit = defineEmits(['saved', 'cancel'])

const saving = ref(false)
const previewing = ref(false)
const previewOut = reactive({ title: '', body: '', error: '' })
const form = reactive({
  id: null,
  name: '',
  format: 'markdown',
  title_tpl: '',
  body_tpl: '',
  variables: [],
  sampleJson: '{}',
})

const hydrate = (t) => {
  previewOut.title = ''
  previewOut.body = ''
  previewOut.error = ''
  if (!t) {
    Object.assign(form, {
      id: null, name: '', format: 'markdown', title_tpl: '', body_tpl: '',
      variables: [], sampleJson: '{\n  "host": "pi-01",\n  "status": "ok"\n}',
    })
    return
  }
  const vars = Array.isArray(t.variables) ? t.variables.map((v) => ({ ...v })) : []
  const defaults = {}
  for (const v of vars) {
    if (v.key) defaults[v.key] = v.default ?? ''
  }
  Object.assign(form, {
    id: t.id,
    name: t.name || '',
    format: t.format || 'text',
    title_tpl: t.title_tpl || '',
    body_tpl: t.body_tpl || '',
    variables: vars,
    sampleJson: JSON.stringify(defaults, null, 2),
  })
}

watch(() => props.initial, hydrate, { immediate: true })

const applyPreset = (p) => {
  if (!form.id) form.name = p.name
  form.format = p.format
  form.title_tpl = p.title_tpl
  form.body_tpl = p.body_tpl
  form.variables = p.variables.map((v) => ({ ...v }))
  form.sampleJson = p.sampleJson
  runPreview()
}

const addVar = () => form.variables.push({ key: '', desc: '', default: '' })

const runPreview = async () => {
  let sampleVars = {}
  try {
    sampleVars = JSON.parse(form.sampleJson || '{}')
  } catch (e) {
    previewOut.error = '示例 JSON 解析错误：' + e.message
    previewOut.title = ''
    previewOut.body = ''
    return
  }
  previewing.value = true
  previewOut.error = ''
  try {
    const r = await props.api('POST', '/api/templates/preview', {
      format: form.format,
      title_tpl: form.title_tpl,
      body_tpl: form.body_tpl,
      variables: form.variables.filter((v) => v.key && v.key.trim()),
      sample_vars: sampleVars,
    })
    previewOut.title = r.title || ''
    previewOut.body = r.body || ''
  } catch (e) {
    previewOut.error = e.message
    previewOut.title = ''
    previewOut.body = ''
  } finally {
    previewing.value = false
  }
}

const save = async () => {
  const payload = {
    name: form.name,
    format: form.format,
    title_tpl: form.title_tpl,
    body_tpl: form.body_tpl,
    variables: form.variables.filter((v) => v.key && v.key.trim()),
  }
  saving.value = true
  try {
    if (form.id) await props.api('PUT', `/api/templates/${form.id}`, payload)
    else await props.api('POST', '/api/templates', payload)
    props.notify('模板已保存')
    emit('saved')
  } catch (e) {
    props.notify('保存失败：' + e.message)
  } finally {
    saving.value = false
  }
}
</script>

<template>
  <form class="hb-form" @submit.prevent="save">
    <div class="hb-row">
      <span class="hb-muted">一键预设：</span>
      <button v-for="p in TEMPLATE_PRESETS" :key="p.label" type="button" class="hb-btn sm" @click="applyPreset(p)">
        {{ p.label }}
      </button>
    </div>

    <div class="hb-form-grid">
      <label class="hb-field">
        <span>模板名称</span>
        <input v-model="form.name" class="hb-input" placeholder="如：巡检报告" required />
      </label>
      <label class="hb-field">
        <span>消息格式</span>
        <select v-model="form.format" class="hb-select">
          <option value="text">text（纯文本）</option>
          <option value="markdown">markdown（富文本，不支持自动降级）</option>
        </select>
      </label>
      <label class="hb-field full">
        <span>标题模板</span>
        <input v-model="form.title_tpl" class="hb-input hb-mono" placeholder="[{{ status }}] {{ host }}" />
      </label>
      <label class="hb-field full">
        <span>正文模板（minijinja / Jinja2 语法）</span>
        <textarea v-model="form.body_tpl" class="hb-textarea" rows="5" placeholder="支持 {{key}}、{{a.b}}、{% for %}/{% if %}" />
      </label>
    </div>

    <div class="hb-subbox">
      <div class="hb-spread">
        <span class="hb-muted">变量默认值（可选；直传 Alertmanager / Grafana JSON 可留空）</span>
        <button type="button" class="hb-btn sm" @click="addVar">
          <HbIcon name="plus" :size="12" /> 变量
        </button>
      </div>
      <div v-for="(v, i) in form.variables" :key="i" class="hb-var-row">
        <input v-model="v.key" class="hb-input hb-mono" placeholder="变量名" />
        <input v-model="v.desc" class="hb-input" placeholder="说明" />
        <input v-model="v.default" class="hb-input" placeholder="默认值" />
        <button type="button" class="hb-btn sm" @click="form.variables.splice(i, 1)">
          <HbIcon name="close" :size="12" />
        </button>
      </div>
      <p v-if="!form.variables.length" class="hb-muted" style="margin: 0">暂未声明变量默认值</p>
    </div>

    <div class="hb-preview-split">
      <label class="hb-field">
        <span class="hb-spread">
          <span>草稿预览示例 JSON（sample_vars）</span>
          <button type="button" class="hb-btn sm" :disabled="previewing" @click="runPreview">
            <HbIcon name="play" :size="12" /> {{ previewing ? '渲染中…' : '预览渲染' }}
          </button>
        </span>
        <textarea v-model="form.sampleJson" class="hb-textarea" rows="5" />
      </label>
      <div class="hb-preview-out">
        <span class="hb-muted">服务端渲染结果（不落库 · {{ form.format }}）</span>
        <div v-if="previewOut.error" class="hb-err" style="font-size: 12.5px">{{ previewOut.error }}</div>
        <template v-else>
          <div style="font-weight: 600">{{ previewOut.title || '（点击「预览渲染」查看标题）' }}</div>
          <pre class="hb-pre">{{ previewOut.body || '（点击「预览渲染」查看正文）' }}</pre>
        </template>
      </div>
    </div>

    <div class="hb-row" style="justify-content: flex-end">
      <button type="button" class="hb-btn" @click="emit('cancel')">取消</button>
      <button type="submit" class="hb-btn primary" :disabled="saving">
        {{ saving ? '保存中…' : '保存模板' }}
      </button>
    </div>
  </form>
</template>
