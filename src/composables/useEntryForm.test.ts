import { beforeEach, describe, expect, it, vi } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'
import type { TaskItem, TimeEntry } from '@/bindings'

const commands = vi.hoisted(() => ({ entryCreate: vi.fn(), entryUpdate: vi.fn(), entryMerge: vi.fn() }))
vi.mock('@/bindings', () => ({ commands }))
vi.mock('vue-i18n', () => ({ useI18n: () => ({ t: (k: string) => k }) }))
vi.mock('vue-sonner', () => ({ toast: { error: vi.fn() } }))
vi.mock('@/plugins/i18n', () => ({ default: { global: { t: (k: string) => k } } }))

import { useEntryForm } from './useEntryForm'
import { useTasksStore } from '@/stores/tasks'

const task = (over: Partial<TaskItem>): TaskItem => ({
  id: 't1', workspaceId: 'w', userId: 'u', title: 'Write', projectId: 'p1', activityId: 'a1', status: 'todo',
  dueDate: null, estimateMinutes: null, assigneeIds: [], tagIds: [], note: '', completedAt: null,
  createdAt: 0, updatedAt: 0, trackedSecs: 0, archived: false, ...over,
})
const entry = (over: Partial<TimeEntry> = {}): TimeEntry => ({
  id: 'e1', workspaceId: 'w', userId: 'u', activityId: 'a1', projectId: null, startAt: 1_699_999_980_000,
  endAt: 1_700_003_580_000, tz: 'UTC', note: '', billable: false, source: 'manual', sourceRef: null, locked: false,
  tagIds: [], costCenterId: null, taskId: null, addonFields: {}, createdAt: 0, updatedAt: 0, ...over,
})
const ok = Promise.resolve({ status: 'ok' as const, data: null })

beforeEach(() => {
  setActivePinia(createPinia())
  Object.values(commands).forEach((c) => c.mockReset())
  commands.entryCreate.mockReturnValue(ok)
  commands.entryUpdate.mockReturnValue(ok)
  useTasksStore().all = [task({}), task({ id: 't2', projectId: null, activityId: null })]
})

describe('useEntryForm tasks', () => {
  it('sends the task of a new entry', async () => {
    const form = useEntryForm(() => null)
    form.reset()
    form.setTask('t1')
    expect(await form.save()).toBe(true)
    expect(commands.entryCreate.mock.calls[0]![0]).toMatchObject({ taskId: 't1' })
  })

  it('fills in the project and the activity from the task, only where they are empty', () => {
    const form = useEntryForm(() => null)
    form.reset()
    form.setTask('t1')
    expect([form.projectId.value, form.activityId.value]).toEqual(['p1', 'a1'])
    form.projectId.value = 'other'
    form.activityId.value = 'mine'
    form.setTask('t1')
    expect([form.projectId.value, form.activityId.value]).toEqual(['other', 'mine'])
  })

  it('round-trips the task of an entry', async () => {
    const form = useEntryForm(() => entry({ taskId: 't2' }))
    form.reset()
    expect(form.taskId.value).toBe('t2')
    expect(form.changed()).toBe(false)
    await form.save()
    expect(commands.entryUpdate.mock.calls[0]![1]).toMatchObject({ taskId: 't2' })
    form.setTask(null)
    expect(form.changed()).toBe(true)
  })

  it('shows a deleted or unknown task as none, without calling that a change', async () => {
    const form = useEntryForm(() => entry({ taskId: 'gone' }))
    form.reset()
    expect(form.taskId.value).toBeNull()
    expect(form.changed()).toBe(false)
    await form.save()
    expect(commands.entryUpdate.mock.calls[0]![1]).toMatchObject({ taskId: null })
  })

  it('starts a draft with its task', () => {
    const form = useEntryForm(() => null, () => undefined, () => ({
      startAt: 1, endAt: 2, activityId: 'a1', projectId: 'p1', tagIds: [], note: '', taskId: 't1',
    }))
    form.reset()
    expect(form.taskId.value).toBe('t1')
  })
})
