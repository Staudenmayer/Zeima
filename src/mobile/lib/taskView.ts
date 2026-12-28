import type { TaskStatus } from '@/bindings'
import { STATUSES } from '@/lib/tasks'

export type TaskChip = TaskStatus | 'all'

/** How many tasks each filter chip shows. */
export function chipCounts(tasks: { status: TaskStatus }[]): Record<TaskChip, number> {
  const out: Record<TaskChip, number> = { all: tasks.length, todo: 0, progress: 0, paused: 0, done: 0 }
  for (const t of tasks) out[t.status]++
  return out
}

/** A tap on the status pill: to do, in progress, done, to do. A paused task goes on. */
export const nextStatus = (s: TaskStatus): TaskStatus =>
  s === 'progress' ? 'done' : s === 'done' ? 'todo' : 'progress'

/** The column next to `s` on the board, or `null` at the ends. */
export const neighbour = (s: TaskStatus, by: -1 | 1): TaskStatus | null =>
  STATUSES[STATUSES.findIndex((x) => x.value === s) + by]?.value ?? null
