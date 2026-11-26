import { createRouter, createWebHistory } from 'vue-router'

import { routes } from './routes'

const HEADER_OFFSET = 84


function reduced(): boolean {
  try { return window.matchMedia('(prefers-reduced-motion: reduce)').matches } catch { return false }
}

const router = createRouter({
  history: createWebHistory(),
  routes,
  scrollBehavior(to, from, saved) {
    const behavior = reduced() ? 'auto' : 'smooth'
    if (to.hash) {
      return new Promise((resolve) => {
        // wait for the lazy page to render before measuring
        setTimeout(() => resolve({ el: to.hash, top: HEADER_OFFSET, behavior }), from.path === to.path ? 0 : 120)
      })
    }
    if (saved) return saved
    return { top: 0, behavior: 'auto' }
  },
})

router.afterEach((to) => {
  const base = 'Zeima'
  document.title = to.meta.title ? `${to.meta.title} | ${base}` : 'Zeima: time tracking for your system tray'
})

export default router
