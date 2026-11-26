<script setup lang="ts">
// Ring chart with its legend.
import { computed } from 'vue'
import { fmtHM, type Slice } from '../../composables/useDashboard'

const props = defineProps<{ slices: Slice[]; label: string }>()

// Each slice is a dash on a circle whose circumference is 100.
const arcs = computed(() => {
  const total = Math.max(1, props.slices.reduce((a, s) => a + s.min, 0))
  let from = 0
  return props.slices.map((s) => {
    const length = (s.min / total) * 100
    const arc = { key: s.id ?? 'none', color: s.color, length, from }
    from += length
    return arc
  })
})
</script>

<template>
  <div class="donut">
    <svg viewBox="0 0 42 42" role="img" :aria-label="label">
      <circle
        v-for="a in arcs" :key="a.key" cx="21" cy="21" r="15.915" fill="none" stroke-width="10"
        :style="{ stroke: a.color }" :stroke-dasharray="`${a.length} ${100 - a.length}`" :stroke-dashoffset="25 - a.from"
      />
    </svg>
    <ul>
      <li v-for="s in slices" :key="s.id ?? 'none'">
        <span class="name"><span class="dot" :style="{ background: s.color }"></span><span class="text">{{ s.name }}</span></span>
        <span class="value">{{ fmtHM(s.min) }} h · {{ s.share }} %</span>
      </li>
    </ul>
  </div>
</template>

<style scoped>
.donut { display: flex; flex-direction: column; gap: 16px; min-width: 0; }
svg { width: clamp(88px, 20cqw, 132px); height: auto; align-self: center; }
ul { margin: 0; padding: 0; list-style: none; display: flex; flex-direction: column; gap: 8px; }
li { display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; column-gap: 8px; }
.name { display: flex; align-items: center; gap: 8px; min-width: 0; }
.dot { width: 10px; height: 10px; border-radius: 999px; flex: none; }
.text { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; min-width: 0; }
.value { margin-left: auto; white-space: nowrap; font-variant-numeric: tabular-nums; color: var(--muted-foreground); }
</style>
