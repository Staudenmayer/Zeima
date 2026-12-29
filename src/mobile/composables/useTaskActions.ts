import { toast } from 'vue-sonner'
import { useI18n } from 'vue-i18n'
import type { TaskItem, TaskStatus } from '@/bindings'
import { timerTaskId } from '@/lib/tasks'
import { useTasksStore } from '@/stores/tasks'
import { useTimerStore } from '@/stores/timer'
import { openStart } from './sheets'
import { run } from './toast'
import { useTouchNav } from './useTouchNav'

/** Status changes and the one-tap start of a task. In progress means tracking, which needs an activity. */
export function useTaskActions() {
  const { t } = useI18n()
  const tasks = useTasksStore()
  const timer = useTimerStore()
  const { goTo } = useTouchNav()

  const tracked = (task: TaskItem) => task.status === 'progress' && timerTaskId(timer.state) === task.id

  async function setStatus(task: TaskItem, status: TaskStatus) {
    if (status === 'progress' && !task.activityId) {
      toast.error(t('activities.required'))
      return false
    }
    let changed = false
    await run(async () => (changed = await tasks.setStatusAsking(task.id, status)))
    return changed
  }

  /** Starts the task (asking for the activity if it has none), or pauses it while it is tracked. */
  async function toggleTimer(task: TaskItem) {
    if (tracked(task)) return void (await setStatus(task, 'paused'))
    if (!task.activityId) return void openStart({ taskId: task.id, projectId: task.projectId })
    if (await setStatus(task, 'progress')) await goTo('/')
  }

  return { tracked, setStatus, toggleTimer }
}
