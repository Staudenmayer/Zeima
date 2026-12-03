import type { ConflictChoice } from '@/bindings'
import { AppError } from '@/lib/ipc'

/** The timer entry in the way of a task being put in progress (the backend's `timer_conflict` error). */
export interface TimerConflict {
  entryId: string
  activityName: string | null
  projectName: string | null
  taskId: string | null
  taskTitle: string | null
  /** The timer is paused, not running. */
  paused: boolean
}

/** The conflict an error carries (its message is the conflict as JSON), or `null` for any other error. */
export function conflictOf(err: unknown): TimerConflict | null {
  if (!(err instanceof AppError) || err.code !== 'timer_conflict') return null
  try {
    return JSON.parse(err.message) as TimerConflict
  } catch {
    return null
  }
}

/**
 * Runs `run`; if a timer is in the way, asks what to do (`ask` returns the choice, or `null` to cancel) and runs
 * it again with the choice. `cancelled` means nothing was changed.
 */
export async function withConflict<T>(
  run: (choice: ConflictChoice | null) => Promise<T>,
  ask: (conflict: TimerConflict) => Promise<ConflictChoice | null>,
): Promise<{ cancelled: false; value: T } | { cancelled: true }> {
  try {
    return { cancelled: false, value: await run(null) }
  } catch (err) {
    const conflict = conflictOf(err)
    if (!conflict) throw err
    const choice = await ask(conflict)
    if (!choice) return { cancelled: true }
    return { cancelled: false, value: await run(choice) }
  }
}
