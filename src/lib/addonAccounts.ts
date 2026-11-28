// The app registration of an addon's account (`[oauth.configurable]`): checks
// for the setup form. The app checks the same again (crates/zeima-core/src/addon.rs).

import type { ClientIdFormat, OAuthProvider } from '@/bindings'

const UUID = /^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/
const NIL_UUID = '00000000-0000-0000-0000-000000000000'
const TOKEN = /^[A-Za-z0-9._-]{1,128}$/
const LABEL = /^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$/

/** Whether the package brings a client id of its own. */
export function hasPackagedClientId(provider: OAuthProvider): boolean {
  const id = provider.client_id?.trim() ?? ''
  return id !== '' && id !== NIL_UUID
}

/** i18n key suffix of what is wrong with an entered client id, or `null`. Empty is fine unless `required`. */
export function clientIdProblem(input: string, format: ClientIdFormat, required: boolean): 'required' | 'clientIdUuid' | 'clientIdToken' | null {
  const id = input.trim()
  if (!id) return required ? 'required' : null
  if (format === 'uuid') return UUID.test(id.toLowerCase()) && id !== NIL_UUID ? null : 'clientIdUuid'
  return TOKEN.test(id) && id !== NIL_UUID ? null : 'clientIdToken'
}

/** i18n key suffix of what is wrong with an entered tenant, or `null`. Empty is fine unless `required`. */
export function tenantProblem(input: string, required: boolean): 'required' | 'tenant' | null {
  const trimmed = input.trim()
  if (!trimmed) return required ? 'required' : null
  // Checked before lower-casing, which turns some other characters into ASCII ones.
  if (!/^[!-~]+$/.test(trimmed)) return 'tenant'
  const tenant = trimmed.toLowerCase()
  const ok =
    UUID.test(tenant) ||
    ['common', 'organizations', 'consumers'].includes(tenant) ||
    (tenant.length <= 253 && tenant.includes('.') && tenant.split('.').every((l) => LABEL.test(l)))
  return ok ? null : 'tenant'
}

/** Whether the account signs in with Microsoft, for which the app has setup steps. */
export function isMicrosoftProvider(provider: OAuthProvider): boolean {
  // The host only: the path may hold the `{tenant}` placeholder.
  return /^https:\/\/login\.microsoftonline\.com\//i.test(provider.auth_url)
}

/** The redirect address to register with the provider. */
export function redirectAddress(provider: OAuthProvider): string {
  return `http://${provider.redirect_host ?? '127.0.0.1'}`
}
