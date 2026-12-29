import { describe, expect, it } from 'vitest'
import { applySafeArea } from './androidBridge'

const collect = (value: string) => {
  const set: Record<string, string> = {}
  applySafeArea(value, { setProperty: (name: string, v: string | null) => void (set[name] = v ?? '') })
  return set
}

describe('applySafeArea', () => {
  it('sets the four sides', () => {
    expect(collect('24.00,0.00,48.00,32.50')).toEqual({
      '--android-safe-top': '24px',
      '--android-safe-right': '0px',
      '--android-safe-bottom': '48px',
      '--android-safe-left': '32.5px',
    })
  })

  it('leaves what it cannot read to the fallback', () => {
    expect(collect('24,x')).toEqual({ '--android-safe-top': '24px' })
  })
})
