<script setup>
import { ref, reactive } from 'vue'

const props = defineProps({
  templates: { type: Array, required: true },
  api: { type: Function, required: true },
  notify: { type: Function, required: true },
  askConfirm: { type: Function, required: true },
})
const emit = defineEmits(['refresh'])

const showModal = ref(false)
const tplForm = reactive({ id: null, name: '', format: 'text', title_tpl: '', body_tpl: '' })
const tplVars = ref([])

const openNew = () => {
  Object.assign(tplForm, { id: null, name: '', format: 'text', title_tpl: '', body_tpl: '' })
  tplVars.value = []
  showModal.value = true
}
const edit = (t) => {
  Object.assign(tplForm, {
    id: t.id, name: t.name, format: t.format || 'text',
    title_tpl: t.title_tpl, body_tpl: t.body_tpl,
  })
  tplVars.value = (t.variables || []).map((v) => ({ key: v.key || '', desc: v.desc || '', default: v.default ?? '' }))
  showModal.value = true
}
const addVar = (key = '') => tplVars.value.push({ key, desc: '', default: '' })

const save = async () => {
  const variables = tplVars.value
    .map((v) => ({ key: v.key.trim(), desc: v.desc.trim(), default: v.default }))
    .filter((v) => v.key)
  const body = {
    name: tplForm.name,
    format: tplForm.format,
    title_tpl: tplForm.title_tpl,
    body_tpl: tplForm.body_tpl,
    variables,
  }
  try {
    if (tplForm.id) await props.api('PUT', `/api/templates/${tplForm.id}`, body)
    else await props.api('POST', '/api/templates', body)
    props.notify('模板已保存')
    showModal.value = false
    emit('refresh')
  } catch (e) { props.notify('保存失败：' + e.message) }
}
const del = (t) => props.askConfirm(
  '删除模板',
  `确定删除模板「${t.name}」？被任务绑定的模板会被服务端拒绝删除。`,
  async () => {
    try { await props.api('DELETE', `/api/templates/${t.id}`); props.notify('已删除'); emit('refresh') }
    catch (e) { props.notify('删除失败：' + e.message) }
  },
)
</script>

<template>
  <div class="page-head">
    <h2>模板 <span class="muted">共 {{ templates.length }} 个</span></h2>
    <button @click="openNew">＋ 新增模板</button>
  </div>
  <div class="card">
    <table>
      <thead><tr><th>名称</th><th>格式</th><th>标题</th><th>正文</th><th>变量</th><th style="text-align:right">操作</th></tr></thead>
      <tbody>
        <tr v-for="t in templates" :key="t.id">
          <td style="font-weight:500">{{ t.name }}</td>
          <td><span class="tag" :class="{ gray: t.format !== 'markdown' }">{{ t.format || 'text' }}</span></td>
          <td><code>{{ t.title_tpl }}</code></td>
          <td class="muted">{{ (t.body_tpl || '').slice(0, 50) }}</td>
          <td>
            <span class="chip mini" v-for="v in t.variables" :key="v.key" style="cursor:default">{{ v.key }}</span>
            <span v-if="!t.variables?.length" class="muted">—</span>
          </td>
          <td>
            <div class="row" style="justify-content:flex-end">
              <button class="ghost" @click="edit(t)">编辑</button>
              <button class="danger" @click="del(t)">删除</button>
            </div>
          </td>
        </tr>
        <tr v-if="!templates.length"><td colspan="6" class="muted" style="text-align:center;padding:30px 0">暂无模板</td></tr>
      </tbody>
    </table>
  </div>

  <div v-if="showModal" class="overlay" @click.self="showModal = false">
    <div class="modal wide">
      <div class="modal-head">
        <h3>{{ tplForm.id ? '编辑模板 · ' + tplForm.name : '新增模板' }}</h3>
        <button class="modal-x" @click="showModal = false">✕</button>
      </div>
      <div class="modal-body">
        <div class="form-grid">
          <label class="field">名称 <input v-model="tplForm.name" placeholder="如：巡检报告" /></label>
          <label class="field">消息格式
            <select v-model="tplForm.format">
              <option value="text">text（纯文本）</option>
              <option value="markdown">markdown（富文本，不支持的渠道自动降级）</option>
            </select>
          </label>
          <label class="field full">标题模板 <input v-model="tplForm.title_tpl" placeholder="巡检:{{host}}" /></label>
          <label class="field full">正文模板（minijinja / Jinja2 语法）
            <textarea v-model="tplForm.body_tpl" rows="4" placeholder="支持 {{host}}、{{a.b.c}}、{% for x in alerts %}...{% endfor %}、{% if %}...{% endif %}"></textarea>
          </label>
        </div>
        <p class="muted" style="margin:8px 0 0;font-size:12px" v-pre>
          引擎支持完整 JSON 类型（数字/布尔/数组/嵌套对象）；缺失键仍渲染为空串；保存时由服务端校验语法，错误会返回 400。
        </p>
        <div style="margin-top:14px">
          <div class="spread" style="margin-bottom:8px">
            <span class="muted">变量默认值（可选；直接推送 Alertmanager/Grafana JSON 时无需逐一列出）</span>
            <button class="ghost" style="padding:4px 12px" @click="addVar()">＋ 变量</button>
          </div>
          <div class="var-row" v-for="(v, i) in tplVars" :key="i">
            <input v-model="v.key" placeholder="变量名（host）" style="font-family:monospace" />
            <input v-model="v.desc" placeholder="说明（主机名）" />
            <input v-model="v.default" placeholder="默认值（pi）" />
            <button class="modal-x" @click="tplVars.splice(i, 1)">✕</button>
          </div>
        </div>
      </div>
      <div class="modal-foot">
        <button class="ghost" @click="showModal = false">取消</button>
        <button @click="save">保存</button>
      </div>
    </div>
  </div>
</template>
