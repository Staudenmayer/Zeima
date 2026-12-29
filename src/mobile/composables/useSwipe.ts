// Swiping sideways over an element. The arrows next to it do the same, so nothing depends on it.
import { swipeStep } from '../lib/timesheet'

export function useSwipe(go: (step: -1 | 1) => void) {
  let from: { x: number; y: number; id: number } | null = null
  let swallow = false
  return {
    pointerdown: (e: PointerEvent) => {
      swallow = false
      from = e.isPrimary ? { x: e.clientX, y: e.clientY, id: e.pointerId } : null
    },
    pointerup: (e: PointerEvent) => {
      const start = from
      from = null
      if (!start || start.id !== e.pointerId) return
      const step = swipeStep(e.clientX - start.x, e.clientY - start.y)
      if (!step) return
      swallow = true
      go(step)
    },
    pointercancel: () => (from = null),
    // The click that ends a swipe is not a tap on what was under the finger.
    clickCapture: (e: Event) => {
      if (!swallow) return
      swallow = false
      e.stopPropagation()
      e.preventDefault()
    },
  }
}
