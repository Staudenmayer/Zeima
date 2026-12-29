import { createRouter, createWebHistory } from 'vue-router'
import { routes, handleHotUpdate } from 'vue-router/auto-routes'
import { isTouchUi } from '@/mobile/platform'

export const router = createRouter({
  history: createWebHistory(),
  // Android and iOS swap these for their own pages before the first navigation (see main.ts).
  routes,
})

// This will update routes at runtime without reloading the page
if (import.meta.hot && !isTouchUi) { 
  handleHotUpdate(router) 
} 
router.onError((err) => console.error('navigation failed', err))
