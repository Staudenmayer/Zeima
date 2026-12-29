import { ref } from 'vue'
import { toast } from 'vue-sonner'
import type { TaskInput, TaskItem, TaskStatus } from '@/bindings'
import { AppError, errorMessage } from '@/lib/ipc'
import { archivedPayload } from '@/lib/tasks'
import { taskToInput, useTasksStore } from '@/stores/tasks'

const empty = (): TaskInput => ({ title: '', projectId: null, activityId: null, status: 'todo', dueDate: null, estimateMinutes: null, assigneeIds: [], tagIds: [], note: '', archivedOverride: null })

/**
 * The state and saving of the task form, shared by the dialog (new task, list rows) and the board popover:
 * one form, one save path (including the timer conflict dialog for status changes).
 */
export function useTaskForm(
  task: () => TaskItem | null,
  presets: () => { projectId?: string | null; status?: TaskStatus } = () => ({}),
  /** `keepOnFailure` (touch): a new task is only done once every call went through; the form stays until then. */
  options: { keepOnFailure?: boolean } = {},
) {
  const tasks = useTasksStore()
  const form = ref<TaskInput>(empty())
  /** Edit mode: the archive switch (shows the effective state). */
  const archivedOn = ref(false)
  /** A new task that exists already, although a later step failed: saving again updates it. */
  let createdId: string | null = null

  function reset() {
    createdId = null
    const t = task()
    archivedOn.value = t?.archived ?? false
    form.value = t ? taskToInput(t) : { ...empty(), projectId: presets().projectId ?? null, status: presets().status ?? 'todo' }
  }

  /**
   * Stores the form. `false`: cancelled in the timer conflict dialog, nothing changed. Throws when the backend
   * refuses.
   */
  async function save(): Promise<boolean> {
    const t = task()
    const input = { ...form.value, title: form.value.title.trim(), archivedOverride: t ? archivedPayload(t.archived, archivedOn.value) : null }
    if (t) return tasks.updateAsking(t.id, input)
    if (createdId) return tasks.updateAsking(createdId, input)
    // The backend starts no timer without an activity: with the form staying open, say so before anything exists.
    if (options.keepOnFailure && input.status === 'progress' && !input.activityId) {
      throw new AppError({ code: 'validation', field: 'activityId', message: 'choose an activity' })
    }
    // In progress means tracking: create the task first, so a refused start (no activity) cannot lose or duplicate it.
    const created = await tasks.create({ ...input, status: input.status === 'progress' ? 'todo' : input.status })
    if (input.status === 'progress') {
      if (options.keepOnFailure) {
        createdId = created.id
        return tasks.setStatusAsking(created.id, 'progress')
      }
      try {
        await tasks.setStatusAsking(created.id, 'progress')
      } catch (err) {
        toast.error(errorMessage(err))
      }
    }
    return true
  }

  return { form, archivedOn, reset, save }
}
