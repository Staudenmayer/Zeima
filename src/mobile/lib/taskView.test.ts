import { describe, expect, it } from 'vitest'
import { chipCounts, neighbour, nextStatus } from './taskView'

describe('task view', () => {
  it('counts per chip', () => {
    expect(chipCounts([{ status: 'todo' }, { status: 'done' }, { status: 'done' }])).toEqual({ all: 3, todo: 1, progress: 0, paused: 0, done: 2 })
  })
  it('cycles the status', () => {
    expect([nextStatus('todo'), nextStatus('progress'), nextStatus('done'), nextStatus('paused')]).toEqual(['progress', 'done', 'todo', 'progress'])
  })
  it('knows the neighbouring columns', () => {
    expect(neighbour('todo', -1)).toBeNull()
    expect(neighbour('todo', 1)).toBe('progress')
    expect(neighbour('done', 1)).toBeNull()
    expect(neighbour('done', -1)).toBe('paused')
  })
})
