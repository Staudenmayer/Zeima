// The budgets that must hold across API replicas (quota_counter, plugins/quota.ts) and the divisor of the per-process ones.
// Two (or more) replicas share one test database, as a multi-replica deployment shares one PostgreSQL.

import { sql } from 'drizzle-orm'
import { afterAll, beforeAll, describe, expect, it } from 'vitest'
import { loadConfig } from '../src/config.ts'
import { schema } from '../src/db/index.ts'
import { perReplica, SHARED_QUOTAS, SharedQuota, sweepQuotaCounters } from '../src/plugins/quota.ts'
import { FakeKeycloak } from './fake-keycloak.ts'
import { replica, token } from './helpers.ts'
import { createTestDatabase, reachable } from './pg.ts'

const id = (n: number) => `00000000-0000-4000-8000-${String(n).padStart(12, '0')}`
const ADA = id(1), BOB = id(2), OWNER = id(3)
const WS = id(100), DEVICE = id(900), ORG = id(901)
const DAY = SHARED_QUOTAS.pushDay.windowSec
const rows = async (db: Awaited<ReturnType<typeof createTestDatabase>>['db'], where = 'true') =>
  (await db.execute(sql.raw(`select key, extract(epoch from window_start)::bigint as ws, used::bigint as used from quota_counter where ${where} order by key, window_start`))) as unknown as { key: string; ws: string; used: string }[]
const windowStart = (db: Awaited<ReturnType<typeof createTestDatabase>>['db'], sec: number) =>
  db.execute(sql`select floor(extract(epoch from now()) / ${sec}::numeric) * ${sec}::numeric as ws`).then((r) => Number((r as unknown as { ws: string }[])[0]!.ws))
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms))

describe('perReplica', () => {
  it('leaves a limit alone by default, divides it by the replica count, rounds up and keeps a floor', () => {
    expect(perReplica(300)).toBe(300)
    expect(perReplica(300, 1)).toBe(300)
    expect(perReplica(300, 3)).toBe(100)
    expect(perReplica(90, 4)).toBe(23)
    expect(perReplica(6, 10)).toBe(1)
    expect(perReplica(5_000, 100, 500)).toBe(500)
  })
})

describe('RATE_LIMIT_REPLICA_DIVISOR', () => {
  it('is 1 by default and validated', () => {
    expect(loadConfig({ NODE_ENV: 'test' }).rateLimitReplicaDivisor).toBe(1)
    expect(loadConfig({ NODE_ENV: 'test', RATE_LIMIT_REPLICA_DIVISOR: '4' }).rateLimitReplicaDivisor).toBe(4)
    expect(() => loadConfig({ NODE_ENV: 'test', RATE_LIMIT_REPLICA_DIVISOR: '0' })).toThrow()
  })
})

describe.skipIf(!(await reachable()))('quotas across replicas', () => {
  let database: Awaited<ReturnType<typeof createTestDatabase>>
  let a: Awaited<ReturnType<typeof replica>>
  let b: Awaited<ReturnType<typeof replica>>
  const kc = new FakeKeycloak()
  const PUBLIC = async () => [{ address: '93.184.216.34' }]
  const SSO = { protocol: 'oidc', name: 'Acme sign-in', sourceUrl: 'https://login.acme.example/tenant/v2.0', clientId: 'zeima', clientSecret: 's3cret', domains: ['acme.example'] }
  const ssoOptions = { keycloakAdmin: kc, dnsResolver: PUBLIC, ssoFetch: async () => '{}' }
  const headers = async (sub: string, groups: string[] = []) => ({ authorization: `Bearer ${await token({ sub, groups })}` })

  beforeAll(async () => {
    database = await createTestDatabase()
    a = await replica(database, ssoOptions, { SSO_VERIFY_DOMAINS: 'false' })
    b = await replica(database, ssoOptions, { SSO_VERIFY_DOMAINS: 'false' })
    await a.ready()
    await b.ready()
    await database.db.insert(schema.organization).values({ id: ORG, name: 'Acme', createdAt: 1 })
    for (const u of [ADA, BOB, OWNER]) await database.db.insert(schema.kcUser).values({ id: u, email: `${u.slice(-1)}@example.com` })
    await database.db.insert(schema.kcOrgMember).values({ orgId: ORG, userId: OWNER, role: 'owner' })
    for (const [app, user] of [[a, ADA], [a, BOB]] as const) {
      await app.inject({ method: 'POST', url: '/v1/workspaces', headers: await headers(user), payload: { id: user === ADA ? WS : id(101), name: 'W' } })
    }
  })
  afterAll(async () => {
    await a?.close()
    await b?.close()
    await database?.drop()
  })

  describe('the table', () => {
    it('is owner only with row level security on (zeima_app gets nothing), like the other cluster tables', async () => {
      const [t] = (await database.db.execute(sql`
        select c.relrowsecurity as rls, c.relpersistence as persistence,
               case when exists (select 1 from pg_roles where rolname = 'zeima_app') then has_table_privilege('zeima_app', 'quota_counter', 'SELECT,INSERT,UPDATE,DELETE') else false end as app
        from pg_class c where c.relname = 'quota_counter'`)) as unknown as { rls: boolean; persistence: string; app: boolean }[]
      expect(t).toEqual({ rls: true, persistence: 'p', app: false })
    })
  })

  describe('SharedQuota', () => {
    it('lets concurrent spends of two handles (replicas) add up to exactly the limit, never more', async () => {
      const x = new SharedQuota(database.db, 'unit', 100, 3600)
      const y = new SharedQuota(database.db, 'unit', 100, 3600)
      const results = await Promise.all(Array.from({ length: 300 }, (_, i) => (i % 2 ? x : y).take('k', 1)))
      expect(results.filter((r) => r.ok).length).toBe(100)
      expect((await rows(database.db, `key = 'unit:k'`))[0]!.used).toBe('100')
      // With unequal costs the total still never passes the limit.
      const costs = Array.from({ length: 80 }, (_, i) => (i % 7) + 1)
      const mixed = await Promise.all(costs.map((c, i) => (i % 2 ? x : y).take('m', c)))
      const spent = costs.reduce((s, c, i) => s + (mixed[i]!.ok ? c : 0), 0)
      expect(spent).toBeLessThanOrEqual(100)
      expect(Number((await rows(database.db, `key = 'unit:m'`))[0]!.used)).toBe(spent)
    })

    it('says when the window ends, and refuses what can never fit without leaving a row', async () => {
      const q = new SharedQuota(database.db, 'unit2', 10, 3600)
      expect(await q.take('k', 11)).toMatchObject({ ok: false })
      expect(await rows(database.db, `key = 'unit2:k'`)).toEqual([])
      expect(await q.take('k', 10)).toEqual({ ok: true })
      const over = await q.take('k', 1)
      expect(over.ok).toBe(false)
      if (!over.ok) expect(over.retryAfter).toBeGreaterThanOrEqual(1), expect(over.retryAfter).toBeLessThanOrEqual(3600)
      await expect(q.spend('k', 1, 'things', 'the hour')).rejects.toMatchObject({ status: 429, code: 'quota_exceeded' })
    })

    it('keeps keys and budgets apart', async () => {
      const p = new SharedQuota(database.db, 'p', 1, 3600)
      const q = new SharedQuota(database.db, 'q', 1, 3600)
      expect((await p.take('same')).ok && (await q.take('same')).ok && (await p.take('other')).ok).toBe(true)
      expect((await p.take('same')).ok).toBe(false)
    })

    it('starts a new window when the old one is over, and the sweep deletes old windows only', async () => {
      const now = await windowStart(database.db, DAY)
      const key = `${SHARED_QUOTAS.pushDay.name}:roll`
      const seed = (w: number, k = key) => database.db.execute(sql`insert into quota_counter (key, window_start, used) values (${k}, to_timestamp(${w}), 5)`)
      await seed(now - DAY * 3)
      await seed(now - DAY * 2)
      await seed(now - DAY) // the previous window stays: a spend near the boundary may still meet it
      await seed(now)
      await seed(now - DAY * 9, 'unrelated:key') // not one of the shared budgets: untouched
      const sso = SHARED_QUOTAS.ssoChanges
      await seed(now - 3600, `${sso.name}:old`) // an hour old window of the minute budget
      // Yesterday's budget being used up does not stop today's spends: the window rolled over.
      const q = new SharedQuota(database.db, SHARED_QUOTAS.pushDay.name, 5, DAY)
      await database.db.execute(sql`update quota_counter set used = 5 where key = ${key}`)
      expect((await q.take('roll', 1)).ok).toBe(false) // today's is used up
      await database.db.execute(sql`delete from quota_counter where key = ${key} and window_start = to_timestamp(${now})`)
      expect((await q.take('roll', 5)).ok).toBe(true) // a new current window
      const removed = await sweepQuotaCounters(database.db)
      expect(removed).toBe(3) // push-day windows older than the previous one, and the old minute window
      const left = (await rows(database.db, `key in ('${key}', 'unrelated:key', '${sso.name}:old')`)).map((r) => `${r.key}@${Number(r.ws) - now}`)
      expect(left).toEqual([`${key}@${-DAY}`, `${key}@0`, `unrelated:key@${-DAY * 9}`])
      expect(await sweepQuotaCounters(database.db)).toBe(0) // idempotent
      // The same sweep on two replicas at once is harmless.
      await seed(now - DAY * 5)
      const both = await Promise.all([sweepQuotaCounters(database.db), sweepQuotaCounters(database.db)])
      expect(both[0]! + both[1]!).toBe(1)
    })

    it('is swept by the periodic sweep of the replicas (presence.sweep)', async () => {
      const now = await windowStart(database.db, DAY)
      await database.db.execute(sql`insert into quota_counter (key, window_start, used) values (${`${SHARED_QUOTAS.pushDay.name}:swept`}, to_timestamp(${now - DAY * 4}), 1)`)
      await a.presence.sweep()
      expect(await rows(database.db, `key like '%:swept'`)).toEqual([])
    })
  })

  describe('the daily push budget', () => {
    const push = async (app: typeof a, user: string, n: number) =>
      app.inject({
        method: 'POST',
        url: '/v1/sync/push',
        headers: await headers(user),
        payload: { workspaceId: user === ADA ? WS : id(101), deviceId: DEVICE, changes: [{ table: 'project', rowId: id(2000 + n), op: 'upsert', hlc: `${String(1_000 + n).padStart(15, '0')}-000000-a`, fields: { name: { v: 'x', h: `${String(1_000 + n).padStart(15, '0')}-000000-a` } } }] },
      })
    const seed = async (user: string, remaining: number) => {
      const key = `${SHARED_QUOTAS.pushDay.name}:${user}`
      const limit = 100 * 1024 * 1024
      await database.db.execute(sql`delete from quota_counter where key = ${key}`)
      await database.db.execute(sql`insert into quota_counter (key, window_start, used) values (${key}, to_timestamp(floor(extract(epoch from now()) / ${DAY}::numeric) * ${DAY}::numeric), ${limit - remaining})`)
    }
    const used = async (user: string) => Number((await rows(database.db, `key = '${SHARED_QUOTAS.pushDay.name}:${user}'`))[0]!.used)

    it('is spent by pushes through both replicas together', async () => {
      // How many bytes one such push costs: the first one, on a fresh budget.
      await seed(ADA, 100 * 1024 * 1024)
      expect((await push(a, ADA, 0)).statusCode).toBe(200)
      const cost = (await used(ADA)) - 0
      expect(cost).toBeGreaterThan(0)
      // Room for exactly two more.
      await seed(ADA, cost * 2 + Math.floor(cost / 2))
      expect((await push(a, ADA, 1)).statusCode).toBe(200)
      expect((await push(b, ADA, 2)).statusCode).toBe(200)
      for (const app of [a, b]) {
        const res = await push(app, ADA, 3)
        expect(res.statusCode).toBe(429)
        expect(res.json().code).toBe('quota_exceeded')
        expect(Number(res.headers['retry-after'])).toBeGreaterThanOrEqual(1)
      }
      // Another person has their own budget.
      expect((await push(b, BOB, 4)).statusCode).toBe(200)
    })

    it('cannot be over-consumed by parallel pushes on both replicas', async () => {
      await seed(ADA, 100 * 1024 * 1024)
      expect((await push(a, ADA, 10)).statusCode).toBe(200)
      const cost = await used(ADA)
      await seed(ADA, cost * 5 + 3)
      const before = await used(ADA)
      const results = await Promise.all(Array.from({ length: 24 }, (_, i) => push(i % 2 ? a : b, ADA, 20 + i)))
      const ok = results.filter((r) => r.statusCode === 200).length
      expect(results.filter((r) => r.statusCode === 429).length).toBe(24 - ok)
      expect(ok).toBe(5)
      expect((await used(ADA)) - before).toBe(cost * 5)
      expect(await used(ADA)).toBeLessThanOrEqual(100 * 1024 * 1024)
    })
  })

  describe('the single sign-on changes budget', () => {
    const put = async (app: typeof a) =>
      app.inject({ method: 'PUT', url: `/v1/orgs/${ORG}/sso`, headers: await headers(OWNER, [`/orgs/${ORG}/roles/owner`]), payload: SSO })

    it('allows 30 a minute across both replicas together, however they are interleaved', async () => {
      // A fixed clock-minute window: do not straddle a minute boundary.
      const into = Date.now() % 60_000
      if (into > 45_000) await sleep(60_000 - into + 200)
      const results = await Promise.all(Array.from({ length: 44 }, (_, i) => put(i % 2 ? a : b)))
      expect(results.filter((r) => r.statusCode === 429).length).toBe(14)
      expect(results.filter((r) => r.statusCode === 200).length).toBe(30)
      const spent = await rows(database.db, `key = '${SHARED_QUOTAS.ssoChanges.name}:${OWNER}'`)
      expect(spent.at(-1)!.used).toBe('30')
    }, 90_000)
  })

  describe('RATE_LIMIT_REPLICA_DIVISOR on the per-process limits', () => {
    const presence = async (app: typeof a, n: number) => {
      const out: number[] = []
      for (let i = 0; i < n; i++) out.push((await app.inject({ method: 'PUT', url: `/v1/orgs/${ORG}/presence`, headers: await headers(OWNER, [`/orgs/${ORG}/roles/owner`]), payload: { state: 'online' } })).statusCode)
      return out
    }
    it('leaves a per-minute budget (90 presence reports) as it was by default', async () => {
      const c = await replica(database)
      try {
        await c.ready()
        const codes = await presence(c, 92)
        expect(codes.slice(0, 90).every((s) => s !== 429)).toBe(true)
        expect(codes.slice(90)).toEqual([429, 429])
      } finally {
        await c.close()
      }
    })
    it('shares a per-minute budget between the replicas', async () => {
      const c = await replica(database, {}, { RATE_LIMIT_REPLICA_DIVISOR: '30' })
      try {
        await c.ready()
        const codes = await presence(c, 5)
        expect(codes.slice(0, 3).every((s) => s !== 429)).toBe(true)
        expect(codes.slice(3)).toEqual([429, 429])
      } finally {
        await c.close()
      }
    })
    it('divides the address limit of the app, and leaves it alone by default', async () => {
      const hit = async (app: typeof a, n: number) => {
        const out: number[] = []
        for (let i = 0; i < n; i++) out.push((await app.inject({ url: '/readyz' })).statusCode)
        return out
      }
      const solo = await replica(database, {}, { RATE_LIMIT_PER_MINUTE: '9' })
      const shared = await replica(database, {}, { RATE_LIMIT_PER_MINUTE: '9', RATE_LIMIT_REPLICA_DIVISOR: '3' })
      try {
        const one = await hit(solo, 10)
        expect(one.slice(0, 9).every((s) => s !== 429)).toBe(true)
        expect(one[9]).toBe(429)
        const three = await hit(shared, 4)
        expect(three.slice(0, 3).every((s) => s !== 429)).toBe(true)
        expect(three[3]).toBe(429)
      } finally {
        await solo.close()
        await shared.close()
      }
    })
  })

  describe('when the counter table fails', () => {
    let broken: Awaited<ReturnType<typeof createTestDatabase>>
    let r: Awaited<ReturnType<typeof replica>>
    beforeAll(async () => {
      broken = await createTestDatabase()
      await broken.db.execute(sql`alter table quota_counter rename to quota_counter_gone`)
      r = await replica(broken, ssoOptions, { SSO_VERIFY_DOMAINS: 'false' })
      await r.ready()
      await broken.db.insert(schema.organization).values({ id: ORG, name: 'Acme', createdAt: 1 })
      await broken.db.insert(schema.kcUser).values({ id: OWNER, email: 'o@example.com' })
      await broken.db.insert(schema.kcOrgMember).values({ orgId: ORG, userId: OWNER, role: 'owner' })
      await broken.db.insert(schema.kcUser).values({ id: ADA, email: 'a@example.com' })
      await r.inject({ method: 'POST', url: '/v1/workspaces', headers: await headers(ADA), payload: { id: WS, name: 'W' } })
    })
    afterAll(async () => {
      await r?.close()
      await broken?.drop()
    })

    it('throws the database error from a plain SharedQuota (a push fails like any database failure)', async () => {
      await expect(new SharedQuota(broken.db, 'x', 5, 60).take('k')).rejects.toThrow()
      const push = await r.inject({ method: 'POST', url: '/v1/sync/push', headers: await headers(ADA), payload: { workspaceId: WS, deviceId: DEVICE, changes: [] } })
      expect(push.statusCode).toBeGreaterThanOrEqual(500)
    })

    it('fails open for the single sign-on changes: counts in this process, warns once, the change goes through', async () => {
      const warnings: unknown[] = []
      const q = new SharedQuota(broken.db, 'x', 3, 60, { failOpen: true, log: { warn: (...a: unknown[]) => void warnings.push(a) } })
      const out = [] as boolean[]
      for (let i = 0; i < 5; i++) out.push((await q.take('k')).ok)
      expect(out).toEqual([true, true, true, false, false])
      expect(warnings.length).toBe(1) // coalesced
      const res = await r.inject({ method: 'PUT', url: `/v1/orgs/${ORG}/sso`, headers: await headers(OWNER, [`/orgs/${ORG}/roles/owner`]), payload: SSO })
      expect(res.statusCode).toBe(200)
    })
  })
})
