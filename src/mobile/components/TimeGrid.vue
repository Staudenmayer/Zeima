<!-- A calendar of one or more days: blocks by time, what lasts all day above, tap a free slot to add. -->
<script setup lang="ts">
import { useElementSize } from '@vueuse/core'
import { computed, ref } from 'vue'
import { useFormat } from '@/composables/useFormat'
import { hourWindow, slotAt } from '../lib/timesheet'
import { type GridDay, blockFit } from '../lib/grid'

const props = defineProps<{ days: GridDay[]; hourPx: number; heads?: boolean }>()
const emit = defineEmits<{ slot: [day: number, minute: number]; open: [key: string]; day: [day: number] }>()
const format = useFormat()

const hours = computed(() => hourWindow(props.days.flatMap((d) => [...d.blocks, ...d.bands])))
const rows = computed(() => Array.from({ length: hours.value.to - hours.value.from + 1 }, (_, i) => hours.value.from + i))
const height = computed(() => (hours.value.to - hours.value.from) * props.hourPx)
const y = (minute: number) => ((minute - hours.value.from * 60) / 60) * props.hourPx
// Full hours: `14:00`, or `2 PM` so it fits the narrow axis.
const label = (hour: number) => format.time(new Date(2026, 0, 1, hour % 24).setMinutes(0)).replace(/:00(?=\s)/, '')

// All day columns are equally wide.
const columns = ref<HTMLElement[]>([])
const { width } = useElementSize(() => columns.value[0])
const fit = (lanes: number) => blockFit(width.value, lanes, props.days.length)

function tap(day: GridDay, e: MouseEvent) {
  if ((e.target as HTMLElement).closest('button')) return
  const top = (e.currentTarget as HTMLElement).getBoundingClientRect().top
  emit('slot', day.from, slotAt(e.clientY - top, props.hourPx, hours.value.from))
}
</script>

<template>
  <div class="t-grid" :style="{ gridTemplateColumns: `var(--t-axis) repeat(${days.length}, minmax(0, 1fr))` }">
    <template v-if="heads">
      <div />
      <button v-for="d in days" :key="`h${d.from}`" type="button" class="t-grid-head" :class="{ 't-grid-today': d.today }" @click="emit('day', d.from)">
        <span class="t-mut block truncate text-xs">{{ d.label }}</span>
        <span class="t-mono block text-xs font-semibold">{{ d.total }}</span>
      </button>
    </template>

    <template v-if="days.some((d) => d.notes.length)">
      <div />
      <ul v-for="d in days" :key="`n${d.from}`" class="grid min-w-0 content-start gap-1 px-px pb-2">
        <li v-for="n in d.notes" :key="n.key" class="t-note" :style="{ '--c': n.color ?? 'var(--t-mut)' }">{{ n.label }}</li>
      </ul>
    </template>

    <div class="relative" :style="{ height: `${height}px` }" aria-hidden="true">
      <span v-for="h in rows" :key="h" class="t-mut t-mono absolute right-1.5 -translate-y-1/2 text-[11px] whitespace-nowrap" :style="{ top: `${y(h * 60)}px` }">{{ label(h) }}</span>
    </div>
    <div v-for="d in days" :key="d.from" ref="columns" class="t-col" :style="{ height: `${height}px` }" :data-day="d.from" @click="tap(d, $event)">
      <span v-for="h in rows" :key="h" class="t-line" :style="{ top: `${y(h * 60)}px` }" aria-hidden="true" />
      <div
        v-for="b in d.bands"
        :key="b.key"
        class="t-band"
        :style="{ '--c': b.color ?? 'var(--t-mut)', top: `${y(b.start)}px`, height: `${y(b.end) - y(b.start)}px` }"
        aria-hidden="true"
      />
      <button
        v-for="b in d.blocks"
        :key="b.key"
        type="button"
        class="t-block"
        :class="[`t-block-${b.kind}`, { 't-block-dim': b.dim, 't-block-short': fit(b.lanes).short }]"
        :style="{
          '--c': b.color,
          top: `${y(b.start)}px`,
          height: `${y(b.end) - y(b.start) - 2}px`,
          left: `${(b.lane / b.lanes) * 100}%`,
          width: `calc(${100 / b.lanes}% - 1px)`,
        }"
        :aria-label="`${b.title}, ${b.sub}`"
        @click="fit(b.lanes).opensDay ? emit('day', d.from) : emit('open', b.key)"
      >
        <span v-if="fit(b.lanes).short" class="block overflow-hidden font-semibold whitespace-nowrap" aria-hidden="true">{{ b.title.slice(0, 3) }}</span>
        <template v-else>
          <span class="block truncate font-semibold">{{ b.title }}</span>
          <span class="t-mono t-mut block truncate">{{ b.sub }}</span>
        </template>
      </button>
    </div>
  </div>
</template>

<style scoped>
.t-grid {
  --t-axis: 40px;
  display: grid;
  column-gap: 1px;
  padding-top: 8px;
}
.t-grid-head {
  min-width: 0;
  min-height: 44px;
  margin-bottom: 10px;
  border-radius: 10px;
}
.t-grid-today {
  background: var(--t-tint);
}
.t-note {
  overflow: hidden;
  padding: 2px 6px;
  border-left: 4px solid var(--c);
  border-radius: 6px;
  background: color-mix(in srgb, var(--c) 14%, transparent);
  font-size: 12px;
  line-height: 16px;
  overflow-wrap: anywhere;
}
.t-col {
  position: relative;
  min-width: 0;
}
.t-line {
  position: absolute;
  right: -2px;
  left: 0;
  border-top: 1px solid var(--t-bd);
}
.t-band {
  position: absolute;
  inset-inline: 0;
  background: repeating-linear-gradient(135deg, color-mix(in srgb, var(--c) 18%, transparent) 0 6px, transparent 6px 12px);
}
.t-block {
  position: absolute;
  display: block;
  overflow: hidden;
  padding: 2px 4px 2px 6px;
  border-radius: 10px;
  border-left: 5px solid var(--c);
  background: linear-gradient(color-mix(in srgb, var(--c) 18%, transparent), color-mix(in srgb, var(--c) 18%, transparent)), var(--t-bg);
  text-align: left;
  font-size: 12px;
  line-height: 16px;
}
.t-block-short {
  padding-inline: 2px;
}
.t-block-meeting {
  border: 2px solid var(--c);
}
.t-block-dim {
  opacity: 0.6;
  border-style: dashed;
}
.t-block-running {
  box-shadow: inset 0 0 0 2px var(--c);
}
</style>
