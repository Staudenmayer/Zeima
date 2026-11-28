import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { combinedFields, debouncedSearch, entryFieldKey, fieldList, noteAfterPick, sameFields, withField, type SearchState } from './entryFields'

const v = (value: string, label = value) => ({ value, label, ref: null })

describe('entry fields', () => {
  it('names, lists, sets and removes fields', () => {
    const key = entryFieldKey('dev.zeima.jira', 'issue')
    expect(key).toBe('dev.zeima.jira/issue')
    const set = withField({}, key, v('ABC-1'))
    expect(fieldList(withField(set, 'a.b/x', v('2'))).map((f) => f.key)).toEqual(['a.b/x', key])
    expect(withField(set, key, null)).toEqual({})
    expect(fieldList(undefined)).toEqual([])
  })

  it('combines the fields of merged entries, the earliest first, at most eight', () => {
    const many = Object.fromEntries(Array.from({ length: 10 }, (_, i) => [`a.b/f${i}`, v('x')]))
    expect(combinedFields([{ startAt: 2, addonFields: { 'a.b/x': v('late'), 'a.b/y': v('only') } }, { startAt: 1, addonFields: { 'a.b/x': v('early') } }])).toEqual({
      'a.b/x': v('early'),
      'a.b/y': v('only'),
    })
    expect(Object.keys(combinedFields([{ startAt: 1, addonFields: many }]))).toHaveLength(8)
  })

  it('compares values and labels, not references', () => {
    expect(sameFields({ 'a.b/x': v('1') }, { 'a.b/x': { ...v('1'), ref: 'r' } })).toBe(true)
    expect(sameFields({ 'a.b/x': v('1') }, { 'a.b/x': v('2') })).toBe(false)
    expect(sameFields(undefined, {})).toBe(true)
  })

  it('fills an empty note only', () => {
    expect(noteAfterPick('  ', 'Fix it')).toBe('Fix it')
    expect(noteAfterPick('mine', 'Fix it')).toBe('mine')
  })
})

describe('debounced search', () => {
  beforeEach(() => void vi.useFakeTimers())
  afterEach(() => void vi.useRealTimers())

  it('waits for a pause and ignores stale answers', async () => {
    const waiting = new Map<string, (r: string[]) => void>()
    const search = vi.fn((q: string) => new Promise<string[]>((resolve) => waiting.set(q, resolve)))
    const seen: SearchState<string>[] = []
    const s = debouncedSearch(search, (state) => seen.push(state))
    s.run('a')
    await vi.advanceTimersByTimeAsync(100)
    s.run('ab')
    await vi.advanceTimersByTimeAsync(250)
    expect(search.mock.calls).toEqual([['ab']])
    s.run('abc')
    await vi.advanceTimersByTimeAsync(250)
    waiting.get('abc')!(['new'])
    waiting.get('ab')!(['old'])
    await vi.advanceTimersByTimeAsync(0)
    expect(seen[seen.length - 1]).toEqual({ results: ['new'], error: null, busy: false })
    expect(seen.some((state) => state.results.includes('old'))).toBe(false)
  })

  it('reports errors and can be cancelled', async () => {
    const seen: SearchState<string>[] = []
    const s = debouncedSearch<string>(() => Promise.reject(new Error('no access')), (state) => seen.push(state), 10)
    s.run('x')
    await vi.advanceTimersByTimeAsync(10)
    expect(seen[seen.length - 1]?.error).toBe('no access')
    seen.length = 0
    s.run('y')
    s.cancel()
    await vi.advanceTimersByTimeAsync(50)
    expect(seen).toHaveLength(1)
  })
})
