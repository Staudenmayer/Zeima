import { computed, type ComputedRef } from 'vue'
import { useTheme } from 'vuetify'
import type { ThemeName } from '../plugins/vuetify'

export interface SiteTheme {
  isDark: ComputedRef<boolean>
  toggle: () => void
}

export function useSiteTheme(): SiteTheme {
  const theme = useTheme()
  const isDark = computed(() => theme.global.name.value === 'dark')
  function set(name: ThemeName) {
    theme.global.name.value = name
    try { localStorage.setItem('zeima-theme', name) } catch {}
  }
  function toggle() { set(isDark.value ? 'light' : 'dark') }
  return { isDark, toggle }
}
