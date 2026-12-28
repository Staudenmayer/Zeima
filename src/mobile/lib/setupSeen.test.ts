import { describe, expect, it } from 'vitest'
import { markSetupSeen, setupSeen } from './setupSeen'

describe('setup seen', () => {
  it('stays seen once marked', () => {
    const data = new Map<string, string>()
    const store = { getItem: (k: string) => data.get(k) ?? null, setItem: (k: string, v: string) => void data.set(k, v) }
    expect(setupSeen(store)).toBe(false)
    markSetupSeen(store)
    expect(setupSeen(store)).toBe(true)
  })
})
