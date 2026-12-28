// The meeting rules of the desktop's `MeetingForm` / `MeetingDetails`, for the touch sheet.
import type { Meeting, MeetingOccurrence } from '@/bindings'
import type { EntryDraft } from '@/composables/useEntryForm'
import { addDays, daysBetween, fromInputs, parseDate, toDateInput, weekday } from '@/lib/time'

export type Repeat = 'none' | 'daily' | 'weekly'
export const WEEKDAY_CODES = ['MO', 'TU', 'WE', 'TH', 'FR', 'SA', 'SU']

/** Weekday of a `YYYY-MM-DD` date, 0 = Monday. */
export const weekdayOf = (date: string) => (weekday(parseDate(date)) + 6) % 7

/** The first date on or after `date` that falls on one of the weekdays. */
export function firstOn(date: string, weekdays: number[]): string {
  if (weekdays.length === 0) return date
  let ms = parseDate(date)
  for (let i = 0; i < 7 && !weekdays.includes(weekdayOf(toDateInput(ms))); i++) ms = addDays(ms, 1)
  return toDateInput(ms)
}

export function repeatRule(repeat: Repeat, weekdays: number[], count: number): string | null {
  if (repeat === 'none') return null
  const n = count > 0 ? `;COUNT=${Math.round(count)}` : ''
  if (repeat === 'weekly') return `FREQ=WEEKLY;BYDAY=${[...weekdays].sort().map((i) => WEEKDAY_CODES[i]).join(',')}${n}`
  return `FREQ=DAILY${n}`
}

export function parseRule(rrule: string | null, date: string): { repeat: Repeat; weekdays: number[]; count: number } {
  const f = /FREQ=(\w+)/.exec(rrule ?? '')?.[1]?.toLowerCase()
  const list = /BYDAY=([A-Z,]+)/.exec(rrule ?? '')?.[1]?.split(',').map((d) => WEEKDAY_CODES.indexOf(d)).filter((i) => i >= 0)
  return {
    repeat: f === 'daily' || f === 'weekly' ? f : 'none',
    weekdays: list?.length ? list : [weekdayOf(date)],
    count: Number(/COUNT=(\d+)/.exec(rrule ?? '')?.[1] ?? 0),
  }
}

/**
 * Start and end of the (first) meeting: a weekly one starts on the first chosen
 * weekday from the date on and keeps its length; an end not after the start is an hour.
 */
export function meetingTimes(f: { date: string; endDate: string; start: string; end: string; repeat: Repeat; weekdays: number[] }) {
  const first = f.repeat === 'weekly' ? firstOn(f.date, f.weekdays) : f.date
  const endDate = f.endDate && f.endDate >= f.date ? f.endDate : f.date
  const last = toDateInput(addDays(parseDate(first), daysBetween(parseDate(f.date), parseDate(endDate))))
  const startAt = fromInputs(first, f.start)
  const endAt = fromInputs(last, f.end)
  return { startAt, endAt: endAt > startAt ? endAt : startAt + 3_600_000 }
}

/** The person is asked to this meeting (not its organizer) and it is on. */
export const canAnswer = (o: MeetingOccurrence, me: string) => !o.meeting.cancelled && o.meeting.attendeeIds.includes(me)
/** Only the organizer changes a meeting. */
export const canEdit = (m: Meeting, me: string) => !m.cancelled && m.userId === me

/** "Track this event": the values of a new entry for one date of a meeting. */
export function trackDraft(o: MeetingOccurrence): EntryDraft {
  const m = o.meeting
  return {
    startAt: o.startAt,
    endAt: o.endAt,
    activityId: m.activityId,
    projectId: m.projectId,
    tagIds: m.tagIds,
    note: m.title,
    billable: m.billable,
    costCenterId: m.costCenterId,
  }
}

export const occurrenceKey = (o: MeetingOccurrence) => `${o.meeting.id}@${o.startAt}`
