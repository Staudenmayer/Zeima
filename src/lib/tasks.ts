import type { TaskItem, TaskStatus, TimerState } from '@/bindings'

export const STATUSES: { value: TaskStatus; color: string }[] = [
  { value: 'todo', color: '#64748b' },
  { value: 'progress', color: '#3b82f6' },
  { value: 'paused', color: '#f59e0b' },
  { value: 'done', color: '#22c55e' },
]

export const statusColor = (status: TaskStatus) => STATUSES.find((s) => s.value === status)!.color

const ORDER: Record<TaskStatus, number> = { todo: 0, progress: 1, paused: 2, done: 3 }

/** Statuses a task can be given in bulk: only one task can be in progress, the one being tracked. */
export const BULK_STATUSES = STATUSES.filter((s) => s.value !== 'progress')

/** Due date ascending, tasks without one last. */
function byDue(a: TaskItem, b: TaskItem): number {
  const x = a.dueDate ?? '9999-99-99'
  const y = b.dueDate ?? '9999-99-99'
  return x < y ? -1 : x > y ? 1 : 0
}

/** List order: status (to do, in progress, done), then due date. */
export const sortForList = (items: TaskItem[]) =>
  [...items].sort((a, b) => ORDER[a.status] - ORDER[b.status] || byDue(a, b))

/** Board column order: due date. */
export const sortForBoard = (items: TaskItem[]) => [...items].sort(byDue)

/** Past its due date and not done. `today` is `YYYY-MM-DD`. */
export const isOverdue = (task: { dueDate: string | null; status: TaskStatus }, today: string) =>
  task.dueDate !== null && task.dueDate < today && task.status !== 'done'

/** Open and done counts of a set of tasks. */
export function counts(items: { status: TaskStatus }[]) {
  const done = items.filter((t) => t.status === 'done').length
  return { open: items.length - done, done }
}

/** Project filter: `null` stands for "no project"; an empty selection matches everything. */
export const matchesProjects = (task: { projectId: string | null }, selected: (string | null)[]) =>
  selected.length === 0 || selected.includes(task.projectId)

export const matchesStatuses = (task: { status: TaskStatus }, selected: (string | null)[]) =>
  selected.length === 0 || selected.includes(task.status)

/** Progress bar width in percent (at most 100) of tracked time against the estimate; `null` without an estimate. */
export function progressPct(trackedSecs: number, estimateMinutes: number | null): number | null {
  if (!estimateMinutes) return null
  return Math.min(100, (trackedSecs / (estimateMinutes * 60)) * 100)
}

export const overEstimate = (trackedSecs: number, estimateMinutes: number | null) =>
  estimateMinutes !== null && trackedSecs > estimateMinutes * 60

/** `H:MM` of seconds. */
export function hm(secs: number): string {
  const m = Math.floor(Math.max(0, secs) / 60)
  return `${Math.floor(m / 60)}:${String(m % 60).padStart(2, '0')}`
}

/**
 * Tasks to offer for an entry: those of the project (all without one), not done unless it is the one linked.
 * A linked task is always offered.
 */
export function entryTaskOptions<T extends { id: string; projectId: string | null; status: TaskStatus }>(
  all: T[],
  projectId: string | null,
  currentId: string | null,
): T[] {
  return all.filter(
    (t) => t.id === currentId || (t.status !== 'done' && (projectId === null || t.projectId === projectId)),
  )
}

/**
 * A card was dropped on a column: shows the new status at once (`pending`) and stores it. On failure the card goes
 * back and `onError` is told. Dropping on its own column does nothing. Returns whether a change was started.
 */
export async function dropTask(
  task: { id: string; status: TaskStatus },
  target: TaskStatus,
  pending: Map<string, TaskStatus>,
  setStatus: (id: string, status: TaskStatus) => Promise<unknown>,
  onError: (err: unknown) => void,
): Promise<boolean> {
  if ((pending.get(task.id) ?? task.status) === target) return false
  pending.set(task.id, target)
  try {
    // `false` means the change was cancelled (e.g. in the timer conflict dialog): the card goes back.
    if ((await setStatus(task.id, target)) === false) pending.delete(task.id)
  } catch (err) {
    pending.delete(task.id)
    onError(err)
  }
  return true
}

/** The task the timer (running, or paused with an entry to resume) is on, if any. */
export function timerTaskId(state: TimerState): string | null {
  if (state.status === 'running') return state.entry.taskId ?? null
  if (state.status === 'paused') return state.resumeEntry?.taskId ?? null
  return null
}

/** Archived tasks (done for over a week) are hidden unless asked for. */
export const matchesArchived = (t: { archived: boolean }, showArchived: boolean) => showArchived || !t.archived

/** Whether anything narrows the Tasks page (for "Clear filters"); the archived toggle counts only while on. */
export function hasActiveTaskFilter(f: {
  searching: boolean
  projects: unknown[]
  statuses: unknown[]
  list: boolean
  showArchived: boolean
}): boolean {
  return f.searching || f.projects.length > 0 || (f.list && f.statuses.length > 0) || f.showArchived
}

/** What the dialog sends for the archive switch: the wanted state only when it differs from the task's, else `null` (unchanged). */
export const archivedPayload = (current: boolean, wanted: boolean): boolean | null => (wanted === current ? null : wanted)
