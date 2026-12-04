import { onScopeDispose, ref } from 'vue'
import { startOfDay } from '@/lib/time'

/** Start of the current day; moves on at midnight (checked every minute). */
export function useToday() {
  const today = ref(startOfDay(Date.now()))
  const id = setInterval(() => {
    today.value = startOfDay(Date.now())
  }, 60_000)
  onScopeDispose(() => clearInterval(id))
  return today
}
