import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { LONG_PRESS_MS, attachLongPress } from './longPress'

const event = (type: string, props: object = {}) => Object.assign(new Event(type, { cancelable: true }), { button: 0, clientX: 0, clientY: 0, ...props })

describe('long press', () => {
  const el = new EventTarget()
  const handler = vi.fn()
  const click = vi.fn()
  let off: () => void
  beforeEach(() => {
    vi.useFakeTimers()
    handler.mockReset()
    click.mockReset()
    off = attachLongPress(el, handler)
    el.addEventListener('click', click)
  })
  afterEach(() => {
    off()
    el.removeEventListener('click', click)
    vi.useRealTimers()
  })

  it('fires after 500 ms and swallows the click that follows', () => {
    el.dispatchEvent(event('pointerdown'))
    vi.advanceTimersByTime(LONG_PRESS_MS)
    el.dispatchEvent(event('pointerup'))
    el.dispatchEvent(event('click'))
    expect(handler).toHaveBeenCalledOnce()
    expect(click).not.toHaveBeenCalled()
    el.dispatchEvent(event('click'))
    expect(click).toHaveBeenCalledOnce()
  })

  it('is cancelled by moving or letting go early', () => {
    el.dispatchEvent(event('pointerdown'))
    el.dispatchEvent(event('pointermove', { clientX: 20 }))
    vi.advanceTimersByTime(LONG_PRESS_MS)
    el.dispatchEvent(event('pointerdown'))
    el.dispatchEvent(event('pointerup'))
    vi.advanceTimersByTime(LONG_PRESS_MS)
    expect(handler).not.toHaveBeenCalled()
  })

  it('takes the context menu (and the menu key) instead, once', () => {
    el.dispatchEvent(event('contextmenu'))
    el.dispatchEvent(event('contextmenu'))
    expect(handler).toHaveBeenCalledOnce()
  })
})
