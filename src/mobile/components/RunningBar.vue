<script setup lang="ts">
import { Pause, Play, Square } from '@lucide/vue'
import { formatClock } from '@/lib/time'
import { openEntry } from '../composables/sheets'
import { useEntryView } from '../composables/useEntryView'
import { useTimerActions } from '../composables/useTimerActions'

const { entry, elapsedMs, paused, toggle, stop } = useTimerActions()
const view = useEntryView()
</script>

<template>
  <div class="t-running" role="region" :aria-label="$t('touch.runningTimer')">
    <button type="button" class="t-running-main" @click="entry && openEntry(entry)">
      <span class="t-dot" :style="{ background: view.color(entry), boxShadow: '0 0 0 2px var(--t-onpri)' }" />
      <span class="min-w-0 flex-1">
        <span class="block truncate text-sm font-semibold">{{ entry ? view.title(entry) : $t('timer.paused') }}</span>
        <span class="block truncate text-xs opacity-90">
          {{ paused ? $t('timer.paused') : (entry && (view.taskTitle(entry.taskId) || entry.note)) || '' }}
        </span>
      </span>
      <span class="t-mono text-base font-medium" role="timer">{{ formatClock(elapsedMs) }}</span>
    </button>
    <button type="button" class="t-icon-btn t-running-btn" :aria-label="$t(paused ? 'timer.resume' : 'timer.pause')" @click="toggle">
      <component :is="paused ? Play : Pause" :size="20" />
    </button>
    <button type="button" class="t-icon-btn t-running-btn" :aria-label="$t('timer.stop')" @click="stop">
      <Square :size="18" fill="currentColor" />
    </button>
  </div>
</template>

<style scoped>
.t-running {
  display: flex;
  align-items: center;
  gap: 4px;
  min-height: 60px;
  padding: 0 8px 0 14px;
  border-radius: 18px;
  background: var(--t-pri);
  color: var(--t-onpri);
  box-shadow: var(--t-shadow);
}
.t-running-main {
  display: flex;
  flex: 1;
  min-width: 0;
  min-height: 48px;
  align-items: center;
  gap: 10px;
  padding-right: 4px;
  text-align: left;
}
.t-running-btn {
  width: 48px;
  height: 48px;
  background: rgb(255 255 255 / 0.18);
}
</style>
