import { describe, expect, it } from 'vitest'
import type { WorkSchedule } from '@/bindings'
import { scheduleDays, scheduleHours, scheduleOn, validHours } from './schedule'

const s = (validFrom: string, minutes: number): WorkSchedule => ({
  id: validFrom,
  validFrom,
  model: 'flextime',
  days: Array.from({ length: 7 }, () => ({ targetMinutes: minutes, coreStart: null, coreEnd: null })),
})

describe('schedule', () => {
  it('picks the schedule begun by the date', () => {
    const all = [s('2026-07-01', 300), s('2026-01-01', 480)]
    expect(scheduleOn(all, '2026-06-30')?.validFrom).toBe('2026-01-01')
    expect(scheduleOn(all, '2026-07-01')?.validFrom).toBe('2026-07-01')
    expect(scheduleOn(all, '2025-01-01')?.validFrom).toBe('2026-01-01')
    expect(scheduleOn([], '2026-01-01')).toBeNull()
  })
  it('turns minutes into hours and back, keeping core hours', () => {
    expect(scheduleHours(null)).toEqual([8, 8, 8, 8, 8, 0, 0])
    expect(scheduleHours(s('2026-01-01', 450))[0]).toBe(7.5)
    const previous = [{ targetMinutes: 0, coreStart: '10:00', coreEnd: '12:00' }]
    expect(scheduleDays([7.5, 0], previous)).toEqual([
      { targetMinutes: 450, coreStart: '10:00', coreEnd: '12:00' },
      { targetMinutes: 0, coreStart: null, coreEnd: null },
    ])
  })
  it('accepts 0 to 24 hours', () => {
    expect([0, 7.5, 24].every(validHours)).toBe(true)
    expect([-1, 25, NaN, ''].some(validHours)).toBe(false)
  })
})
