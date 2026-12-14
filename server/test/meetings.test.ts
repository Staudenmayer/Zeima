import { readFileSync } from 'node:fs'
import { describe, expect, it } from 'vitest'
import type { Db } from '../src/db/index.ts'
import { freeBusy } from '../src/meetings/freebusy.ts'
import { isValidRule, meetingShapeProblem, occurrences } from '../src/meetings/occurrences.ts'
import { anyOverlap } from '../src/meetings/rooms.ts'

interface Case {
  name: string
  startAt: number
  endAt: number
  tz: string
  rrule: string | null
  from: number
  to: number
  expected: [number, number][]
}

const cases = JSON.parse(readFileSync(new URL('../../packages/shared-fixtures/meetings/occurrences.json', import.meta.url), 'utf8')) as Case[]

describe('meeting occurrences (shared vectors with the desktop app)', () => {
  for (const c of cases) {
    it(c.name, () => {
      expect(occurrences(c.startAt, c.endAt, c.tz, c.rrule, c.from, c.to)).toEqual(c.expected)
    })
  }

  it('checks rules', () => {
    expect(isValidRule('FREQ=WEEKLY;BYDAY=MO,WE;COUNT=4')).toBe(true)
    expect(isValidRule('FREQ=HOURLY')).toBe(false)
    expect(isValidRule('INTERVAL=2')).toBe(false)
    expect(isValidRule('FREQ=WEEKLY;BYDAY=XX')).toBe(false)
  })
})

describe('anyOverlap', () => {
  it('finds exactly the overlaps of the nested comparison', () => {
    const naive = (a: [number, number][], b: [number, number][]) => a.some(([s, e]) => b.some(([c, d]) => s < d && c < e))
    const list = (start: number, step: number, len: number, n: number): [number, number][] => Array.from({ length: n }, (_, i) => [start + i * step, start + i * step + len])
    const cases: [[number, number][], [number, number][]][] = [
      [list(0, 10, 5, 20), list(5, 10, 5, 20)], // back to back
      [list(0, 10, 5, 20), list(4, 10, 5, 20)], // overlapping by one
      [list(0, 10, 0, 5), list(0, 10, 10, 5)], // zero length
      [list(0, 7, 3, 30), list(100, 11, 2, 30)],
      [[], list(0, 1, 1, 3)],
    ]
    for (const [a, b] of cases) expect(anyOverlap(a, b)).toBe(naive(a, b))
  })
})

describe('oversized repeat interval', () => {
  const huge = 'FREQ=DAILY;INTERVAL=1000000000'
  it('is rejected when a meeting is checked', () => {
    expect(meetingShapeProblem(Date.now() + 86_400_000, Date.now() + 90_000_000, 'UTC', huge)).toBe('rule')
    expect(meetingShapeProblem(Date.now() + 86_400_000, Date.now() + 90_000_000, 'UTC', 'FREQ=DAILY;INTERVAL=1000')).toBeNull()
    expect(isValidRule('FREQ=WEEKLY;INTERVAL=1001')).toBe(false)
  })

  it('does not break free/busy for a stored row that has one', async () => {
    const start = Date.now() + 86_400_000
    const field = (v: unknown) => ({ v, h: '' })
    const rows = [
      {
        table: 'meeting',
        rowId: 'm1',
        deleted: null,
        fields: { userId: field('u1'), startAt: field(start), endAt: field(start + 3_600_000), tz: field('UTC'), rrule: field(huge) },
      },
    ]
    const db = { select: () => ({ from: () => ({ where: async () => rows }) }) } as unknown as Db
    const busy = await freeBusy(db, 'w1', ['u1'], start - 86_400_000, start + 30 * 86_400_000, 'UTC')
    expect(busy.u1).toEqual([{ from: start, to: start + 3_600_000, kind: 'meeting' }])
  })
})

describe('free/busy of absences', () => {
  const busy = async (span: object, clock?: object) => {
    const field = (v: unknown) => ({ v, h: '' })
    const fields = { userId: field('u1'), status: field('approved'), span: field(span), ...(clock ? { clock: field(clock) } : {}) }
    const rows = [{ table: 'absence', rowId: 'a1', deleted: null, fields }]
    const db = { select: () => ({ from: () => ({ where: async () => rows }) }) } as unknown as Db
    return (await freeBusy(db, 'w1', ['u1'], Date.UTC(2026, 0, 1), Date.UTC(2027, 0, 1), 'Europe/Vienna')).u1!.map((b) => [new Date(b.from).toISOString(), new Date(b.to).toISOString()])
  }
  const day = (startDate: string, endDate = startDate, halfDay: string | null = null) => ({ startDate, endDate, halfDay })

  it('reads the dates from the group they travel in', async () => {
    expect(await busy(day('2026-06-01', '2026-06-02'))).toEqual([['2026-05-31T22:00:00.000Z', '2026-06-02T22:00:00.000Z']])
  })

  it('uses the times on the first and last day', async () => {
    expect(await busy(day('2026-06-01'), { startTime: '09:00', endTime: '10:30' })).toEqual([['2026-06-01T07:00:00.000Z', '2026-06-01T08:30:00.000Z']])
    expect(await busy(day('2026-06-01', '2026-06-03'), { startTime: '12:00', endTime: '11:00' })).toEqual([['2026-06-01T10:00:00.000Z', '2026-06-03T09:00:00.000Z']])
  })

  it('follows the wall clock over a change of the clocks', async () => {
    expect(await busy(day('2026-03-29'), { startTime: '01:00', endTime: '04:00' })).toEqual([['2026-03-29T00:00:00.000Z', '2026-03-29T02:00:00.000Z']])
  })

  it('takes whole days when the times do not fit', async () => {
    const whole = [['2026-05-31T22:00:00.000Z', '2026-06-01T22:00:00.000Z']]
    expect(await busy(day('2026-06-01'), { startTime: null, endTime: null })).toEqual(whole)
    expect(await busy(day('2026-06-01'), { startTime: '10:00', endTime: '09:00' })).toEqual(whole)
    expect(await busy(day('2026-06-01', '2026-06-01', 'am'), { startTime: '09:00', endTime: '10:00' })).toEqual(whole)
  })
})
