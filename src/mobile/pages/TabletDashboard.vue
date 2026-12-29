<!-- The tablet's part of "Today": tasks, this week's breakdown, hours per day, projects, budgets, cost centers. -->
<script setup lang="ts">
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { useFormat } from '@/composables/useFormat'
import { useToday } from '@/composables/useToday'
import { STATUSES } from '@/lib/tasks'
import { taskStats } from '@/lib/taskStats'
import { HOUR, startOfWeek, toDateInput } from '@/lib/time'
import { useSettingsStore } from '@/stores/settings'
import { useTasksStore } from '@/stores/tasks'
import { useTimerStore } from '@/stores/timer'
import BarList from '../components/BarList.vue'
import DonutCard from '../components/DonutCard.vue'
import { useDashboard } from '../composables/useDashboard'
import { useTouchNav } from '../composables/useTouchNav'
import type { useWeek } from '../composables/useWeek'
import { overlapMs } from '../lib/time'

const props = defineProps<{ week: ReturnType<typeof useWeek> }>()
const { t } = useI18n()
const format = useFormat()
const settings = useSettingsStore()
const tasks = useTasksStore()
const timer = useTimerStore()
const today = useToday()
const { goTo } = useTouchNav()
const { byActivity, byProject, budgetRows, costCenterRows } = useDashboard(props.week.entries, props.week.range)

const stats = computed(() => taskStats(tasks.all, Math.max(timer.now, tasks.loadedAt), startOfWeek(today.value)))
const taskTotal = computed(() => STATUSES.reduce((sum, s) => sum + stats.value.byStatus[s.value], 0))
const onTasks = computed(() =>
  props.week.entries.value.filter((e) => e.taskId).reduce((sum, e) => sum + overlapMs(e, props.week.range.value, timer.now), 0),
)

const perDay = computed(() => {
  const days = props.week.days.value.map((d) => ({
    key: d.from,
    label: format.weekday(d.from),
    hours: props.week.totalMs(d) / HOUR,
    target: (props.week.byDate(toDateInput(d.from))?.targetMs ?? 0) / HOUR,
  }))
  return { days, max: Math.max(8, Math.ceil(Math.max(...days.map((d) => Math.max(d.hours, d.target))) / 4) * 4) }
})
const share = (ms: number, list: { ms: number }[]) => (ms / Math.max(1, ...list.map((x) => x.ms))) * 100
const projectRows = computed(() =>
  byProject.value.map((s) => ({ key: s.key, label: s.label, dot: s.color, color: s.color, value: settings.formatDuration(s.ms), pct: share(s.ms, byProject.value) })),
)
</script>

<template>
  <section class="t-card" aria-labelledby="t-tasks">
    <div class="mb-2 flex items-center justify-between">
      <h2 id="t-tasks" class="t-h2">{{ t('dashboard.tasks') }}</h2>
      <button type="button" class="t-mut min-h-11 px-2 text-sm" @click="goTo('/tasks')">{{ t('dashboard.allTasks') }}</button>
    </div>
    <div class="grid grid-cols-4 gap-2">
      <div v-for="s in STATUSES" :key="s.value" class="t-card !p-3">
        <div class="t-mut truncate text-xs">{{ t(`tasks.statuses.${s.value}`) }}</div>
        <div class="t-mono text-3xl font-semibold">{{ stats.byStatus[s.value] }}</div>
      </div>
    </div>
    <div class="mt-3 flex h-2 overflow-hidden rounded-full" style="background: var(--t-card)" aria-hidden="true">
      <span v-for="s in STATUSES" :key="s.value" :style="{ width: `${(stats.byStatus[s.value] / (taskTotal || 1)) * 100}%`, background: s.color }" />
    </div>
    <p class="t-mut mt-2 text-xs">{{ t('touch.trackedOnTasks', { time: settings.formatDuration(onTasks) }) }}</p>
  </section>

  <section aria-labelledby="t-break">
    <h2 id="t-break" class="t-h2 mb-2">{{ t('touch.breakdown') }}</h2>
    <div class="grid gap-3 min-[700px]:grid-cols-2">
      <DonutCard :title="t('nav.activities')" :slices="byActivity" />
      <DonutCard :title="t('nav.projects')" :slices="byProject" />
    </div>
  </section>

  <section class="t-card" aria-labelledby="t-perday">
    <div class="mb-3 flex items-center justify-between gap-3">
      <h2 id="t-perday" class="t-h2">{{ t('dashboard.perDay') }}</h2>
      <span class="t-mut flex gap-3 text-xs">
        <span class="flex items-center gap-1.5"><span class="t-dot" style="background: var(--t-pri)" />{{ t('dashboard.hours') }}</span>
        <span class="flex items-center gap-1.5"><span class="t-dot" style="background: var(--t-mut)" />{{ t('dashboard.target') }}</span>
      </span>
    </div>
    <div class="flex gap-2">
      <div class="t-mut t-mono flex h-[200px] flex-col justify-between text-xs" aria-hidden="true">
        <span>{{ perDay.max }}</span><span>{{ perDay.max / 2 }}</span><span>0</span>
      </div>
      <ul class="grid flex-1 grid-cols-7 gap-2">
        <li v-for="d in perDay.days" :key="d.key" class="text-center">
          <div class="flex h-[200px] items-end justify-center gap-1" role="img" :aria-label="`${d.label}: ${format.number(d.hours)} h / ${format.number(d.target)} h`">
            <span class="w-2/5 max-w-5 rounded-t" style="background: var(--t-pri)" :style="{ height: `${(d.hours / perDay.max) * 100}%` }" />
            <span class="w-2/5 max-w-5 rounded-t opacity-50" style="background: var(--t-mut)" :style="{ height: `${(d.target / perDay.max) * 100}%` }" />
          </div>
          <div class="t-mut mt-1 text-xs">{{ d.label }}</div>
        </li>
      </ul>
    </div>
  </section>

  <div class="grid gap-3 min-[700px]:grid-cols-2">
    <section class="t-card">
      <h2 class="t-h2 mb-3">{{ t('dashboard.byProject') }}</h2>
      <BarList v-if="projectRows.length" :rows="projectRows" />
      <p v-else class="t-mut text-sm">{{ t('dashboard.noData') }}</p>
    </section>
    <section class="t-card">
      <h2 class="t-h2 mb-3">{{ t('dashboard.budgets') }}</h2>
      <BarList
        v-if="budgetRows.length"
        :rows="budgetRows.map((b) => ({ key: b.projectId, label: b.project?.name ?? '', value: `${settings.formatDuration(b.usedMs)} / ${settings.formatDuration(b.budgetMs)}`, pct: b.pct, color: b.color }))"
      />
      <p v-else class="t-mut text-sm">{{ t('dashboard.noBudgets') }}</p>
    </section>
  </div>

  <section class="t-card">
    <h2 class="t-h2 mb-3">{{ t('dashboard.costCentersMonth') }}</h2>
    <BarList v-if="costCenterRows.length" :rows="costCenterRows.map((c) => ({ key: c.key, label: c.label, value: settings.formatDuration(c.ms), pct: c.pct }))" />
    <p v-else class="t-mut text-sm">{{ t('dashboard.noCostCenters') }}</p>
  </section>
</template>
