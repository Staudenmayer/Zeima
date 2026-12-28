import { computed } from 'vue'
import { useTimerStore } from '@/stores/timer'
import type { StartPreset } from './sheets'
import { run } from './toast'

/** The timer as the touch UI shows it, and its actions with errors shown. */
export function useTimerActions() {
  const timer = useTimerStore()
  const entry = computed(() => timer.running ?? timer.paused?.resumeEntry ?? null)
  const active = computed(() => timer.state.status !== 'idle')
  /** Elapsed time of the current entry; stands still while paused. */
  const elapsedMs = computed(() => {
    if (timer.running) return timer.elapsedMs
    const e = timer.paused?.resumeEntry
    return e?.endAt ? e.endAt - e.startAt : 0
  })
  return {
    entry,
    active,
    elapsedMs,
    paused: computed(() => timer.paused !== null),
    toggle: () => run(timer.paused ? timer.resume : timer.pause),
    stop: () => run(timer.stop),
    /** Starting while something runs stops that first (the backend does). */
    start: (p: StartPreset) =>
      run(() =>
        timer.start({
          activityId: p.activityId ?? null,
          projectId: p.projectId ?? null,
          taskId: p.taskId ?? null,
          tagIds: [],
          note: '',
          billable: null,
        }),
      ),
  }
}
