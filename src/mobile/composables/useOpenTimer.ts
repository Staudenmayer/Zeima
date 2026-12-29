import { useEventListener } from '@vueuse/core'

/** A tap on the timer notification (MainActivity.kt) asks for the Timer page. */
export function useOpenTimer(goTo: (path: string) => unknown) {
  useEventListener(window, 'zeima-open-timer', () => void goTo('/'))
}
