<!-- 概览图表组件：基于真实 days7（total - ok = failed）与 channels7 渲染 SVG 柱状图与环形图 -->
<script setup>
import { computed } from 'vue'

const props = defineProps({
  overview: { type: Object, required: true },
  accent: { type: String, default: '#10b981' },
})

const days7 = computed(() => {
  const rows = Array.isArray(props.overview?.days7) ? props.overview.days7 : []
  return rows.map((d) => {
    const total = Number(d.total) || 0
    const ok = Number(d.ok) || 0
    return { date: d.date || '', total, ok, failed: Math.max(0, total - ok) }
  })
})

const maxDay = computed(() => Math.max(1, ...days7.value.map((d) => d.total)))
const yTicks = computed(() => [0, 0.25, 0.5, 0.75, 1])

const bars = computed(() => {
  const n = Math.max(1, days7.value.length)
  const slot = 660 / n
  const barW = Math.min(44, Math.max(18, slot * 0.54))
  return days7.value.map((d, i) => {
    const okH = (d.ok / maxDay.value) * 136
    const failH = (d.failed / maxDay.value) * 136
    const cx = 44 + i * slot + slot / 2
    return { ...d, x: cx - barW / 2, cx, w: barW, okH, failH }
  })
})

const channelsTotal = computed(() =>
  (props.overview?.channels7 || []).reduce((acc, c) => acc + (Number(c.count) || 0), 0),
)

const donutSegments = computed(() => {
  const palette = [props.accent, '#3b82f6', '#d97706', '#0d9488', '#dc2626', '#64748b', '#7c3aed', '#0891b2']
  const list = Array.isArray(props.overview?.channels7) ? props.overview.channels7 : []
  const total = channelsTotal.value
  const C = 2 * Math.PI * 56
  let acc = 0
  return list.map((c, idx) => {
    const count = Number(c.count) || 0
    const frac = total ? count / total : 0
    const seg = {
      name: c.name || '未知',
      count,
      pct: Math.round(frac * 100),
      color: palette[idx % palette.length],
      dasharray: `${(frac * C).toFixed(1)} ${C.toFixed(1)}`,
      dashoffset: (-acc * C).toFixed(1),
    }
    acc += frac
    return seg
  })
})
</script>

<template>
  <div class="hb-chart-grid">
    <div class="hb-panel">
      <div class="hb-panel-head">
        <h3>近 7 天推送量</h3>
        <span class="hb-muted">成功 / 失败（UTC）</span>
      </div>
      <svg v-if="days7.length" class="hb-chart-svg" viewBox="0 0 716 206" role="img" aria-label="近 7 天推送量柱状图">
        <g v-for="f in yTicks" :key="f">
          <line x1="42" :y1="168 - f * 136" x2="704" :y2="168 - f * 136" stroke="currentColor" stroke-opacity="0.1" stroke-width="1" />
          <text x="36" :y="172 - f * 136" text-anchor="end" font-size="10.5" fill="currentColor" opacity="0.58">{{ Math.round(maxDay * f) }}</text>
        </g>
        <g v-for="b in bars" :key="b.date">
          <title>{{ b.date }}｜成功 {{ b.ok }}，失败 {{ b.failed }}</title>
          <rect v-if="b.ok" :x="b.x" :y="168 - b.okH" :width="b.w" :height="b.okH" rx="2" :fill="accent" opacity="0.92" />
          <rect v-if="b.failed" :x="b.x" :y="168 - b.okH - b.failH" :width="b.w" :height="b.failH" rx="2" fill="#dc2626" />
          <text :x="b.cx" :y="162 - b.okH - b.failH" text-anchor="middle" font-size="10.5" fill="currentColor" opacity="0.72">{{ b.total }}</text>
          <text :x="b.cx" y="188" text-anchor="middle" font-size="11" fill="currentColor" opacity="0.65">{{ b.date.slice(5) }}</text>
        </g>
      </svg>
      <p v-else class="hb-muted" style="padding: 28px 0; text-align: center; margin: 0">近 7 天暂无推送记录</p>
    </div>

    <div class="hb-panel">
      <div class="hb-panel-head">
        <h3>渠道分布（近 7 天）</h3>
        <span class="hb-muted hb-tabular">TOP {{ donutSegments.length }}</span>
      </div>
      <div v-if="donutSegments.length" class="hb-donut-wrap">
        <svg viewBox="0 0 160 160" width="144" height="144" aria-label="渠道分布环形图">
          <circle cx="80" cy="80" r="56" fill="none" stroke="currentColor" stroke-opacity="0.1" stroke-width="20" />
          <circle
            v-for="seg in donutSegments"
            :key="seg.name"
            cx="80"
            cy="80"
            r="56"
            fill="none"
            :stroke="seg.color"
            stroke-width="20"
            :stroke-dasharray="seg.dasharray"
            :stroke-dashoffset="seg.dashoffset"
            transform="rotate(-90 80 80)"
          >
            <title>{{ seg.name }}：{{ seg.count }}（{{ seg.pct }}%）</title>
          </circle>
          <text x="80" y="76" text-anchor="middle" font-size="22" font-weight="700" fill="currentColor">{{ channelsTotal }}</text>
          <text x="80" y="94" text-anchor="middle" font-size="10.5" fill="currentColor" opacity="0.62">近 7 天推送</text>
        </svg>
        <div class="hb-legend">
          <div v-for="seg in donutSegments" :key="seg.name" class="hb-legend-row">
            <span class="hb-legend-dot" :style="{ background: seg.color }" />
            <span class="hb-legend-name">{{ seg.name }}</span>
            <span class="hb-muted hb-tabular">{{ seg.count }} · {{ seg.pct }}%</span>
          </div>
        </div>
      </div>
      <p v-else class="hb-muted" style="padding: 28px 0; text-align: center; margin: 0">暂无渠道分布数据</p>
    </div>
  </div>
</template>
