// `v-long-press="handler"`: press and hold for 500 ms. Moving cancels; the click that follows is
// swallowed. The context menu (also the keyboard's menu key and Shift+F10) is the alternative.
import type { Directive } from 'vue'

export const LONG_PRESS_MS = 500
const MOVE_PX = 10

interface State {
  handler: () => void
  off: () => void
}
const states = new WeakMap<EventTarget, State>()

export function attachLongPress(el: EventTarget, handler: () => void): () => void {
  let timer: ReturnType<typeof setTimeout> | undefined
  let fired = false
  let x = 0
  let y = 0
  const cancel = () => {
    clearTimeout(timer)
    timer = undefined
  }
  const fire = () => {
    cancel()
    fired = true
    ;(states.get(el)?.handler ?? handler)()
  }
  const listeners: [string, (e: Event) => void, boolean?][] = [
    [
      'pointerdown',
      (e) => {
        const p = e as PointerEvent
        if (p.button) return
        fired = false
        x = p.clientX
        y = p.clientY
        cancel()
        timer = setTimeout(fire, LONG_PRESS_MS)
      },
    ],
    [
      'pointermove',
      (e) => {
        const p = e as PointerEvent
        if (Math.hypot(p.clientX - x, p.clientY - y) > MOVE_PX) cancel()
      },
    ],
    ['pointerup', cancel],
    ['pointercancel', cancel],
    ['pointerleave', cancel],
    [
      'contextmenu',
      (e) => {
        e.preventDefault()
        if (!fired) fire()
      },
    ],
    [
      'keydown',
      (e) => {
        // A fresh key press is not the click of the last long press.
        if ((e as KeyboardEvent).key === 'Enter' || (e as KeyboardEvent).key === ' ') fired = false
      },
    ],
    [
      'click',
      (e) => {
        if (!fired) return
        fired = false
        e.preventDefault()
        e.stopImmediatePropagation()
      },
      true,
    ],
  ]
  for (const [type, fn, capture] of listeners) el.addEventListener(type, fn, capture)
  return () => {
    cancel()
    for (const [type, fn, capture] of listeners) el.removeEventListener(type, fn, capture)
  }
}

export const vLongPress: Directive<HTMLElement, () => void> = {
  // `created` runs before the element's own listeners are added, so the click can be stopped.
  created(el, { value }) {
    states.set(el, { handler: value, off: () => {} })
    states.get(el)!.off = attachLongPress(el, value)
  },
  updated(el, { value }) {
    const s = states.get(el)
    if (s) s.handler = value
  },
  unmounted(el) {
    states.get(el)?.off()
    states.delete(el)
  },
}
