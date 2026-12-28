import { describe, expect, it } from 'vitest'
import { detectTouchUi } from './platform'

const env = (userAgent: string, over = {}) => ({ userAgent, maxTouchPoints: 0, search: '', dev: false, ...over })
const LINUX = 'Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15'
const MAC = 'Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)'

describe('detectTouchUi', () => {
  it('runs on Android and iOS', () => {
    expect(detectTouchUi(env('Mozilla/5.0 (Linux; Android 15; Pixel 9; wv)'))).toBe(true)
    expect(detectTouchUi(env('Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X)'))).toBe(true)
    expect(detectTouchUi(env(MAC, { maxTouchPoints: 5 }))).toBe(true)
  })

  it('does not run on desktops, touch screen or not', () => {
    expect(detectTouchUi(env(LINUX, { maxTouchPoints: 10 }))).toBe(false)
    expect(detectTouchUi(env(MAC))).toBe(false)
    expect(detectTouchUi(env('Mozilla/5.0 (Windows NT 10.0)', { maxTouchPoints: 10 }))).toBe(false)
  })

  it('takes ?touch=1 in dev only', () => {
    expect(detectTouchUi(env(LINUX, { search: '?touch=1', dev: true }))).toBe(true)
    expect(detectTouchUi(env(LINUX, { remembered: true, dev: true }))).toBe(true)
    expect(detectTouchUi(env(LINUX, { search: '?touch=1', remembered: true }))).toBe(false)
  })
})
