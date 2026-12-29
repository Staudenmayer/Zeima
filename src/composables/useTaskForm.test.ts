import { beforeEach, describe, expect, it, vi } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'
import type { TaskItem } from '@/bindings'

const commands = vi.hoisted(() => ({ taskUpdate: vi.fn(), taskCreate: vi.fn(), taskSetStatus: vi.fn(), taskList: vi.fn(), taskDelete: vi.fn() }))
vi.mock('@/bindings', () => ({ commands }))
vi.mock('@/plugins/i18n', () => ({ default: { global: { t: (k: string) => k } } }))
vi.mock('vue-sonner', () => ({ toast: { error: vi.fn() } }))

import { useTaskForm } from './useTaskForm'

const ok = <T>(data: T) => Promise.resolve({ status: 'ok' as const, data })
const task = (over: Partial<TaskItem> = {}): TaskItem => ({
  id: 't1', workspaceId: 'w', userId: 'u', title: 'Write', projectId: null, activityId: null, status: 'todo',
  dueDate: null, estimateMinutes: null, assigneeIds: [], tagIds: [], note: '', completedAt: null,
  createdAt: 0, updatedAt: 0, trackedSecs: 0, archived: false, archivedOverride: null, ...over,
})

beforeEach(() => {
  setActivePinia(createPinia())
  Object.values(commands).forEach((c) => c.mockReset())
})

describe('useTaskForm', () => {
  it('sends archivedOverride only when the switch was changed', async () => {
    commands.taskUpdate.mockReturnValue(ok(task()))
    const t = task({ archived: true })
    const f = useTaskForm(() => t)
    f.reset()
    await f.save()
    expect(commands.taskUpdate.mock.calls[0]![1].archivedOverride).toBeNull()
    f.archivedOn.value = false
    await f.save()
    expect(commands.taskUpdate.mock.calls[1]![1].archivedOverride).toBe(false)
  })

  it('creates a task in progress as to do, then starts it', async () => {
    commands.taskCreate.mockReturnValue(ok(task({ id: 'n' })))
    commands.taskSetStatus.mockReturnValue(ok(task({ id: 'n' })))
    const f = useTaskForm(() => null, () => ({ status: 'progress' }))
    f.reset()
    f.form.value.title = ' New '
    expect(await f.save()).toBe(true)
    expect(commands.taskCreate.mock.calls[0]![0]).toMatchObject({ title: 'New', status: 'todo' })
    expect(commands.taskSetStatus).toHaveBeenCalledWith('n', 'progress', null)
  })

  it('keepOnFailure: creates nothing in progress without an activity', async () => {
    const f = useTaskForm(() => null, () => ({ status: 'progress' }), { keepOnFailure: true })
    f.reset()
    f.form.value.title = 'New'
    await expect(f.save()).rejects.toMatchObject({ field: 'activityId' })
    expect(commands.taskCreate).not.toHaveBeenCalled()
  })

  it('keepOnFailure: after a failed second call, saving again keeps one task', async () => {
    commands.taskCreate.mockReturnValue(ok(task({ id: 'n' })))
    commands.taskSetStatus.mockResolvedValue({ status: 'error', error: { code: 'validation', field: null, message: 'no' } })
    commands.taskUpdate.mockReturnValue(ok(task({ id: 'n' })))
    const f = useTaskForm(() => null, () => ({ status: 'progress' }), { keepOnFailure: true })
    f.reset()
    Object.assign(f.form.value, { title: 'New', activityId: 'a' })
    await expect(f.save()).rejects.toThrow('no')
    expect(await f.save()).toBe(true)
    expect(commands.taskCreate).toHaveBeenCalledTimes(1)
    expect(commands.taskUpdate.mock.calls[0]).toMatchObject(['n', { title: 'New', status: 'progress' }, null])
    // A fresh form creates again.
    f.reset()
    Object.assign(f.form.value, { title: 'Other', status: 'todo' })
    await f.save()
    expect(commands.taskCreate).toHaveBeenCalledTimes(2)
  })
})
