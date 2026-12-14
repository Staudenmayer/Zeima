import type { Absence, AddonTimelineItem, HalfDay } from '@/bindings'
import { type DayRange, addDays, fromInputs, toDateInput } from '@/lib/time'

// Absences and public holidays as read-only timeline items of the timesheet.

export const ABSENCES = 'zeima.absences'
export const HOLIDAYS = 'zeima.holidays'

/** The hours a working day is taken to cover: what a half day is half of. */
export const WORKING_HOURS = { first: 7, last: 20 } as const

/** Local `HH:MM` of a timed absence: start on the first day, end on the last. */
export interface AbsenceTimes {
  start: string
  end: string
}

/** The hour a working day is taken to start (see `WORKDAY_START` in `worktime.rs`). */
export const WORKDAY_START = '08:00'

/** The times of a timed absence; `null` for full and half days (twin of `Absence::times`). */
export function absenceTimes(a: Pick<Absence, 'startDate' | 'endDate' | 'halfDay' | 'startTime' | 'endTime'>): AbsenceTimes | null {
  if (a.halfDay || !a.startTime || !a.endTime) return null
  return a.startDate < a.endDate || a.startTime < a.endTime ? { start: a.startTime, end: a.endTime } : null
}

/** How much of a day with `plannedMs` of work a timed absence covers on `date` (0 to 1). */
export function timedShare(a: Pick<Absence, 'startDate' | 'endDate'>, times: AbsenceTimes, date: string, plannedMs: number): number {
  if (plannedMs <= 0) return 0
  const first = date === a.startDate
  const last = date === a.endDate
  if (!first && !last) return 1
  const windowStart = fromInputs(date, WORKDAY_START)
  let from = first ? fromInputs(date, times.start) : windowStart
  let to = last ? fromInputs(date, times.end) : windowStart + plannedMs
  // Over several days only the part inside the working day counts.
  if (!(first && last)) {
    from = Math.max(from, windowStart)
    to = Math.min(to, windowStart + plannedMs)
  }
  return Math.min(1, Math.max(0, to - from) / plannedMs)
}

export interface AbsenceItem extends AddonTimelineItem {
  halfDay: HalfDay | null
  times: AbsenceTimes | null
  /** Not yet approved. */
  requested: boolean
  /** Type, half day or time range and whether it is only requested. */
  chip: string
}

export interface AbsenceLabels {
  am: string
  pm: string
  /** Mark of a request, e.g. `(requested)`. */
  requested: string
  timeRange: (times: AbsenceTimes) => string
}

export const isAbsenceItem = (item: AddonTimelineItem): item is AbsenceItem => item.addonId === ABSENCES

function absencePart(a: Absence, labels: AbsenceLabels): string {
  const times = absenceTimes(a)
  if (times) return labels.timeRange(times)
  return a.halfDay ? labels[a.halfDay] : ''
}

export function absenceLabel(a: Absence, title: string, labels: AbsenceLabels): string {
  const part = absencePart(a, labels)
  const name = part ? `${title} · ${part}` : title
  return a.status === 'requested' ? `${name} ${labels.requested}` : name
}

function readOnlyItem(fields: Pick<AddonTimelineItem, 'addonId' | 'id' | 'title' | 'startAt' | 'endAt' | 'detail' | 'color'>): AddonTimelineItem {
  return { ...fields, allDay: true, activityId: null, projectId: null, tagIds: [], billable: false, costCenterId: null, note: '' }
}

export function absenceItem(a: Absence, title: string, color: string | null, labels: AbsenceLabels): AbsenceItem {
  const detail = [absencePart(a, labels), a.status === 'requested' ? labels.requested : '', a.note].filter(Boolean)
  return {
    ...readOnlyItem({
      addonId: ABSENCES,
      id: a.id,
      title,
      startAt: fromInputs(a.startDate, '00:00'),
      // The end date is inclusive.
      endAt: addDays(fromInputs(a.endDate, '00:00'), 1),
      detail: detail.join(' · ') || null,
      color,
    }),
    halfDay: a.halfDay,
    times: absenceTimes(a),
    requested: a.status === 'requested',
    chip: absenceLabel(a, title, labels),
  }
}

export function holidayItem(day: DayRange, name: string): AddonTimelineItem {
  return readOnlyItem({ addonId: HOLIDAYS, id: toDateInput(day.from), title: name, startAt: day.from, endAt: day.to, detail: null, color: null })
}

/** The working hours of a day, by the wall clock (DST-safe). */
export function workingWindow(day: DayRange): DayRange {
  const date = toDateInput(day.from)
  const at = (hour: number) => fromInputs(date, `${String(hour).padStart(2, '0')}:00`)
  return { from: at(WORKING_HOURS.first), to: at(WORKING_HOURS.last) }
}

/** The first (morning) or second (afternoon) half of a window. */
export function halfDayBand(window: DayRange, half: HalfDay): DayRange {
  const middle = (window.from + window.to) / 2
  return half === 'am' ? { from: window.from, to: middle } : { from: middle, to: window.to }
}

/**
 * The absences among `items` that cover only part of `day` (half days, the
 * first and last day of timed ones), each with that part. `window` is the
 * part of the day that half days split and longer timed absences run to.
 */
export function absenceBands(items: AddonTimelineItem[], day: DayRange, window: DayRange) {
  const date = toDateInput(day.from)
  return items
    .filter(isAbsenceItem)
    .filter((i) => i.startAt < day.to && i.endAt > day.from)
    .flatMap((item) => {
      if (item.halfDay) return [{ item, ...halfDayBand(window, item.halfDay) }]
      if (!item.times) return []
      // `startAt` and `endAt` are the midnights around the dates.
      const start = item.startAt >= day.from ? fromInputs(date, item.times.start) : null
      const end = item.endAt <= day.to ? fromInputs(date, item.times.end) : null
      if (start !== null && end !== null) return [{ item, from: start, to: end }]
      if (start !== null) return [{ item, from: start, to: start < window.to ? window.to : day.to }]
      if (end !== null) return [{ item, from: end > window.from ? window.from : day.from, to: end }]
      return []
    })
}
