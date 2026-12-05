import type { TaskItem, TaskStatus } from '@/bindings'
import { addDays, toDateInput } from '@/lib/time'
import { isOverdue } from '@/lib/tasks'


export interface TaskStats {
  /** Open (not done, not archived) tasks per status; `done` counts the non-archived done tasks. */
  byStatus: Record<TaskStatus, number>
  open: number
  overdue: number
  /** Not done, due today up to 7 days ahead (overdue ones are not counted). */
  dueSoon: number
  /** Tasks whose `completedAt` (ms) lies in [weekStart, weekStart + 7 days). Archived ones count: they were done this week. */
  doneThisWeek: number
  /** Seconds tracked on open tasks. */
  trackedOpenSecs: number
}

/**
 * Figures for the dashboard. `now` and `weekStart` are ms (the start of the current week per the week-start setting);
 * `completedAt` is ms, `trackedSecs` seconds, `estimateMinutes` minutes, `dueDate` is `YYYY-MM-DD`.
 */
export function taskStats(items: TaskItem[], now: number, weekStart: number): TaskStats {
  const today = toDateInput(now)
  const soonLimit = toDateInput(addDays(now, 7))
  const weekEnd = addDays(weekStart, 7)
  const byStatus: Record<TaskStatus, number> = { todo: 0, progress: 0, paused: 0, done: 0 }
  const s: TaskStats = {
    byStatus,
    open: 0,
    overdue: 0,
    dueSoon: 0,
    doneThisWeek: 0,
    trackedOpenSecs: 0,
  }
  for (const t of items) {
    if (t.status === 'done' && t.completedAt !== null && t.completedAt >= weekStart && t.completedAt < weekEnd) s.doneThisWeek++
    if (t.archived) continue
    byStatus[t.status]++
    if (t.status === 'done') continue
    s.open++
    s.trackedOpenSecs += t.trackedSecs
    if (isOverdue(t, today)) s.overdue++
    else if (t.dueDate !== null && t.dueDate <= soonLimit) s.dueSoon++
  }
  return s
}
