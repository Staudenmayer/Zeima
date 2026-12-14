<script setup lang="ts">
import { useSettingsStore } from '@/stores/settings'

/** Tracked time, the target and the absence time of a day (or a week). */
defineProps<{ total: number; target?: number; absence?: number }>()

const settings = useSettingsStore()
</script>

<template>
  <span class="inline-flex flex-wrap items-baseline justify-end gap-x-1.5 tabular-nums text-muted-foreground">
    <span>{{ settings.formatDuration(total) }}<template v-if="target || absence"> / {{ settings.formatDuration(target ?? 0) }}</template></span>
    <span v-if="absence" class="whitespace-nowrap">{{ $t('timesheet.absentTime', { time: settings.formatDuration(absence) }) }}</span>
  </span>
</template>
