import { beforeEach, describe, expect, it, vi } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'
import type { TaskItem } from '@/bindings'

const commands = vi.hoisted(() => ({
  taskList: vi.fn(),
  taskCreate: vi.fn(),
  taskUpdate: vi.fn(),
  taskSetStatus: vi.fn(),
  taskDelete: vi.fn(),
}))
vi.mock('@/bindings', () => ({ commands }))
vi.mock('@/plugins/i18n', () => ({ default: { global: { t: (k: string) => k } } }))
vi.mock('vue-sonner', () => ({ toast: { error: vi.fn() } }))

import { taskToInput, useTasksStore } from './tasks'

const ok = <T>(data: T) => Promise.resolve({ status: 'ok' as const, data })
const item = (over: Partial<TaskItem> = {}): TaskItem => ({
  id: 't1', workspaceId: 'w', userId: 'u', title: 'Write', projectId: null, activityId: null, status: 'todo',
  dueDate: null, estimateMinutes: null, assigneeIds: [], tagIds: [], note: '', completedAt: null,
  createdAt: 0, updatedAt: 0, trackedSecs: 0, archived: false, ...over,
})

beforeEach(() => {
  setActivePinia(createPinia())
  Object.values(commands).forEach((c) => c.mockReset())
})

describe('tasks store', () => {
  it('loads every task and indexes them by id', async () => {
    commands.taskList.mockReturnValue(ok([item(), item({ id: 't2' })]))
    const tasks = useTasksStore()
    await tasks.load()
    expect(commands.taskList).toHaveBeenCalledWith({ projectIds: null, statuses: null, assignedToMe: false, includeArchived: true })
    expect(tasks.all).toHaveLength(2)
    expect(tasks.byId.get('t2')?.id).toBe('t2')
  })

  it('toggles done and to do', async () => {
    commands.taskSetStatus.mockReturnValue(ok(item()))
    const tasks = useTasksStore()
    await tasks.toggleDone(item({ status: 'progress' }))
    expect(commands.taskSetStatus).toHaveBeenLastCalledWith('t1', 'done', null)
    await tasks.toggleDone(item({ status: 'done' }))
    expect(commands.taskSetStatus).toHaveBeenLastCalledWith('t1', 'todo', null)
  })

  it('turns backend errors into exceptions', async () => {
    commands.taskDelete.mockReturnValue(Promise.resolve({ status: 'error', error: { code: 'conflict', message: 'has entries', field: null } }))
    await expect(useTasksStore().remove('t1')).rejects.toThrow('has entries')
  })

  it('makes an input out of a task', () => {
    expect(taskToInput(item({ title: 'A', estimateMinutes: 90 }))).toMatchObject({ title: 'A', estimateMinutes: 90, status: 'todo' })
  })

  it('archives and unarchives by hand through an update with the wanted state', async () => {
    commands.taskUpdate.mockReturnValue(ok(item()))
    const tasks = useTasksStore()
    await tasks.setArchived(item({ id: 't9' }), true)
    expect(commands.taskUpdate).toHaveBeenLastCalledWith('t9', expect.objectContaining({ archivedOverride: true }), null)
    await tasks.setArchived(item({ id: 't9', archived: true }), false)
    expect(commands.taskUpdate).toHaveBeenLastCalledWith('t9', expect.objectContaining({ archivedOverride: false }), null)
  })
})
