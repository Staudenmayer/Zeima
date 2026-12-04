import { ref } from 'vue'
import { toast } from 'vue-sonner'
import type { TaskInput, TaskItem, TaskStatus } from '@/bindings'
import { errorMessage } from '@/lib/ipc'
import { archivedPayload } from '@/lib/tasks'
import { taskToInput, useTasksStore } from '@/stores/tasks'

const empty = (): TaskInput => ({ title: '', projectId: null, activityId: null, status: 'todo', dueDate: null, estimateMinutes: null, assigneeIds: [], tagIds: [], note: '', archivedOverride: null })

/**
 * The state and saving of the task form, shared by the dialog (new task, list rows) and the board popover:
 * one form, one save path (including the timer conflict dialog for status changes).
 */
export function useTaskForm(task: () => TaskItem | null, presets: () => { projectId?: string | null; status?: TaskStatus } = () => ({})) {
  const tasks = useTasksStore()
  const form = ref<TaskInput>(empty())
  /** Edit mode: the archive switch (shows the effective state). */
  const archivedOn = ref(false)

  function reset() {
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
    // In progress means tracking: create the task first, so a refused start (no activity) cannot lose or duplicate it.
    const created = await tasks.create({ ...input, status: input.status === 'progress' ? 'todo' : input.status })
    if (input.status === 'progress') {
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
