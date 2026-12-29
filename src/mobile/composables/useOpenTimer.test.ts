import { describe, expect, it, vi } from 'vitest'
import { effectScope } from 'vue'
import { useOpenTimer } from './useOpenTimer'

describe('useOpenTimer', () => {
  it('goes to the Timer page until the layout is gone', () => {
    vi.stubGlobal('window', new EventTarget())
    const goTo = vi.fn()
    const scope = effectScope()
    scope.run(() => useOpenTimer(goTo))
    window.dispatchEvent(new Event('zeima-open-timer'))
    expect(goTo).toHaveBeenCalledExactlyOnceWith('/')
    scope.stop()
    window.dispatchEvent(new Event('zeima-open-timer'))
    expect(goTo).toHaveBeenCalledTimes(1)
    vi.unstubAllGlobals()
  })
})
