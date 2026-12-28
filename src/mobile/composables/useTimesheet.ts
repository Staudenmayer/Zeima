// What the touch timesheet shows for a range: entries, absences, holidays and meetings.
import { computed, onScopeDispose, ref, watch, type Ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { commands, events, type MeetingOccurrence, type Range, type TimeEntry } from '@/bindings'
import { useAbsenceLabels, useAbsences } from '@/composables/useAbsences'
import { useWorkDays } from '@/composables/useWorkDays'
import { absenceItem, holidayItem } from '@/lib/absenceItems'
import { call, errorMessage } from '@/lib/ipc'
import { type DayRange, addDays, startOfMonth, startOfWeek, toDateInput } from '@/lib/time'
import { useWorkStore } from '@/stores/work'
import { useWorkspaceStore } from '@/stores/workspace'
import { occurrenceKey } from '../lib/meeting'

/** Reloads when data of one of the kinds changes, for as long as the caller lives. */
function onDataChanged(kinds: string[], reload: () => unknown) {
  const unlisten = events.dataChanged.listen((e) => {
    if (e.payload.kinds.some((k) => kinds.includes(k))) void reload()
  })
  onScopeDispose(() => void unlisten.then((fn) => fn()))
}

export function useTimesheet(range: Ref<Range>) {
  const { t } = useI18n()
  const work = useWorkStore()
  const workspaces = useWorkspaceStore()

  const entries = ref<TimeEntry[]>([])
  /** Nothing to show yet for this range. */
  const loading = ref(true)
  const error = ref('')
  let request = 0
  async function reload() {
    const mine = ++request
    try {
      const list = await call(commands.entryList(range.value))
      if (mine !== request) return
      entries.value = list
      error.value = ''
    } catch (err) {
      if (mine !== request) return
      entries.value = []
      error.value = errorMessage(err)
    }
    loading.value = false
  }
  watch(
    () => `${range.value.from}-${range.value.to}`,
    () => {
      loading.value = true
      void reload()
    },
    { immediate: true },
  )
  onDataChanged(['entry', 'project', 'tag'], reload)

  const meetings = ref<MeetingOccurrence[]>([])
  let meetingRequest = 0
  async function loadMeetings() {
    const mine = ++meetingRequest
    const list = workspaces.inOrg
      ? await call(commands.meetingsList(toDateInput(range.value.from), toDateInput(range.value.to - 1))).catch(() => [])
      : []
    if (mine === meetingRequest) meetings.value = list.filter((o) => !o.meeting.cancelled)
  }
  watch([() => `${range.value.from}-${range.value.to}`, () => workspaces.active?.id], loadMeetings, { immediate: true })
  onDataChanged(['timeline', 'work'], loadMeetings)

  const absences = useAbsences(range)
  const labels = useAbsenceLabels()
  const absenceItems = computed(() =>
    absences.value
      .filter((a) => a.status !== 'rejected')
      .map((a) => {
        const type = work.absenceTypesById.get(a.typeId)
        return absenceItem(a, type ? work.absenceTypeName(type) : t('nav.absences'), type?.color ?? null, labels.value)
      }),
  )

  const { byDate, holidayName } = useWorkDays(range)

  /** Holidays first, then absences: what belongs to the whole `day`. */
  function dayNotes(day: DayRange) {
    const name = holidayName(toDateInput(day.from)) ?? byDate(toDateInput(day.from))?.holiday
    const holiday = name ? [{ key: `h-${day.from}`, label: holidayItem(day, name).title, color: null as string | null }] : []
    const away = absenceItems.value
      .filter((i) => i.startAt < day.to && i.endAt > day.from)
      .map((i) => ({ key: `a-${i.id}`, label: i.chip, color: i.color }))
    return [...holiday, ...away]
  }

  const meetingsByKey = computed(() => new Map(meetings.value.map((o) => [occurrenceKey(o), o])))

  return { entries, loading, error, reload, meetings, meetingsByKey, absenceItems, dayNotes }
}

/** The days with entries in the month a date picker shows. */
export function useMarkedDays() {
  const marked = ref(new Set<string>())
  async function load(month: number) {
    const from = startOfWeek(startOfMonth(month))
    const list = await call(commands.entryList({ from, to: addDays(from, 42) })).catch(() => [])
    marked.value = new Set(list.map((e) => toDateInput(e.startAt)))
  }
  return { marked, load }
}
