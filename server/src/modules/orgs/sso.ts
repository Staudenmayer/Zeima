// Single sign-on per organization (SPEC §7.2, Phase 7): an organization connects its own identity
// provider (Microsoft Entra ID, Google Workspace, any OIDC or SAML provider); people whose email
// address is in the organization's domains are sent there when they sign in and join the
// organization. Keycloak does the work (an identity provider linked to the organization,
// src/keycloak/admin.ts); these routes are how an owner or admin sets it up.

import { createHmac } from 'node:crypto'
import { lookup as dnsLookup } from 'node:dns'
import { lookup, resolveTxt } from 'node:dns/promises'
import http from 'node:http'
import https from 'node:https'
import { isIP } from 'node:net'
import type { FastifyPluginAsyncTypebox } from '@fastify/type-provider-typebox'
import { Type } from 'typebox'
import type { Config } from '../../config.ts'
import { SSO_ADDRESS_KEYS, ssoAlias, type KeycloakAdmin, type SsoInput } from '../../keycloak/admin.ts'
import { SECURITY } from '../../plugins/auth.ts'
import { authorize } from '../../plugins/authz.ts'
import { HttpProblem, problems } from '../../plugins/errors.ts'
import { perReplica, SHARED_QUOTAS, SharedQuota } from '../../plugins/quota.ts'
import { audit } from './service.ts'

const OrgParams = Type.Object({ orgId: Type.String({ format: 'uuid' }) })
const Protocol = Type.Union([Type.Literal('oidc'), Type.Literal('saml')])

const SsoView = Type.Object(
  {
    configured: Type.Boolean(),
    redirectUri: Type.String({ description: 'Give this to the identity provider as the address it redirects back to (OIDC) or posts the assertion to (SAML)' }),
    samlMetadataUrl: Type.String({ description: 'The service provider metadata of a SAML identity provider' }),
    domainChallenge: Type.Union([Type.Null(), Type.Object({ name: Type.String(), value: Type.String() })], {
      description: 'When domains must be proven: the TXT record to publish for each domain (`<name>.<domain>` with this value); `null` when not required',
    }),
    protocol: Type.Optional(Protocol),
    name: Type.Optional(Type.String()),
    sourceUrl: Type.Optional(Type.String()),
    clientId: Type.Optional(Type.String()),
    domains: Type.Array(Type.String()),
    enabled: Type.Boolean(),
  },
  { description: 'The organization\'s single sign-on; the client secret is never returned' },
)

const SsoBody = Type.Object({
  protocol: Protocol,
  name: Type.String({ minLength: 1, maxLength: 80, description: 'Shown to the people who sign in' }),
  sourceUrl: Type.String({ minLength: 1, maxLength: 500, description: 'OIDC: the issuer address; SAML: the metadata address' }),
  clientId: Type.Optional(Type.String({ minLength: 1, maxLength: 200 })),
  clientSecret: Type.Optional(Type.String({ minLength: 1, maxLength: 500, description: 'Left out on a change, the stored secret stays' })),
  domains: Type.Array(Type.String({ minLength: 1, maxLength: 253 }), { minItems: 1, maxItems: 10, description: 'Email domains whose people sign in here' }),
  enabled: Type.Optional(Type.Boolean({ default: true })),
})

const DOMAIN = /^(?=.{1,253}$)([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,63}$/
export const CHALLENGE_NAME = '_zeima-challenge'

/** Whether an IPv4 address is anything but an ordinary public one (private, loopback, link-local, documentation, benchmarking, multicast, reserved). */
function privateV4(a: number, b: number, c: number): boolean {
  return (
    a === 0 || a === 10 || a === 127 || a >= 224 ||
    (a === 100 && b >= 64 && b <= 127) ||
    (a === 169 && b === 254) ||
    (a === 172 && b >= 16 && b <= 31) ||
    (a === 192 && b === 168) ||
    (a === 192 && b === 0 && (c === 0 || c === 2)) ||
    (a === 192 && b === 88 && c === 99) ||
    (a === 198 && (b === 18 || b === 19)) ||
    (a === 198 && b === 51 && c === 100) ||
    (a === 203 && b === 0 && c === 113)
  )
}

/** The 16 bytes of an IPv6 address in any notation (compressed, long, with a dotted tail), or null. */
function v6Bytes(ip: string): number[] | null {
  let text = ip.toLowerCase().split('%')[0]!
  const tail = /(\d+)\.(\d+)\.(\d+)\.(\d+)$/.exec(text)
  if (tail) {
    const q = tail.slice(1).map(Number)
    if (q.some((n) => n > 255)) return null
    text = `${text.slice(0, tail.index)}${((q[0]! << 8) | q[1]!).toString(16)}:${((q[2]! << 8) | q[3]!).toString(16)}`
  }
  const halves = text.split('::')
  if (halves.length > 2) return null
  const groups = (part: string) => (part === '' ? [] : part.split(':'))
  const head = groups(halves[0]!)
  const rest = halves.length === 2 ? groups(halves[1]!) : []
  const missing = 8 - head.length - rest.length
  if (halves.length === 1 ? head.length !== 8 : missing < 1) return null
  const all = [...head, ...Array<string>(halves.length === 2 ? missing : 0).fill('0'), ...rest]
  const out: number[] = []
  for (const g of all) {
    if (!/^[0-9a-f]{1,4}$/.test(g)) return null
    const n = parseInt(g, 16)
    out.push(n >> 8, n & 255)
  }
  return out
}

/**
 * Whether an address is not an ordinary public one. IPv4 is checked against every special-use range; IPv6 is an
 * allow-list (global unicast, 2000::/3 only), and the forms that carry an IPv4 address (mapped, compatible, NAT64)
 * are judged by the address inside them. Anything that cannot be read is refused.
 */
export function privateAddress(ip: string): boolean {
  if (isIP(ip) === 4) {
    const [a = 0, b = 0, c = 0] = ip.split('.').map(Number)
    return privateV4(a, b, c)
  }
  const bytes = v6Bytes(ip)
  if (!bytes) return true
  const zeros = (n: number) => bytes.slice(0, n).every((x) => x === 0)
  const embedded = () => privateV4(bytes[12]!, bytes[13]!, bytes[14]!)
  if (zeros(10) && bytes[10] === 0xff && bytes[11] === 0xff) return embedded() // ::ffff:a.b.c.d
  if (zeros(12)) return true // ::, ::1 and IPv4-compatible addresses: never a public host
  if (bytes[0] === 0x00 && bytes[1] === 0x64 && bytes[2] === 0xff && bytes[3] === 0x9b && bytes.slice(4, 12).every((x) => x === 0)) return embedded() // NAT64
  if ((bytes[0]! & 0xe0) !== 0x20) return true // outside 2000::/3
  if (bytes[0] === 0x20 && bytes[1] === 0x02) return true // 6to4
  if (bytes[0] === 0x20 && bytes[1] === 0x01 && (bytes[2] === 0 && bytes[3] === 0)) return true // Teredo
  if (bytes[0] === 0x20 && bytes[1] === 0x01 && bytes[2] === 0x0d && bytes[3] === 0xb8) return true // documentation
  return false
}

/**
 * The address Keycloak is asked to read the provider's metadata from. Keycloak fetches it from its
 * own network, so an address that reaches inside it must be refused: https only, no login in the
 * address, no names or numbers on a private network (also after resolving the name).
 */
export type Resolver = (host: string) => Promise<{ address: string }[]>
const systemResolver: Resolver = (host) => lookup(host, { all: true })

export async function checkSourceUrl(raw: string, allowPrivate: boolean, resolver: Resolver = systemResolver): Promise<URL> {
  let url: URL
  try {
    url = new URL(raw)
  } catch {
    throw new HttpProblem(400, 'bad_request', 'the address is not a web address')
  }
  if (url.username || url.password) throw new HttpProblem(400, 'bad_request', 'the address must not contain a user name or password')
  if (allowPrivate) {
    if (url.protocol !== 'https:' && url.protocol !== 'http:') throw new HttpProblem(400, 'bad_request', 'the address must start with https://')
    return url
  }
  if (url.protocol !== 'https:') throw new HttpProblem(400, 'bad_request', 'the address must start with https://')
  const host = url.hostname.replace(/^\[|\]$/g, '').toLowerCase()
  const internalName = host === 'localhost' || host.endsWith('.localhost') || host.endsWith('.local') || host.endsWith('.internal') || !host.includes('.')
  if (isIP(host) || internalName) throw new HttpProblem(400, 'bad_request', 'the address must be a public host name')
  const found = await resolver(host).catch(() => [])
  if (found.length === 0) throw new HttpProblem(400, 'bad_request', 'the host of the address cannot be found')
  if (found.some((f) => privateAddress(f.address))) throw new HttpProblem(400, 'bad_request', 'the address must be a public host name')
  return url
}

/** Most the API reads of a provider's metadata document. */
const MAX_METADATA_BYTES = 1024 * 1024

/**
 * Reads the provider's metadata document itself, so that Keycloak never has to go to an address a tenant
 * chose. The connection goes to the very address that was checked (no second look-up that could answer
 * differently, DNS rebinding), redirects are not followed, and the answer is size- and time-limited.
 */
export async function fetchMetadata(url: URL, allowPrivate: boolean, resolver: Resolver = systemResolver): Promise<string> {
  const client = url.protocol === 'https:' ? https : http
  return new Promise<string>((resolve, reject) => {
    const req = client.request(
      url,
      {
        method: 'GET',
        timeout: 10_000,
        headers: { accept: 'application/json, application/samlmetadata+xml, application/xml, text/xml', 'user-agent': 'zeima-api' },
        // The address that is connected to is the address that was checked.
        lookup: ((host: string, options: { all?: boolean }, callback: (...args: unknown[]) => void) => {
          resolver(host).then(
            (found) => {
              if (found.length === 0 || (!allowPrivate && found.some((f) => privateAddress(f.address)))) return callback(new Error('the address must be a public host name'))
              const first = found[0]!.address
              const entry = { address: first, family: isIP(first) }
              if (options.all) callback(null, [entry])
              else callback(null, first, entry.family)
            },
            (err: unknown) => callback(err),
          )
        }) as unknown as typeof dnsLookup,
      },
      (res) => {
        if (res.statusCode !== 200) {
          res.resume()
          return reject(new HttpProblem(400, 'bad_request', `the provider's metadata address answered ${res.statusCode}${res.statusCode && res.statusCode < 400 && res.statusCode >= 300 ? ' (redirects are not followed)' : ''}`))
        }
        const chunks: Buffer[] = []
        let size = 0
        res.on('data', (chunk: Buffer) => {
          size += chunk.length
          if (size > MAX_METADATA_BYTES) {
            req.destroy(new HttpProblem(400, 'bad_request', 'the provider\'s metadata is larger than 1 MB'))
            return
          }
          chunks.push(chunk)
        })
        res.on('end', () => resolve(Buffer.concat(chunks).toString('utf8')))
        res.on('error', reject)
      },
    )
    req.on('timeout', () => req.destroy(new HttpProblem(400, 'bad_request', 'the provider\'s metadata address did not answer in time')))
    req.on('error', (err) => reject(err instanceof HttpProblem ? err : new HttpProblem(400, 'bad_request', `the provider's metadata could not be read: ${err.message}`)))
    req.end()
  })
}

/**
 * Keycloak contacts these addresses at every sign-in, with the organization's client secret in the token
 * request: a provider whose metadata names an internal address must not be set up.
 */
export async function checkImportedAddresses(config: Record<string, string>, allowPrivate: boolean, resolver: Resolver = systemResolver): Promise<void> {
  if (allowPrivate) return
  for (const key of SSO_ADDRESS_KEYS) {
    const value = config[key]
    if (!value) continue
    try {
      await checkSourceUrl(value, false, resolver)
    } catch {
      throw new HttpProblem(400, 'bad_request', `the provider's metadata points ${key} at an address that is not public`)
    }
  }
}

export function normalizeDomains(domains: readonly string[]): string[] {
  const out = [...new Set(domains.map((d) => d.trim().toLowerCase().replace(/^@/, '')))]
  for (const d of out) {
    if (!DOMAIN.test(d)) throw new HttpProblem(400, 'bad_request', `"${d}" is not an email domain such as example.com`)
  }
  return out
}

export interface SsoRouteOptions {
  config: Config
  /** The TXT records of a name; the real DNS unless a test gives its own. */
  txt?: (name: string) => Promise<string[][]>
  /** Resolves a host name to its addresses; the real DNS unless a test gives its own. */
  resolver?: Resolver
  /** Reads a provider's metadata document; the real network unless a test gives its own. */
  fetchMetadata?: (url: URL) => Promise<string>
}

export const ssoRoutes: FastifyPluginAsyncTypebox<SsoRouteOptions> = async (app, { config, txt = resolveTxt, resolver, fetchMetadata: fetchDocument }) => {
  const keycloak = (): KeycloakAdmin => {
    if (!app.keycloakAdmin) {
      throw new HttpProblem(503, 'org_admin_unavailable', 'organization management is not set up: the API has no Keycloak admin credentials')
    }
    return app.keycloakAdmin
  }
  const database = () => {
    if (!app.db) throw new HttpProblem(503, 'unavailable', 'the database is not configured')
    return app.db
  }
  const actorIn = (request: { user: NonNullable<import('fastify').FastifyRequest['user']> }, orgId: string) => {
    if (!request.user.orgs[orgId]) throw new HttpProblem(403, 'org_forbidden', 'you are not a member of this organization')
    return { user: request.user, orgId }
  }

  /**
   * Each change reads a provider's metadata and talks to Keycloak: a few a minute is plenty. Kept in the database, so
   * 30 a minute holds across all replicas (fixed clock-minute windows). Fails OPEN: if the counter cannot be read or
   * written, a coalesced warning is logged and this replica counts on its own (same limit, divided by
   * RATE_LIMIT_REPLICA_DIVISOR), because the change itself does not need the counter table.
   */
  let changes: SharedQuota | null = null
  const changeQuota = () =>
    (changes ??= new SharedQuota(database(), SHARED_QUOTAS.ssoChanges.name, 30, SHARED_QUOTAS.ssoChanges.windowSec, {
      failOpen: true,
      log: app.log,
      localMax: perReplica(30, config.rateLimitReplicaDivisor),
    }))

  // Single sign-on is an enterprise feature on the cloud.
  app.addHook('preHandler', async (request) => {
    if (request.user && app.licensing.enforced) await app.licensing.require(database(), request.user, 'sso')
  })

  /** Proves the organization owns a domain: the same value for every domain of the organization, from a secret only the API has. */
  const challengeValue = (orgId: string) => {
    // Never a built-in value: anyone could compute the proof of any organization from it.
    const key = config.sso.challengeSecret ?? config.keycloak.admin?.clientSecret
    if (!key) throw new HttpProblem(503, 'org_admin_unavailable', 'no secret is set to prove domains with (KEYCLOAK_ADMIN_CLIENT_SECRET or SSO_CHALLENGE_SECRET)')
    return `zeima-verification=${createHmac('sha256', key).update(`sso-domain:${orgId}`).digest('hex').slice(0, 32)}`
  }

  const owns = async (orgId: string, domain: string) => {
    const records = await txt(`${CHALLENGE_NAME}.${domain}`).catch(() => [] as string[][])
    return records.some((r) => r.join('') === challengeValue(orgId))
  }

  const view = async (orgId: string) => {
    const alias = ssoAlias(orgId)
    const sso = await keycloak().getSso(orgId)
    return {
      configured: sso !== null,
      redirectUri: `${config.keycloak.issuer}/broker/${alias}/endpoint`,
      samlMetadataUrl: `${config.keycloak.issuer}/broker/${alias}/endpoint/descriptor`,
      domainChallenge: config.sso.verifyDomains ? { name: CHALLENGE_NAME, value: challengeValue(orgId) } : null,
      ...(sso && { protocol: sso.protocol, name: sso.name, sourceUrl: sso.sourceUrl, ...(sso.clientId && { clientId: sso.clientId }) }),
      domains: sso?.domains ?? [],
      enabled: sso?.enabled ?? false,
    }
  }

  app.get(
    '/orgs/:orgId/sso',
    {
      schema: {
        tags: ['organizations'],
        summary: 'The single sign-on of the organization (those who manage its settings)',
        description: 'Also tells where the identity provider has to be pointed (`redirectUri`) before it is configured.',
        security: SECURITY,
        params: OrgParams,
        response: { 200: SsoView, ...problems(401, 403, 404, 502, 503) },
      },
    },
    async (request) => {
      const { orgId } = request.params
      authorize(actorIn({ user: request.user! }, orgId), 'org.settings', { orgId })
      return view(orgId)
    },
  )

  app.put(
    '/orgs/:orgId/sso',
    {
      schema: {
        tags: ['organizations'],
        summary: 'Sets up or changes the single sign-on (those who manage the organization\'s settings)',
        description:
          'People whose email address is in `domains` are sent to the identity provider when they sign in, and join the organization. ' +
          'Where domains must be proven (`domainChallenge` is not null), each needs the TXT record. The provider\'s metadata is read from `sourceUrl` by Keycloak.',
        security: SECURITY,
        params: OrgParams,
        body: SsoBody,
        response: { 200: SsoView, ...problems(400, 401, 403, 404, 409, 502, 503) },
      },
    },
    async (request) => {
      const { orgId } = request.params
      const actor = actorIn({ user: request.user! }, orgId)
      authorize(actor, 'org.settings', { orgId })
      await changeQuota().spend(request.user!.id, 1, 'single sign-on changes', 'the minute')
      const body = request.body
      const source = await checkSourceUrl(body.sourceUrl, config.sso.allowPrivateUrls, resolver)
      const domains = normalizeDomains(body.domains)
      if (body.protocol === 'oidc') {
        const existing = await keycloak().getSso(orgId)
        if (!body.clientId) throw new HttpProblem(400, 'bad_request', 'an OIDC provider needs a client id')
        if (!body.clientSecret && !(existing?.protocol === 'oidc')) throw new HttpProblem(400, 'bad_request', 'an OIDC provider needs a client secret')
      }
      if (config.sso.verifyDomains) {
        for (const domain of domains) {
          if (!(await owns(orgId, domain))) {
            throw new HttpProblem(400, 'domain_not_verified', `publish the TXT record ${CHALLENGE_NAME}.${domain} with the value ${challengeValue(orgId)}, then try again`)
          }
        }
      }
      const input: SsoInput = {
        protocol: body.protocol,
        name: body.name.trim(),
        sourceUrl: body.sourceUrl.trim(),
        ...(body.protocol === 'oidc' && { clientId: body.clientId, ...(body.clientSecret && { clientSecret: body.clientSecret }) }),
        domains,
        enabled: body.enabled ?? true,
      }
      // The API reads the metadata (pinned to the checked address); Keycloak only parses what it is given.
      const documentUrl = body.protocol === 'oidc' ? new URL(`${source.href.replace(/\/+$/, '')}/.well-known/openid-configuration`) : source
      const document = await (fetchDocument ?? ((u: URL) => fetchMetadata(u, config.sso.allowPrivateUrls, resolver)))(documentUrl)
      const imported = await keycloak().parseSsoMetadata(body.protocol, document)
      await checkImportedAddresses(imported, config.sso.allowPrivateUrls, resolver)
      await keycloak().setSso(orgId, input, imported)
      await audit(database(), { orgId, actorId: actor.user.id, action: 'sso.set', target: ssoAlias(orgId), detail: { protocol: input.protocol, domains, enabled: input.enabled } })
      return view(orgId)
    },
  )

  app.delete(
    '/orgs/:orgId/sso',
    {
      schema: {
        tags: ['organizations'],
        summary: 'Removes the single sign-on; people sign in with their own accounts again (those who manage the organization\'s settings)',
        description: 'The people who joined through it stay members and keep their accounts.',
        security: SECURITY,
        params: OrgParams,
        response: { 204: Type.Null(), ...problems(401, 403, 404, 502, 503) },
      },
    },
    async (request, reply) => {
      const { orgId } = request.params
      const actor = actorIn({ user: request.user! }, orgId)
      authorize(actor, 'org.settings', { orgId })
      await keycloak().deleteSso(orgId)
      await audit(database(), { orgId, actorId: actor.user.id, action: 'sso.delete', target: ssoAlias(orgId) })
      return reply.code(204).send(null)
    },
  )
}
