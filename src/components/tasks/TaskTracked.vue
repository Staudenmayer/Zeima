<script setup lang="ts">
import { computed } from 'vue'
import type { TaskItem } from '@/bindings'
import { hm, overEstimate, progressPct } from '@/lib/tasks'
import { useLiveTracked } from '@/composables/useLiveTracked'

const props = defineProps<{ task: TaskItem; /** One line: the bar sits beside the text (table rows). */ inline?: boolean; /** Only the text: the bar is drawn by the parent. */ textOnly?: boolean }>()

const live = useLiveTracked()
const secs = computed(() => live(props.task))
const over = computed(() => overEstimate(secs.value, props.task.estimateMinutes))
const pct = computed(() => progressPct(secs.value, props.task.estimateMinutes))
</script>

<template>
  <div class="min-w-0 text-sm tabular-nums" :class="inline ? 'flex items-center gap-2 whitespace-nowrap' : ''">
    <span>
      <span :class="over ? 'text-[#dc2626]' : ''">{{ hm(secs) }}</span>
      <span v-if="task.estimateMinutes" class="text-muted-foreground"> / {{ hm(task.estimateMinutes * 60) }}</span>
    </span>
    <div v-if="pct !== null && !textOnly" class="h-1 overflow-hidden rounded-full bg-muted" :class="inline ? 'min-w-[60px] flex-1' : 'mt-1 w-full'">
      <div class="h-full rounded-full" :class="over ? 'bg-[#dc2626]' : 'bg-primary'" :style="{ width: `${pct}%` }" />
    </div>
  </div>
</template>
