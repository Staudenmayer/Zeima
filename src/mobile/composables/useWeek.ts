import { computed, type Ref } from 'vue'
import { useEntries } from '@/composables/useEntries'
import { useWorkDays } from '@/composables/useWorkDays'
import { toDateInput, weekDays } from '@/lib/time'
import { useTimerStore } from '@/stores/timer'
import { overlapMs } from '../lib/time'

/** Entries and work days of the week containing `day`, with live totals. */
export function useWeek(day: Ref<number>) {
  const timer = useTimerStore()
  const days = computed(() => weekDays(day.value))
  const range = computed(() => ({ from: days.value[0].from, to: days.value[6].to }))
  const { entries, reload, loading } = useEntries(range)
  const { byDate, holidayName } = useWorkDays(range)

  /** Newest last, as the timesheet lists them. */
  const entriesOn = (r: { from: number; to: number }) =>
    entries.value.filter((e) => e.startAt < r.to && (e.endAt ?? timer.now) > r.from).sort((a, b) => a.startAt - b.startAt)
  const totalMs = (r: { from: number; to: number }) => entries.value.reduce((sum, e) => sum + overlapMs(e, r, timer.now), 0)
  const targetMs = (from: number) => byDate(toDateInput(from))?.targetMs ?? 0

  return { days, range, entries, reload, loading, byDate, holidayName, entriesOn, totalMs, targetMs }
}
