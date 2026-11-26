import { computed } from 'vue'
import { useMediaQuery } from '@vueuse/core'

// Window-width tiers shared by the shell: phone < 540, tablet 540-799,
// desktop >= 800. Mirrors the phone/tablet/compact variants in style.css.
export const PHONE_MAX = 540
export const DESKTOP_MIN = 800

export function useBreakpoint() {
  const isPhone = useMediaQuery(`(max-width: ${PHONE_MAX - 0.02}px)`)
  const isDesktop = useMediaQuery(`(min-width: ${DESKTOP_MIN}px)`)
  const isTablet = computed(() => !isPhone.value && !isDesktop.value)
  return { isPhone, isTablet, isDesktop }
}
