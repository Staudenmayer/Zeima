import { describe, expect, it } from 'vitest'
import type { AddonInfo } from '@/bindings'
import de from '@/i18n/de'
import en from '@/i18n/en'
import { addonControls } from './addons'
import { AppError, errorMessage } from './ipc'

const info = (paused: boolean) => ({ paused, manifest: { settings: [{ key: 'url' }], oauth: [{ id: 'ms' }] } }) as unknown as AddonInfo

describe('an add-on of another account', () => {
  it('offers nothing but removing it', () => {
    expect(addonControls(info(false))).toEqual({ settings: true, toggle: true, accounts: true })
    expect(addonControls(info(true))).toEqual({ settings: false, toggle: false, accounts: false })
  })

  it('says why in both languages', () => {
    for (const messages of [en, de]) {
      expect(messages.addons.paused.title).toBeTruthy()
      expect(messages.addons.paused.body).toBeTruthy()
    }
  })

  it('explains a refused command', () => {
    const refused = new AppError({ code: 'addon_other_account', message: 'refused', field: null })
    expect([en.addons.paused.body, de.addons.paused.body]).toContain(errorMessage(refused))
  })
})
