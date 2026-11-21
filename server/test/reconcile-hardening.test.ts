// Hardening of the reconcile paths after review: sign-in invitations only try the organization lock, department
// routes write under it, `kc_user.active` is written compare-and-set, a re-enabled account is not signed out, and a
// long nightly interval cannot overflow a timer.

import { randomUUID } from 'node:crypto'
import { and, eq, sql } from 'drizzle-orm'
import { afterAll, beforeAll, describe, expect, it, vi } from 'vitest'
import { loadConfig } from '../src/config.ts'
import { schema } from '../src/db/index.ts'
import { reconcileOrganization } from '../src/modules/orgs/reconcile.ts'
import { OWNER_LOCK_TIMEOUT_MS, OwnerLockBusy, setOwnerLockTimeoutMs, withOwnerLock } from '../src/modules/orgs/service.ts'
import { inviteRetry } from '../src/plugins/identity.ts'
import { MAX_TIMER_MS } from '../src/plugins/reconciler.ts'
import { FakeKeycloak } from './fake-keycloak.ts'
import { replica, token } from './helpers.ts'
import { createTestDatabase, reachable } from './pg.ts'

const id = (n: number) => `00000000-0000-4000-8000-${String(n).padStart(12, '0')}`
const sleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms))
const gate = () => {
  let open!: () => void
  const promise = new Promise<void>((resolve) => (open = resolve))
  return { promise, open }
}
const PENDING = Symbol('pending')
const stillWaiting = async <T>(p: Promise<T>, ms = 300) => Promise.race([p, sleep(ms).then(() => PENDING as typeof PENDING)])
const until = async (fn: () => boolean | Promise<boolean>, ms = 5_000) => {
  const end = Date.now() + ms
  while (Date.now() < end) {
    if (await fn()) return true
    await sleep(15)
  }
  return fn()
}

describe('config', () => {
  it('RECONCILE_INTERVAL_HOURS beyond what a Node timer holds is refused', () => {
    expect(loadConfig({ RECONCILE_INTERVAL_HOURS: '596' }).reconcileIntervalHours).toBe(596)
    expect(() => loadConfig({ RECONCILE_INTERVAL_HOURS: '597' })).toThrow()
    expect(596 * 3_600_000).toBeLessThanOrEqual(MAX_TIMER_MS)
  })

  it('a request waits at most 5 s for an organization lock by default (it holds an owner-pool connection meanwhile), and the setting changes it', () => {
    expect(OWNER_LOCK_TIMEOUT_MS).toBe(5_000)
    expect(loadConfig({}).ownerLockTimeoutMs).toBe(5_000)
    expect(loadConfig({ OWNER_LOCK_TIMEOUT_MS: '2000' }).ownerLockTimeoutMs).toBe(2_000)
    expect(() => loadConfig({ OWNER_LOCK_TIMEOUT_MS: '60001' })).toThrow()
  })
})

describe.skipIf(!(await reachable()))('reconcile hardening', () => {
  let database: Awaited<ReturnType<typeof createTestDatabase>>
  let a: Awaited<ReturnType<typeof replica>>
  let kc: FakeKeycloak
  let n = 0

  const as = async (sub: string, orgId: string | null, role: string | null, extra: object = {}) => ({
    authorization: `Bearer ${await token({ sub, email: `${sub.slice(-6)}@h.example`, groups: orgId && role ? [`/orgs/${orgId}/roles/${role}`] : [], ...extra })}`,
    ...(orgId ? { 'x-org-id': orgId } : {}),
  })
  const world = async (memberCount = 1) => {
    const k = ++n
    const orgId = id(7000 + k)
    const owner = id(8000 + k * 100)
    await database.db.insert(schema.organization).values({ id: orgId, name: `H${k}`, createdAt: 1 })
    const ids = [owner, ...Array.from({ length: memberCount }, (_, i) => id(8001 + k * 100 + i))]
    for (const [i, userId] of ids.entries()) {
      await database.db.insert(schema.kcUser).values({ id: userId, email: `${userId.slice(-6)}@h.example`, displayName: userId.slice(-6) })
      await database.db.insert(schema.kcOrgMember).values({ orgId, userId, role: i === 0 ? 'owner' : 'member' })
    }
    return { orgId, owner, members: ids.slice(1) }
  }
  const keycloakSays = (people: { userId: string; role: string; enabled?: boolean }[]) => {
    kc.members = people.map((p) => ({ id: p.userId, email: `${p.userId.slice(-6)}@h.example`, name: p.userId.slice(-6), enabled: p.enabled ?? true }))
    kc.roles = { owner: [], admin: [], manager: [], member: [] }
    for (const p of people) kc.roles[p.role]!.push(p.userId)
  }
  /** Holds the owner lock of an organization from a transaction that stays open until `release`. */
  const holdLock = async (orgId: string) => {
    const g = gate()
    const reached = gate()
    const done = withOwnerLock(database.db, orgId, async () => {
      reached.open()
      await g.promise
    })
    await reached.promise
    return { release: () => g.open(), done }
  }
  const checkHeldAtRead = (orgId: string) => {
    const g = gate()
    const reached = gate()
    const list = kc.listMembers.bind(kc)
    kc.listMembers = async (o: string) => {
      const answer = await list(o)
      reached.open()
      await g.promise
      return answer
    }
    const run = reconcileOrganization(database.db, kc, orgId)
    return {
      reached: reached.promise,
      run,
      release: () => {
        kc.listMembers = list
        g.open()
      },
    }
  }

  beforeAll(async () => {
    database = await createTestDatabase()
    kc = new FakeKeycloak()
    a = await replica(database, { keycloakAdmin: kc })
  })
  afterAll(async () => {
    inviteRetry.ms = 10_000
    await a?.close()
    await database?.drop()
  })

  describe('F1: sign-in invitations only try the organization lock', () => {
    const invite = async (orgId: string, invitedBy: string, email: string, userId: string) => {
      await database.db.insert(schema.kcUser).values({ id: userId, email }).onConflictDoNothing()
      await database.db.insert(schema.orgInvitation).values({ orgId, email, role: 'member', invitedBy, createdAt: Date.now() })
    }
    const signIn = async (sub: string, email: string) => a.inject({ method: 'GET', url: '/v1/me', headers: await as(sub, null, null, { email, email_verified: true }) })
    const members = async (orgId: string) => (await database.db.select().from(schema.kcOrgMember).where(eq(schema.kcOrgMember.orgId, orgId))).map((m) => m.userId)

    it('a busy organization is skipped, the other one is accepted, and the busy one is accepted by a later request', async () => {
      const wa = await world(0)
      const wb = await world(0)
      const person = randomUUID()
      const email = 'two@h.example'
      await invite(wa.orgId, wa.owner, email, person)
      await invite(wb.orgId, wb.owner, email, person)
      inviteRetry.ms = 20
      const held = await holdLock(wa.orgId)
      const t0 = Date.now()
      const res = await signIn(person, email)
      expect(res.statusCode).toBe(200)
      expect(Date.now() - t0).toBeLessThan(2_000)
      expect(await members(wb.orgId)).toContain(person) // the other organization was not blocked
      expect(await members(wa.orgId)).not.toContain(person)
      const [pending] = await database.db.select().from(schema.orgInvitation).where(eq(schema.orgInvitation.orgId, wa.orgId))
      expect(pending!.acceptedAt).toBeNull() // not marked done: a later request tries again
      held.release()
      await held.done
      await sleep(40)
      expect((await signIn(person, email)).statusCode).toBe(200)
      inviteRetry.ms = 10_000
      expect(await members(wa.orgId)).toContain(person)
    })

    it('20 simultaneous sign-ins against a held lock do not exhaust a small owner pool', async () => {
      const w = await world(0)
      const people = Array.from({ length: 20 }, (_, i) => ({ id: randomUUID(), email: `bulk${i}@h.example` }))
      for (const p of people) await invite(w.orgId, w.owner, p.email, p.id)
      const held = await holdLock(w.orgId) // takes 1 of the 4 connections of the test pool
      const t0 = Date.now()
      const all = Promise.all(people.map((p) => signIn(p.id, p.email)))
      await sleep(150)
      const probe = Date.now()
      await database.db.execute(sql`select 1`)
      const probeMs = Date.now() - probe // other owner-pool queries stay fast
      const results = await stillWaiting(all, 3_000)
      expect(results).not.toBe(PENDING)
      expect((results as { statusCode: number }[]).every((r) => r.statusCode === 200)).toBe(true)
      expect(Date.now() - t0).toBeLessThan(3_000)
      expect(probeMs).toBeLessThan(500)
      held.release()
      await held.done
    })
  })

  describe('F2: department changes wait for a check and are not overwritten by its older list', () => {
    /** An organization with a department D holding the second member (as the mirror and as the older Keycloak list say). */
    const withDepartment = async (inD: boolean) => {
      const w = await world(1)
      const dept = randomUUID()
      const path = `/orgs/${w.orgId}/groups/Dev`
      await database.db.insert(schema.kcGroup).values({ id: dept, orgId: w.orgId, path })
      if (inD) await database.db.insert(schema.kcGroupMember).values({ groupId: dept, userId: w.members[0]! })
      keycloakSays([{ userId: w.owner, role: 'owner' }, { userId: w.members[0]!, role: 'member' }])
      kc.departments = [{ id: dept, path, memberIds: inD ? [w.members[0]!] : [] }]
      return { ...w, dept, path }
    }
    const groupsOf = async (orgId: string) => database.db.select().from(schema.kcGroup).where(eq(schema.kcGroup.orgId, orgId))
    const membersOf = async (dept: string) => (await database.db.select().from(schema.kcGroupMember).where(eq(schema.kcGroupMember.groupId, dept))).map((m) => m.userId)

    it('rename', async () => {
      const w = await withDepartment(false)
      const held = checkHeldAtRead(w.orgId)
      await held.reached
      const request = a.inject({ method: 'PATCH', url: `/v1/orgs/${w.orgId}/groups/${w.dept}`, headers: await as(w.owner, w.orgId, 'owner'), payload: { name: 'Ops' } })
      expect(await stillWaiting(request)).toBe(PENDING)
      held.release()
      expect((await request).statusCode).toBe(200)
      await held.run
      expect((await groupsOf(w.orgId)).map((g) => g.path)).toEqual([`/orgs/${w.orgId}/groups/Ops`]) // not the old path of the older list
    })

    it('delete', async () => {
      const w = await withDepartment(false)
      const held = checkHeldAtRead(w.orgId)
      await held.reached
      const request = a.inject({ method: 'DELETE', url: `/v1/orgs/${w.orgId}/groups/${w.dept}`, headers: await as(w.owner, w.orgId, 'owner') })
      expect(await stillWaiting(request)).toBe(PENDING)
      held.release()
      expect((await request).statusCode).toBe(204)
      await held.run
      expect(await groupsOf(w.orgId)).toEqual([]) // the older list does not bring the department back
    })

    it('create waits for the check', async () => {
      const w = await withDepartment(false)
      const held = checkHeldAtRead(w.orgId)
      await held.reached
      const request = a.inject({ method: 'POST', url: `/v1/orgs/${w.orgId}/groups`, headers: await as(w.owner, w.orgId, 'owner'), payload: { name: 'New' } })
      expect(await stillWaiting(request)).toBe(PENDING)
      held.release()
      expect((await request).statusCode).toBe(201)
      await held.run
      expect((await groupsOf(w.orgId)).map((g) => g.path)).toContain(`/orgs/${w.orgId}/groups/New`)
    })

    it('member removed', async () => {
      const w = await withDepartment(true) // the older list still has the person in the department
      const held = checkHeldAtRead(w.orgId)
      await held.reached
      const request = a.inject({ method: 'DELETE', url: `/v1/orgs/${w.orgId}/groups/${w.dept}/members/${w.members[0]}`, headers: await as(w.owner, w.orgId, 'owner') })
      expect(await stillWaiting(request)).toBe(PENDING)
      held.release()
      expect((await request).statusCode).toBe(204)
      await held.run
      expect(await membersOf(w.dept)).toEqual([]) // not given back by the older list
    })

    it('member added', async () => {
      const w = await withDepartment(false)
      const held = checkHeldAtRead(w.orgId)
      await held.reached
      const request = a.inject({ method: 'PUT', url: `/v1/orgs/${w.orgId}/groups/${w.dept}/members/${w.members[0]}`, headers: await as(w.owner, w.orgId, 'owner') })
      expect(await stillWaiting(request)).toBe(PENDING)
      held.release()
      expect((await request).statusCode).toBe(204)
      await held.run
      expect(await membersOf(w.dept)).toEqual([w.members[0]]) // not taken away by the older list
    })
  })

  describe('F3 and F4: the account state', () => {
    it('a request path wait for a held organization lock ends in the configured time with OwnerLockBusy', async () => {
      const w = await world(1)
      setOwnerLockTimeoutMs(250)
      try {
        const held = gate()
        const taken = gate()
        const holder = withOwnerLock(database.db, w.orgId, async () => {
          taken.open()
          await held.promise
        })
        await taken.promise
        const began = Date.now()
        await expect(withOwnerLock(database.db, w.orgId, async () => {})).rejects.toBeInstanceOf(OwnerLockBusy)
        expect(Date.now() - began).toBeLessThan(4_000)
        held.open()
        await holder
      } finally {
        setOwnerLockTimeoutMs(OWNER_LOCK_TIMEOUT_MS)
      }
    })

    it('F3: a reactivation committed between the snapshot and the write of another organization is not overwritten', async () => {
      const w = await world(1)
      const [u] = w.members
      await database.db.update(schema.kcUser).set({ active: false }).where(eq(schema.kcUser.id, u!))
      const newcomer = randomUUID()
      // The older list (Keycloak says the person is still off); one newcomer beyond the seats, whose removal is the hook
      // that runs after the snapshot and before the write.
      keycloakSays([{ userId: w.owner, role: 'owner' }, { userId: u!, role: 'member', enabled: false }, { userId: newcomer, role: 'member' }])
      const removeMember = kc.removeMember.bind(kc)
      kc.removeMember = async (o: string, user: string) => {
        await removeMember(o, user)
        await database.db.update(schema.kcUser).set({ active: true }).where(eq(schema.kcUser.id, u!)) // org A's reactivation commits
      }
      try {
        const result = await reconcileOrganization(database.db, kc, w.orgId, { seatLimit: async () => 2 })
        expect(result.rejectedMembers).toBe(1)
      } finally {
        kc.removeMember = removeMember
      }
      const [row] = await database.db.select().from(schema.kcUser).where(eq(schema.kcUser.id, u!))
      expect(row!.active).toBe(true)
      expect(kc.calls).not.toContain(`logoutUser ${u}`)
    })

    it('F3: without a competing change the list still switches an account off and on', async () => {
      const w = await world(1)
      const [u] = w.members
      keycloakSays([{ userId: w.owner, role: 'owner' }, { userId: u!, role: 'member', enabled: false }])
      const off = await reconcileOrganization(database.db, kc, w.orgId)
      expect(off.signedOut).toBe(1)
      expect((await database.db.select().from(schema.kcUser).where(eq(schema.kcUser.id, u!)))[0]!.active).toBe(false)
      keycloakSays([{ userId: w.owner, role: 'owner' }, { userId: u!, role: 'member' }])
      await reconcileOrganization(database.db, kc, w.orgId)
      expect((await database.db.select().from(schema.kcUser).where(eq(schema.kcUser.id, u!)))[0]!.active).toBe(true)
    })

    /** Runs `fn` right after the check has read Keycloak's list (before its write): a change another organization commits in between. */
    const afterList = (fn: () => Promise<void>) => {
      const list = kc.listMembers.bind(kc)
      kc.listMembers = async (o: string) => {
        const answer = await list(o)
        await fn()
        return answer
      }
      return () => {
        kc.listMembers = list
      }
    }

    it('F2: a switch-off committed by another organization after the list was read wins; the person is signed out and a check is queued', async () => {
      const w = await world(1)
      const [u] = w.members
      keycloakSays([{ userId: w.owner, role: 'owner' }, { userId: u!, role: 'member' }]) // the older list: still enabled
      const restore = afterList(async () => {
        await database.db.update(schema.kcUser).set({ active: false }).where(eq(schema.kcUser.id, u!)) // org B's check or SCIM commits
      })
      const requeued: number[] = []
      kc.calls.length = 0
      try {
        await reconcileOrganization(database.db, kc, w.orgId, { requeue: (ms) => requeued.push(ms) })
      } finally {
        restore()
      }
      const [row] = await database.db.select().from(schema.kcUser).where(eq(schema.kcUser.id, u!))
      expect(row!.active).toBe(false) // the older list did not turn the account back on
      expect(kc.calls).toContain(`logoutUser ${u}`) // its sessions end
      expect(requeued.length).toBeGreaterThan(0) // and Keycloak is looked at again
    })

    it('F3: false -> true -> false around the list (re-enable before it, disable before the write) ends inactive, signed out, re-run queued', async () => {
      const w = await world(1)
      const [u] = w.members
      await database.db.update(schema.kcUser).set({ active: false }).where(eq(schema.kcUser.id, u!)) // baseline: stored false
      // The list is read after a re-enable committed (so it says enabled) ...
      keycloakSays([{ userId: w.owner, role: 'owner' }, { userId: u!, role: 'member' }])
      const restore = afterList(async () => {
        // ... and a disable commits before this run's write: the stored value equals the baseline again.
        await database.db.update(schema.kcUser).set({ active: true }).where(eq(schema.kcUser.id, u!))
        await database.db.update(schema.kcUser).set({ active: false }).where(eq(schema.kcUser.id, u!))
        await database.db.insert(schema.logoutPending).values({ userId: u!, attempts: 1, notBefore: sql`now() - interval '1 second'` })
      })
      const requeued: number[] = []
      kc.calls.length = 0
      try {
        await reconcileOrganization(database.db, kc, w.orgId, { requeue: (ms) => requeued.push(ms) })
      } finally {
        restore()
      }
      expect((await database.db.select().from(schema.kcUser).where(eq(schema.kcUser.id, u!)))[0]!.active).toBe(false)
      expect(requeued.length).toBeGreaterThan(0)
      expect(kc.calls).toContain(`logoutUser ${u}`) // the pending sign-out is carried out, not dropped
    })

    it('F3: an unrelated update of the row after the baseline causes one re-run that converges', async () => {
      const w = await world(1)
      const [u] = w.members
      await database.db.update(schema.kcUser).set({ active: false }).where(eq(schema.kcUser.id, u!))
      keycloakSays([{ userId: w.owner, role: 'owner' }, { userId: u!, role: 'member' }]) // Keycloak: enabled again
      const restore = afterList(async () => {
        await database.db.update(schema.kcUser).set({ displayName: 'Renamed' }).where(eq(schema.kcUser.id, u!)) // identity upsert
      })
      const requeued: number[] = []
      try {
        await reconcileOrganization(database.db, kc, w.orgId, { requeue: (ms) => requeued.push(ms) })
      } finally {
        restore()
      }
      expect(requeued.length).toBe(1)
      const again: number[] = []
      await reconcileOrganization(database.db, kc, w.orgId, { requeue: (ms) => again.push(ms) })
      expect(again).toHaveLength(0)
      expect((await database.db.select().from(schema.kcUser).where(eq(schema.kcUser.id, u!)))[0]!.active).toBe(true)
    })

    it('F2: ...and when the sign-out fails the pending record stays', async () => {
      const w = await world(1)
      const [u] = w.members
      keycloakSays([{ userId: w.owner, role: 'owner' }, { userId: u!, role: 'member' }])
      const restore = afterList(async () => {
        await database.db.update(schema.kcUser).set({ active: false }).where(eq(schema.kcUser.id, u!))
      })
      const logout = kc.logoutUser.bind(kc)
      kc.logoutUser = async () => {
        throw new Error('keycloak is down')
      }
      try {
        await reconcileOrganization(database.db, kc, w.orgId, { requeue: () => {} })
      } finally {
        restore()
        kc.logoutUser = logout
      }
      expect((await database.db.select().from(schema.kcUser).where(eq(schema.kcUser.id, u!)))[0]!.active).toBe(false)
      expect(await database.db.select().from(schema.logoutPending).where(eq(schema.logoutPending.userId, u!))).toHaveLength(1)
    })

    it('F2: a switch-on committed after the list was read (the list is older) is kept and not signed out', async () => {
      const w = await world(1)
      const [u] = w.members
      await database.db.update(schema.kcUser).set({ active: false }).where(eq(schema.kcUser.id, u!))
      keycloakSays([{ userId: w.owner, role: 'owner' }, { userId: u!, role: 'member', enabled: false }])
      const restore = afterList(async () => {
        await database.db.update(schema.kcUser).set({ active: true }).where(eq(schema.kcUser.id, u!))
      })
      const requeued: number[] = []
      kc.calls.length = 0
      try {
        await reconcileOrganization(database.db, kc, w.orgId, { requeue: (ms) => requeued.push(ms) })
      } finally {
        restore()
      }
      expect((await database.db.select().from(schema.kcUser).where(eq(schema.kcUser.id, u!)))[0]!.active).toBe(true)
      expect(kc.calls).not.toContain(`logoutUser ${u}`)
      expect(requeued.length).toBeGreaterThan(0)
    })

    it('F4: an account re-enabled after the list was read is not signed out', async () => {
      const w = await world(2)
      const [d1, d2] = w.members
      keycloakSays([{ userId: w.owner, role: 'owner' }, { userId: d1!, role: 'member', enabled: false }, { userId: d2!, role: 'member', enabled: false }])
      const logout = kc.logoutUser.bind(kc)
      kc.logoutUser = async (userId: string) => {
        await logout(userId)
        // While the first one is being signed out, the second one is switched on again (a committed change elsewhere).
        await database.db.update(schema.kcUser).set({ active: true }).where(eq(schema.kcUser.id, userId === d1 ? d2! : d1!))
      }
      kc.calls.length = 0
      try {
        const result = await reconcileOrganization(database.db, kc, w.orgId)
        expect(result.signedOut).toBe(1)
      } finally {
        kc.logoutUser = logout
      }
      const calls = kc.calls.filter((c) => c.startsWith('logoutUser'))
      expect(calls).toHaveLength(1) // the second one was looked at again and found active
      const pending = await database.db.select().from(schema.logoutPending).where(and(eq(schema.logoutPending.userId, d1!)))
      expect(pending).toEqual([])
    })
  })

  describe('F5: a long nightly interval does not overflow a timer', () => {
    it('waits are chunked to what a timer holds', async () => {
      const delays: number[] = []
      const real = globalThis.setTimeout
      const spy = vi.spyOn(globalThis, 'setTimeout').mockImplementation(((fn: () => void, ms?: number) => {
        delays.push(ms ?? 0)
        // A wait beyond the limit would fire after 1 ms in Node: never actually start one, so a failing run does not hammer anything.
        return real(fn, (ms ?? 0) > MAX_TIMER_MS ? 60_000 : ms)
      }) as typeof setTimeout)
      const b = await replica(database, { keycloakAdmin: new FakeKeycloak(), reconcileTiming: { autostart: true, firstMs: 5, everyMs: 3 * MAX_TIMER_MS, pollMs: 60_000, leaseTtlMs: 600_000 } })
      try {
        expect(await until(() => delays.includes(MAX_TIMER_MS), 3_000)).toBe(true) // the first chunk of the wait after the first tick
        expect(delays.every((d) => d <= MAX_TIMER_MS)).toBe(true)
      } finally {
        spy.mockRestore()
        await b.close()
      }
    })
  })
})
