// Server configuration from environment variables (SPEC §7.1: everything is
// configured through env vars and checked at start-up).

import { type Static, Type } from 'typebox'
import { Value } from 'typebox/value'

const LogLevel = Type.Union(['fatal', 'error', 'warn', 'info', 'debug', 'trace', 'silent'].map((l) => Type.Literal(l)))

export const EnvSchema = Type.Object({
  NODE_ENV: Type.Union([Type.Literal('development'), Type.Literal('production'), Type.Literal('test')], {
    // Production unless said otherwise: a deployment that forgets the setting must not trust development keys.
    default: 'production',
  }),
  HOST: Type.String({ default: '0.0.0.0' }),
  PORT: Type.Integer({ minimum: 1, maximum: 65535, default: 3000 }),
  /** Address clients use, for the API docs and links. */
  PUBLIC_URL: Type.String({ format: 'uri', default: 'http://localhost:3000' }),
  LOG_LEVEL: { ...LogLevel, default: 'info' },
  /** Behind a reverse proxy (Caddy, ingress): trust its X-Forwarded-* headers. */
  /**
   * Password for the restricted database login `zeima_app` (16+ letters, digits and `_ . ~ -`). Set, the API sets that login
   * up and runs requests through it (not through the owner's connection): see docs/admin-guide.md. Without it
   * requests step down from the owner's session with `SET ROLE`, which is weaker.
   */
  APP_DATABASE_PASSWORD: Type.Optional(Type.String({ pattern: '^[A-Za-z0-9_.~-]{16,128}$' })),
  /**
   * A second port for what only the installation calls: Keycloak's events (`/v1/internal/*`) and `/metrics`. Set, those
   * paths are served there only and are 404 on PORT, so a proxy that forwards everything cannot publish them.
   * Keep it off the proxy and off the internet.
   */
  INTERNAL_PORT: Type.Optional(Type.Integer({ minimum: 1, maximum: 65535 })),
  TRUST_PROXY: Type.String({ default: 'false' }),
  /** `cloud` enables billing and sign-up modules; self-hosted installs keep the default. */
  DEPLOYMENT_MODE: Type.Union([Type.Literal('cloud'), Type.Literal('self_hosted')], { default: 'self_hosted' }),

  /** PostgreSQL connection string. */
  DATABASE_URL: Type.String({ minLength: 1, default: 'postgres://zeima:zeima@localhost:5432/zeima' }),

  /** Keycloak base URL, without `/realms/…`. */
  KEYCLOAK_URL: Type.String({ format: 'uri', default: 'http://localhost:8080' }),
  /** Where the API itself reaches Keycloak, if not at KEYCLOAK_URL (e.g.
   * `http://keycloak:8080` inside Docker). Tokens are still checked against
   * the public KEYCLOAK_URL as issuer. */
  KEYCLOAK_INTERNAL_URL: Type.Optional(Type.String({ format: 'uri' })),
  KEYCLOAK_REALM: Type.String({ minLength: 1, default: 'zeima' }),
  /** `aud` access tokens must carry. */
  API_AUDIENCE: Type.String({ minLength: 1, default: 'zeima-api' }),
  /** Clients (`azp`) whose tokens are accepted, comma-separated. */
  ALLOWED_CLIENTS: Type.String({ default: 'zeima-desktop,zeima-mobile' }),
  /** Public client of the Swagger UI "Authorize" button. */
  DOCS_CLIENT_ID: Type.String({ default: 'zeima-swagger' }),

  /** Service-account client the API uses to manage users, groups and organizations in Keycloak. */
  KEYCLOAK_ADMIN_CLIENT_ID: Type.String({ minLength: 1, default: 'zeima-api-admin' }),
  /** Its secret. Without it, organization management is switched off. */
  KEYCLOAK_ADMIN_CLIENT_SECRET: Type.Optional(Type.String({ minLength: 1 })),

  /** Secret that signs the calls of Keycloak's event listener (`POST /v1/internal/keycloak-events`). Without it the endpoint is off. */
  KEYCLOAK_WEBHOOK_SECRET: Type.Optional(Type.String({ minLength: 16 })),
  /** Lets an organization point its single sign-on at an address on a private network or without https (development only). */
  SSO_ALLOW_PRIVATE_URLS: Type.Boolean({ default: false }),
  /**
   * Makes an organization prove it owns the email domains it signs people in for (a TXT record
   * `_zeima-challenge.<domain>`). On by default everywhere: without it any organization admin could claim
   * another organization's domain and redirect, add or (through SCIM) disable that organization's people.
   * An installation of one company, which trusts all its administrators, can switch it off.
   */
  SSO_VERIFY_DOMAINS: Type.Boolean({ default: true }),
  /** Secret the domain-proof value is derived from. Default: KEYCLOAK_ADMIN_CLIENT_SECRET (a value only the API has). */
  SSO_CHALLENGE_SECRET: Type.Optional(Type.String({ minLength: 16 })),
  /** Hours between checks of the member and department mirror against Keycloak; 0 turns the check off. At most 596: a longer wait does not fit a Node timer (2^31-1 ms) and would fire at once. */
  RECONCILE_INTERVAL_HOURS: Type.Integer({ minimum: 0, maximum: 596, default: 24 }),
  /** How long the replica that runs the periodic check keeps its lease without renewing it (it renews every third of this); another replica takes over after. */
  RECONCILE_LEASE_TTL_MS: Type.Integer({ minimum: 100, maximum: 86_400_000, default: 600_000 }),
  /** About how often each replica looks for organizations waiting to be checked (jittered). */
  RECONCILE_POLL_MS: Type.Integer({ minimum: 20, maximum: 600_000, default: 3_000 }),
  /** Organizations one replica checks at the same time. */
  RECONCILE_CONCURRENCY: Type.Integer({ minimum: 1, maximum: 64, default: 2 }),
  /** A claimed organization goes back to the queue when its worker has not renewed the claim for this long (a crashed worker). */
  RECONCILE_CLAIM_TTL_MS: Type.Integer({ minimum: 100, maximum: 86_400_000, default: 300_000 }),
  /** Longest wait for another change of the organization's owners (or for a push, when somebody leaves) before the check is put back and retried. */
  RECONCILE_LOCK_TIMEOUT_MS: Type.Integer({ minimum: 10, maximum: 600_000, default: 5_000 }),
  /** Delay before a check that found the organization busy is tried again. */
  RECONCILE_BUSY_RETRY_MS: Type.Integer({ minimum: 10, maximum: 600_000, default: 2_000 }),
  /** First delay after a failed check (Keycloak or the database failing); it doubles with every failure in a row, with jitter, up to RECONCILE_RETRY_CAP_MS. Also the first delay of a failed sign-out. */
  RECONCILE_RETRY_BASE_MS: Type.Integer({ minimum: 10, maximum: 3_600_000, default: 5_000 }),
  /** Longest delay between retries of a failing check. */
  RECONCILE_RETRY_CAP_MS: Type.Integer({ minimum: 10, maximum: 86_400_000, default: 900_000 }),
  /** Failures in a row after which the queue gives up on an organization (it is logged as an error; the next periodic check queues it again). */
  RECONCILE_MAX_ATTEMPTS: Type.Integer({ minimum: 1, maximum: 100, default: 8 }),
  /** Milliseconds between a shutdown signal and closing connections: /readyz answers 503 meanwhile, and WebSockets are closed (1012) spread over it. */
  SHUTDOWN_DRAIN_MS: Type.Integer({ minimum: 0, maximum: 300_000, default: 10_000 }),
  /**
   * How API replicas tell each other about pushes and stale caches: `pg` (PostgreSQL LISTEN/NOTIFY on one extra
   * connection per replica) or `memory` (nobody to tell: one replica). Default: `pg`, except `memory` when NODE_ENV is `test`.
   */
  BUS: Type.Optional(Type.Union([Type.Literal('pg'), Type.Literal('memory')])),
  /**
   * Whether the database driver uses prepared statements. Set false when DATABASE_URL goes through a pooler in
   * transaction mode (PgBouncer) that does not support them. The bus and the migrations want a direct connection.
   */
  DB_PREPARE: Type.Boolean({ default: true }),
  /**
   * Pushes into different workspaces run side by side and take the cluster-wide push lock only to number their rows.
   * False: one push at a time for the whole cluster. Either way, replicas of a release without this setting must not
   * run beside this one: stop them all before upgrading (docs/admin-guide.md, "Upgrading to parallel pushes").
   */
  SYNC_PARALLEL_PUSH: Type.Boolean({ default: true }),
  /** Connection string for the bus's LISTEN connection when DATABASE_URL goes through a pooler that cannot LISTEN (transaction mode). Default: DATABASE_URL. */
  BUS_DATABASE_URL: Type.Optional(Type.String({ minLength: 1 })),
  /** Milliseconds between the bus's own pings (a ping that does not come back means the listening connection was lost silently); 0 turns it off. */
  BUS_PING_INTERVAL_MS: Type.Integer({ minimum: 0, maximum: 3_600_000, default: 30_000 }),
  /** Longest wait for a ping to come back. */
  BUS_PING_TIMEOUT_MS: Type.Integer({ minimum: 10, maximum: 600_000, default: 5_000 }),
  /** After a lost bus connection comes back, the devices are told to pull spread over a window of 0.5x to 1.5x this many ms (0: at once). */
  BUS_RESYNC_SPREAD_MS: Type.Integer({ minimum: 0, maximum: 600_000, default: 10_000 }),
  /** At most one such resync per this many ms. */
  BUS_RESYNC_MIN_INTERVAL_MS: Type.Integer({ minimum: 0, maximum: 3_600_000, default: 30_000 }),
  /**
   * Whether the API migrates the database (and sets up the restricted login) when it starts. Default true: a single
   * container needs no separate step. With several replicas set false and run `node src/migrate.ts` once before the
   * replicas start (compose service `migrate`, Helm hook Job); a database lock keeps concurrent migrators apart either way.
   */
  RUN_MIGRATIONS_ON_START: Type.Boolean({ default: true }),
  /** Most connections of the pool that connects as the database owner. */
  DB_OWNER_POOL_MAX: Type.Integer({ minimum: 2, maximum: 500, default: 10 }),
  /** Most connections of the pool of the restricted login (used when APP_DATABASE_PASSWORD is set). */
  DB_TENANT_POOL_MAX: Type.Integer({ minimum: 1, maximum: 500, default: 10 }),

  /**
   * A folder with the addons this server offers: signed packages and an `index.json`
   * (made by `node scripts/addons.mjs publish`). Without it the registry is empty.
   */
  ADDON_REGISTRY_DIR: Type.Optional(Type.String({ minLength: 1 })),
  /** A folder of extra country profiles (`<ID>.toml`, docs/country-profiles.md) the apps download. */
  JURISDICTIONS_DIR: Type.Optional(Type.String({ minLength: 1 })),

  DOCS_ENABLED: Type.Boolean({ default: false }),
  METRICS_ENABLED: Type.Boolean({ default: false }),
  /** Browser origins allowed by CORS, comma-separated (the desktop app needs none). */
  CORS_ORIGINS: Type.String({ default: '' }),
  /** Requests per minute and address the in-app limit lets through, across the cluster (see RATE_LIMIT_REPLICA_DIVISOR). */
  RATE_LIMIT_PER_MINUTE: Type.Integer({ minimum: 1, default: 300 }),
  /**
   * Number of API replicas that share the per-minute anti-flood limits (counted per process; each replica allows 1/N,
   * rounded up). Leave it unset: the replicas count each other through a heartbeat in the database. Set, it is used
   * as it is and the count is ignored. While counting fails the last good count stays; until one has succeeded (or
   * without a database) the value here applies, 1 if unset.
   * The 24 h push budget and the single sign-on changes are in the database and unaffected.
   */
  RATE_LIMIT_REPLICA_DIVISOR: Type.Integer({ minimum: 1, maximum: 1000, default: 1 }),
  /**
   * Longest (ms) a request waits for an organization's owner lock before it answers 503 `busy`. A waiting request holds a
   * connection of the owner pool, so keep it short; the reconcile worker has its own (RECONCILE_LOCK_TIMEOUT_MS).
   */
  OWNER_LOCK_TIMEOUT_MS: Type.Integer({ minimum: 100, maximum: 60_000, default: 5_000 }),
  /** Event loop delay (ms) past which the API answers 503 `overloaded`. The default suits production; tests on a busy machine raise it. */
  MAX_EVENT_LOOP_DELAY_MS: Type.Integer({ minimum: 100, maximum: 60_000, default: 1000 }),

  /** Ed25519 private key (PKCS#8 DER, base64url) that signs entitlement tokens. Cloud only; development uses a built-in key. */
  ENTITLEMENT_SIGNING_KEY: Type.Optional(Type.String()),
  /** Raw Ed25519 public keys (base64url, comma-separated) whose license tokens are accepted. Development adds the built-in key. */
  ENTITLEMENT_PUBLIC_KEYS: Type.String({ default: '' }),
  /** Oldest desktop app version this server works with, `major.minor.patch`. Older apps are told to update. */
  MIN_CLIENT_VERSION: Type.String({ pattern: '^[0-9]+\\.[0-9]+\\.[0-9]+$', default: '0.0.0' }),
  /** Lemon Squeezy webhook signing secret (cloud). Without it the billing webhook is off. */
  BILLING_WEBHOOK_SECRET: Type.Optional(Type.String({ minLength: 8 })),
  /** Store address for checkout links, e.g. `https://zeima.lemonsqueezy.com`. */
  BILLING_STORE_URL: Type.Optional(Type.String({ format: 'uri' })),
  /** What is for sale, as JSON: `[{"key":"pro_monthly","plan":"pro","variantId":"123","checkoutId":"<uuid>"}]`. */
  BILLING_PLANS: Type.String({ default: '[]' }),
  /** Plan for users without an entitlement. Anything but `free` needs a signing key; for development. */
  DEFAULT_PLAN: Type.String({ minLength: 1, default: 'free' }),
})

export type Env = Static<typeof EnvSchema>

export interface Config {
  env: Env['NODE_ENV']
  host: string
  port: number
  publicUrl: string
  logLevel: string
  trustProxy: boolean | number | string[]
  internalPort: number | null
  appDatabasePassword: string | null
  deploymentMode: Env['DEPLOYMENT_MODE']
  databaseUrl: string
  bus: 'pg' | 'memory'
  busDatabaseUrl: string
  busPingIntervalMs: number
  busPingTimeoutMs: number
  busResyncSpreadMs: number
  busResyncMinIntervalMs: number
  keycloak: {
    url: string
    realm: string
    /** `<url>/realms/<realm>`: the token `iss`. */
    issuer: string
    jwksUrl: string
    authorizationUrl: string
    tokenUrl: string
    /** Admin REST API access; `null` when no client secret is set. */
    admin: { clientId: string; clientSecret: string; tokenUrl: string; apiUrl: string } | null
  }
  audience: string
  keycloakWebhookSecret: string | null
  sso: { allowPrivateUrls: boolean; verifyDomains: boolean; challengeSecret: string | null }
  reconcileIntervalHours: number
  reconcile: { leaseTtlMs: number; pollMs: number; concurrency: number; claimTtlMs: number; lockTimeoutMs: number; busyRetryMs: number; retryBaseMs: number; retryCapMs: number; maxAttempts: number }
  runMigrationsOnStart: boolean
  shutdownDrainMs: number
  dbOwnerPoolMax: number
  dbTenantPoolMax: number
  addonRegistryDir: string | null
  jurisdictionsDir: string | null
  allowedClients: string[]
  docsClientId: string
  docsEnabled: boolean
  metricsEnabled: boolean
  corsOrigins: string[]
  rateLimitPerMinute: number
  rateLimitReplicaDivisor: number
  /** RATE_LIMIT_REPLICA_DIVISOR is set: it wins over the heartbeat count. */
  rateLimitReplicaDivisorSet: boolean
  dbPrepare: boolean
  syncParallelPush: boolean
  maxEventLoopDelayMs: number
  ownerLockTimeoutMs: number
  minClientVersion: string
  billing: {
    webhookSecret: string | null
    storeUrl: string | null
    plans: { key: string; plan: string; variantId: string; checkoutId: string }[]
  }
  licensing: {
    signingKey: string | null
    publicKeys: string[]
    defaultPlan: string
  }
}

export class ConfigError extends Error {
  readonly problems: string[]

  constructor(problems: string[]) {
    super(`invalid configuration:\n  ${problems.join('\n  ')}`)
    this.name = 'ConfigError'
    this.problems = problems
  }
}

const list = (value: string) =>
  value
    .split(',')
    .map((v) => v.trim())
    .filter(Boolean)

/** `BILLING_PLANS`: what is for sale. */
function billingPlans(json: string, problems: string[]): Config['billing']['plans'] {
  let parsed: unknown
  try {
    parsed = JSON.parse(json)
  } catch {
    problems.push('BILLING_PLANS: not valid JSON')
    return []
  }
  if (!Array.isArray(parsed)) {
    problems.push('BILLING_PLANS: expected a JSON array')
    return []
  }
  const plans: Config['billing']['plans'] = []
  for (const [i, item] of parsed.entries()) {
    const p = item as Record<string, unknown>
    const ok = ['key', 'plan', 'variantId', 'checkoutId'].every((k) => typeof p?.[k] === 'string' && p[k] !== '')
    if (!ok) problems.push(`BILLING_PLANS[${i}]: key, plan, variantId and checkoutId are required strings`)
    else plans.push(p as Config['billing']['plans'][number])
  }
  return plans
}

/** Reads and checks the configuration; throws `ConfigError` listing every problem. */
/**
 * `TRUST_PROXY`: `false` (no proxy), a number (how many proxies are in front: `1` for Caddy or one ingress),
 * a list of addresses or CIDR ranges of the proxies, or `true` (trust everything: a caller can then name their own
 * address in `X-Forwarded-For` and escape the rate limit; only for development).
 */
export function parseTrustProxy(raw: string): boolean | number | string[] {
  const value = raw.trim().toLowerCase()
  if (value === '' || value === 'false' || value === '0') return false
  if (value === 'true') return true
  if (/^\d+$/.test(value)) return Number(value)
  const list = raw.split(',').map((p) => p.trim()).filter(Boolean)
  if (list.every((p) => /^[0-9a-fA-F:.]+(\/\d{1,3})?$/.test(p) || ['loopback', 'linklocal', 'uniquelocal'].includes(p))) return list
  throw new ConfigError(['TRUST_PROXY: use false, a number of proxies, or a list of addresses or CIDR ranges'])
}

export function loadConfig(source: Record<string, string | undefined> = process.env): Config {
  // Only our keys; empty values count as unset.
  const raw: Record<string, unknown> = {}
  for (const key of Object.keys(EnvSchema.properties)) {
    const value = source[key]
    if (value !== undefined && value.trim() !== '') raw[key] = value.trim()
  }
  const value = Value.Convert(EnvSchema, Value.Default(EnvSchema, raw))
  if (!Value.Check(EnvSchema, value)) {
    const problems = [...Value.Errors(EnvSchema, value)].map((e) => {
      const key = e.instancePath.replace(/^\//, '') || String(e.params && 'requiredProperties' in e.params ? e.params.requiredProperties : '')
      return `${key}: ${e.message}`
    })
    throw new ConfigError(problems)
  }
  const env = value as Env
  const planProblems: string[] = []
  const plans = billingPlans(env.BILLING_PLANS, planProblems)
  if (planProblems.length) throw new ConfigError(planProblems)
  const keycloakUrl = env.KEYCLOAK_URL.replace(/\/+$/, '')
  const realmPath = `/realms/${encodeURIComponent(env.KEYCLOAK_REALM)}`
  const issuer = `${keycloakUrl}${realmPath}`
  const internal = `${(env.KEYCLOAK_INTERNAL_URL ?? keycloakUrl).replace(/\/+$/, '')}${realmPath}`
  return {
    env: env.NODE_ENV,
    host: env.HOST,
    port: env.PORT,
    publicUrl: env.PUBLIC_URL.replace(/\/+$/, ''),
    logLevel: env.LOG_LEVEL,
    trustProxy: parseTrustProxy(env.TRUST_PROXY),
    internalPort: env.INTERNAL_PORT ?? null,
    appDatabasePassword: env.APP_DATABASE_PASSWORD ?? null,
    deploymentMode: env.DEPLOYMENT_MODE,
    databaseUrl: env.DATABASE_URL,
    bus: env.BUS ?? (env.NODE_ENV === 'test' ? 'memory' : 'pg'),
    busDatabaseUrl: env.BUS_DATABASE_URL ?? env.DATABASE_URL,
    busPingIntervalMs: env.BUS_PING_INTERVAL_MS,
    busPingTimeoutMs: env.BUS_PING_TIMEOUT_MS,
    busResyncSpreadMs: env.BUS_RESYNC_SPREAD_MS,
    busResyncMinIntervalMs: env.BUS_RESYNC_MIN_INTERVAL_MS,
    keycloak: {
      url: keycloakUrl,
      realm: env.KEYCLOAK_REALM,
      issuer,
      jwksUrl: `${internal}/protocol/openid-connect/certs`,
      authorizationUrl: `${issuer}/protocol/openid-connect/auth`,
      tokenUrl: `${issuer}/protocol/openid-connect/token`,
      admin: env.KEYCLOAK_ADMIN_CLIENT_SECRET
        ? {
            clientId: env.KEYCLOAK_ADMIN_CLIENT_ID,
            clientSecret: env.KEYCLOAK_ADMIN_CLIENT_SECRET,
            tokenUrl: `${internal}/protocol/openid-connect/token`,
            apiUrl: `${(env.KEYCLOAK_INTERNAL_URL ?? keycloakUrl).replace(/\/+$/, '')}/admin/realms/${encodeURIComponent(env.KEYCLOAK_REALM)}`,
          }
        : null,
    },
    audience: env.API_AUDIENCE,
    keycloakWebhookSecret: env.KEYCLOAK_WEBHOOK_SECRET ?? null,
    sso: { allowPrivateUrls: env.SSO_ALLOW_PRIVATE_URLS, verifyDomains: env.SSO_VERIFY_DOMAINS, challengeSecret: env.SSO_CHALLENGE_SECRET ?? null },
    reconcileIntervalHours: env.RECONCILE_INTERVAL_HOURS,
    reconcile: {
      leaseTtlMs: env.RECONCILE_LEASE_TTL_MS,
      pollMs: env.RECONCILE_POLL_MS,
      concurrency: env.RECONCILE_CONCURRENCY,
      claimTtlMs: env.RECONCILE_CLAIM_TTL_MS,
      lockTimeoutMs: env.RECONCILE_LOCK_TIMEOUT_MS,
      busyRetryMs: env.RECONCILE_BUSY_RETRY_MS,
      retryBaseMs: env.RECONCILE_RETRY_BASE_MS,
      retryCapMs: env.RECONCILE_RETRY_CAP_MS,
      maxAttempts: env.RECONCILE_MAX_ATTEMPTS,
    },
    runMigrationsOnStart: env.RUN_MIGRATIONS_ON_START,
    shutdownDrainMs: env.SHUTDOWN_DRAIN_MS,
    dbOwnerPoolMax: env.DB_OWNER_POOL_MAX,
    dbTenantPoolMax: env.DB_TENANT_POOL_MAX,
    addonRegistryDir: env.ADDON_REGISTRY_DIR ?? null,
    jurisdictionsDir: env.JURISDICTIONS_DIR ?? null,
    // The Swagger client is accepted only while the API docs are switched on.
    allowedClients: [...new Set([...list(env.ALLOWED_CLIENTS), ...(env.DOCS_ENABLED ? [env.DOCS_CLIENT_ID] : [])])],
    docsClientId: env.DOCS_CLIENT_ID,
    docsEnabled: env.DOCS_ENABLED,
    metricsEnabled: env.METRICS_ENABLED,
    corsOrigins: list(env.CORS_ORIGINS),
    rateLimitPerMinute: env.RATE_LIMIT_PER_MINUTE,
    rateLimitReplicaDivisor: env.RATE_LIMIT_REPLICA_DIVISOR,
    // `source`, not `raw`: the defaults were filled into `raw`.
    rateLimitReplicaDivisorSet: Boolean(source.RATE_LIMIT_REPLICA_DIVISOR?.trim()),
    dbPrepare: env.DB_PREPARE,
    syncParallelPush: env.SYNC_PARALLEL_PUSH,
    maxEventLoopDelayMs: env.MAX_EVENT_LOOP_DELAY_MS,
    ownerLockTimeoutMs: env.OWNER_LOCK_TIMEOUT_MS,
    minClientVersion: env.MIN_CLIENT_VERSION,
    billing: {
      webhookSecret: env.BILLING_WEBHOOK_SECRET ?? null,
      storeUrl: env.BILLING_STORE_URL?.replace(/\/+$/, '') ?? null,
      plans,
    },
    licensing: {
      signingKey: env.ENTITLEMENT_SIGNING_KEY ?? null,
      publicKeys: list(env.ENTITLEMENT_PUBLIC_KEYS),
      defaultPlan: env.DEFAULT_PLAN,
    },
  }
}
