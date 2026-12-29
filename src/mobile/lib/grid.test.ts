import { describe, expect, it } from 'vitest'
import { blockFit } from './grid'

describe('blockFit', () => {
  it('keeps both lines where there is room', () => {
    expect(blockFit(90, 1, 7)).toEqual({ short: false, opensDay: false })
  })
  it('shortens narrow blocks', () => {
    expect(blockFit(100, 2, 7)).toEqual({ short: true, opensDay: false })
  })
  it('opens the day for overlapping blocks narrower than a finger', () => {
    expect(blockFit(86, 2, 7)).toEqual({ short: true, opensDay: true })
  })
  it('opens the block itself in day view', () => {
    expect(blockFit(120, 3, 1).opensDay).toBe(false)
  })
  it('does nothing before the column is measured', () => {
    expect(blockFit(0, 2, 7)).toEqual({ short: false, opensDay: false })
  })
})
