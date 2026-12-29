import { describe, expect, it } from 'vitest'
import type { MeetingOccurrence } from '@/bindings'
import { fromInputs } from '@/lib/time'
import { canAnswer, canEdit, meetingTimes, parseRule, repeatRule, trackDraft } from './meeting'

describe('repeat rules', () => {
  it('writes and reads them back', () => {
    const rule = repeatRule('weekly', [2, 0], 4)
    expect(rule).toBe('FREQ=WEEKLY;BYDAY=MO,WE;COUNT=4')
    expect(parseRule(rule, '2026-11-13')).toEqual({ repeat: 'weekly', weekdays: [0, 2], count: 4 })
    expect(repeatRule('none', [1], 3)).toBeNull()
    // 13 November 2026 is a Friday.
    expect(parseRule(null, '2026-11-13')).toEqual({ repeat: 'none', weekdays: [4], count: 0 })
  })
  it('starts a weekly meeting on the first chosen day and keeps its length', () => {
    const t = meetingTimes({ date: '2026-11-13', endDate: '2026-11-13', start: '09:00', end: '10:30', repeat: 'weekly', weekdays: [0] })
    expect(t).toEqual({ startAt: fromInputs('2026-11-16', '09:00'), endAt: fromInputs('2026-11-16', '10:30') })
  })
  it('gives an end before the start an hour', () => {
    const t = meetingTimes({ date: '2026-11-13', endDate: '2026-11-13', start: '09:00', end: '08:00', repeat: 'none', weekdays: [] })
    expect(t.endAt - t.startAt).toBe(3_600_000)
  })
})

it('knows who may answer, change and track', () => {
  const meeting = { id: 'm', userId: 'boss', attendeeIds: ['me'], cancelled: false, title: 'Sync', tagIds: [], billable: true, activityId: 'a', projectId: 'p', costCenterId: null }
  const o = { meeting, startAt: 1, endAt: 2 } as unknown as MeetingOccurrence
  expect([canAnswer(o, 'me'), canAnswer(o, 'boss'), canEdit(o.meeting, 'boss'), canEdit(o.meeting, 'me')]).toEqual([true, false, true, false])
  expect(trackDraft(o)).toMatchObject({ startAt: 1, endAt: 2, note: 'Sync', billable: true, activityId: 'a', projectId: 'p' })
})
