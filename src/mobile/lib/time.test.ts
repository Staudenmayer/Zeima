import { afterEach, describe, expect, it } from 'vitest'
import { HOUR, setTimeZone, setWeekStart } from '@/lib/time'
import { monthGrid, overlapMs, stepTime } from './time'

afterEach(() => {
  setTimeZone(undefined)
  setWeekStart(1)
})

describe('stepTime', () => {
  it('moves in steps and stays within the day', () => {
    expect(stepTime('09:00', 15)).toBe('09:15')
    expect(stepTime('09:00', -15)).toBe('08:45')
    expect(stepTime('00:05', -15)).toBe('00:00')
    expect(stepTime('23:50', 15)).toBe('23:59')
    expect(stepTime('', 15)).toBe('00:15')
  })
})

describe('monthGrid', () => {
  it('has six weeks from the week start day', () => {
    setTimeZone('Europe/Vienna')
    const feb = Date.UTC(2026, 1, 15, 12)
    const monday = monthGrid(feb)
    expect(monday).toHaveLength(42)
    expect(monday[0]!.date).toBe('2026-01-26')
    expect(monday.filter((c) => c.inMonth)).toHaveLength(28)
    setWeekStart(0)
    expect(monthGrid(feb)[0]!.date).toBe('2026-02-01')
  })
})

describe('overlapMs', () => {
  const range = { from: 10 * HOUR, to: 20 * HOUR }
  it('clips to the range and counts a running entry up to now', () => {
    expect(overlapMs({ startAt: 9 * HOUR, endAt: 11 * HOUR }, range, 0)).toBe(HOUR)
    expect(overlapMs({ startAt: 19 * HOUR, endAt: null }, range, 19.5 * HOUR)).toBe(HOUR / 2)
    expect(overlapMs({ startAt: 1 * HOUR, endAt: 2 * HOUR }, range, 0)).toBe(0)
  })
})
