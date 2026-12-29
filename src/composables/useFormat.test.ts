import { beforeEach, describe, expect, it, vi } from 'vitest'
import { ref } from 'vue'

const locale = vi.hoisted(() => ({ value: 'en' }))
const settings = vi.hoisted(() => ({ systemRegion: 'US', settings: { dateFormat: 'auto' }, hour12: false, dateOrder: 'dmy' }))
vi.mock('vue-i18n', () => ({ useI18n: () => ({ locale: ref(locale.value) }) }))
vi.mock('@/stores/settings', () => ({ useSettingsStore: () => settings }))
vi.mock('@/lib/time', () => ({ getTimeZone: () => 'UTC' }))

import { useFormat } from './useFormat'

const from = Date.UTC(2026, 11, 27)
const last = Date.UTC(2027, 0, 2)

beforeEach(() => {
  settings.settings.dateFormat = 'auto'
})

describe('dateRange', () => {
  it.each([
    ['en', 'US', 'Dec 27 – Jan 2, 2027'],
    ['de', 'DE', '27. Dez. – 2. Jan. 2027'],
  ])('writes both ends short (%s)', (lang, region, expected) => {
    locale.value = lang
    settings.systemRegion = region
    expect(useFormat().dateRange(from, last)).toBe(expected)
  })

  it('keeps a numeric date format', () => {
    settings.settings.dateFormat = 'dmy'
    expect(useFormat().dateRange(from, last)).toBe('27.12.2026 – 02.01.2027')
  })

  it('leaves longDate as it was', () => {
    locale.value = 'en'
    settings.systemRegion = 'US'
    expect(useFormat().longDate(last)).toBe('January 2, 2027')
  })
})
