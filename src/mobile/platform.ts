// Decides once, at startup, whether the touch UI (src/mobile) runs instead of the desktop one.
import { connectAndroid } from './androidBridge'

export function detectTouchUi(env: { userAgent: string; maxTouchPoints: number; search: string; dev: boolean; remembered?: boolean }): boolean {
  if (/Android|iPhone|iPad|iPod/i.test(env.userAgent)) return true
  // iPadOS says it is a Mac, but a Mac has no touch screen.
  if (/Macintosh/.test(env.userAgent) && env.maxTouchPoints > 1) return true
  // Dev only: `?touch=1` in a plain browser (remembered for this tab, as reloads drop the query).
  return env.dev && (env.remembered === true || new URLSearchParams(env.search).get('touch') === '1')
}

function decide(): boolean {
  if (typeof window === 'undefined') return false
  const dev = import.meta.env.DEV
  const touch = detectTouchUi({
    userAgent: navigator.userAgent,
    maxTouchPoints: navigator.maxTouchPoints,
    search: window.location.search,
    dev,
    remembered: dev && window.sessionStorage.getItem('touch') === '1',
  })
  if (dev && touch) window.sessionStorage.setItem('touch', '1')
  return touch
}

export const isTouchUi = decide()

/** Once, before the app mounts: safe areas and a keyboard that resizes the page. */
export function prepareTouchDocument() {
  document.documentElement.classList.add('touch')
  document
    .querySelector('meta[name="viewport"]')
    ?.setAttribute('content', 'width=device-width, initial-scale=1.0, viewport-fit=cover, interactive-widget=resizes-content')
  connectAndroid()
}
