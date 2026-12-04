import { describe, expect, it } from 'vitest'
import { selectionState, withSelected } from './selection'

describe('selection', () => {
  it('reports none, some and all', () => {
    const ids = ['a', 'b']
    expect(selectionState(ids, new Set())).toBe(false)
    expect(selectionState(ids, new Set(['a']))).toBe('indeterminate')
    expect(selectionState(ids, new Set(['a', 'b', 'x']))).toBe(true)
    expect(selectionState([], new Set())).toBe(false)
  })

  it('adds and removes without changing the original', () => {
    const base = new Set(['a'])
    expect([...withSelected(base, ['b', 'c'], true)]).toEqual(['a', 'b', 'c'])
    expect([...withSelected(base, ['a'], false)]).toEqual([])
    expect([...base]).toEqual(['a'])
  })
})
