import { onMounted, onUnmounted } from 'vue'

/**
 * Keeps `--t-kb` at the height the virtual keyboard covers (0 where the page itself shrinks) and
 * brings the focused field into view. Sheets sit above that height.
 */
export function useKeyboardInset() {
  const vv = window.visualViewport
  const reveal = () => {
    const el = document.activeElement
    if (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement) el.scrollIntoView({ block: 'nearest' })
  }
  const update = () => {
    const covered = vv ? Math.max(0, window.innerHeight - vv.height - vv.offsetTop) : 0
    document.documentElement.style.setProperty('--t-kb', `${Math.round(covered)}px`)
    requestAnimationFrame(reveal)
  }
  onMounted(() => vv?.addEventListener('resize', update))
  onUnmounted(() => vv?.removeEventListener('resize', update))
}
