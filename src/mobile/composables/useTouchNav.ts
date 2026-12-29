import { BarChart3, CalendarDays, CalendarX2, Clock, SquareCheckBig, Users } from '@lucide/vue'
import { computed, nextTick } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRouter } from 'vue-router'
import { useWorkspaceStore } from '@/stores/workspace'
import { backStack } from './backStack'
import { useIsTablet } from './useLayout'

/**
 * History stays at most [first tab, current page]: back goes to the first tab, then leaves the app.
 */
export function useTouchNav() {
  const { t } = useI18n()
  const router = useRouter()
  const workspaces = useWorkspaceStore()
  const tablet = useIsTablet()

  const items = computed(() => [
    { path: '/', label: t(tablet.value ? 'touch.nav.today' : 'touch.nav.timer'), icon: Clock },
    { path: '/timesheet', label: t('nav.timesheet'), short: t('touch.nav.timesheet'), icon: CalendarDays },
    { path: '/tasks', label: t('nav.tasks'), icon: SquareCheckBig },
    { path: '/absences', label: t('nav.absences'), short: t('touch.nav.absences'), icon: CalendarX2 },
    { path: '/reports', label: t('nav.reports'), icon: BarChart3 },
    ...(workspaces.inOrg ? [{ path: '/team', label: t('nav.team'), icon: Users }] : []),
  ])

  async function goTo(path: string) {
    // A sheet closing right now releases its history entry only after the next render.
    await nextTick()
    await backStack().settled()
    if (path === router.currentRoute.value.path) return
    // A settings sub-page still has its history entry.
    backStack().closeAll()
    await nextTick()
    await backStack().settled()
    const current = router.currentRoute.value.path
    if (current === '/') await router.push(path)
    else if (path === '/' && window.history.state?.back === '/') router.back()
    else await router.replace(path)
  }

  return { items, goTo }
}
