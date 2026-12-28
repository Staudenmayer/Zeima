// Ranges and rows of the touch report; the numbers themselves come from `commands.report`.
import type { ReportRow, TimeEntry } from '@/bindings'
import { type DayRange, addDays, addMonths, dayRange, startOfDay, startOfMonth, toDateInput, weekDays } from '@/lib/time'

export type ReportMode = 'week' | 'month'

export function reportRange(mode: ReportMode, anchor: number): DayRange {
  if (mode === 'week') {
    const days = weekDays(anchor)
    return { from: days[0].from, to: days[6].to }
  }
  const from = startOfMonth(anchor)
  return { from, to: addMonths(from, 1) }
}

export const shiftAnchor = (mode: ReportMode, anchor: number, step: number) =>
  mode === 'week' ? addDays(anchor, 7 * step) : addMonths(startOfMonth(anchor), step)

/** Every day of the range with the time the report's `day` grouping gave it. */
export function dayBars(rows: ReportRow[], range: DayRange): { date: string; from: number; ms: number }[] {
  const byKey = new Map(rows.map((r) => [r.key, r.ms]))
  const out = []
  for (let d = range.from; d < range.to; d = addDays(d, 1)) {
    const date = toDateInput(d)
    out.push({ date, from: dayRange(d).from, ms: byKey.get(date) ?? 0 })
  }
  return out
}

/** Entries by the day they start on (inside the range), newest first. */
export function entriesByDay(entries: TimeEntry[], range: DayRange): { day: number; entries: TimeEntry[] }[] {
  const map = new Map<number, TimeEntry[]>()
  for (const e of [...entries].sort((a, b) => a.startAt - b.startAt)) {
    const day = startOfDay(Math.max(e.startAt, range.from))
    map.set(day, [...(map.get(day) ?? []), e])
  }
  return [...map].sort((a, b) => b[0] - a[0]).map(([day, list]) => ({ day, entries: list }))
}

export const percent = (ms: number, total: number) => (total > 0 ? Math.round((ms / total) * 100) : 0)
