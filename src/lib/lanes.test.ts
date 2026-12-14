import { describe, expect, it } from 'vitest'
import { layoutLanes } from './lanes'

describe('layoutLanes', () => {
  it('gives touching entries the full width', () => {
    const t = 1_700_000_010_000
    const blocks = layoutLanes([{ start: t - 3_600_000, end: t }, { start: t, end: t + 20_000 }])
    expect(blocks.map((b) => b.lanes)).toEqual([1, 1])
  })
})
