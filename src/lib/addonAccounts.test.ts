import { describe, expect, it } from 'vitest'
import type { OAuthProvider } from '@/bindings'
import { clientIdProblem, hasPackagedClientId, isMicrosoftProvider, redirectAddress, tenantProblem } from './addonAccounts'

const GUID = '12345678-90ab-cdef-1234-567890abcdef'
const NIL = '00000000-0000-0000-0000-000000000000'
const provider = (extra: Partial<OAuthProvider> = {}): OAuthProvider => ({
  id: 'ms',
  name: 'M',
  auth_url: 'https://login.microsoftonline.com/{tenant}/oauth2/v2.0/authorize',
  token_url: 'https://login.microsoftonline.com/{tenant}/oauth2/v2.0/token',
  ...extra,
})

describe('the account setup checks', () => {
  it('accepts client ids of the declared format', () => {
    expect(clientIdProblem(` ${GUID.toUpperCase()} `, 'uuid', true)).toBeNull()
    for (const bad of [NIL, '123', `${GUID}0`, GUID.split('-').join('')]) expect(clientIdProblem(bad, 'uuid', false), bad).toBe('clientIdUuid')
    expect(clientIdProblem('123.apps.googleusercontent.com', 'token', true)).toBeNull()
    for (const bad of [NIL, 'a b', 'a/b', 'ä', 'x'.repeat(129)]) expect(clientIdProblem(bad, 'token', false), bad).toBe('clientIdToken')
    expect(clientIdProblem('  ', 'uuid', true)).toBe('required')
    expect(clientIdProblem('', 'uuid', false)).toBeNull()
  })

  it('accepts only tenants that stay one path segment', () => {
    for (const good of ['common', 'Organizations', 'consumers', GUID, 'contoso.com', ' a-b.onmicrosoft.com ']) {
      expect(tenantProblem(good, true), good).toBeNull()
    }
    const bad = ['contoso', 'a/b', '..', 'a..b', 'a.com.', '%2f', 'x?y', 'x#', '@h', 'a.com:1', 'a b.com', '-a.com', 'bücher.de', 'K.com', `${'abcdefghi.'.repeat(26)}com`, `${'a'.repeat(64)}.com`]
    for (const t of bad) expect(tenantProblem(t, false), t).toBe('tenant')
    expect(tenantProblem('', true)).toBe('required')
    expect(tenantProblem('', false)).toBeNull()
  })

  it('knows what the package and the provider bring', () => {
    expect(hasPackagedClientId(provider())).toBe(false)
    expect(hasPackagedClientId(provider({ client_id: NIL }))).toBe(false)
    expect(hasPackagedClientId(provider({ client_id: 'abc' }))).toBe(true)
    expect(isMicrosoftProvider(provider())).toBe(true)
    expect(isMicrosoftProvider(provider({ auth_url: 'https://login.microsoftonline.com.example.com/a' }))).toBe(false)
    expect(redirectAddress(provider())).toBe('http://127.0.0.1')
    expect(redirectAddress(provider({ redirect_host: 'localhost' }))).toBe('http://localhost')
  })
})
