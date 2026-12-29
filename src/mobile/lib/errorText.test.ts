import { afterAll, describe, expect, it } from 'vitest'
import { AppError, errorMessage, setErrorTexts } from '@/lib/ipc'
import i18n from '@/plugins/i18n'
import { syncErrorDetail, touchErrorText } from './errorText'

const err = (code: string, message: string, field: string | null = null) => new AppError({ code, message, field })
const t = (key: string) => i18n.global.t(key)

describe('error texts on touch devices', () => {
  afterAll(() => setErrorTexts(null))

  it('names an untrusted certificate, also inside "could not reach"', () => {
    expect(touchErrorText(err('server', 'could not reach the server: io: invalid peer certificate: UnknownIssuer'))).toBe(t('touch.errors.certificate'))
  })

  it('maps known messages', () => {
    expect(touchErrorText(err('server', 'could not reach the server: dns error'))).toBe(t('touch.errors.unreachable'))
    expect(touchErrorText(err('oauth', 'access_denied'))).toBe(t('touch.errors.denied'))
    expect(touchErrorText(err('sync', 'syncing is not part of your plan'))).toBe(t('sync.syncError.plan'))
    expect(touchErrorText(err('validation', 'choose an activity', 'activityId'))).toBe(t('activities.required'))
  })

  it('drops the field name and leaves unknown messages alone', () => {
    expect(touchErrorText(err('validation', 'task not found', 'taskId'))).toBe('task not found')
    expect(touchErrorText(err('oauth', 'invalid_grant'))).toBeNull()
  })

  it('is used by errorMessage only once registered', () => {
    const denied = err('oauth', 'access_denied')
    expect(errorMessage(denied)).toBe('access_denied')
    setErrorTexts(touchErrorText)
    expect(errorMessage(denied)).toBe(t('touch.errors.denied'))
  })

  it('does not repeat what the sync state already says', () => {
    expect(syncErrorDetail('syncing is not part of your plan', 'plan')).toBe('')
    expect(syncErrorDetail('could not reach the server: timeout', 'offline')).toBe('')
    expect(syncErrorDetail('the server answered 500: boom', 'server')).toBe('the server answered 500: boom')
  })
})
