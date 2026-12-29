import { describe, expect, it } from 'vitest'
import { AppError } from '@/lib/ipc'
import i18n from '@/plugins/i18n'
import { signInMessage } from './useSignIn'

const err = (code: string) => new AppError({ code, message: 'raw', field: null })

describe('sign-in messages', () => {
  it('says nothing about a cancel', () => {
    expect(signInMessage(err('cancelled'))).toBe('')
  })
  it('explains a server that is too old', () => {
    expect(signInMessage(err('server_needs_update'))).toBe(i18n.global.t('touch.account.serverNeedsUpdate'))
  })
  it('keeps other messages', () => {
    expect(signInMessage(err('oauth'))).toBe('raw')
  })
})
