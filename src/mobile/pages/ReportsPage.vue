<!-- The report of a week or month: the desktop report's numbers, summarized or entry by entry. -->
<script lang="ts">
import { ref } from 'vue'
import { startOfDay } from '@/lib/time'
import type { ReportMode } from '../lib/report'

// Kept while moving between pages.
const mode = ref<ReportMode>('week')
const anchor = ref(startOfDay(Date.now()))
</script>

<script setup lang="ts">
import { useIntervalFn } from '@vueuse/core'
import { Download, FileSpreadsheet, FileText } from '@lucide/vue'
import { computed, onScopeDispose, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { toast } from 'vue-sonner'
import { commands, events, type ExportFormat, type Report, type ReportGroup, type ReportQuery, type ReportRow } from '@/bindings'
import { useFormat } from '@/composables/useFormat'
import { useReportLabels } from '@/composables/useReportLabels'
import { useReportsState } from '@/composables/useReportsState'
import { useToday } from '@/composables/useToday'
import { call, errorMessage } from '@/lib/ipc'
import { addDays, isoWeek, toDateInput } from '@/lib/time'
import { useSettingsStore } from '@/stores/settings'
import { useTimerStore } from '@/stores/timer'
import BottomSheet from '../components/BottomSheet.vue'
import DatePickerSheet from '../components/DatePickerSheet.vue'
import EmptyState from '../components/EmptyState.vue'
import EntryCard from '../components/EntryCard.vue'
import FabButton from '../components/FabButton.vue'
import LoadState from '../components/LoadState.vue'
import PeriodNav from '../components/PeriodNav.vue'
import SegmentedControl from '../components/SegmentedControl.vue'
import { useIsTablet } from '../composables/useLayout'
import { useSwipe } from '../composables/useSwipe'
import { useMarkedDays } from '../composables/useTimesheet'
import { dayBars, entriesByDay, percent, reportRange, shiftAnchor } from '../lib/report'
import { overlapMs } from '../lib/time'

const { t } = useI18n()
const format = useFormat()
const settings = useSettingsStore()
const timer = useTimerStore()
const labels = useReportLabels()
const tablet = useIsTablet()
const today = useToday()
watch(today, (now, before) => anchor.value === before && (anchor.value = now))

// Summary or entries is remembered with the desktop's report settings; touch has no filters.
const { state } = useReportsState(computed(() => false))
const tab = computed({ get: () => (state.value.view === 'entries' ? 'entries' : 'summary'), set: (v) => (state.value.view = v) })

const range = computed(() => reportRange(mode.value, anchor.value))
const query = (group: ReportGroup): ReportQuery => ({ range: range.value, filter: { projectIds: [], tagIds: [], costCenterIds: [], billable: null }, groupBy: [group] })

const reports = ref<{ key: string; day: Report; project: Report; activity: Report } | null>(null)
const error = ref('')
let request = 0
async function reload() {
  const mine = ++request
  const key = `${range.value.from}-${range.value.to}`
  try {
    const [day, project, activity] = await Promise.all((['day', 'project', 'activity'] as const).map((g) => call(commands.report(query(g)))))
    if (mine !== request) return
    reports.value = { key, day, project, activity }
    error.value = ''
  } catch (err) {
    if (mine === request) error.value = errorMessage(err)
  }
}
watch(() => `${range.value.from}-${range.value.to}`, reload, { immediate: true })
useIntervalFn(() => timer.running && void reload(), 60_000)
const unlisten = events.dataChanged.listen((e) => {
  if (e.payload.kinds.some((k) => k === 'entry' || k === 'activity' || k === 'project' || k === 'tag' || k === 'costCenter')) void reload()
})
onScopeDispose(() => void unlisten.then((fn) => fn()))
const loading = computed(() => reports.value?.key !== `${range.value.from}-${range.value.to}`)

const total = computed(() => reports.value?.day.totalMs ?? 0)
const bars = computed(() => {
  const list = dayBars(reports.value?.day.rows ?? [], range.value)
  const max = Math.max(1, ...list.map((b) => b.ms))
  return list.map((b, i) => ({
    ...b,
    pct: (b.ms / max) * 100,
    today: b.from === today.value,
    // A month has room for every fifth date only.
    label: mode.value === 'week' ? format.weekday(b.from) : i % 5 === 0 ? String(i + 1) : '',
  }))
})
const groups = computed(() => entriesByDay(reports.value?.day.entries ?? [], range.value))
const dayTotal = (day: number) => {
  const next = addDays(day, 1)
  return (reports.value?.day.entries ?? []).reduce((sum, e) => sum + overlapMs(e, { from: day, to: next }, timer.now), 0)
}
const shares = (group: 'project' | 'activity', rows: ReportRow[]) =>
  [...rows]
    .sort((a, b) => b.ms - a.ms)
    .map((r) => ({
      key: r.key ?? '_',
      label: labels.label(group, r.key),
      color: labels.color(group, r.key),
      value: settings.formatDuration(r.ms),
      pct: percent(r.ms, total.value),
    }))
const breakdowns = computed(() => [
  { title: t('touch.reports.byProject'), rows: shares('project', reports.value?.project.rows ?? []) },
  ...(tablet.value ? [{ title: t('touch.reports.byActivity'), rows: shares('activity', reports.value?.activity.rows ?? []) }] : []),
])

const last = computed(() => addDays(range.value.to, -1))
const current = computed(() => today.value >= range.value.from && today.value < range.value.to)
const weekName = computed(() => t('touch.weekNumber', { n: isoWeek(toDateInput(addDays(range.value.from, 3))).week }))
const title = computed(() => (mode.value === 'month' ? format.monthYear(range.value.from) : format.dateRange(range.value.from, last.value)))
const sub = computed(() => (mode.value === 'month' ? `${format.shortDate(range.value.from)} – ${format.shortDate(last.value)}` : weekName.value))
const heading = computed(() => {
  if (mode.value === 'month') return current.value ? t('reports.periods.thisMonth') : format.monthYear(range.value.from)
  return current.value ? t('reports.periods.thisWeek') : weekName.value
})
const shift = (step: number) => (anchor.value = shiftAnchor(mode.value, anchor.value, step))
const swipe = useSwipe(shift)
const picking = ref(false)
const marked = useMarkedDays()

// Export: the desktop's formats, through the same command.
const exportOpen = ref(false)
const exporting = ref(false)
const exportError = ref('')
watch(exportOpen, () => (exportError.value = ''))
const FORMATS: { value: ExportFormat; label: string }[] = [
  { value: 'xlsx', label: 'reports.exportXlsx' },
  { value: 'csvEntries', label: 'reports.exportCsvEntries' },
  { value: 'csvSummary', label: 'reports.exportCsvSummary' },
  { value: 'csvDays', label: 'reports.exportCsvDays' },
]
async function exportAs(fmt: ExportFormat) {
  exporting.value = true
  exportError.value = ''
  try {
    // The three CSVs would otherwise be offered under one name.
    const kind = { xlsx: '', csvEntries: 'entries', csvSummary: 'summary', csvDays: 'days' }[fmt]
    const stem = `${t('nav.reports').toLowerCase()}-${toDateInput(range.value.from)}-${toDateInput(last.value)}${kind && `-${t(`touch.reports.file.${kind}`)}`}`
    const path = await call(commands.reportExport(query('project'), fmt, stem))
    if (!path) return
    exportOpen.value = false
    // Android answers with a `content://` address, which says nothing to anybody.
    toast.success(path.startsWith('content:') ? t('touch.reports.saved') : t('reports.exported', { path }))
  } catch (err) {
    exportError.value = errorMessage(err)
  } finally {
    exporting.value = false
  }
}
</script>

<template>
  <div class="mx-auto grid max-w-3xl grid-cols-[minmax(0,1fr)] gap-3">
    <PeriodNav
      :title="title"
      :sub="sub"
      :pill="current ? null : $t('touch.reports.now')"
      :prev-label="$t('timesheet.previous')"
      :next-label="$t('timesheet.next')"
      @prev="shift(-1)"
      @next="shift(1)"
      @pick="picking = true"
      @now="anchor = today"
    />
    <div class="grid gap-2" :class="tablet ? 'grid-cols-2 gap-3' : 'grid-cols-[minmax(0,1fr)_minmax(0,1.3fr)]'">
      <SegmentedControl v-model="mode" :label="$t('touch.reports.period')" :options="[{ value: 'week', label: $t('timesheet.week') }, { value: 'month', label: $t('touch.reports.month') }]" />
      <SegmentedControl v-model="tab" :label="$t('timesheet.show')" :options="[{ value: 'summary', label: $t('reports.summary') }, { value: 'entries', label: $t('reports.entries') }]" />
    </div>

    <div class="t-swipe" v-on="swipe">
      <LoadState :loading="loading" :error="error" @retry="reload">
        <template v-if="tab === 'summary'">
          <section class="t-panel" :aria-label="heading">
            <div class="flex flex-wrap items-baseline justify-between gap-x-3">
              <h2 class="t-mut">{{ heading }}</h2>
              <span class="t-mono text-[32px] leading-10 font-semibold">{{ settings.formatDuration(total) }}</span>
            </div>
            <p class="t-mut text-sm">
              {{ $t('touch.reports.billable', { time: settings.formatDuration(reports!.day.billableMs) }) }} ·
              {{ $t('touch.reports.entryCount', { n: reports!.day.entryCount }, reports!.day.entryCount) }}
            </p>
            <ul class="mt-4 flex items-end" :class="mode === 'week' ? 'gap-2' : 'gap-px'">
              <li v-for="b in bars" :key="b.date" class="min-w-0 flex-1 text-center" :aria-label="`${format.day(b.from)}: ${settings.formatDuration(b.ms)}`">
                <div class="flex flex-col justify-end" :class="tablet ? 'h-[200px]' : 'h-[124px]'" aria-hidden="true">
                  <span v-if="mode === 'week'" class="t-mono t-mut mb-1 text-[11px] leading-4">{{ b.ms ? settings.formatDuration(b.ms) : '–' }}</span>
                  <span class="t-bar" :class="{ 't-bar-today': b.today }" :style="{ height: `calc((100% - 20px) * ${b.pct / 100} + 3px)` }" />
                </div>
                <div class="t-mut mt-1 h-4 text-[11px] leading-4 whitespace-nowrap" aria-hidden="true">{{ b.label }}</div>
              </li>
            </ul>
          </section>

          <EmptyState v-if="!reports!.day.entryCount" class="mt-4" :text="$t('reports.empty')" />
          <div v-else class="mt-5 grid gap-5" :class="{ 'grid-cols-2': tablet }">
            <section v-for="s in breakdowns" :key="s.title" class="min-w-0">
              <h2 class="t-h2 mb-2">{{ s.title }}</h2>
              <ul class="grid gap-3">
                <li v-for="r in s.rows" :key="r.key">
                  <div class="flex items-center gap-2">
                    <span v-if="r.color" class="t-dot" :style="{ background: r.color }" />
                    <span class="min-w-0 flex-1 truncate">{{ r.label }}</span>
                    <span class="t-mono font-semibold">{{ r.value }}</span>
                    <span class="t-mut w-10 text-right text-sm">{{ r.pct }}%</span>
                  </div>
                  <div class="t-track mt-1" aria-hidden="true"><span :style="{ width: `${r.pct}%`, background: r.color }" /></div>
                </li>
              </ul>
            </section>
          </div>
        </template>

        <template v-else>
          <EmptyState v-if="!groups.length" :text="$t('reports.empty')" />
          <div v-else class="grid gap-4">
            <section v-for="g in groups" :key="g.day" :aria-label="format.day(g.day)">
              <div class="mb-2 flex items-baseline justify-between gap-3">
                <h2 class="t-h2">{{ format.weekday(g.day) }} {{ format.shortDate(g.day) }}</h2>
                <span class="t-mono font-semibold">{{ settings.formatDuration(dayTotal(g.day)) }}</span>
              </div>
              <ul class="grid gap-2">
                <li v-for="e in g.entries" :key="e.id"><EntryCard :entry="e" /></li>
              </ul>
            </section>
          </div>
        </template>
      </LoadState>
    </div>

    <FabButton :icon="Download" :label="$t('reports.export')" @click="exportOpen = true" />
    <DatePickerSheet v-model:open="picking" :title="$t('common.pickDate')" :model-value="anchor" :marked="marked.marked.value" @month="marked.load" @update:model-value="anchor = $event" />
    <BottomSheet v-model:open="exportOpen" :title="$t('reports.export')" :description="title" :width="440">
      <p v-if="exportError" class="mb-3 text-sm" role="alert" style="color: var(--t-danger)">{{ exportError }}</p>
      <div class="grid gap-2">
        <button v-for="f in FORMATS" :key="f.value" type="button" class="t-btn t-btn-plain !justify-start text-left" :disabled="exporting" @click="exportAs(f.value)">
          <component :is="f.value === 'xlsx' ? FileSpreadsheet : FileText" :size="20" class="flex-none" />
          {{ $t(f.label) }}
        </button>
      </div>
    </BottomSheet>
  </div>
</template>

<style scoped>
.t-swipe {
  min-height: 240px;
  touch-action: pan-y;
}
.t-bar {
  display: block;
  flex: none;
  border-radius: 6px 6px 3px 3px;
  background: color-mix(in srgb, var(--t-pri) 40%, var(--t-card));
}
.t-bar-today {
  background: var(--t-pri);
}
</style>
