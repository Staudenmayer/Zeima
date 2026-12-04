import { useTasksStore } from '@/stores/tasks'
import { useTimerStore } from '@/stores/timer'

/** Tracked seconds of a task. The one being tracked ticks: its running entry has grown since the list was read. */
export function useLiveTracked() {
  const timer = useTimerStore()
  const tasks = useTasksStore()
  return (task: { id: string; trackedSecs: number }) => {
    const running = timer.running
    const extra = running && running.taskId === task.id ? Math.max(0, (timer.now - tasks.loadedAt) / 1000) : 0
    return task.trackedSecs + extra
  }
}
