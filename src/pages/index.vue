<script setup lang="ts">
import { computed, onScopeDispose, ref } from 'vue'
import { useIntervalFn } from '@vueuse/core'
import { useI18n } from 'vue-i18n'
import { Clock, Landmark, ListChecks, Target } from '@lucide/vue'
import { commands, events, type BudgetStatus, type Report } from '@/bindings'
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card'
import DonutChart, { type DonutSlice } from '@/components/time/DonutChart.vue'
import EmptyState from '@/components/time/EmptyState.vue'
import ProjectDot from '@/components/time/ProjectDot.vue'
import WeekChart from '@/components/time/WeekChart.vue'
import { useEntries } from '@/composables/useEntries'
import { useToday } from '@/composables/useToday'
import { useWorkDays } from '@/composables/useWorkDays'
import { useFormat } from '@/composables/useFormat'
import { call } from '@/lib/ipc'
import { taskStats } from '@/lib/taskStats'
import { hm, statusColor, STATUSES } from '@/lib/tasks'
import { HOUR, dayRange, parseDate, presetRange, startOfWeek, toDateInput, weekDays } from '@/lib/time'
import { costCenterLabel, useCostCentersStore } from '@/stores/costCenters'
import { useActivitiesStore } from '@/stores/activities'
import { useProjectsStore } from '@/stores/projects'
import { useSettingsStore } from '@/stores/settings'
import { useTagsStore } from '@/stores/tags'
import { useTasksStore } from '@/stores/tasks'
import { useTimerStore } from '@/stores/timer'
import { useWorkStore } from '@/stores/work'

definePage({ meta: { titleKey: 'nav.dashboard' } })

const { t } = useI18n()
const activities = useActivitiesStore()
const projects = useProjectsStore()
const settings = useSettingsStore()
const tags = useTagsStore()
const tasks = useTasksStore()
const timer = useTimerStore()
const work = useWorkStore()
const costCenters = useCostCentersStore()
const format = useFormat()

type Widget = 'stats' | 'tasks' | 'breakdown' | 'perDay' | 'projects' | 'budgets' | 'costCenters'
const widgets: Widget[] = ['stats', 'tasks', 'breakdown', 'perDay', 'projects', 'budgets', 'costCenters']

const today = useToday()
const days = computed(() => weekDays(today.value))
const week = computed(() => ({ from: days.value[0].from, to: days.value[6].to }))
const ranges = computed(() => [...days.value, week.value])

const { entries, summaries, reload } = useEntries(week, ranges)
const { byDate } = useWorkDays(week)
const todayWork = computed(() => byDate(toDateInput(today.value)))
const balanceMs = computed(() => (work.balance ? work.balance.untilYesterdayMs + work.balance.todayMs : 0))

// Budgets and this month's cost centers.
const budgets = ref<BudgetStatus[]>([])
const monthByCostCenter = ref<Report | null>(null)
async function loadExtras() {
  const month = presetRange('thisMonth', Date.now())
  const [b, r] = await Promise.all([
    call(commands.budgetList()).catch(() => []),
    call(
      commands.report({
        range: month,
        filter: { projectIds: [], tagIds: [], costCenterIds: [], billable: null },
        groupBy: ['costCenter'],
      }),
    ).catch(() => null),
  ])
  budgets.value = b
  monthByCostCenter.value = r
}
void loadExtras()
const unlisten = events.dataChanged.listen((e) => {
  if (e.payload.kinds.some((k) => k === 'entry' || k === 'project' || k === 'costCenter')) void loadExtras()
})
onScopeDispose(() => void unlisten.then((fn) => fn()))

// Running time grows; refresh totals every minute while tracking.
useIntervalFn(() => {
  if (timer.running) {
    void reload()
    void loadExtras()
  }
}, 60_000)

const budgetRows = computed(() =>
  budgets.value
    .map((b) => ({
      ...b,
      project: projects.byId.get(b.projectId),
      pct: b.budgetMs > 0 ? (b.usedMs / b.budgetMs) * 100 : 0,
    }))
    .sort((a, b) => b.pct - a.pct),
)

const costCenterRows = computed(() => {
  const rows = monthByCostCenter.value?.rows ?? []
  const total = Math.max(1, monthByCostCenter.value?.totalMs ?? 0)
  return rows.map((r) => ({
    key: r.key,
    label: r.key ? costCenterLabel(costCenters.byId.get(r.key)) || r.key : null,
    ms: r.ms,
    pct: (r.ms / total) * 100,
  }))
})

const todayIndex = computed(() => days.value.findIndex((d) => d.from === dayRange(today.value).from))
const todaySummary = computed(() => summaries.value[todayIndex.value])
const weekSummary = computed(() => summaries.value[7])

const chartDays = computed(() =>
  days.value.map((d) => {
    const day = byDate(toDateInput(d.from))
    return { label: format.weekday(d.from), hours: (day?.netMs ?? 0) / HOUR, target: (day?.targetMs ?? 0) / HOUR }
  }),
)

// This week's time split by activity, project and tag. An entry with several
// tags counts in full for each of them.
const breakdown = computed(() => {
  const none = 'var(--muted-foreground)'
  const maps = { activity: new Map<string, DonutSlice>(), project: new Map<string, DonutSlice>(), tag: new Map<string, DonutSlice>() }
  const add = (m: Map<string, DonutSlice>, key: string, label: string, color: string, ms: number) => {
    const slice = m.get(key) ?? { key, label, color, ms: 0 }
    slice.ms += ms
    m.set(key, slice)
  }
  for (const e of entries.value) {
    const ms = Math.min(e.endAt ?? timer.now, week.value.to) - Math.max(e.startAt, week.value.from)
    if (ms <= 0) continue
    const a = e.activityId ? activities.byId.get(e.activityId) : null
    const p = e.projectId ? projects.byId.get(e.projectId) : null
    add(maps.activity, a?.id ?? '_', a?.name ?? t('activities.none'), a?.color ?? none, ms)
    add(maps.project, p?.id ?? '_', p?.name ?? t('common.noProject'), p?.color ?? none, ms)
    const own = e.tagIds.map((id) => tags.byId.get(id)).filter((x) => x !== undefined)
    if (own.length === 0) add(maps.tag, '_', t('dashboard.untagged'), none, ms)
    for (const tag of own) add(maps.tag, tag.id, `#${tag.name}`, tag.color, ms)
  }
  const sorted = (m: Map<string, DonutSlice>) => [...m.values()].sort((a, b) => b.ms - a.ms)
  return [
    { key: 'activities', title: t('nav.activities'), slices: sorted(maps.activity) },
    { key: 'projects', title: t('nav.projects'), slices: sorted(maps.project) },
    { key: 'tags', title: t('nav.tags'), slices: sorted(maps.tag) },
  ]
})

// Task figures. The tasks store reloads itself on task and entry changes (see the backend plugin).
const taskNow = computed(() => Math.max(timer.now, tasks.loadedAt))
const tStats = computed(() => taskStats(tasks.all, taskNow.value, startOfWeek(today.value)))
const hasTasks = computed(() => tasks.all.some((x) => !x.archived))
const statusSegments = computed(() => {
  const total = STATUSES.reduce((sum, s) => sum + tStats.value.byStatus[s.value], 0) || 1
  return STATUSES.map((s) => ({
    ...s,
    n: tStats.value.byStatus[s.value],
    pct: (tStats.value.byStatus[s.value] / total) * 100,
  })).filter((s) => s.n > 0)
})
const taskTiles = computed(() => [
  { key: 'open', label: t('dashboard.tasksOpen'), value: tStats.value.open, bad: false },
  { key: 'progress', label: t('dashboard.tasksInProgress'), value: tStats.value.byStatus.progress, bad: false },
  { key: 'overdue', label: t('dashboard.tasksOverdue'), value: tStats.value.overdue, bad: tStats.value.overdue > 0 },
  { key: 'done', label: t('dashboard.tasksDoneWeek'), value: tStats.value.doneThisWeek, bad: false },
])

const byProject = computed(() => {
  const list = weekSummary.value?.byProject ?? []
  const max = Math.max(1, ...list.map((p) => p.ms))
  return list.map((p) => ({
    project: p.projectId ? projects.byId.get(p.projectId) : null,
    ms: p.ms,
    pct: (p.ms / max) * 100,
  }))
})
</script>

<template>
  <div class="@container">
  <div class="grid gap-4 @3xl:grid-cols-2 @6xl:grid-cols-3">
    <section
      v-for="w in widgets"
      :key="w"
      class="min-w-0"
      :class="w === 'stats' || w === 'tasks' || w === 'breakdown' ? 'col-span-full' : ''"
    >
      <template v-if="w === 'stats'">
        <div class="grid gap-4 @xl:grid-cols-3">
          <Card>
            <CardHeader>
              <CardDescription>{{ $t('dashboard.today') }} · {{ format.shortDate(today) }}</CardDescription>
              <CardTitle class="text-2xl tabular-nums @md:text-3xl @4xl:text-4xl">{{ settings.formatDuration(todayWork?.netMs ?? todaySummary?.totalMs ?? 0) }} h</CardTitle>
            </CardHeader>
            <CardContent class="text-sm text-muted-foreground">
              <template v-if="todayWork && todayWork.targetMs > 0">
                {{ $t('dashboard.ofTarget', { target: settings.formatDuration(todayWork.targetMs) }) }} ·
              </template>
              {{ $t('dashboard.entries', todaySummary?.entryCount ?? 0) }}
            </CardContent>
          </Card>
          <Card>
            <CardHeader>
              <CardDescription>{{ $t('work.balance') }}</CardDescription>
              <CardTitle
                class="text-2xl tabular-nums @md:text-3xl @4xl:text-4xl"
                :class="balanceMs < 0 ? 'text-amber-600 dark:text-amber-400' : ''"
              >{{ settings.formatSigned(balanceMs) }} h</CardTitle>
            </CardHeader>
            <CardContent class="text-sm text-muted-foreground">
              <template v-if="work.balance?.since">{{ $t('work.balanceSince', { date: format.longDate(parseDate(work.balance.since)) }) }}</template>
              <template v-else>–</template>
            </CardContent>
          </Card>
          <Card>
            <CardHeader>
              <CardDescription>{{ $t('dashboard.thisWeek') }}</CardDescription>
              <CardTitle class="text-2xl tabular-nums @md:text-3xl @4xl:text-4xl">{{ settings.formatDuration(weekSummary?.totalMs ?? 0) }} h</CardTitle>
            </CardHeader>
            <CardContent class="text-sm text-muted-foreground">
              {{ format.shortDate(week.from) }} – {{ format.shortDate(days[6].from) }}
            </CardContent>
          </Card>
        </div>
      </template>

      <Card v-else-if="w === 'tasks'">
        <CardHeader>
          <div class="flex items-baseline justify-between gap-2">
            <CardTitle>{{ $t('dashboard.tasks') }}</CardTitle>
            <RouterLink to="/tasks" class="text-xs text-muted-foreground hover:underline">{{ $t('dashboard.allTasks') }}</RouterLink>
          </div>
        </CardHeader>
        <CardContent>
          <EmptyState v-if="!hasTasks" :icon="ListChecks" :text="$t('dashboard.noTasks')" />
          <div v-else class="grid gap-5">
            <div class="grid grid-cols-2 gap-3 @2xl:grid-cols-4">
              <div v-for="tile in taskTiles" :key="tile.key" class="min-w-0 rounded-lg border p-3">
                <div class="truncate text-xs text-muted-foreground">{{ tile.label }}</div>
                <div
                  class="text-2xl font-semibold tabular-nums @md:text-3xl"
                  :class="tile.bad ? 'text-destructive' : ''"
                >{{ tile.value }}</div>
              </div>
            </div>
            <div class="grid gap-2">
              <div class="flex h-2.5 overflow-hidden rounded-full bg-muted" role="img" :aria-label="$t('dashboard.tasks')">
                <div
                  v-for="seg in statusSegments"
                  :key="seg.value"
                  :style="{ width: `${seg.pct}%`, backgroundColor: statusColor(seg.value) }"
                />
              </div>
              <ul class="flex flex-wrap gap-x-4 gap-y-1 text-xs text-muted-foreground">
                <li v-for="seg in statusSegments" :key="seg.value" class="flex items-center gap-1.5">
                  <span class="size-2 rounded-full" :style="{ backgroundColor: seg.color }" />
                  {{ $t(`tasks.statuses.${seg.value}`) }}
                  <span class="tabular-nums">{{ seg.n }}</span>
                </li>
              </ul>
              <div class="text-xs text-muted-foreground">{{ $t('dashboard.tasksTracked', { time: hm(tStats.trackedOpenSecs) }) }}</div>
            </div>
          </div>
        </CardContent>
      </Card>

      <template v-else-if="w === 'breakdown'">
        <div class="grid gap-4 @xl:grid-cols-2 @4xl:grid-cols-3">
          <Card v-for="chart in breakdown" :key="chart.key">
            <CardHeader>
              <div class="flex items-baseline justify-between gap-2">
                <CardTitle>{{ chart.title }}</CardTitle>
                <span class="text-xs tabular-nums text-muted-foreground">
                  {{ settings.formatDuration(chart.slices.reduce((sum, s) => sum + s.ms, 0)) }} h
                </span>
              </div>
            </CardHeader>
            <CardContent>
              <EmptyState v-if="chart.slices.length === 0" :icon="Clock" :text="$t('dashboard.noData')" />
              <DonutChart v-else :slices="chart.slices" :label="chart.title" :format-duration="settings.formatDuration" />
            </CardContent>
          </Card>
        </div>
      </template>

      <template v-else-if="w === 'perDay'">
        <Card class="h-full">
          <CardHeader>
            <CardTitle>{{ $t('dashboard.perDay') }}</CardTitle>
          </CardHeader>
          <CardContent>
            <WeekChart :days="chartDays" />
          </CardContent>
        </Card>
      </template>

      <template v-else-if="w === 'projects'">
        <Card class="h-full">
          <CardHeader>
            <CardTitle>{{ $t('dashboard.byProject') }}</CardTitle>
          </CardHeader>
          <CardContent>
            <EmptyState v-if="byProject.length === 0" :icon="Clock" :text="$t('dashboard.noData')" />
            <ul v-else class="grid gap-3">
              <li v-for="row in byProject" :key="row.project?.id ?? 'none'" class="grid gap-1">
                <div class="flex items-center justify-between gap-2 text-sm">
                  <ProjectDot :project="row.project" />
                  <span class="tabular-nums text-muted-foreground">{{ settings.formatDuration(row.ms) }} h</span>
                </div>
                <div class="h-1.5 overflow-hidden rounded-full bg-muted">
                  <div
                    class="h-full rounded-full"
                    :style="{ width: `${row.pct}%`, backgroundColor: row.project?.color ?? 'var(--muted-foreground)' }"
                  />
                </div>
              </li>
            </ul>
          </CardContent>
        </Card>
      </template>

      <Card v-else-if="w === 'budgets'" class="h-full">
        <CardHeader>
          <CardTitle>{{ $t('dashboard.budgets') }}</CardTitle>
        </CardHeader>
        <CardContent>
          <EmptyState v-if="budgetRows.length === 0" :icon="Target" :text="$t('dashboard.noBudgets')" />
          <ul v-else class="grid gap-3">
            <li v-for="b in budgetRows" :key="b.projectId" class="grid gap-1">
              <div class="flex items-center justify-between gap-2 text-sm">
                <ProjectDot :project="b.project" />
                <span class="shrink-0 tabular-nums text-muted-foreground">
                  {{ settings.formatDuration(b.usedMs) }} / {{ settings.formatDuration(b.budgetMs) }} h
                  · {{ $t(`projects.periods.${b.period}`) }}
                </span>
              </div>
              <div class="h-1.5 overflow-hidden rounded-full bg-muted">
                <div
                  class="h-full rounded-full"
                  :class="b.pct >= 100 ? 'bg-red-500' : b.pct >= b.warnPct ? 'bg-amber-500' : 'bg-primary/70'"
                  :style="{ width: `${Math.min(100, b.pct)}%` }"
                />
              </div>
            </li>
          </ul>
        </CardContent>
      </Card>

      <Card v-else-if="w === 'costCenters'" class="h-full">
        <CardHeader>
          <CardTitle>{{ $t('dashboard.costCentersMonth') }}</CardTitle>
        </CardHeader>
        <CardContent>
          <EmptyState v-if="costCenters.all.length === 0" :icon="Landmark" :text="$t('dashboard.noCostCenters')"></EmptyState>
          <EmptyState v-else-if="costCenterRows.length === 0" :icon="Clock" :text="$t('dashboard.noData')" />
          <ul v-else class="grid gap-3">
            <li v-for="row in costCenterRows" :key="row.key ?? 'none'" class="grid gap-1">
              <div class="flex items-center justify-between gap-2 text-sm">
                <span class="truncate" :class="row.label ? '' : 'text-muted-foreground'">{{ row.label ?? $t('reports.noCostCenter') }}</span>
                <span class="shrink-0 tabular-nums text-muted-foreground">
                  {{ settings.formatDuration(row.ms) }} h · {{ Math.round(row.pct) }} %
                </span>
              </div>
              <div class="h-1.5 overflow-hidden rounded-full bg-muted">
                <div class="h-full rounded-full bg-primary/70" :style="{ width: `${row.pct}%` }" />
              </div>
            </li>
          </ul>
        </CardContent>
      </Card>
    </section>
  </div>
  </div>
</template>
