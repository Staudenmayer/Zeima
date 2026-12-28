import { describe, expect, it } from 'vitest'
import { dayRange, fromInputs } from '@/lib/time'
import { dayBlocks, hourWindow, minuteOfDay, slotAt, swipeStep } from './timesheet'

const day = dayRange(fromInputs('2026-11-13', '12:00'))
const at = (d: string, t: string) => fromInputs(d, t)
const span = (a: string, b: string) => ({ startAt: at('2026-11-13', a), endAt: at('2026-11-13', b) })

describe('dayBlocks', () => {
  it('cuts entries crossing midnight', () => {
    const [b] = dayBlocks([{ startAt: at('2026-11-12', '22:00'), endAt: at('2026-11-13', '02:00') }], day, 30)
    expect([b.start, b.end]).toEqual([0, 120])
  })
  it('puts overlapping entries side by side and gives short ones a tappable length', () => {
    const blocks = dayBlocks([span('09:00', '10:00'), span('09:30', '10:30'), span('12:00', '12:05'), span('12:10', '13:00')], day, 45)
    expect(blocks.map((b) => [b.lane, b.lanes])).toEqual([[0, 2], [1, 2], [0, 2], [1, 2]])
    expect(blocks[2].end - blocks[2].start).toBe(45)
  })
  it('keeps a late short entry inside the day and leaves other days out', () => {
    const [b] = dayBlocks([span('23:50', '23:55'), { startAt: at('2026-11-14', '09:00'), endAt: at('2026-11-14', '10:00') }], day, 45)
    expect([b.start, b.end]).toEqual([1395, 1440])
  })
  it('does not show an entry that ended at midnight', () => {
    expect(dayBlocks([{ startAt: at('2026-11-12', '23:00'), endAt: at('2026-11-13', '00:00') }], day, 45)).toEqual([])
  })
})

it('widens the hours to every block', () => {
  expect(hourWindow([])).toEqual({ from: 8, to: 18 })
  expect(hourWindow([{ start: 330, end: 400 }, { start: 1300, end: 1430 }])).toEqual({ from: 5, to: 24 })
})

it('reads taps and swipes', () => {
  expect(slotAt(56 * 1.6, 56, 8)).toBe(570)
  expect(slotAt(10_000, 56, 8)).toBe(1410)
  expect(minuteOfDay(at('2026-11-13', '08:15'), day)).toBe(495)
  expect([swipeStep(-80, 10), swipeStep(80, 0), swipeStep(30, 0), swipeStep(80, 90)]).toEqual([1, -1, 0, 0])
})
