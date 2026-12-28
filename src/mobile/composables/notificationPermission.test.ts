import { describe, expect, it, vi } from 'vitest'
import { askForNotifications } from './notificationPermission'

const storage = () => {
  const map = new Map<string, string>()
  return { getItem: (k: string) => map.get(k) ?? null, setItem: (k: string, v: string) => void map.set(k, v) }
}

describe('askForNotifications', () => {
  it('asks once when the permission is not granted', async () => {
    const call = vi.fn(async (_: string) => null)
    const s = storage()
    await askForNotifications(call, s)
    await askForNotifications(call, s)
    expect(call.mock.calls.map((c) => c[0])).toEqual(['plugin:notification|is_permission_granted', 'plugin:notification|request_permission'])
  })

  it('does not ask when it is granted', async () => {
    const call = vi.fn(async (_: string) => true)
    await askForNotifications(call, storage())
    expect(call).toHaveBeenCalledTimes(1)
  })

  it('tries again next time after a failure', async () => {
    vi.spyOn(console, 'warn').mockImplementation(() => {})
    const call = vi.fn(async (_: string): Promise<null> => Promise.reject(new Error('no')))
    const s = storage()
    await askForNotifications(call, s)
    await askForNotifications(call, s)
    expect(call).toHaveBeenCalledTimes(2)
  })
})
