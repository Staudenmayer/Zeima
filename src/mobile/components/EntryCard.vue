<!-- One time entry; a button that opens the entry sheet unless the parent handles `select`. -->
<script setup lang="ts">
import { computed } from 'vue'
import type { TimeEntry } from '@/bindings'
import { useSettingsStore } from '@/stores/settings'
import { useTimerStore } from '@/stores/timer'
import { openEntry } from '../composables/sheets'
import { useEntryView } from '../composables/useEntryView'

const props = defineProps<{ entry: TimeEntry; compact?: boolean }>()
const view = useEntryView()
const settings = useSettingsStore()
const timer = useTimerStore()
const ms = computed(() => (props.entry.endAt ?? timer.now) - props.entry.startAt)
</script>

<template>
  <button type="button" class="t-entry" @click="openEntry(entry)">
    <span class="t-entry-bar" :style="{ background: view.color(entry) }" />
    <span class="min-w-0 flex-1">
      <span class="block truncate text-sm font-medium">{{ view.title(entry) }}</span>
      <span class="t-mut block truncate text-sm" :class="{ 't-mono text-xs': compact }">{{ compact ? view.range(entry) : view.sub(entry) }}</span>
    </span>
    <span class="flex-none text-right">
      <span class="t-mono block text-sm font-semibold">{{ settings.formatDuration(ms) }}</span>
      <span v-if="!compact" class="t-mut t-mono block text-xs">{{ view.range(entry) }}</span>
    </span>
  </button>
</template>

<style scoped>
.t-entry {
  display: flex;
  width: 100%;
  align-items: center;
  gap: 12px;
  min-height: 68px;
  padding: 10px 14px 10px 12px;
  border: 1px solid var(--t-bd);
  border-radius: 16px;
  text-align: left;
}
.t-entry-bar {
  flex: none;
  align-self: stretch;
  width: 6px;
  border-radius: 99px;
}
</style>
