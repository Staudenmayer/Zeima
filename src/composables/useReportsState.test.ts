import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { effectScope, ref } from 'vue'
import { useReportsState } from './useReportsState'
import { useToday } from './useToday'
import { presetRange, startOfDay } from '@/lib/time'

beforeEach(() => vi.useFakeTimers())
afterEach(() => vi.useRealTimers())

describe('useReportsState', () => {
  it('sets up without throwing while the team view is not allowed', () => {
    const scope = effectScope()
    expect(() => scope.run(() => useReportsState(ref(false)))).not.toThrow()
    scope.stop()
  })

  it('drops a remembered team view when the permission is missing', async () => {
    const scope = effectScope()
    const canSeeTeam = ref(true)
    const { state } = scope.run(() => useReportsState(canSeeTeam))!
    state.value.view = 'team'
    canSeeTeam.value = false
    await Promise.resolve()
    expect(state.value.view).toBe('summary')
    scope.stop()
  })

  it('moves preset ranges on when the day changes', async () => {
    vi.setSystemTime(new Date(2026, 0, 31, 23, 59, 30)) // last day of a month, local time
    const scope = effectScope()
    const { state, range } = scope.run(() => useReportsState(ref(false)))!
    state.value.period = 'thisMonth'
    const before = range.value
    expect(before).toEqual(presetRange('thisMonth', Date.now()))
    await vi.advanceTimersByTimeAsync(60_000)
    expect(range.value).toEqual(presetRange('thisMonth', Date.now()))
    expect(range.value.from).toBeGreaterThan(before.from)
    scope.stop()
  })
})

describe('useToday', () => {
  it('advances at local midnight', async () => {
    vi.setSystemTime(new Date(2026, 5, 10, 23, 59, 30))
    const scope = effectScope()
    const today = scope.run(() => useToday())!
    const first = today.value
    expect(first).toBe(startOfDay(Date.now()))
    await vi.advanceTimersByTimeAsync(60_000)
    expect(today.value).toBe(startOfDay(Date.now()))
    expect(today.value).toBeGreaterThan(first)
    scope.stop()
  })
})
