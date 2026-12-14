import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import type { Absence } from '@/bindings'
import { absenceBands, absenceItem, absenceTimes, halfDayBand, timedShare, workingWindow } from '@/lib/absenceItems'
import { HOUR, dayRange, parseDate, setTimeZone } from '@/lib/time'

const labels = { am: 'Morning', pm: 'Afternoon', requested: '(requested)', timeRange: (t: { start: string; end: string }) => `${t.start}–${t.end}` }
const absence = (over: Partial<Absence> = {}): Absence => ({
  id: 'a',
  userId: 'u',
  typeId: 't',
  startDate: '2026-06-01',
  endDate: '2026-06-01',
  halfDay: null,
  status: 'approved',
  note: '',
  decidedBy: null,
  decisionNote: '',
  ...over,
})

beforeEach(() => setTimeZone('Europe/Vienna'))
afterEach(() => setTimeZone(undefined))

describe('absenceItem', () => {
  it('marks requests and half days', () => {
    const item = absenceItem(absence({ halfDay: 'pm', status: 'requested', note: 'doctor' }), 'Sick leave', null, labels)
    expect(item).toMatchObject({ requested: true, halfDay: 'pm', chip: 'Sick leave · Afternoon (requested)', detail: 'Afternoon · (requested) · doctor', allDay: true })
    const approved = absenceItem(absence(), 'Vacation', '#fff', labels)
    expect(approved).toMatchObject({ requested: false, halfDay: null, chip: 'Vacation', detail: null, color: '#fff' })
  })

  it('covers several days up to the end of the last one', () => {
    const item = absenceItem(absence({ endDate: '2026-06-03' }), 'Vacation', null, labels)
    expect(item.startAt).toBe(parseDate('2026-06-01'))
    expect(item.endAt).toBe(parseDate('2026-06-04'))
  })
})

describe('half-day bands', () => {
  // Read after `beforeEach` has set the time zone, not when the file is collected.
  let day: ReturnType<typeof dayRange>
  beforeEach(() => {
    day = dayRange(parseDate('2026-06-01'))
  })

  it('splits the working window in two', () => {
    const window = workingWindow(day)
    expect(window).toEqual({ from: day.from + 7 * HOUR, to: day.from + 20 * HOUR })
    expect(halfDayBand(window, 'am')).toEqual({ from: window.from, to: day.from + 13.5 * HOUR })
    expect(halfDayBand(window, 'pm')).toEqual({ from: day.from + 13.5 * HOUR, to: window.to })
  })

  it('keeps the wall clock on a DST day', () => {
    // 2026-03-29: 02:00 is skipped, so 07:00 is six hours after midnight.
    const dst = dayRange(parseDate('2026-03-29'))
    expect(workingWindow(dst)).toEqual({ from: dst.from + 6 * HOUR, to: dst.from + 19 * HOUR })
  })

  it('only takes the absences that cover part of the day', () => {
    const items = [
      absenceItem(absence({ id: 'full' }), 'Vacation', null, labels),
      absenceItem(absence({ id: 'half', halfDay: 'am' }), 'Vacation', null, labels),
      absenceItem(absence({ id: 'other', halfDay: 'am', startDate: '2026-06-02', endDate: '2026-06-02' }), 'Vacation', null, labels),
    ]
    expect(absenceBands(items, day, workingWindow(day)).map((b) => b.item.id)).toEqual(['half'])
  })
})

describe('timed absences', () => {
  const timed = (over: Partial<Absence> = {}) => absence({ startTime: '12:00', endTime: '14:00', ...over })
  const day = (date: string) => dayRange(parseDate(date))
  const bandsOn = (a: Absence, date: string) =>
    absenceBands([absenceItem(a, 'Sick leave', null, labels)], day(date), workingWindow(day(date))).map((b) => [(b.from - day(date).from) / HOUR, (b.to - day(date).from) / HOUR])

  it('is timed only with both times, in order, and no half day', () => {
    expect(absenceTimes(timed())).toEqual({ start: '12:00', end: '14:00' })
    expect(absenceTimes(timed({ halfDay: 'am' }))).toBeNull()
    expect(absenceTimes(timed({ endTime: null }))).toBeNull()
    expect(absenceTimes(timed({ endTime: '11:00' }))).toBeNull()
    expect(absenceTimes(timed({ endTime: '11:00', endDate: '2026-06-02' }))).not.toBeNull()
  })

  it('says the times', () => {
    expect(absenceItem(timed(), 'Sick leave', null, labels)).toMatchObject({ chip: 'Sick leave · 12:00–14:00', detail: '12:00–14:00' })
  })

  it('covers its hours, and the first and last of several days', () => {
    expect(bandsOn(timed(), '2026-06-01')).toEqual([[12, 14]])
    const long = timed({ endDate: '2026-06-03' })
    expect(bandsOn(long, '2026-06-01')).toEqual([[12, 20]])
    expect(bandsOn(long, '2026-06-02')).toEqual([])
    expect(bandsOn(long, '2026-06-03')).toEqual([[7, 14]])
  })

  it('counts the part of the planned day', () => {
    const times = { start: '12:00', end: '12:00' }
    const long = { startDate: '2026-06-01', endDate: '2026-06-03' }
    expect(['2026-06-01', '2026-06-02', '2026-06-03'].map((d) => timedShare(long, times, d, 8 * HOUR))).toEqual([0.5, 1, 0.5])
    expect(timedShare({ startDate: '2026-06-01', endDate: '2026-06-01' }, { start: '09:00', end: '11:00' }, '2026-06-01', 8 * HOUR)).toBe(0.25)
    expect(timedShare(long, times, '2026-06-01', 0)).toBe(0)
  })
})
