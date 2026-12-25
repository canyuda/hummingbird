<script setup>
import { computed } from 'vue'

const props = defineProps({
  overview: { type: Object, default: () => ({}) },
})

// 近 7 天逐日补零（UTC 口径，与后端 date('now') 一致）
const days7 = computed(() => {
  const map = Object.fromEntries((props.overview.days7 || []).map((d) => [d.date, d]))
  const out = []
  for (let i = 6; i >= 0; i--) {
    const date = new Date(Date.now() - i * 864e5).toISOString().slice(0, 10)
    const d = map[date] || { date, total: 0, ok: 0 }
    out.push({ date, total: d.total, ok: d.ok, failed: d.total - d.ok })
  }
  return out
})
const barMax = computed(() => Math.max(1, ...days7.value.map((d) => d.total)))

const PALETTE = ['#10b981', '#3b82f6', '#f59e0b', '#8b5cf6', '#ec4899', '#14b8a6', '#f43f5e', '#94a3b8']
const channels7 = computed(() => props.overview.channels7 || [])
const donutTotal = computed(() => channels7.value.reduce((s, c) => s + c.count, 0))
const donutSegs = computed(() => {
  const C = 2 * Math.PI * 56
  let acc = 0
  return channels7.value.map((c, i) => {
    const frac = donutTotal.value ? c.count / donutTotal.value : 0
    const seg = {
      ...c,
      frac,
      color: PALETTE[i % PALETTE.length],
      dasharray: `${(frac * C).toFixed(1)} ${C.toFixed(1)}`,
      dashoffset: (-acc * C).toFixed(1),
    }
    acc += frac
    return seg
  })
})
</script>

<template>
  <div class="page-head"><h2>概览</h2><span class="muted">数据口径 UTC</span></div>
  <div class="stat-grid">
    <div class="stat"><span class="muted">今日推送</span><b>{{ overview.today_total ?? '—' }}</b></div>
    <div class="stat"><span class="muted">今日成功</span><b style="color:var(--ok)">{{ overview.today_ok ?? '—' }}</b></div>
    <div class="stat"><span class="muted">今日失败</span><b style="color:var(--danger)">{{ overview.today_failed ?? '—' }}</b></div>
    <div class="stat"><span class="muted">渠道数</span><b>{{ overview.channels ?? '—' }}</b></div>
    <div class="stat"><span class="muted">任务数</span><b>{{ overview.tasks ?? '—' }}</b></div>
    <div class="stat"><span class="muted">失联告警</span><b :style="{ color: overview.heartbeats_down > 0 ? 'var(--danger)' : 'var(--ok)' }">{{ overview.heartbeats_down ?? 0 }} / {{ overview.heartbeats_total ?? 0 }}</b></div>
    <div class="stat" v-if="overview.pending_retries"><span class="muted">待处理队列</span><b style="color:var(--theme)">{{ overview.pending_retries }}</b></div>
  </div>

  <div class="chart-grid">
    <div class="card chart-card">
      <h3>近 7 天推送量</h3>
      <svg class="chart-svg" viewBox="0 0 720 220" role="img">
        <g v-for="f in [0, .25, .5, .75, 1]" :key="f">
          <line x1="44" :y1="172 - f * 140" x2="716" :y2="172 - f * 140" stroke="#eef2f7" stroke-width="1" />
          <text x="38" :y="176 - f * 140" text-anchor="end" font-size="11" fill="#94a3b8">{{ Math.round(barMax * f) }}</text>
        </g>
        <g v-for="(d, i) in days7" :key="d.date">
          <title>{{ d.date }}｜成功 {{ d.ok }}，失败 {{ d.failed }}</title>
          <rect v-if="d.ok" :x="44 + i * 96 + 26" :y="172 - (d.ok / barMax) * 140"
                width="44" :height="(d.ok / barMax) * 140" rx="3" fill="var(--theme)" opacity=".9" />
          <rect v-if="d.failed" :x="44 + i * 96 + 26" :y="172 - (d.total / barMax) * 140"
                width="44" :height="(d.failed / barMax) * 140" rx="3" fill="#f87171" />
          <text :x="44 + i * 96 + 48" y="192" text-anchor="middle" font-size="11" fill="#64748b">{{ d.date.slice(5) }}</text>
        </g>
      </svg>
    </div>

    <div class="card chart-card">
      <h3>渠道分布（近 7 天）</h3>
      <div v-if="donutSegs.length" class="donut-wrap">
        <svg viewBox="0 0 160 160">
          <circle cx="80" cy="80" r="56" fill="none" stroke="#eef2f7" stroke-width="22" />
          <circle v-for="s in donutSegs" :key="s.name" cx="80" cy="80" r="56" fill="none"
                  stroke-width="22" :stroke="s.color" :stroke-dasharray="s.dasharray"
                  :stroke-dashoffset="s.dashoffset" transform="rotate(-90 80 80)">
            <title>{{ s.name }}：{{ s.count }} 条（{{ Math.round(s.frac * 100) }}%）</title>
          </circle>
          <text x="80" y="76" text-anchor="middle" font-size="22" font-weight="700" fill="#0f172a">{{ donutTotal }}</text>
          <text x="80" y="94" text-anchor="middle" font-size="10" fill="#94a3b8">近 7 天推送</text>
        </svg>
        <div class="legend">
          <div v-for="s in donutSegs" :key="s.name" class="row">
            <span class="dot" :style="{ background: s.color }"></span>
            <span style="min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap" :title="s.name">{{ s.name }}</span>
            <span class="muted" style="margin-left:auto">{{ s.count }} · {{ Math.round(s.frac * 100) }}%</span>
          </div>
        </div>
      </div>
      <p v-else class="muted" style="padding:40px 0;text-align:center">近 7 天暂无推送记录</p>
    </div>
  </div>

  <div class="card" style="margin-top:16px">
    <h3 style="font-size:14px">快速开始</h3>
    <p class="muted" style="line-height:2;margin-top:8px">
      1. 渠道页添加推送渠道（钉钉/企微/飞书/TG/Bark/Discord/Slack/PushPlus/ServerChan/SMTP…），点「测试」验证连通<br>
      2. 模板页创建消息模板（支持 Jinja2 <code v-pre>{{key}}</code>、<code v-pre>{{a.b}}</code>、<code v-pre>{% if %}/{% for %}</code> 与 Markdown）<br>
      3. 任务页把模板绑定到主/备渠道并配置去重冷却/静默时段/重试策略，生成 token 给脚本使用<br>
      4. 脚本里 <code>curl -H "Authorization: Bearer &lt;token&gt;" .../api/push</code> 即可推送
    </p>
  </div>
</template>
