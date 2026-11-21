// (An invitation accepted at sign-in only tries the lock, see reconcile-hardening.test.ts.) Every other writer of the member copy takes the organization lock, so a check against Keycloak that is under way (it reads
// Keycloak inside that lock) cannot undo what the writer did, and the writer cannot be purged by it. Each test holds
// a check at its Keycloak read (so the lock is held), sends the write, shows the write waits, lets the check go on and
// then looks at what is left. Also: revocation reaches the other replica at once.

import { randomUUID } from 'node:crypto'
import { eq } from 'drizzle-orm'
import { afterAll, beforeAll, describe, expect, it } from 'vitest'
import { schema } from '../src/db/index.ts'
import { sign } from '../src/modules/internal/routes.ts'
import { inviteRetry } from '../src/plugins/identity.ts'
import { reconcileOrganization } from '../src/modules/orgs/reconcile.ts'
import { hashToken } from '../src/modules/orgs/scim.ts'
import { FakeKeycloak } from './fake-keycloak.ts'
import { replica, token } from './helpers.ts'
import { createTestDatabase, reachable } from './pg.ts'

const id = (n: number) => `00000000-0000-4000-8000-${String(n).padStart(12, '0')}`
const sleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms))
const until = async (fn: () => boolean | Promise<boolean>, ms = 5_000) => {
  const end = Date.now() + ms
  while (Date.now() < end) {
    if (await fn()) return true
    await sleep(15)
  }
  return fn()
}
const gate = () => {
  let open!: () => void
  const promise = new Promise<void>((resolve) => (open = resolve))
  return { promise, open }
}
const PENDING = Symbol('pending')
/** Resolves to PENDING when the promise is still not done after `ms`. */
const stillWaiting = async <T>(p: Promise<T>, ms = 300) => Promise.race([p, sleep(ms).then(() => PENDING as typeof PENDING)])

describe.skipIf(!(await reachable()))('writers of the member copy and a check against Keycloak', () => {
  let database: Awaited<ReturnType<typeof createTestDatabase>>
  let a: Awaited<ReturnType<typeof replica>>
  let b: Awaited<ReturnType<typeof replica>>
  let kc: FakeKeycloak
  let n = 0

  const as = async (sub: string, orgId: string | null, role: string | null, extra: object = {}) => ({
    authorization: `Bearer ${await token({ sub, email: `${sub.slice(-6)}@w.example`, groups: orgId && role ? [`/orgs/${orgId}/roles/${role}`] : [], ...extra })}`,
    ...(orgId ? { 'x-org-id': orgId } : {}),
  })

  /** An organization with an owner, an admin and the given members, Keycloak listing exactly them. */
  const world = async (members: { role: string; enabled?: boolean }[]) => {
    const k = ++n
    const orgId = id(5000 + k)
    const owner = id(6000 + k * 100)
    const admin = id(6001 + k * 100)
    await database.db.insert(schema.organization).values({ id: orgId, name: `W${k}`, createdAt: 1 })
    const people = [{ userId: owner, role: 'owner', enabled: true }, { userId: admin, role: 'admin', enabled: true }, ...members.map((m, i) => ({ userId: id(6002 + k * 100 + i), role: m.role, enabled: m.enabled ?? true }))]
    for (const p of people) {
      await database.db.insert(schema.kcUser).values({ id: p.userId, email: `${p.userId.slice(-6)}@w.example`, displayName: p.userId.slice(-6), active: p.enabled })
      await database.db.insert(schema.kcOrgMember).values({ orgId, userId: p.userId, role: p.role })
    }
    return { orgId, owner, admin, people: people.slice(2).map((p) => p.userId) }
  }
  /** What Keycloak says about an organization: these people with these roles. */
  const keycloakSays = (people: { userId: string; role: string; enabled?: boolean }[]) => {
    kc.members = people.map((p) => ({ id: p.userId, email: `${p.userId.slice(-6)}@w.example`, name: p.userId.slice(-6), enabled: p.enabled ?? true }))
    kc.roles = { owner: [], admin: [], manager: [], member: [] }
    for (const p of people) {
      kc.roles[p.role] ??= []
      kc.roles[p.role]!.push(p.userId)
    }
  }
  const snapshotOf = async (orgId: string) => {
    const rows = await database.db.select().from(schema.kcOrgMember).where(eq(schema.kcOrgMember.orgId, orgId))
    return rows.map((r) => ({ userId: r.userId, role: r.role }))
  }
  /**
   * Starts a check that stops at its Keycloak read, with the (older) list it reads. The returned `release` lets it go
   * on. The check holds the organization lock from before the read: that is the point.
   */
  const checkHeldAtRead = (orgId: string) => {
    const g = gate()
    const reached = gate()
    const list = kc.listMembers.bind(kc)
    kc.listMembers = async (o: string) => {
      const answer = await list(o) // the list as it is when the check reads it
      reached.open()
      await g.promise // ...and the check is slow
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
    a = await replica(database, { keycloakAdmin: kc }, { KEYCLOAK_WEBHOOK_SECRET: 'w'.repeat(20) })
    b = await replica(database, { keycloakAdmin: kc })
  })
  afterAll(async () => {
    await a?.close()
    await b?.close()
    await database?.drop()
  })

  it('deactivating a member waits for the check and is not overwritten by its older list', async () => {
    const w = await world([{ role: 'member' }])
    const [member] = w.people
    keycloakSays([{ userId: w.owner, role: 'owner' }, { userId: w.admin, role: 'admin' }, { userId: member!, role: 'member' }])
    const held = checkHeldAtRead(w.orgId)
    await held.reached
    const request = a.inject({ method: 'PATCH', url: `/v1/orgs/${w.orgId}/members/${member}`, headers: await as(w.admin, w.orgId, 'admin'), payload: { active: false } })
    expect(await stillWaiting(request)).toBe(PENDING) // waits for the organization lock
    held.release()
    const res = await request
    await held.run
    expect(res.statusCode).toBe(200)
    expect(res.json().active).toBe(false)
    const [row] = await database.db.select().from(schema.kcUser).where(eq(schema.kcUser.id, member!))
    expect(row!.active).toBe(false) // the older list said enabled; the deactivation came after it
  })

  it('an invitation at sign-in does not wait for the check; it is accepted by a later request and the new member is not purged by the check', async () => {
    const w = await world([])
    const invitee = randomUUID()
    const email = 'invitee@w.example'
    await database.db.insert(schema.kcUser).values({ id: invitee, email })
    await database.db.insert(schema.orgInvitation).values({ orgId: w.orgId, email, role: 'member', invitedBy: w.owner, createdAt: Date.now() })
    keycloakSays([{ userId: w.owner, role: 'owner' }, { userId: w.admin, role: 'admin' }]) // the older list: the invitee is not in yet
    inviteRetry.ms = 20 // the next request after 20 ms may try again (10 s in production)
    const held = checkHeldAtRead(w.orgId)
    await held.reached
    // The sign-in answers at once (it never waits for the organization lock); the invitation stays pending.
    const first = await stillWaiting(a.inject({ method: 'GET', url: '/v1/me', headers: await as(invitee, null, null, { email, email_verified: true }) }), 2_000)
    expect(first).not.toBe(PENDING)
    expect((first as { statusCode: number }).statusCode).toBe(200)
    expect((await snapshotOf(w.orgId)).map((m) => m.userId)).not.toContain(invitee)
    held.release()
    await held.run
    await sleep(40)
    const second = await a.inject({ method: 'GET', url: '/v1/me', headers: await as(invitee, null, null, { email, email_verified: true }) })
    inviteRetry.ms = 10_000
    expect(second.statusCode).toBe(200)
    expect((await snapshotOf(w.orgId)).map((m) => m.userId)).toContain(invitee)
    expect(kc.calls).toContain(`addMember ${w.orgId} ${invitee}`)
  })

  it('role deletion waits for the check and its older list does not give the role back', async () => {
    const w = await world([{ role: 'member' }])
    const [holder] = w.people
    const roleId = randomUUID()
    await database.db.insert(schema.orgRole).values({ id: roleId, orgId: w.orgId, key: null, name: 'Custom', permissions: {} })
    await database.db.update(schema.kcOrgMember).set({ role: roleId }).where(eq(schema.kcOrgMember.userId, holder!))
    keycloakSays([{ userId: w.owner, role: 'owner' }, { userId: w.admin, role: 'admin' }, { userId: holder!, role: roleId }])
    const held = checkHeldAtRead(w.orgId)
    await held.reached
    const request = a.inject({ method: 'DELETE', url: `/v1/orgs/${w.orgId}/roles/${roleId}`, headers: await as(w.owner, w.orgId, 'owner') })
    expect(await stillWaiting(request)).toBe(PENDING)
    held.release()
    expect((await request).statusCode).toBe(204)
    await held.run
    const mine = (await snapshotOf(w.orgId)).find((m) => m.userId === holder)
    expect(mine!.role).toBe('member') // not the deleted role the older list still named
  })

  describe('SCIM', () => {
    const key = 'zscim_writers_test_key'
    const scim = async (method: 'POST' | 'PATCH' | 'DELETE', orgId: string, path: string, payload?: object) => {
      await database.db.insert(schema.scimToken).values({ orgId, name: 'k', hash: hashToken(`${key}${orgId}`), hint: 'zscim_writ', createdAt: 1 }).onConflictDoNothing()
      return a.inject({ method, url: `/v1/scim/v2${path}`, headers: { authorization: `Bearer ${key}${orgId}`, ...(payload && { 'content-type': 'application/scim+json' }) }, payload: payload && JSON.stringify(payload) })
    }
    const sso = async (orgId: string) => {
      await database.db.insert(schema.entitlement).values({ id: randomUUID(), orgId, plan: 'enterprise', seats: 50, updatedAt: 1 }).onConflictDoNothing()
      kc.sso.set(orgId, { protocol: 'oidc', name: 'W', enabled: true, sourceUrl: 'https://login.w.example', clientId: 'z', domains: ['w.example'] })
    }

    it('the active switch waits for the check and is not overwritten by its older list', async () => {
      const w = await world([{ role: 'member' }])
      const [member] = w.people
      await sso(w.orgId)
      keycloakSays([{ userId: w.owner, role: 'owner' }, { userId: w.admin, role: 'admin' }, { userId: member!, role: 'member' }])
      const held = checkHeldAtRead(w.orgId)
      await held.reached
      const request = scim('PATCH', w.orgId, `/Users/${member}`, { schemas: ['urn:ietf:params:scim:api:messages:2.0:PatchOp'], Operations: [{ op: 'Replace', path: 'active', value: false }] })
      expect(await stillWaiting(request)).toBe(PENDING)
      held.release()
      expect((await request).statusCode).toBe(200)
      await held.run
      const [row] = await database.db.select().from(schema.kcUser).where(eq(schema.kcUser.id, member!))
      expect(row!.active).toBe(false)
    })

    it('creating a user waits for the check and the new member is not purged by it', async () => {
      const w = await world([])
      await sso(w.orgId)
      keycloakSays([{ userId: w.owner, role: 'owner' }, { userId: w.admin, role: 'admin' }])
      const held = checkHeldAtRead(w.orgId)
      await held.reached
      const request = scim('POST', w.orgId, '/Users', { schemas: ['urn:ietf:params:scim:schemas:core:2.0:User'], userName: `created${n}@w.example`, name: { givenName: 'Cre', familyName: 'Ated' }, active: true })
      expect(await stillWaiting(request)).toBe(PENDING)
      held.release()
      const res = await request
      expect(res.statusCode).toBe(201)
      await held.run
      expect((await snapshotOf(w.orgId)).map((m) => m.userId)).toContain(res.json().id)
    })
  })

  describe('revocation reaches the other replica at once', () => {
    const status = async (app: typeof a, sub: string, orgId: string, role: string) => (await app.inject({ method: 'GET', url: '/v1/me', headers: await as(sub, orgId, role) })).statusCode
    const secret = 'w'.repeat(20)

    it('a member taken out by SCIM loses access on the other replica immediately', async () => {
      const w = await world([{ role: 'member' }])
      const [member] = w.people
      await database.db.insert(schema.entitlement).values({ id: randomUUID(), orgId: w.orgId, plan: 'enterprise', seats: 50, updatedAt: 1 }).onConflictDoNothing()
      kc.sso.set(w.orgId, { protocol: 'oidc', name: 'W', enabled: true, sourceUrl: 'https://login.w.example', clientId: 'z', domains: ['w.example'] })
      expect(await status(b, member!, w.orgId, 'member')).toBe(200) // B remembers the membership
      await database.db.insert(schema.scimToken).values({ orgId: w.orgId, name: 'k', hash: hashToken(`k${w.orgId}`), hint: 'k', createdAt: 1 })
      const res = await a.inject({ method: 'DELETE', url: `/v1/scim/v2/Users/${member}`, headers: { authorization: `Bearer k${w.orgId}` } })
      expect(res.statusCode).toBe(204)
      // No waiting for the cache time (the test app has it on): the bus told B.
      expect(await until(async () => (await status(b, member!, w.orgId, 'member')) === 403, 1_500)).toBe(true)
    })

    it('a member the check finds gone from Keycloak, and an account it finds switched off, lose access on the other replica immediately', async () => {
      const w = await world([{ role: 'member' }, { role: 'member' }])
      const [leaver, disabled] = w.people
      expect(await status(b, leaver!, w.orgId, 'member')).toBe(200)
      expect(await status(b, disabled!, w.orgId, 'member')).toBe(200)
      keycloakSays([{ userId: w.owner, role: 'owner' }, { userId: w.admin, role: 'admin' }, { userId: disabled!, role: 'member', enabled: false }])
      // The webhook goes to replica A; the check runs on A's worker; B must notice through the bus.
      const body = JSON.stringify({ type: 'admin.membership', orgId: w.orgId })
      const stamp = String(Date.now())
      const hook = await a.inject({ method: 'POST', url: '/v1/internal/keycloak-events', headers: { 'content-type': 'application/json', 'x-zeima-signature': sign(secret, body, stamp), 'x-zeima-timestamp': stamp }, payload: body })
      expect(hook.statusCode).toBe(202)
      expect(await until(async () => (await status(b, leaver!, w.orgId, 'member')) === 403, 3_000)).toBe(true)
      expect(await until(async () => (await status(b, disabled!, w.orgId, 'member')) === 401, 3_000)).toBe(true)
      expect(await until(() => kc.calls.includes(`logoutUser ${disabled}`), 3_000)).toBe(true) // B may answer 401 a moment before the sign-out call
    })
  })
})
