import { nextTick } from 'vue'

/** After a refused save: brings the first field marked invalid in the top sheet into view and focuses it. */
export async function showInvalid() {
  await nextTick()
  const sheets = document.querySelectorAll('.t-sheet[data-state="open"]')
  const el = sheets[sheets.length - 1]?.querySelector<HTMLElement>('[aria-invalid="true"]')
  if (!el) return
  el.scrollIntoView({ block: 'center' })
  const target = el.matches('input, textarea, select, button') ? el : el.querySelector<HTMLElement>('input, button')
  target?.focus({ preventScroll: true })
}
