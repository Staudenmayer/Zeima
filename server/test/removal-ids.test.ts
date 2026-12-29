// Stopping a removed person's work, rejoining, the ids of organization rows, and writers racing a deletion.
// Real PostgreSQL.

import { randomUUID } from 'node:crypto'
import { and, eq, sql } from 'drizzle-orm'
import { afterAll, beforeAll, describe, expect, it } from 'vitest'
import type { App } from '../src/app.ts'
import { connect, type Db, schema } from '../src/db/index.ts'
import { lockPushOrder } from '../src/db/locks.ts'
import { privateKeyFromPkcs8, signEntitlement } from '../src/licensing/entitlement.ts'
import { reconcileOrganization } from '../src/modules/orgs/reconcile.ts'
import { hashToken } from '../src/modules/orgs/scim.ts'
import { acceptInvitations, ensureOrgWorkspace } from '../src/modules/orgs/service.ts'
import { orgRowId } from '../src/sync/ids.ts'
import vectors from '../../packages/shared-fixtures/sync/ids.json' with { type: 'json' }
import dev from '../../packages/shared-fixtures/entitlement/dev-key.json' with { type: 'json' }
import { FakeKeycloak } from './fake-keycloak.ts'
import { syncMirror, testApp, token } from './helpers.ts'
import { createTestDatabase, reachable } from './pg.ts'

const hlc = (wall: number, counter = 0) => `${String(wall).padStart(15, '0')}-${String(counter).padStart(6, '0')}-a`
function gate() {
  let open!: () => void
  const opened = new Promise<void>((resolve) => (open = resolve))
  return { opened, open }
}
const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms))

describe('ids of organization rows', () => {
  it('match the shared vectors', () => {
    for (const v of vectors.vectors) expect(orgRowId(v.table, v.workspaceId, v.fields), JSON.stringify(v)).toBe(v.id)
  })
})

describe.skipIf(!(await reachable()))('organizations: removal, rejoin, row ids, deletion races', () => {
  let database: Awaited<ReturnType<typeof createTestDatabase>>
  let pool: ReturnType<typeof connect>
  let db: Db
  const apps: App[] = []

  beforeAll(async () => {
    database = await createTestDatabase()
    pool = connect(database.url, { onnotice: () => {}, max: 12 })
    db = pool.db
  })
  afterAll(async () => {
    for (const app of apps) await app.close()
    await pool?.client.end()
    await database?.drop()
  })

  async function setUp() {
    const kc = new FakeKeycloak()
    const app = await testApp({ db, keycloakAdmin: kc }, { rateLimitPerMinute: 100_000 })
    apps.push(app)
    const org = randomUUID(), owner = randomUUID(), admin = randomUUID(), member = randomUUID(), other = randomUUID()
    await db.insert(schema.organization).values({ id: org, name: 'Acme', createdAt: 1 })
    const roles: Record<string, string> = { [owner]: 'owner', [admin]: 'admin', [member]: 'member', [other]: 'member' }
    const headers = async (sub: string) => {
      const groups = [`/orgs/${org}/roles/${roles[sub]}`]
      return { authorization: `Bearer ${await token({ sub, email: `${sub}@example.test`, groups, realm_access: { roles: ['user', 'platform-admin'] } })}` }
    }
    for (const sub of Object.keys(roles)) await syncMirror(db, sub, [`/orgs/${org}/roles/${roles[sub]}`])
    const ws = await ensureOrgWorkspace(db, org, 'Acme')
    const listed = (id: string) => ({ id, email: `${id}@example.test`, name: 'x', enabled: true })
    kc.members = Object.keys(roles).map(listed)
    kc.roles = { owner: [owner], admin: [admin], manager: [], member: [member, other] }
    const call = async (sub: string, method: 'DELETE' | 'POST' | 'GET' | 'PUT' | 'PATCH', url: string, payload?: object) =>
      app.inject({ method, url, headers: await headers(sub), ...(payload && { payload }) })
    const upsert = (table: string, rowId: string, fields: Record<string, unknown>, stamp = hlc(Date.now())) => ({ table, rowId, op: 'upsert', hlc: stamp, fields })
    const push = async (sub: string, changes: unknown[]) => {
      const res = await call(sub, 'POST', '/v1/sync/push', { workspaceId: ws, deviceId: randomUUID(), changes })
      expect(res.statusCode, res.body).toBe(200)
      return res.json().results as { status: string; reason?: string }[]
    }
    const row = async (rowId: string) => (await db.select().from(schema.syncRow).where(and(eq(schema.syncRow.workspaceId, ws), eq(schema.syncRow.rowId, rowId))))[0]!
    const endOf = async (rowId: string) => (((await row(rowId)).fields as Record<string, { v: { endAt: number | null } }>).span!.v.endAt)
    /** A running entry and an open pause of a person, pushed by them. */
    const running = async (sub: string, startAt = Date.now() - 3_600_000, stamp = hlc(Date.now())) => {
      const entry = randomUUID(), pause = randomUUID()
      expect(
        await push(sub, [
          upsert('time_entry', entry, { userId: sub, span: { startAt, endAt: null, tz: 'UTC' }, locked: false }, stamp),
          upsert('pause', pause, { userId: sub, span: { startAt, endAt: null } }, stamp),
        ]),
      ).toEqual([{ status: 'applied' }, { status: 'applied' }])
      return { entry, pause, startAt }
    }
    return { kc, app, org, ws, owner, admin, member, other, call, push, upsert, row, endOf, running, listed, headers }
  }
  type O = Awaited<ReturnType<typeof setUp>>

  const scimKey = async (o: O, domain: boolean) => {
    const key = `zscim_${randomUUID()}`
    await db.insert(schema.scimToken).values({ orgId: o.org, name: 'idp', hash: hashToken(key), hint: 'zscim_', createdAt: 1 })
    if (domain) o.kc.sso.set(o.org, { protocol: 'oidc', name: 'x', enabled: true, sourceUrl: 'https://x.example', clientId: 'z', domains: ['example.test'] })
    return { authorization: `Bearer ${key}` }
  }

  const removals: [string, (o: O) => Promise<unknown>][] = [
    ['an administrator removes them', async (o) => expect((await o.call(o.owner, 'DELETE', `/v1/orgs/${o.org}/members/${o.member}`)).statusCode).toBe(204)],
    ['they leave', async (o) => expect((await o.call(o.member, 'DELETE', `/v1/orgs/${o.org}/members/${o.member}`)).statusCode).toBe(204)],
    ['SCIM removes them', async (o) => expect((await o.app.inject({ method: 'DELETE', url: `/v1/scim/v2/Users/${o.member}`, headers: await scimKey(o, true) })).statusCode).toBe(204)],
    [
      'a check against Keycloak finds them gone (account deleted)',
      async (o) => {
        o.kc.members = o.kc.members.filter((m) => m.id !== o.member)
        await reconcileOrganization(db, o.kc, o.org)
      },
    ],
  ]

  describe.each(removals)('when %s', (_name, remove) => {
    it('their running entry and open pause end then, and managers pull that', async () => {
      const o = await setUp()
      const mine = await o.running(o.member, Date.now() - 3_600_000, hlc(Date.now() + 90_000))
      const theirs = await o.running(o.other)
      const before = (await o.call(o.owner, 'GET', '/v1/sync/pull')).json()
      const at = Date.now()
      await remove(o)
      for (const id of [mine.entry, mine.pause]) {
        expect(await o.endOf(id)).toBeGreaterThanOrEqual(at)
        expect(await o.endOf(id)).toBeLessThanOrEqual(Date.now())
        // Beats what a device whose clock is ahead had written.
        expect((await o.row(id)).fields).toMatchObject({ span: { h: expect.stringMatching(/-server$/) } })
        expect(((await o.row(id)).fields as Record<string, { h: string }>).span!.h > hlc(at + 80_000)).toBe(true)
      }
      expect(((await o.row(mine.entry)).fields as Record<string, { v: unknown }>).span!.v).toMatchObject({ startAt: mine.startAt, tz: 'UTC' })
      expect(await o.endOf(theirs.entry)).toBeNull()
      expect(await o.endOf(theirs.pause)).toBeNull()
      const after = (await o.call(o.owner, 'GET', `/v1/sync/pull?cursor=${before.cursor}`)).json()
      expect((after.rows as { rowId: string }[]).map((r) => r.rowId).sort()).toEqual([mine.entry, mine.pause].sort())
      expect(await db.execute(sql`select 1 from sync_row where seq = 0`)).toHaveLength(0)
    })
  })

  it('ends work that starts in the future at its start', async () => {
    const o = await setUp()
    const mine = await o.running(o.member, Date.now() + 3_600_000)
    await removals[0]![1](o)
    expect(await o.endOf(mine.entry)).toBe(mine.startAt)
    expect(await o.endOf(mine.pause)).toBe(mine.startAt)
  })

  it('after a rejoin, a change made before it is refused and reopens nothing; a first join is not restricted', async () => {
    const o = await setUp()
    const old = hlc(Date.now() - 3_600_000)
    // A first-time member may send changes made long before they joined.
    expect(await o.push(o.other, [o.upsert('pause', randomUUID(), { userId: o.other, span: { startAt: 1, endAt: 2 } }, old)])).toEqual([{ status: 'applied' }])
    const mine = await o.running(o.member, Date.now() - 3_600_000, old)
    await removals[0]![1](o)
    const ended = await o.endOf(mine.entry)
    await db.insert(schema.kcOrgMember).values({ orgId: o.org, userId: o.member, role: 'member' })
    const joined = async () => (await db.select().from(schema.kcOrgMember).where(and(eq(schema.kcOrgMember.orgId, o.org), eq(schema.kcOrgMember.userId, o.member))))[0]!.joinedAt
    const at = await joined()
    expect(at).toBeGreaterThan(Date.now() - 60_000)
    const held = o.upsert('time_entry', mine.entry, { span: { startAt: mine.startAt, endAt: null, tz: 'UTC' } }, hlc(Date.now() - 600_000))
    expect(await o.push(o.member, [held])).toEqual([{ status: 'rejected', reason: 'before_join' }])
    expect(await o.endOf(mine.entry)).toBe(ended)
    // Within the tolerance for clocks that are a little off, and anything newer.
    expect(await o.push(o.member, [o.upsert('pause', randomUUID(), { userId: o.member, span: { startAt: 1, endAt: 2 } }, hlc(at! - 60_000))])).toEqual([{ status: 'applied' }])
    // A check against Keycloak writes the member again and keeps the time.
    await reconcileOrganization(db, o.kc, o.org)
    expect(await joined()).toBe(at)
  })

  it('leaves running work alone when someone is turned away or deactivated', async () => {
    const o = await setUp()
    const mine = await o.running(o.member)
    expect((await o.call(o.owner, 'PATCH', `/v1/orgs/${o.org}/members/${o.member}`, { active: false })).statusCode).toBe(200)
    const newcomer = randomUUID()
    o.kc.members = [...o.kc.members.map((m) => (m.id === o.member ? { ...m, enabled: false } : m)), o.listed(newcomer)]
    const result = await reconcileOrganization(db, o.kc, o.org, { seatLimit: async () => 4 })
    expect(result.rejectedMembers).toBe(1)
    expect(await o.endOf(mine.entry)).toBeNull()
    expect(await o.endOf(mine.pause)).toBeNull()
  })

  it('removes nobody when Keycloak lists no member at all', async () => {
    const o = await setUp()
    const mine = await o.running(o.member)
    o.kc.members = []
    const department = randomUUID()
    o.kc.departments = [{ id: department, path: `/orgs/${o.org}/groups/dev`, memberIds: [] }]
    o.kc.roles = { owner: [o.owner], admin: [o.admin], manager: [o.other], member: [o.member] }
    const logged: string[] = []
    const result = await reconcileOrganization(db, o.kc, o.org, { log: (m) => logged.push(m) })
    expect(result).toMatchObject({ removedMembers: 0, members: 4 })
    expect(await db.select().from(schema.kcOrgMember).where(eq(schema.kcOrgMember.orgId, o.org))).toHaveLength(4)
    expect(await o.endOf(mine.entry)).toBeNull()
    expect(logged.join()).toContain('listed no member')
    // Departments and the roles Keycloak names are still taken over.
    expect(await db.select().from(schema.kcGroup).where(eq(schema.kcGroup.id, department))).toHaveLength(1)
    const [changed] = await db.select().from(schema.kcOrgMember).where(and(eq(schema.kcOrgMember.orgId, o.org), eq(schema.kcOrgMember.userId, o.other)))
    expect(changed!.role).toBe('manager')
  })

  it('a SCIM removal that cannot take the push lock is finished by the next check, work stopped', { timeout: 40_000 }, async () => {
    const o = await setUp()
    const mine = await o.running(o.member)
    const headers = await scimKey(o, true)
    const held = gate(), release = gate()
    const holder = db.transaction(async (tx) => {
      await lockPushOrder(tx)
      held.open()
      await release.opened
    })
    await held.opened
    // The test's Keycloak forgets them, as the real one would.
    o.kc.removeMember = async (_org, id) => {
      o.kc.members = o.kc.members.filter((m) => m.id !== id)
    }
    const res = await o.app.inject({ method: 'DELETE', url: `/v1/scim/v2/Users/${o.member}`, headers })
    release.open()
    await holder
    expect(res.statusCode).toBeGreaterThanOrEqual(500)
    expect(await o.endOf(mine.entry)).toBeNull()
    await reconcileOrganization(db, o.kc, o.org)
    expect(await o.endOf(mine.entry)).not.toBeNull()
    expect(await o.endOf(mine.pause)).not.toBeNull()
  })

  describe('rows every device names itself', () => {
    it('are each person\'s own: two managers set two people\'s settings and schedules, once each', async () => {
      const o = await setUp()
      for (const [manager, person, days] of [[o.owner, o.member, 20], [o.admin, o.other, 30]] as const) {
        const settings = orgRowId('work_settings', o.ws, { userId: person })!
        expect(await o.push(manager, [o.upsert('work_settings', settings, { userId: person, vacationDaysPerYear: days })])).toEqual([{ status: 'applied' }])
        expect((await o.row(settings)).fields).toMatchObject({ userId: { v: person }, vacationDaysPerYear: { v: days } })
      }
      // A second device with the same start date writes the same row.
      const schedule = orgRowId('work_schedule', o.ws, { userId: o.member, validFrom: '2026-01-01' })!
      for (const manager of [o.owner, o.admin]) {
        expect(await o.push(manager, [o.upsert('work_schedule', schedule, { userId: o.member, validFrom: '2026-01-01', model: 'fixed', days: [] })])).toEqual([{ status: 'applied' }])
      }
      // The date is part of the id: it cannot change in place.
      expect(await o.push(o.owner, [o.upsert('work_schedule', schedule, { validFrom: '2026-02-01' })])).toEqual([{ status: 'rejected', reason: 'forbidden_field' }])
    })

    it('are refused under any other id, the old fixed ones included', async () => {
      const o = await setUp()
      const forbidden = [{ status: 'rejected', reason: 'forbidden_field' }]
      // `work_settings` as one id for everyone (what older apps send).
      expect(await o.push(o.owner, [o.upsert('work_settings', 'b229a678-d8a0-5fa3-957c-15e5d5b6d1d0', { userId: o.member })])).toEqual(forbidden)
      expect(await o.push(o.owner, [o.upsert('work_schedule', randomUUID(), { userId: o.member, validFrom: '2026-01-01' })])).toEqual(forbidden)
      expect(await o.push(o.owner, [o.upsert('jurisdiction_selection', randomUUID(), { profileId: 'AT' })])).toEqual(forbidden)
      expect(await o.push(o.owner, [o.upsert('jurisdiction_selection', orgRowId('jurisdiction_selection', o.ws, {})!, { profileId: 'AT' })])).toEqual([{ status: 'applied' }])
      expect(await o.push(o.owner, [o.upsert('absence_type', randomUUID(), { key: 'vacation', name: 'V' })])).toEqual(forbidden)
      expect(await o.push(o.owner, [o.upsert('absence_type', randomUUID(), { name: 'Own' })])).toEqual([{ status: 'applied' }])
    })
  })

  describe('a writer racing the deletion of the organization', () => {
    /** Deletes inside a transaction, starts `write` while that is not yet committed, then commits. */
    async function racing<T>(remove: (tx: Db) => Promise<unknown>, write: () => Promise<T>): Promise<T> {
      const done = gate(), release = gate()
      const holder = db.transaction(async (tx) => {
        await remove(tx as unknown as Db)
        done.open()
        await release.opened
      })
      await done.opened
      const writing = write()
      await sleep(300)
      release.open()
      await holder
      return writing
    }
    const dropOrg = (o: O) => async (tx: Db) => {
      await tx.execute(sql`delete from sync_row where workspace_id in (select id from workspace where org_id = ${o.org})`)
      await tx.execute(sql`delete from workspace where org_id = ${o.org}`)
      await tx.delete(schema.organization).where(eq(schema.organization.id, o.org))
    }

    it.each([
      ['a new job description', (o: O) => o.call(o.owner, 'POST', `/v1/orgs/${o.org}/jobs`, { name: 'Dev' })],
      ['the addon rules', (o: O) => o.call(o.owner, 'PUT', `/v1/orgs/${o.org}/addons`, { mode: 'open', requireSigned: false, allowed: [] })],
      ['a provisioning key', (o: O) => o.call(o.owner, 'POST', `/v1/orgs/${o.org}/scim/tokens`, { name: 'idp' })],
    ])('answers 404 to %s', async (_name, request) => {
      const o = await setUp()
      const res = await racing(dropOrg(o), () => request(o))
      expect(res.statusCode, res.body).toBe(404)
    })

    it('answers 400 to a license being installed', async () => {
      const o = await setUp()
      const now = Math.floor(Date.now() / 1000)
      const license = signEntitlement({ v: 1, sub: o.owner, orgId: o.org, plan: 'team', features: ['sync'], iat: now, exp: now + 86_400, graceDays: 1 }, privateKeyFromPkcs8(dev.privateKeyPkcs8))
      const res = await racing(dropOrg(o), () => o.call(o.owner, 'PUT', '/v1/license', { token: license }))
      expect(res.statusCode, res.body).toBe(400)
    })

    it('writes no presence', async () => {
      const o = await setUp()
      await expect(racing(dropOrg(o), () => o.app.presence.report(o.org, o.owner, 'online', null, Date.now()))).resolves.toBe(false)
    })
  })

  describe('a job description deleted while something comes to refer to it', () => {
    async function withJob(o: O) {
      const job = randomUUID()
      await db.insert(schema.orgJob).values({ id: job, orgId: o.org, name: 'Dev', description: '' })
      /** Runs `request` while the deletion of the job is not yet committed. */
      const racing = async <T>(request: () => Promise<T>) => {
        const done = gate(), release = gate()
        const holder = db.transaction(async (tx) => {
          await tx.delete(schema.orgJob).where(eq(schema.orgJob.id, job))
          done.open()
          await release.opened
        })
        await done.opened
        const writing = request()
        await sleep(300)
        release.open()
        await holder
        return writing
      }
      return { job, racing }
    }

    it('answers 404 to giving it to a member, inviting with it and editing an invitation to it', async () => {
      const o = await setUp()
      const [invitation] = await db.insert(schema.orgInvitation).values({ orgId: o.org, email: 'i@example.test', role: 'member', createdAt: Date.now() }).returning()
      const requests = [
        (job: string) => o.call(o.owner, 'PUT', `/v1/orgs/${o.org}/members/${o.member}/job`, { jobId: job }),
        (job: string) => o.call(o.owner, 'POST', `/v1/orgs/${o.org}/invitations`, { email: 'n@example.test', jobId: job }),
        (job: string) => o.call(o.owner, 'PATCH', `/v1/orgs/${o.org}/invitations/${invitation!.id}`, { jobId: job }),
      ]
      for (const request of requests) {
        await db.delete(schema.orgJob).where(eq(schema.orgJob.orgId, o.org))
        const { job, racing } = await withJob(o)
        const res = await racing(() => request(job))
        expect(res.statusCode, res.body).toBe(404)
      }
    })

    it('lets an invitation be accepted, without the job', async () => {
      const o = await setUp()
      const { job, racing } = await withJob(o)
      const joiner = randomUUID()
      await db.insert(schema.kcUser).values({ id: joiner, email: `${joiner}@example.test` })
      await db.insert(schema.orgInvitation).values({ orgId: o.org, email: `${joiner}@example.test`, role: 'member', jobId: job, createdAt: Date.now() })
      await racing(() => acceptInvitations(db, o.kc, { id: joiner, email: `${joiner}@example.test`, emailVerified: true }))
      const [member] = await db.select().from(schema.kcOrgMember).where(eq(schema.kcOrgMember.userId, joiner))
      expect(member).toMatchObject({ orgId: o.org, jobId: null, joinedAt: null })
    })
  })
})
