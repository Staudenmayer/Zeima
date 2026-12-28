// The only routes of the touch UI. Desktop pages and windows are not reachable.
import type { Router, RouteRecordRaw } from 'vue-router'

const page = (path: string, titleKey: string, component: () => Promise<unknown>): RouteRecordRaw => ({
  path,
  component: component as () => Promise<never>,
  meta: { titleKey, layout: 'touch' },
})

export const touchRoutes: RouteRecordRaw[] = [
  page('/', 'touch.nav.today', () => import('./pages/TimerPage.vue')),
  page('/timesheet', 'nav.timesheet', () => import('./pages/TimesheetPage.vue')),
  page('/tasks', 'nav.tasks', () => import('./pages/TasksPage.vue')),
  page('/absences', 'nav.absences', () => import('./pages/AbsencesPage.vue')),
  page('/reports', 'nav.reports', () => import('./pages/ReportsPage.vue')),
  page('/account', 'account.title', () => import('./pages/AccountPage.vue')),
  page('/team', 'nav.team', () => import('./pages/TeamPage.vue')),
  { path: '/:rest(.*)*', redirect: '/' },
]

/** Before the app uses the router. Not in plugins/router.ts: the small desktop windows load that. */
export function useTouchRoutes(router: Router) {
  router.clearRoutes()
  for (const route of touchRoutes) router.addRoute(route)
}
