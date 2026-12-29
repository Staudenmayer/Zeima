// The arithmetic of the touch timesheet: where blocks sit in a day, taps and swipes.
import { layoutLanes, type Lanes } from '@/lib/lanes'
import { type DayRange, toTimeInput } from '@/lib/time'

export const DAY_MINUTES = 24 * 60

/** Wall clock minutes of `ms` within `day`, cut at its midnights (DST-safe). */
export function minuteOfDay(ms: number, day: DayRange): number {
  if (ms <= day.from) return 0
  if (ms >= day.to) return DAY_MINUTES
  const [h, m] = toTimeInput(ms).split(':').map(Number)
  return h * 60 + m
}

export type Block<T> = { start: number; end: number; item: T } & Lanes

/**
 * The part of each item on `day` as a block in minutes, at least `minMinutes`
 * long so it can be tapped; blocks that overlap (on screen) sit side by side.
 */
export function dayBlocks<T extends { startAt: number; endAt: number }>(items: T[], day: DayRange, minMinutes: number): Block<T>[] {
  return layoutLanes(
    items
      .filter((i) => i.startAt < day.to && i.endAt >= day.from && (i.endAt > day.from || i.startAt >= day.from))
      .map((item) => {
        let start = minuteOfDay(item.startAt, day)
        const end = Math.min(DAY_MINUTES, Math.max(minuteOfDay(item.endAt, day), start + minMinutes))
        start = Math.min(start, end - minMinutes)
        return { start, end, item }
      }),
  )
}

/** The hours the calendar shows: the working day, widened until every block fits. */
export function hourWindow(spans: { start: number; end: number }[], from = 8, to = 18): { from: number; to: number } {
  return {
    from: Math.min(from, ...spans.map((s) => Math.floor(s.start / 60))),
    to: Math.max(to, ...spans.map((s) => Math.ceil(s.end / 60))),
  }
}

/** The minute of the day tapped at `offsetPx` below the first hour line, rounded down to `step`. */
export function slotAt(offsetPx: number, hourPx: number, fromHour: number, step = 30): number {
  const minute = fromHour * 60 + (offsetPx / hourPx) * 60
  return Math.min(DAY_MINUTES - step, Math.max(0, Math.floor(minute / step) * step))
}

/** -1 (back), 1 (forward) or 0 (not a sideways swipe): the finger moving left goes forward. */
export function swipeStep(dx: number, dy: number): -1 | 0 | 1 {
  if (Math.abs(dx) < 60 || Math.abs(dx) < Math.abs(dy) * 1.5) return 0
  return dx < 0 ? 1 : -1
}
