<script setup lang="ts">
import { computed } from 'vue'
import { useSettingsStore } from '@/stores/settings'
import type { Slice } from '../composables/useDashboard'

const props = defineProps<{ title: string; slices: Slice[] }>()
const settings = useSettingsStore()
const total = computed(() => props.slices.reduce((sum, s) => sum + s.ms, 0))
const gradient = computed(() => {
  if (!total.value) return 'var(--t-card)'
  let acc = 0
  const stops = props.slices.map((s) => {
    const from = (acc / total.value) * 100
    acc += s.ms
    return `${s.color} ${from}% ${(acc / total.value) * 100}%`
  })
  return `conic-gradient(${stops.join(', ')})`
})
</script>

<template>
  <section class="t-card t-donut">
    <div class="mb-3 flex items-baseline justify-between gap-2">
      <h3 class="text-sm font-semibold">{{ title }}</h3>
      <span class="t-mut t-mono text-xs">{{ settings.formatDuration(total) }} h</span>
    </div>
    <div class="t-donut-body">
      <div class="t-ring" role="img" :aria-label="title" :style="{ background: gradient }" />
      <ul class="min-w-0 flex-1 text-[13px]">
        <li v-for="s in slices" :key="s.key" class="flex items-center gap-2">
          <span class="t-dot" :style="{ background: s.color }" />
          <span class="min-w-0 flex-1 truncate">{{ s.label }}</span>
          <span class="t-mut t-mono flex-none">{{ settings.formatDuration(s.ms) }} · {{ Math.round((s.ms / total) * 100) }}%</span>
        </li>
      </ul>
    </div>
  </section>
</template>

<style scoped>
.t-donut {
  container-type: inline-size;
}
.t-donut-body {
  display: flex;
  align-items: center;
  gap: 16px;
}
.t-ring {
  flex: none;
  width: 112px;
  height: 112px;
  border-radius: 999px;
  mask: radial-gradient(circle closest-side, transparent 62%, #000 63%);
}
@container (max-width: 340px) {
  .t-donut-body {
    flex-direction: column;
    align-items: stretch;
  }
  .t-ring {
    align-self: center;
  }
}
</style>
