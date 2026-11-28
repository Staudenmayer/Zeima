import { describe, expect, it } from 'vitest'
import type { AddonInfo, SettingField } from '@/bindings'
import { addressEdited, plainSettings, savedFor, secretsMissing } from './addonSecrets'

const field = (key: string, type: SettingField['type'], bound_to: string | null = null): SettingField => ({ key, label: key, type, bound_to })
const fields = [field('base_url', 'text'), field('token', 'secret', 'base_url')]
const info = (host: string | null) => ({ manifest: { settings: fields }, secrets: [{ key: 'token', savedFor: host }] }) as unknown as AddonInfo

describe('secret settings', () => {
  it('never sends secrets with the other settings', () => {
    expect(plainSettings(fields, { base_url: 'https://a.example', token: 'x' })).toEqual({ base_url: 'https://a.example' })
  })

  it('knows what is saved for which host', () => {
    expect(savedFor(info('a.example'), 'token')).toBe('a.example')
    expect(savedFor(null, 'token')).toBeNull()
    expect(secretsMissing(info(null))).toBe(true)
    expect(secretsMissing(info('a.example'))).toBe(false)
  })

  it('notices an unsaved address', () => {
    expect(addressEdited(fields[1]!, { base_url: 'https://b.example' }, { base_url: 'https://a.example' })).toBe(true)
    expect(addressEdited(fields[1]!, { base_url: ' https://a.example ' }, { base_url: 'https://a.example' })).toBe(false)
  })
})
