<!-- 一次性令牌展示弹窗（支持单个任务/心跳令牌及批量配置导入生成的新令牌集合） -->
<script setup>
import HbIcon from '../HbIcon.vue'

const props = defineProps({
  secret: { type: Object, required: true },
  notify: { type: Function, required: true },
})
const emit = defineEmits(['close'])

const copyText = async (txt, label) => {
  try {
    await navigator.clipboard.writeText(txt)
    props.notify(`已复制${label}`)
  } catch {
    props.notify('复制失败，请手动选中复制')
  }
}
</script>

<template>
  <div class="hb-overlay" @click.self="emit('close')">
    <div class="hb-modal" role="dialog" aria-modal="true">
      <div class="hb-modal-head">
        <h3><HbIcon name="key" :size="16" /> {{ secret.title }}</h3>
        <button class="hb-btn sm ghost" @click="emit('close')" aria-label="关闭">
          <HbIcon name="close" :size="15" />
        </button>
      </div>
      <div class="hb-modal-body hb-form">
        <p class="hb-muted" style="margin: 0">
          以下明文令牌仅显示这一次（数据库仅存储 SHA-256 哈希），请立即保存到脚本或密码管理器：
        </p>

        <template v-if="secret.token">
          <code class="hb-secret-code">{{ secret.token }}</code>
          <pre v-if="secret.curl" class="hb-pre">{{ secret.curl }}</pre>
          <div class="hb-row">
            <button type="button" class="hb-btn sm" @click="copyText(secret.token, '令牌')">
              <HbIcon name="copy" :size="13" /> 复制令牌
            </button>
            <button v-if="secret.curl" type="button" class="hb-btn sm" @click="copyText(secret.curl, ' curl 示例')">
              <HbIcon name="copy" :size="13" /> 复制 curl
            </button>
          </div>
        </template>

        <template v-if="secret.batch">
          <div v-if="secret.batch.tasks && Object.keys(secret.batch.tasks).length" class="hb-subbox">
            <strong>新建任务令牌</strong>
            <div v-for="(tok, name) in secret.batch.tasks" :key="'t-' + name" class="hb-spread">
              <div>
                <div style="font-weight: 500">{{ name }}</div>
                <code class="hb-mono" style="font-size: 12px; word-break: break-all">{{ tok }}</code>
              </div>
              <button type="button" class="hb-btn sm" @click="copyText(tok, `任务「${name}」令牌`)">
                <HbIcon name="copy" :size="12" /> 复制
              </button>
            </div>
          </div>
          <div v-if="secret.batch.heartbeats && Object.keys(secret.batch.heartbeats).length" class="hb-subbox">
            <strong>新建心跳令牌</strong>
            <div v-for="(tok, name) in secret.batch.heartbeats" :key="'h-' + name" class="hb-spread">
              <div>
                <div style="font-weight: 500">{{ name }}</div>
                <code class="hb-mono" style="font-size: 12px; word-break: break-all">{{ tok }}</code>
              </div>
              <button type="button" class="hb-btn sm" @click="copyText(tok, `心跳「${name}」令牌`)">
                <HbIcon name="copy" :size="12" /> 复制
              </button>
            </div>
          </div>
        </template>
      </div>
      <div class="hb-modal-foot">
        <button class="hb-btn primary" @click="emit('close')">我已保存，关闭</button>
      </div>
    </div>
  </div>
</template>
