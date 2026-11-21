// Checking the member copy against Keycloak from a shared queue with a leader lease (plugins/reconciler.ts): two API
// replicas, one database, Keycloak stubbed. Timings are tens of milliseconds so the tests stay fast.

import { eq, sql } from 'drizzle-orm'
import { afterAll, beforeAll, describe, expect, it } from 'vitest'
import { schema } from '../src/db/index.ts'
import { sign } from '../src/modules/internal/routes.ts'
import { withOwnerLock } from '../src/modules/orgs/service.ts'
import type { ReconcileTiming } from '../src/plugins/reconciler.ts'
import { FakeKeycloak } from './fake-keycloak.ts'
import { replica } from './helpers.ts'
import { createTestDatabase, reachable } from './pg.ts'

const id = (n: number) => `00000000-0000-4000-8000-${String(n).padStart(12, '0')}`
const SECRET = 'webhook-secret-for-the-tests'
const sleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms))
const until = async (fn: () => boolean | Promise<boolean>, ms = 5_000) => {
  const end = Date.now() + ms
  while (Date.now() < end) {
    if (await fn()) return true
    await sleep(15)
  }
  return fn()
}
/** A promise that is released from outside. */
const gate = () => {
  let open!: () => void
  const promise = new Promise<void>((resolve) => (open = resolve))
  return { promise, open }
}

const FAST: Partial<ReconcileTiming> = {
  autostart: true,
  pollMs: 30,
  concurrency: 2,
  leaseTtlMs: 600,
  claimTtlMs: 600,
  lockTimeoutMs: 150,
  busyRetryMs: 60,
  retryBaseMs: 80,
  retryCapMs: 400,
  maxAttempts: 6,
  firstMs: 50,
  bootGapMs: 600_000,
  everyMs: 300,
}

describe.skipIf(!(await reachable()))('reconcile queue and lease, several replicas', () => {
  let database: Awaited<ReturnType<typeof createTestDatabase>>
  const apps: Awaited<ReturnType<typeof replica>>[] = []
  let n = 0

  /** A fresh organization with an owner and one member, the mirror as Keycloak lists them. */
  const org = async (kc: FakeKeycloak) => {
    const orgId = id(1000 + ++n)
    const owner = id(2000 + n * 10)
    const member = id(2001 + n * 10)
    await database.db.insert(schema.organization).values({ id: orgId, name: `Org ${n}`, createdAt: 1 })
    for (const [userId, role] of [[owner, 'owner'], [member, 'member']] as const) {
      await database.db.insert(schema.kcUser).values({ id: userId, email: `${userId.slice(-4)}@q.example`, displayName: role })
      await database.db.insert(schema.kcOrgMember).values({ orgId, userId, role })
    }
    kc.members = [
      { id: owner, email: `${owner.slice(-4)}@q.example`, name: 'owner', enabled: true },
      { id: member, email: `${member.slice(-4)}@q.example`, name: 'member', enabled: true },
    ]
    kc.roles = { owner: [owner], admin: [], manager: [], member: [member] }
    return { orgId, owner, member }
  }
  const make = async (kc: FakeKeycloak, timing: Partial<ReconcileTiming> = {}, env: Record<string, string> = {}) => {
    const app = await replica(database, { keycloakAdmin: kc, reconcileTiming: { ...FAST, ...timing } }, { KEYCLOAK_WEBHOOK_SECRET: SECRET, ...env })
    apps.push(app)
    return app
  }
  const stop = async (app: Awaited<ReturnType<typeof replica>>) => {
    await app.close()
    apps.splice(apps.indexOf(app), 1)
  }
  const rowOf = async (orgId: string) =>
    ((await database.db.execute(sql`select *, extract(epoch from (not_before - now())) * 1000 as wait_ms from reconcile_request where org_id = ${orgId}`)) as unknown as Record<string, unknown>[])[0]
  const lease = async () => ((await database.db.execute(sql`select holder, until < now() as lapsed, last_run from job_lease where name = 'reconcile'`)) as unknown as { holder: string; lapsed: boolean; last_run: Date | null }[])[0]
  const reset = async () => {
    await database.db.execute(sql`delete from reconcile_request`)
    await database.db.execute(sql`delete from job_lease`)
    await database.db.execute(sql`delete from logout_pending`)
  }

  beforeAll(async () => {
    database = await createTestDatabase()
  })
  afterAll(async () => {
    for (const a of [...apps]) await a.close()
    await database?.drop()
  })

  describe('the nightly tick', () => {
    it('is run by one replica at a time; a crashed leader is replaced after the lease runs out', async () => {
      await reset()
      const kc = new FakeKeycloak()
      await org(kc)
      const ticks: { who: string; at: number }[] = []
      const a = await make(kc)
      const b = await make(kc)
      for (const app of [a, b]) {
        const real = app.reconciler!.queue.enqueueAll.bind(app.reconciler!.queue)
        app.reconciler!.queue.enqueueAll = async () => {
          ticks.push({ who: app.reconciler!.queue.id, at: Date.now() })
          return real()
        }
      }
      expect(await until(() => ticks.length >= 4, 4_000)).toBe(true)
      // Two replicas have the timer, one queues: after the first (boot) tick every one comes from the same replica,
      // and two ticks are never closer than half the interval.
      const later = ticks.slice(1)
      expect(new Set(later.map((t) => t.who)).size).toBe(1)
      for (let i = 1; i < ticks.length; i++) expect(ticks[i]!.at - ticks[i - 1]!.at).toBeGreaterThanOrEqual(100)
      const leader = a.reconciler!.isLeader() ? a : b
      const follower = leader === a ? b : a
      expect(leader.reconciler!.isLeader()).toBe(true)
      expect(follower.reconciler!.isLeader()).toBe(false)

      // The leader dies without letting go: its lease stays until the time is up, then the other replica takes over.
      leader.reconciler!.stop()
      const mark = ticks.length
      expect(follower.reconciler!.isLeader()).toBe(false)
      expect(await until(() => follower.reconciler!.isLeader(), 3_000)).toBe(true)
      expect(await until(() => ticks.slice(mark).some((t) => t.who === follower.reconciler!.queue.id), 3_000)).toBe(true)
      expect(ticks.slice(mark).every((t) => t.who === follower.reconciler!.queue.id)).toBe(true)
      await stop(a)
      await stop(b)
    }, 20_000)

    it('runs the first tick after a start, even if a killed process left its lease behind; not when a replica ticked a minute ago', async () => {
      await reset()
      const kc = new FakeKeycloak()
      await org(kc)
      // A process that was killed: the lease is still valid for an hour, the last tick was 11 minutes ago.
      await database.db.execute(sql`insert into job_lease (name, holder, until, last_run) values ('reconcile', 'ghost', now() + interval '1 hour', now() - interval '11 minutes')`)
      const c = await make(kc, { everyMs: 3_600_000, firstMs: 80 })
      expect(await until(() => c.reconciler!.stats.ticks === 1, 3_000)).toBe(true)
      expect(c.reconciler!.isLeader()).toBe(false) // the ghost still holds the lease
      await stop(c)

      // Another replica ran a tick a minute ago: this one does not repeat it at boot.
      await reset()
      await database.db.execute(sql`insert into job_lease (name, holder, until, last_run) values ('reconcile', 'other', now() + interval '1 hour', now() - interval '1 minute')`)
      const d = await make(kc, { everyMs: 3_600_000, firstMs: 80 })
      await sleep(500)
      expect(d.reconciler!.stats.ticks).toBe(0)
      await stop(d)
    }, 20_000)
  })

  describe('webhooks', () => {
    const webhook = (app: Awaited<ReturnType<typeof replica>>, orgId: string) => {
      const body = JSON.stringify({ type: 'admin.membership', orgId })
      const stamp = String(Date.now())
      return app.inject({ method: 'POST', url: '/v1/internal/keycloak-events', headers: { 'content-type': 'application/json', 'x-zeima-signature': sign(SECRET, body, stamp), 'x-zeima-timestamp': stamp }, payload: body })
    }

    it('50 at once on two replicas for one organization make a few runs, and never hold the small pool', async () => {
      await reset()
      const kc = new FakeKeycloak()
      const { orgId } = await org(kc)
      const g = gate()
      let calls = 0
      let inside = 0
      let most = 0
      const list = kc.listMembers.bind(kc)
      kc.listMembers = async (o: string) => {
        calls++
        inside++
        most = Math.max(most, inside)
        try {
          await g.promise // released after every webhook has been answered
          return await list(o)
        } finally {
          inside--
        }
      }
      const a = await make(kc, { everyMs: 0 })
      const b = await make(kc, { everyMs: 0 })
      // The pool of this database has 4 connections; the first run holds one (inside the owner lock) until the gate opens.
      const replies = await Promise.all(Array.from({ length: 50 }, (_, i) => webhook(i % 2 ? a : b, orgId)))
      expect(replies.every((r) => r.statusCode === 202)).toBe(true)
      g.open()
      expect(await until(async () => (await rowOf(orgId)) === undefined && inside === 0, 8_000)).toBe(true)
      expect(calls).toBeGreaterThanOrEqual(1)
      expect(calls).toBeLessThanOrEqual(3)
      expect(most).toBe(1) // never two runs of one organization at once, across both replicas
      await stop(a)
      await stop(b)
    }, 30_000)
  })

  describe('failures', () => {
    it('a failing run is retried with a growing delay, does not spin, and is given up after the limit', async () => {
      await reset()
      const kc = new FakeKeycloak()
      const { orgId } = await org(kc)
      let calls = 0
      kc.listMembers = async () => {
        calls++
        throw new Error('Keycloak is down')
      }
      const a = await make(kc, { everyMs: 0 })
      const started = Date.now()
      await a.reconciler!.request([orgId])
      expect(await until(() => calls >= 3, 3_000)).toBe(true)
      const row = await rowOf(orgId)
      expect(row).toBeDefined()
      expect(Number(row!.attempts)).toBeGreaterThanOrEqual(2)
      expect(String(row!.last_error)).toMatch(/Keycloak is down/)
      // A request while it waits does not bring the retry forward.
      const before = calls
      for (let i = 0; i < 20; i++) await a.reconciler!.request([orgId])
      expect(await rowOf(orgId)).toBeDefined()
      // Gives up after maxAttempts (6) failures in a row; the delays are at least 40+80+160+200+200 ms (jittered, capped).
      expect(await until(() => a.reconciler!.stats.gaveUp === 1, 5_000)).toBe(true)
      expect(Date.now() - started).toBeGreaterThanOrEqual(400)
      expect(calls).toBe(6)
      expect(a.reconciler!.stats.failures).toBe(6)
      expect(await rowOf(orgId)).toBeUndefined()
      await sleep(400)
      expect(calls).toBe(6) // nothing runs it again until the next nightly tick
      expect(before).toBeLessThanOrEqual(6)
      await stop(a)
    }, 20_000)

    it('a later request cannot shorten a delay, even while a run is in progress (not_before only moves later)', async () => {
      await reset()
      const kc = new FakeKeycloak()
      const { orgId } = await org(kc)
      const a = await make(kc, { autostart: false })
      const q = a.reconciler!.queue
      await q.enqueue([orgId], 5_000)
      await q.enqueue([orgId], 0)
      expect(Number((await rowOf(orgId))!.wait_ms)).toBeGreaterThan(4_000)
      expect(await q.claim()).toBeNull() // not due
      await database.db.execute(sql`update reconcile_request set not_before = now()`)
      expect(await q.claim()).toBe(orgId)
      await q.enqueue([orgId], 3_000) // while the run is in progress
      expect((await rowOf(orgId))!.dirty).toBe(true)
      expect(await q.complete(orgId)).toBe('again')
      const after = (await rowOf(orgId))!
      expect(Number(after.wait_ms)).toBeGreaterThan(2_000) // honoured
      expect(after.dirty).toBe(false)
      expect(await q.claim()).toBeNull()
      await stop(a)
    })

    it('recovers: two failures, then a run that works; the row is gone and the count starts over', async () => {
      await reset()
      const kc = new FakeKeycloak()
      const { orgId } = await org(kc)
      let calls = 0
      const list = kc.listMembers.bind(kc)
      kc.listMembers = async (o: string) => {
        if (++calls <= 2) throw new Error('boom')
        return list(o)
      }
      const a = await make(kc, { everyMs: 0 })
      await a.reconciler!.request([orgId])
      expect(await until(async () => calls >= 3 && (await rowOf(orgId)) === undefined, 4_000)).toBe(true)
      expect(a.reconciler!.stats.failures).toBe(2)
      await stop(a)
    })

    it('a sign-out that keeps failing backs off instead of spinning, and stops when it works', async () => {
      await reset()
      const kc = new FakeKeycloak()
      const { orgId, member } = await org(kc)
      kc.members = kc.members.map((m) => (m.id === member ? { ...m, enabled: false } : m)) // switched off in Keycloak
      let logouts = 0
      let failing = true
      kc.logoutUser = async () => {
        logouts++
        if (failing) throw new Error('sessions endpoint is down')
      }
      const a = await make(kc, { everyMs: 0, retryBaseMs: 100, retryCapMs: 400 })
      await a.reconciler!.request([orgId])
      expect(await until(() => logouts >= 3, 4_000)).toBe(true)
      // Webhook storms in the meantime do not hurry it.
      for (let i = 0; i < 30; i++) await a.reconciler!.request([orgId])
      await sleep(600)
      expect(logouts).toBeLessThanOrEqual(9) // a spinning loop would be in the hundreds (the poll is 30 ms)
      const [pending] = await database.db.select().from(schema.logoutPending).where(eq(schema.logoutPending.userId, member))
      expect(pending!.attempts).toBeGreaterThanOrEqual(3)
      expect(a.reconciler!.stats.logoutFailures).toBeGreaterThanOrEqual(3)
      // Keycloak is back: the next retry ends the session and clears the memory.
      failing = false
      expect(await until(async () => (await database.db.select().from(schema.logoutPending)).length === 0, 4_000)).toBe(true)
      const done = logouts
      await sleep(500)
      expect(logouts).toBe(done)
      await stop(a)
    }, 20_000)

    it('a sign-out that is no longer wanted (account switched on again) is forgotten', async () => {
      await reset()
      const kc = new FakeKeycloak()
      const { orgId, member } = await org(kc)
      kc.members = kc.members.map((m) => (m.id === member ? { ...m, enabled: false } : m))
      kc.logoutUser = async () => {
        throw new Error('down')
      }
      const a = await make(kc, { autostart: false, retryBaseMs: 60_000, retryCapMs: 60_000 })
      expect((await a.reconciler!.runNow(orgId)).signedOut).toBe(0)
      expect((await database.db.select().from(schema.logoutPending)).length).toBe(1)
      kc.members = kc.members.map((m) => ({ ...m, enabled: true }))
      await a.reconciler!.runNow(orgId)
      expect((await database.db.select().from(schema.logoutPending)).length).toBe(0)
      await stop(a)
    })
  })

  describe('the organization lock', () => {
    it('a busy organization puts the run back without holding a connection, and the run happens when the lock is free', async () => {
      await reset()
      const kc = new FakeKeycloak()
      const { orgId } = await org(kc)
      let reads = 0
      const list = kc.listMembers.bind(kc)
      kc.listMembers = async (o: string) => {
        reads++
        return list(o)
      }
      const held = gate()
      const holding = withOwnerLock(database.db, orgId, () => held.promise)
      await sleep(50)
      const a = await make(kc, { everyMs: 0 })
      await a.reconciler!.request([orgId])
      expect(await until(() => a.reconciler!.stats.busy >= 2, 4_000)).toBe(true)
      expect(reads).toBe(0) // Keycloak is only read inside the lock
      // The timed-out runs gave their connection back: only the holder (and at most one waiting run) is on the lock.
      const waiting = (await database.db.execute(sql`select count(*)::int as n from pg_stat_activity where datname = current_database() and wait_event_type = 'Lock'`)) as unknown as { n: number }[]
      expect(waiting[0]!.n).toBeLessThanOrEqual(2)
      expect(a.reconciler!.stats.failures).toBe(0) // busy is not a failure
      held.open()
      await holding
      expect(await until(async () => reads === 1 && (await rowOf(orgId)) === undefined, 4_000)).toBe(true)
      await stop(a)
    }, 20_000)

    it('the manual check answers 503 busy (with Retry-After) instead of hanging on a held lock', async () => {
      await reset()
      const kc = new FakeKeycloak()
      const { orgId } = await org(kc)
      const a = await make(kc, { autostart: false })
      const held = gate()
      const holding = withOwnerLock(database.db, orgId, () => held.promise)
      await sleep(50)
      await expect(a.reconciler!.runNow(orgId)).rejects.toMatchObject({ status: 503, code: 'busy' })
      held.open()
      await holding
      await stop(a)
    })
  })

  describe('claims', () => {
    it('a crashed worker\'s organization is taken over by another replica after its claim runs out', async () => {
      await reset()
      const kc = new FakeKeycloak()
      const { orgId } = await org(kc)
      let reads = 0
      const list = kc.listMembers.bind(kc)
      kc.listMembers = async (o: string) => {
        reads++
        return list(o)
      }
      await database.db.execute(sql`insert into reconcile_request (org_id, claimed_by, claimed_until) values (${orgId}, 'dead-replica', now() + interval '500 milliseconds')`)
      const b = await make(kc, { everyMs: 0 })
      await sleep(250)
      expect(reads).toBe(0) // the claim is alive
      expect(await until(async () => reads === 1 && (await rowOf(orgId)) === undefined, 4_000)).toBe(true)
      await stop(b)
    })

    it('a long run keeps its claim alive (renewed), so the other replica does not start a second one', async () => {
      await reset()
      const kc = new FakeKeycloak()
      const { orgId } = await org(kc)
      const g = gate()
      let reads = 0
      const list = kc.listMembers.bind(kc)
      kc.listMembers = async (o: string) => {
        reads++
        await g.promise
        return list(o)
      }
      const a = await make(kc, { everyMs: 0, claimTtlMs: 300 })
      const b = await make(kc, { everyMs: 0, claimTtlMs: 300 })
      await a.reconciler!.request([orgId])
      expect(await until(() => reads === 1, 3_000)).toBe(true)
      await sleep(1_000) // three times the claim time
      expect(reads).toBe(1)
      g.open()
      expect(await until(async () => (await rowOf(orgId)) === undefined, 4_000)).toBe(true)
      expect(reads).toBe(1)
      await stop(a)
      await stop(b)
    }, 20_000)

    it('the per-replica limit holds', async () => {
      await reset()
      const kc = new FakeKeycloak()
      const orgs = [await org(kc), await org(kc), await org(kc), await org(kc)]
      const g = gate()
      let inside = 0
      let most = 0
      kc.listMembers = async () => {
        inside++
        most = Math.max(most, inside)
        await g.promise
        inside--
        return []
      }
      const a = await make(kc, { everyMs: 0, concurrency: 2 })
      await a.reconciler!.queue.enqueue(orgs.map((o) => o.orgId))
      await a.reconciler!.request([])
      await sleep(400)
      expect(inside).toBe(2)
      g.open()
      expect(await until(async () => (await database.db.execute(sql`select 1 from reconcile_request`) as unknown as unknown[]).length === 0, 5_000)).toBe(true)
      expect(most).toBe(2)
      await stop(a)
    })
  })

  describe('shutdown', () => {
    it('releases the lease and this replica\'s claims, claims nothing afterwards and leaves no timer behind', async () => {
      await reset()
      const kc = new FakeKeycloak()
      const { orgId } = await org(kc)
      // Every timer the reconciler creates is recorded (by the file that created it).
      const made: (NodeJS.Timeout & { _destroyed?: boolean })[] = []
      const realTimeout = globalThis.setTimeout
      const realInterval = globalThis.setInterval
      const record = <T extends NodeJS.Timeout>(t: T) => {
        if ((new Error().stack ?? '').includes('plugins/reconciler.ts')) made.push(t)
        return t
      }
      globalThis.setTimeout = ((...args: Parameters<typeof setTimeout>) => record(realTimeout(...args))) as typeof setTimeout
      globalThis.setInterval = ((...args: Parameters<typeof setInterval>) => record(realInterval(...args))) as typeof setInterval
      let a!: Awaited<ReturnType<typeof replica>>
      try {
        a = await make(kc, { everyMs: 200 })
        expect(await until(() => a.reconciler!.isLeader(), 3_000)).toBe(true)
        expect((await lease())!.lapsed).toBe(false)
        // A claim this replica holds (as if mid-run) when it is told to stop. The nightly tick (every 200 ms here) may have queued the
        // organization already, so this is an upsert (an insert raced with the tick and failed on the primary key).
        await database.db.execute(sql`insert into reconcile_request (org_id, claimed_by, claimed_until, not_before) values (${orgId}, ${a.reconciler!.queue.id}, now() + interval '1 hour', now() + interval '1 hour')
          on conflict (org_id) do update set claimed_by = excluded.claimed_by, claimed_until = excluded.claimed_until, not_before = excluded.not_before`)
        await a.close()
        apps.splice(apps.indexOf(a), 1)
      } finally {
        globalThis.setTimeout = realTimeout
        globalThis.setInterval = realInterval
      }
      expect((await lease())!.lapsed).toBe(true) // released at once, not after the TTL
      const row = await rowOf(orgId)
      expect(row!.claimed_by).toBeNull()
      expect(made.length).toBeGreaterThanOrEqual(3) // at least the poll, the lease renewal and the first nightly tick; more when they fired before the stop (timing-dependent)
      expect(made.every((t) => t.hasRef() === false)).toBe(true) // none keeps the process alive
      expect(made.every((t) => t._destroyed === true)).toBe(true) // none pending after close
      // Nothing is claimed or ticked afterwards.
      await database.db.execute(sql`update reconcile_request set not_before = now() where org_id = ${orgId}`)
      const runs = a.reconciler!.stats.runs
      await sleep(400)
      expect(a.reconciler!.stats.runs).toBe(runs)
      expect((await rowOf(orgId))!.claimed_by).toBeNull()
      // Another replica now takes the lease at once.
      const b = await make(kc, { everyMs: 0 })
      expect(await until(() => b.reconciler!.isLeader(), 2_000)).toBe(true)
      await stop(b)
    }, 20_000)

    it('a stopped replica claims nothing, but its enqueued request is taken by another one', async () => {
      await reset()
      const kc = new FakeKeycloak()
      const { orgId } = await org(kc)
      const a = await make(kc, { everyMs: 0 })
      const b = await make(kc, { everyMs: 0 })
      a.reconciler!.stop()
      const runs = a.reconciler!.stats.runs
      await a.reconciler!.request([orgId])
      expect(await until(async () => (await rowOf(orgId)) === undefined, 3_000)).toBe(true)
      expect(a.reconciler!.stats.runs).toBe(runs)
      expect(b.reconciler!.stats.runs).toBe(1)
      await stop(a)
      await stop(b)
    })
  })
})
