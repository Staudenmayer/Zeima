import { describe, expect, it } from 'vitest'
import { applyInOrder } from './setupOrder'

describe('applyInOrder', () => {
  it('saves reloading settings only after the setup is marked done', async () => {
    const log: string[] = []
    await applyInOrder({
      data: async () => void log.push('data'),
      markDone: async () => void log.push('jurisdiction'),
      reloading: async () => void log.push('settings'),
    })
    expect(log).toEqual(['data', 'jurisdiction', 'settings'])
  })

  it('a reload at the settings save finds the setup done; one before it never happens', async () => {
    let jurisdiction: string | null = null
    let reloadedWith: string | null | undefined
    await applyInOrder({
      data: async () => {},
      markDone: async () => void (jurisdiction = 'AT'),
      reloading: async () => void (reloadedWith = jurisdiction), // the reload fires here
    })
    expect(reloadedWith).toBe('AT')
  })

  it('does not save the reloading settings when an earlier write fails', async () => {
    const log: string[] = []
    await expect(
      applyInOrder({
        data: async () => {
          throw new Error('boom')
        },
        markDone: async () => void log.push('jurisdiction'),
        reloading: async () => void log.push('settings'),
      }),
    ).rejects.toThrow('boom')
    expect(log).toEqual([])
  })
})
