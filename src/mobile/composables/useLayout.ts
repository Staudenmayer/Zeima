import { useMediaQuery } from '@vueuse/core'

/** Tablet (left rail) from this width, phone (bottom tabs) below. */
export const TABLET_MIN = 600

export const useIsTablet = () => useMediaQuery(`(min-width: ${TABLET_MIN}px)`)
