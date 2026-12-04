import { describe, expect, it, vi } from 'vitest'

vi.mock('@/plugins/i18n', () => ({ default: { global: { t: (k: string) => k } } }))
vi.mock('vue-sonner', () => ({ toast: { error: vi.fn() } }))

import { AppError } from '@/lib/ipc'
import { conflictOf, withConflict, type TimerConflict } from './taskConflict'

const conflict: TimerConflict = { entryId: 'e', activityName: 'Work', projectName: null, taskId: 't', taskTitle: 'Old', paused: false }
const conflictError = () => new AppError({ code: 'timer_conflict', message: JSON.stringify(conflict), field: null })

describe('timer conflict flow', () => {
  it('reads the conflict out of the error, and only out of that one', () => {
    expect(conflictOf(conflictError())).toEqual(conflict)
    expect(conflictOf(new AppError({ code: 'validation', message: 'x', field: null }))).toBeNull()
    expect(conflictOf(new Error('x'))).toBeNull()
  })

  it('does not ask when there is no conflict', async () => {
    const ask = vi.fn()
    const r = await withConflict(async () => 'ok', ask)
    expect(r).toEqual({ cancelled: false, value: 'ok' })
    expect(ask).not.toHaveBeenCalled()
  })

  it('retries with the chosen option', async () => {
    const run = vi.fn().mockRejectedValueOnce(conflictError()).mockResolvedValueOnce('done')
    const ask = vi.fn().mockResolvedValue('switchCompletePrevious')
    expect(await withConflict(run, ask)).toEqual({ cancelled: false, value: 'done' })
    expect(ask).toHaveBeenCalledWith(conflict)
    expect(run.mock.calls.map((c) => c[0])).toEqual([null, 'switchCompletePrevious'])
  })

  it('retries with statusOnly', async () => {
    const run = vi.fn().mockRejectedValueOnce(conflictError()).mockResolvedValueOnce('done')
    expect(await withConflict(run, vi.fn().mockResolvedValue('statusOnly'))).toEqual({ cancelled: false, value: 'done' })
    expect(run.mock.calls.map((c) => c[0])).toEqual([null, 'statusOnly'])
  })

  it('changes nothing when cancelled', async () => {
    const run = vi.fn().mockRejectedValue(conflictError())
    expect(await withConflict(run, vi.fn().mockResolvedValue(null))).toEqual({ cancelled: true })
    expect(run).toHaveBeenCalledTimes(1)
  })

  it('passes other errors on', async () => {
    await expect(withConflict(() => Promise.reject(new Error('boom')), vi.fn())).rejects.toThrow('boom')
  })
})
