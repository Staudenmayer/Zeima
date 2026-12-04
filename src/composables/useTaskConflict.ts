import { ref } from 'vue'
import type { ConflictChoice } from '@/bindings'
import type { TimerConflict } from '@/lib/taskConflict'

// One conflict dialog for the Tasks page: `askConflict` opens it and resolves with the choice (`null`: cancelled).
export const pendingConflict = ref<{ conflict: TimerConflict; resolve: (choice: ConflictChoice | null) => void } | null>(null)

export function askConflict(conflict: TimerConflict): Promise<ConflictChoice | null> {
  pendingConflict.value?.resolve(null)
  return new Promise((resolve) => {
    pendingConflict.value = {
      conflict,
      resolve: (choice) => {
        pendingConflict.value = null
        resolve(choice)
      },
    }
  })
}
