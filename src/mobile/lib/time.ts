import { addDays, startOfMonth, startOfWeek, toDateInput } from '@/lib/time'

const DAY_MINUTES = 24 * 60

/** `HH:MM` moved by `delta` minutes, kept within the day. */
export function stepTime(hhmm: string, delta: number): string {
  const [h, m] = hhmm.split(':').map(Number)
  const at = Number.isFinite(h) && Number.isFinite(m) ? h * 60 + m : 0
  const next = Math.min(DAY_MINUTES - 1, Math.max(0, at + delta))
  return `${String(Math.floor(next / 60)).padStart(2, '0')}:${String(next % 60).padStart(2, '0')}`
}

/** Six weeks of days (00:00) covering the month of `month`, starting on the week start day. */
export function monthGrid(month: number): { ms: number; date: string; inMonth: boolean }[] {
  const first = startOfMonth(month)
  const start = startOfWeek(first)
  const prefix = toDateInput(first).slice(0, 7)
  return Array.from({ length: 42 }, (_, i) => {
    const ms = addDays(start, i)
    const date = toDateInput(ms)
    return { ms, date, inMonth: date.startsWith(prefix) }
  })
}

/** Milliseconds of an entry inside `[from, to)`; a running one counts up to `now`. */
export function overlapMs(entry: { startAt: number; endAt: number | null }, range: { from: number; to: number }, now: number): number {
  return Math.max(0, Math.min(entry.endAt ?? now, range.to) - Math.max(entry.startAt, range.from))
}
