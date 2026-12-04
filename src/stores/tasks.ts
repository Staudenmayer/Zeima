import { defineStore } from 'pinia'
import { computed, ref } from 'vue'
import { commands, type ConflictChoice, type TaskInput, type TaskItem, type TaskStatus } from '@/bindings'
import { askConflict } from '@/composables/useTaskConflict'
import { call } from '@/lib/ipc'
import { withConflict } from '@/lib/taskConflict'

/** A task with the time tracked on it, as the list command returns it (the task's fields are at the top). */
export type { TaskItem }

export const useTasksStore = defineStore('tasks', () => {
  /** All live tasks of the workspace, archived ones included (they carry `archived`; the page hides them). */
  const all = ref<TaskItem[]>([])
  /** When `all` was read (ms): tracked time of the running entry is counted up to then. */
  const loadedAt = ref(Date.now())

  const byId = computed(() => new Map(all.value.map((t) => [t.id, t])))

  async function load() {
    const now = Date.now()
    all.value = await call(commands.taskList({ projectIds: null, statuses: null, assignedToMe: false, includeArchived: true }))
    loadedAt.value = now
  }

  const create = (input: TaskInput, onConflict: ConflictChoice | null = null) => call(commands.taskCreate(input, onConflict))
  const update = (id: string, input: TaskInput, onConflict: ConflictChoice | null = null) =>
    call(commands.taskUpdate(id, input, onConflict))
  const setStatus = (id: string, status: TaskStatus, onConflict: ConflictChoice | null = null) =>
    call(commands.taskSetStatus(id, status, onConflict))
  /** Like `setStatus`, asking what to do when a timer is on something else. `false`: cancelled, nothing changed. */
  const setStatusAsking = async (id: string, status: TaskStatus) =>
    !(await withConflict((choice) => setStatus(id, status, choice), askConflict)).cancelled
  /** Like `update`, asking in the same way. */
  const updateAsking = async (id: string, input: TaskInput) =>
    !(await withConflict((choice) => update(id, input, choice), askConflict)).cancelled
  /** Archives or unarchives a task by hand (the backend keeps an override only when it differs from the automatic rule). */
  const setArchived = (task: TaskItem, archived: boolean) => update(task.id, { ...taskToInput(task), archivedOverride: archived })
  const remove = (id: string) => call(commands.taskDelete(id))
  /** Done ↔ to do, as the checkbox does. */
  const toggleDone = (task: { id: string; status: TaskStatus }) =>
    setStatus(task.id, task.status === 'done' ? 'todo' : 'done')

  return { all, loadedAt, byId, load, create, update, setStatus, setStatusAsking, updateAsking, setArchived, remove, toggleDone }
})

/** The input that stores `task` as it is (for changing single fields). */
export function taskToInput(t: TaskItem): TaskInput {
  return {
    title: t.title,
    projectId: t.projectId,
    activityId: t.activityId,
    status: t.status,
    dueDate: t.dueDate,
    estimateMinutes: t.estimateMinutes,
    assigneeIds: t.assigneeIds,
    tagIds: t.tagIds,
    note: t.note,
    // Only sent when the person changes it.
    archivedOverride: null,
  }
}
