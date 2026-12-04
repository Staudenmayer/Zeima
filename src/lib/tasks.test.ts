import { describe, expect, it, vi } from 'vitest'
import type { TaskStatus } from '@/bindings'
import { BULK_STATUSES, STATUSES, counts, dropTask, entryTaskOptions, hm, isOverdue, matchesProjects, progressPct, sortForBoard, sortForList, timerTaskId, matchesArchived, hasActiveTaskFilter, archivedPayload } from './tasks'

const t = (id: string, status: TaskStatus, dueDate: string | null = null, projectId: string | null = null) =>
  ({ id, status, dueDate, projectId }) as never

describe('task helpers', () => {
  it('sorts the list by status, then due date, undated last', () => {
    const sorted = sortForList([t('a', 'done', '2026-01-01'), t('b', 'todo'), t('c', 'todo', '2026-02-01'), t('d', 'progress')])
    expect(sorted.map((x: { id: string }) => x.id)).toEqual(['c', 'b', 'd', 'a'])
    expect(sortForBoard([t('a', 'todo'), t('b', 'todo', '2026-01-01')]).map((x: { id: string }) => x.id)).toEqual(['b', 'a'])
  })

  it('knows what is overdue', () => {
    expect(isOverdue({ dueDate: '2026-01-01', status: 'todo' }, '2026-01-02')).toBe(true)
    expect(isOverdue({ dueDate: '2026-01-01', status: 'done' }, '2026-01-02')).toBe(false)
    expect(isOverdue({ dueDate: '2026-01-02', status: 'todo' }, '2026-01-02')).toBe(false)
    expect(isOverdue({ dueDate: null, status: 'todo' }, '2026-01-02')).toBe(false)
  })

  it('counts open and done, and filters by project including none', () => {
    expect(counts([{ status: 'todo' }, { status: 'progress' }, { status: 'done' }])).toEqual({ open: 2, done: 1 })
    expect(matchesProjects({ projectId: null }, [null])).toBe(true)
    expect(matchesProjects({ projectId: 'p' }, [null])).toBe(false)
    expect(matchesProjects({ projectId: 'p' }, [])).toBe(true)
  })

  it('caps the progress bar and formats H:MM', () => {
    expect(progressPct(3600, null)).toBeNull()
    expect(progressPct(1800, 60)).toBe(50)
    expect(progressPct(7200, 60)).toBe(100)
    expect(hm(3660)).toBe('1:01')
  })

  it('offers open tasks of the project and the linked one', () => {
    const all = [t('a', 'todo', null, 'p'), t('b', 'done', null, 'p'), t('c', 'todo', null, 'q'), t('d', 'done', null, 'q')]
    const ids = (list: { id: string }[]) => list.map((x) => x.id)
    expect(ids(entryTaskOptions(all as never[], 'p', null))).toEqual(['a'])
    expect(ids(entryTaskOptions(all as never[], 'p', 'b'))).toEqual(['a', 'b'])
    expect(ids(entryTaskOptions(all as never[], null, 'd'))).toEqual(['a', 'c', 'd'])
  })
})

describe('dropTask', () => {
  it('shows the new status at once and keeps it when stored', async () => {
    const pending = new Map<string, TaskStatus>()
    const set = vi.fn().mockResolvedValue(null)
    expect(await dropTask({ id: 'a', status: 'todo' }, 'done', pending, set, vi.fn())).toBe(true)
    expect(set).toHaveBeenCalledWith('a', 'done')
    expect(pending.get('a')).toBe('done')
  })

  it('does nothing on the same column', async () => {
    const set = vi.fn()
    expect(await dropTask({ id: 'a', status: 'todo' }, 'todo', new Map(), set, vi.fn())).toBe(false)
    expect(set).not.toHaveBeenCalled()
  })

  it('puts the card back when the change is cancelled', async () => {
    const pending = new Map<string, TaskStatus>()
    await dropTask({ id: 'a', status: 'todo' }, 'progress', pending, vi.fn().mockResolvedValue(false), vi.fn())
    expect(pending.has('a')).toBe(false)
  })

  it('reverts and reports when the backend fails', async () => {
    const pending = new Map<string, TaskStatus>()
    const onError = vi.fn()
    await dropTask({ id: 'a', status: 'todo' }, 'progress', pending, vi.fn().mockRejectedValue(new Error('x')), onError)
    expect(pending.has('a')).toBe(false)
    expect(onError).toHaveBeenCalled()
  })
})

describe('statuses', () => {
  it('has four board columns in order', () => {
    expect(STATUSES.map((s) => s.value)).toEqual(['todo', 'progress', 'paused', 'done'])
    expect(STATUSES.find((s) => s.value === 'paused')?.color).toBe('#f59e0b')
  })

  it('does not offer "In progress" in bulk', () => {
    expect(BULK_STATUSES.map((s) => s.value)).toEqual(['todo', 'paused', 'done'])
  })

  it('sorts the list with paused before done', () => {
    expect(sortForList([t('a', 'done'), t('b', 'paused'), t('c', 'progress')]).map((x: { id: string }) => x.id)).toEqual(['c', 'b', 'a'])
  })
})

describe('timerTaskId', () => {
  const entry = (taskId: string | null) => ({ taskId }) as never
  it('names the task of a running or paused timer', () => {
    expect(timerTaskId({ status: 'idle' })).toBeNull()
    expect(timerTaskId({ status: 'running', entry: entry('a') })).toBe('a')
    expect(timerTaskId({ status: 'paused', pause: {} as never, resumeEntry: entry('b') })).toBe('b')
    expect(timerTaskId({ status: 'paused', pause: {} as never, resumeEntry: null })).toBeNull()
  })
})

describe('archived filter', () => {
  it('hides archived tasks unless shown', () => {
    expect(matchesArchived({ archived: true }, false)).toBe(false)
    expect(matchesArchived({ archived: true }, true)).toBe(true)
    expect(matchesArchived({ archived: false }, false)).toBe(true)
  })
  it('counts as an active filter only while on', () => {
    const base = { searching: false, projects: [], statuses: [], list: true, showArchived: false }
    expect(hasActiveTaskFilter(base)).toBe(false)
    expect(hasActiveTaskFilter({ ...base, showArchived: true })).toBe(true)
  })
})

describe('archivedPayload', () => {
  it('is sent only when changed', () => {
    expect(archivedPayload(false, false)).toBeNull()
    expect(archivedPayload(true, true)).toBeNull()
    expect(archivedPayload(false, true)).toBe(true)
    expect(archivedPayload(true, false)).toBe(false)
  })
})
