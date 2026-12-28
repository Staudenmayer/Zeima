<!-- The timesheet: a day or a week, as a list or a calendar. -->
<script lang="ts">
import { ref } from 'vue'
import { startOfDay } from '@/lib/time'

// Kept while moving between pages.
const day = ref(startOfDay(Date.now()))
</script>

<script setup lang="ts">
import { useStorage } from '@vueuse/core'
import { Plus } from '@lucide/vue'
import { computed, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import type { TimeEntry } from '@/bindings'
import { useFormat } from '@/composables/useFormat'
import { useToday } from '@/composables/useToday'
import { absenceBands, workingWindow } from '@/lib/absenceItems'
import { type DayRange, addDays, dayRange, isoWeek, toDateInput, weekDays } from '@/lib/time'
import { useAccountStore } from '@/stores/account'
import { useSettingsStore } from '@/stores/settings'
import { useTimerStore } from '@/stores/timer'
import { useWorkspaceStore } from '@/stores/workspace'
import BottomSheet from '../components/BottomSheet.vue'
import DatePickerSheet from '../components/DatePickerSheet.vue'
import EmptyState from '../components/EmptyState.vue'
import EntryCard from '../components/EntryCard.vue'
import FabButton from '../components/FabButton.vue'
import LoadState from '../components/LoadState.vue'
import MeetingCard from '../components/MeetingCard.vue'
import PeriodNav from '../components/PeriodNav.vue'
import SegmentedControl from '../components/SegmentedControl.vue'
import TimeGrid from '../components/TimeGrid.vue'
import { openEntry, openMeeting } from '../composables/sheets'
import { useEntryView } from '../composables/useEntryView'
import { useIsTablet } from '../composables/useLayout'
import { useSwipe } from '../composables/useSwipe'
import { useMarkedDays, useTimesheet } from '../composables/useTimesheet'
import type { GridDay } from '../lib/grid'
import { occurrenceKey } from '../lib/meeting'
import { meetingColor } from '../lib/meetingColor'
import { overlapMs } from '../lib/time'
import { dayBlocks, minuteOfDay } from '../lib/timesheet'

/** Height of an hour; a block is never shorter than the 44 px a finger needs. */
const HOUR_PX = 56
const MIN_MINUTES = Math.ceil((46 / HOUR_PX) * 60)

const { t } = useI18n()
const format = useFormat()
const settings = useSettingsStore()
const timer = useTimerStore()
const account = useAccountStore()
const workspaces = useWorkspaceStore()
const view = useEntryView()
const tablet = useIsTablet()
const today = useToday()
watch(today, (now, before) => day.value === before && (day.value = now))

const layout = useStorage<'list' | 'calendar'>('touch.timesheet.layout', 'list')
const scopeChoice = useStorage<'day' | 'week'>('touch.timesheet.scope', 'week')
// The phone always has a week to pick a day from.
const scope = computed(() => (tablet.value ? scopeChoice.value : 'day'))

const week = computed(() => weekDays(day.value))
const range = computed(() => ({ from: week.value[0].from, to: week.value[6].to }))
const data = useTimesheet(range)

const entriesOn = (r: DayRange) =>
  data.entries.value.filter((e) => e.startAt < r.to && (e.endAt ?? timer.now) > r.from).sort((a, b) => a.startAt - b.startAt)
const meetingsOn = (r: DayRange) => data.meetings.value.filter((o) => o.startAt < r.to && o.endAt > r.from)
const totalMs = (r: DayRange) => data.entries.value.reduce((sum, e) => sum + overlapMs(e, r, timer.now), 0)
const dayName = (ms: number) => `${format.weekday(ms)} ${format.shortDate(ms)}`

/** A day's list: entries and meetings by start time, below what lasts all day. */
function listDay(r: DayRange) {
  const rows = [
    ...entriesOn(r).map((e) => ({ key: e.id, at: e.startAt, entry: e, meeting: null })),
    ...meetingsOn(r).map((o) => ({ key: occurrenceKey(o), at: o.startAt, entry: null, meeting: o })),
  ].sort((a, b) => a.at - b.at)
  return { from: r.from, notes: data.dayNotes(r), rows, total: totalMs(r) }
}
/** The chosen day, or on the tablet's week every day with something in it, newest first. */
const groups = computed(() => {
  if (scope.value === 'day') return [listDay(dayRange(day.value))]
  return week.value.map(listDay).filter((g) => g.rows.length || g.notes.length).reverse()
})
const nothing = computed(() => groups.value.every((g) => !g.rows.length && !g.notes.length))

function gridDay(r: DayRange): GridDay {
  const me = account.status.user?.id ?? ''
  const timed = [
    ...entriesOn(r).map((e) => ({ startAt: e.startAt, endAt: e.endAt ?? timer.now, entry: e, meeting: null })),
    ...meetingsOn(r).map((o) => ({ startAt: o.startAt, endAt: o.endAt, entry: null, meeting: o })),
  ]
  const blocks = dayBlocks(timed, r, MIN_MINUTES).map(({ item, ...pos }) => {
    const { entry, meeting } = item
    const times = `${format.time(item.startAt)}–${entry && entry.endAt === null ? '…' : format.time(item.endAt)}`
    return meeting
      ? { ...pos, key: occurrenceKey(meeting), title: meeting.meeting.title, sub: times, color: meetingColor(meeting, me), kind: 'meeting' as const, dim: meeting.myStatus === 'declined' }
      : { ...pos, key: entry!.id, title: view.title(entry!), sub: times, color: view.color(entry), kind: entry!.endAt === null ? ('running' as const) : ('entry' as const) }
  })
  const bands = absenceBands(data.absenceItems.value, r, workingWindow(r)).map((b) => ({
    key: b.item.id,
    start: minuteOfDay(b.from, r),
    end: minuteOfDay(b.to, r),
    color: b.item.color,
  }))
  return { from: r.from, label: `${format.weekday(r.from)} ${Number(toDateInput(r.from).slice(8))}`, total: settings.formatDuration(totalMs(r)), today: r.from === today.value, notes: data.dayNotes(r), bands, blocks }
}
const gridDays = computed(() => (scope.value === 'day' ? [dayRange(day.value)] : week.value).map(gridDay))

function openBlock(key: string) {
  const meeting = data.meetingsByKey.value.get(key)
  if (meeting) return openMeeting(meeting)
  const entry = data.entries.value.find((e: TimeEntry) => e.id === key)
  if (entry) openEntry(entry)
}

// Adding: a time entry, or in an organization also a meeting.
const adding = ref<{ day: number; times?: { startAt: number; endAt: number } } | null>(null)
const addOpen = computed({ get: () => adding.value !== null, set: (v) => !v && (adding.value = null) })
function add(at: number, minute?: number) {
  let times: { startAt: number; endAt: number } | undefined
  if (minute !== undefined) {
    // By the wall clock, so the tapped hour holds on days the clocks change.
    const startAt = new Date(at).setHours(0, minute, 0, 0)
    times = { startAt, endAt: startAt + 3_600_000 }
  }
  if (workspaces.inOrg) adding.value = { day: at, times }
  else addEntry(at, times)
}
function addEntry(at: number, times?: { startAt: number; endAt: number }) {
  adding.value = null
  openEntry(null, at, times ? { ...times, activityId: null, projectId: null, tagIds: [], note: '' } : undefined)
}
function addMeeting() {
  const a = adding.value!
  adding.value = null
  openMeeting(null, { day: a.day, times: a.times })
}

const thisWeek = computed(() => today.value >= range.value.from && today.value < range.value.to)
const byDay = computed(() => scope.value === 'day' && tablet.value)
const shift = (step: number) => (day.value = addDays(day.value, step * (byDay.value ? 1 : 7)))
const title = computed(() => (byDay.value ? format.day(day.value) : `${format.shortDate(range.value.from)} – ${format.longDate(week.value[6].from)}`))
const sub = computed(() => {
  const number = t('touch.weekNumber', { n: isoWeek(toDateInput(week.value[3].from)).week })
  return `${number} · ${settings.formatDuration(totalMs(byDay.value ? dayRange(day.value) : range.value))}`
})
const pill = computed(() => {
  if (byDay.value) return day.value === today.value ? null : t('timesheet.today')
  return thisWeek.value ? null : t('dashboard.thisWeek')
})

const picking = ref(false)
const marked = useMarkedDays()

// Sideways: the day strip moves by weeks, the content by what it shows.
const stripSwipe = useSwipe((step) => (day.value = addDays(day.value, step * 7)))
const bodySwipe = useSwipe((step) => (day.value = addDays(day.value, step * (scope.value === 'day' ? 1 : 7))))
</script>

<template>
  <div class="mx-auto grid grid-cols-[minmax(0,1fr)] gap-3" :class="{ 'max-w-2xl': tablet && layout === 'list' }">
    <PeriodNav
      :title="title"
      :sub="sub"
      :pill="pill"
      :prev-label="$t(byDay ? 'timesheet.previous' : 'touch.timesheet.previousWeek')"
      :next-label="$t(byDay ? 'timesheet.next' : 'touch.timesheet.nextWeek')"
      @prev="shift(-1)"
      @next="shift(1)"
      @pick="picking = true"
      @now="day = today"
    />

    <div class="grid gap-3" :class="{ 'grid-cols-2': tablet }">
      <SegmentedControl
        v-if="tablet"
        v-model="scopeChoice"
        :label="$t('touch.timesheet.range')"
        :options="[{ value: 'day', label: $t('timesheet.day') }, { value: 'week', label: $t('timesheet.week') }]"
      />
      <SegmentedControl
        v-model="layout"
        :label="$t('timesheet.show')"
        :options="[{ value: 'list', label: $t('touch.timesheet.list') }, { value: 'calendar', label: $t('timesheet.calendar') }]"
      />
    </div>

    <ul v-if="!tablet" class="t-strip" :aria-label="$t('timesheet.week')" v-on="stripSwipe">
      <li v-for="d in week" :key="d.from" class="min-w-0">
        <button type="button" class="t-strip-day" :aria-pressed="d.from === day" :aria-current="d.from === today ? 'date' : undefined" :aria-label="`${format.day(d.from)}, ${settings.formatDuration(totalMs(d))}`" @click="day = d.from">
          <span class="text-xs">{{ format.weekday(d.from) }}</span>
          <span class="text-[17px] font-semibold">{{ Number(toDateInput(d.from).slice(8)) }}</span>
          <span class="t-mono text-[11px] opacity-80">{{ settings.formatDuration(totalMs(d)) }}</span>
        </button>
      </li>
    </ul>

    <div class="t-swipe" v-on="bodySwipe">
      <LoadState :loading="data.loading.value" :error="data.error.value" @retry="data.reload">
        <TimeGrid
          v-if="layout === 'calendar'"
          :days="gridDays"
          :hour-px="HOUR_PX"
          :heads="scope === 'week'"
          @slot="add"
          @open="openBlock"
          @day="(d) => ((day = d), (scopeChoice = 'day'))"
        />
        <EmptyState v-else-if="nothing" :text="$t(scope === 'week' ? 'touch.timesheet.emptyWeek' : 'touch.timesheet.emptyDay')" />
        <div v-else class="grid gap-4">
          <section v-for="g in groups" :key="g.from" :aria-label="dayName(g.from)">
            <div class="mb-2 flex items-baseline justify-between gap-3">
              <h2 class="t-h2">{{ dayName(g.from) }}</h2>
              <span class="t-mono font-semibold">{{ settings.formatDuration(g.total) }}</span>
            </div>
            <ul class="grid gap-2">
              <li v-for="n in g.notes" :key="n.key" class="flex min-h-11 items-center gap-3 rounded-2xl px-3 py-2 text-sm" style="background: var(--t-card)">
                <span class="h-6 w-1.5 flex-none rounded-full" :style="{ background: n.color ?? 'var(--t-mut)' }" />
                <span class="min-w-0 flex-1">{{ n.label }}</span>
                <span class="t-mut flex-none text-xs">{{ $t(n.key.startsWith('h-') ? 'touch.timesheet.holiday' : 'touch.timesheet.absence') }}</span>
              </li>
              <li v-for="r in g.rows" :key="r.key">
                <EntryCard v-if="r.entry" :entry="r.entry" :compact="scope === 'week'" />
                <MeetingCard v-else-if="r.meeting" :occurrence="r.meeting" @click="openMeeting(r.meeting)" />
              </li>
            </ul>
            <p v-if="scope === 'day' && !g.rows.length" class="t-mut mt-3 text-center text-sm">{{ $t('touch.timesheet.emptyDay') }}</p>
          </section>
        </div>
      </LoadState>
    </div>

    <FabButton :icon="Plus" :label="$t('touch.timesheet.add')" @click="add(day)" />
    <DatePickerSheet v-model:open="picking" :title="$t('common.pickDate')" :model-value="day" :marked="marked.marked.value" @month="marked.load" @update:model-value="day = $event" />
    <BottomSheet v-model:open="addOpen" :title="$t('timesheet.whatToAdd')" :width="440">
      <div class="grid gap-3">
        <button type="button" class="t-btn" @click="addEntry(adding!.day, adding!.times)">{{ $t('timesheet.addKindEntry') }}</button>
        <button type="button" class="t-btn t-btn-plain" @click="addMeeting">{{ $t('timesheet.addKindMeeting') }}</button>
      </div>
    </BottomSheet>
  </div>
</template>

<style scoped>
.t-strip {
  display: grid;
  grid-template-columns: repeat(7, minmax(0, 1fr));
  gap: 2px;
  touch-action: pan-y;
}
.t-strip-day {
  display: flex;
  width: 100%;
  min-height: 68px;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  border: 1px solid var(--t-bd);
  border-radius: 14px;
  line-height: 20px;
}
.t-strip-day[aria-current='date'] {
  border-color: var(--t-pri);
}
.t-strip-day[aria-pressed='true'] {
  border-color: var(--t-pri);
  background: var(--t-pri);
  color: var(--t-onpri);
}
.t-swipe {
  min-height: 240px;
  touch-action: pan-y;
}
</style>
