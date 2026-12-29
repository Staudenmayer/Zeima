// The Android activity (MainActivity.kt) tells the page the safe areas, as a WebView does not reliably report
// `env(safe-area-inset-*)`, and gets the app's theme for the status bar icons.

export interface AndroidBridge {
  /** `top,right,bottom,left` in CSS px. */
  safeArea(): string
  setDarkTheme(dark: boolean): void
}

const SIDES = ['top', 'right', 'bottom', 'left'] as const

export function applySafeArea(value: string, style: Pick<CSSStyleDeclaration, 'setProperty'>) {
  const parts = value.split(',').map(Number)
  SIDES.forEach((side, i) => {
    const px = parts[i]
    if (px !== undefined && Number.isFinite(px)) style.setProperty(`--android-safe-${side}`, `${px}px`)
  })
}

/** Does nothing where there is no bridge (iOS, a browser). */
export function connectAndroid(bridge = (window as { ZeimaAndroid?: AndroidBridge }).ZeimaAndroid) {
  if (!bridge) return
  const root = document.documentElement
  const insets = () => applySafeArea(bridge.safeArea(), root.style)
  window.addEventListener('zeima-insets', insets)
  insets()
  const theme = () => bridge.setDarkTheme(root.classList.contains('dark'))
  new MutationObserver(theme).observe(root, { attributes: true, attributeFilter: ['class'] })
  theme()
}
