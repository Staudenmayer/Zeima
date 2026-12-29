// What a device may see changes without the rows changing: a pull says so (the epoch), and the device pulls again.
// Real PostgreSQL; the API with its caches on, and changes made behind its back (another replica, a job).

import { randomUUID } from 'node:crypto'
import { and, eq, sql } from 'drizzle-orm'
import { afterAll, beforeAll, describe, expect, it } from 'vitest'
import type { App } from '../src/app.ts'
import { connect, type Db, schema, withUser } from '../src/db/index.ts'
import { reconcileOrganization } from '../src/modules/orgs/reconcile.ts'
import { ensureOrgWorkspace } from '../src/modules/orgs/service.ts'
import { FakeKeycloak } from './fake-keycloak.ts'
import { replica, syncMirror, token } from './helpers.ts'
import { createTestDatabase, reachable } from './pg.ts'

const id = (n: number) => `00000000-0000-4000-8000-${String(n).padStart(12, '0')}`
const hlc = (wall: number) => `${String(wall).padStart(15, '0')}-000000-a`
const DEVICE = id(900)

type Row = { workspaceId: string; table: string; rowId: string; fields: Record<string, { v: unknown; h: string }> }
type Page = { rows: Row[]; cursor: number; more: boolean; epoch: string; resync?: boolean }

describe.skipIf(!(await reachable()))('pulling after visibility changed', () => {
  let database: Awaited<ReturnType<typeof createTestDatabase>>
  let pool: ReturnType<typeof connect>
  let db: Db
  let app: App
  const kc = new FakeKeycloak()
  let wall = 1

  beforeAll(async () => {
    database = await createTestDatabase()
    pool = connect(database.url, { onnotice: () => {}, max: 12 })
    db = pool.db
    app = await replica({ db, url: database.url }, { keycloakAdmin: kc })
  })
  afterAll(async () => {
    await app?.close()
    await pool?.client.end()
    await database?.drop()
  })

  /** An organization with an owner; `join` adds people to the mirror, `who` signs them in. */
  async function organization() {
    const org = randomUUID()
    await db.insert(schema.organization).values({ id: org, name: 'Acme', createdAt: 1 })
    const ws = await ensureOrgWorkspace(db, org, 'Acme')
    const group = (name: string) => `/orgs/${org}/groups/${name}`
    const join = async (role = 'member', departments: string[] = []) => {
      const user = randomUUID()
      const groups = [`/orgs/${org}/roles/${role}`, ...departments.map(group)]
      await syncMirror(db, user, groups)
      return who(user, groups)
    }
    const who = async (user: string, groups: string[]) => ({ user, headers: { authorization: `Bearer ${await token({ sub: user, email: `${user}@example.test`, groups })}` } })
    const owner = await join('owner')
    return { org, ws, group, join, who, owner }
  }
  type Person = Awaited<ReturnType<Awaited<ReturnType<typeof organization>>['join']>>

  const push = async (as: Person, workspaceId: string, table: string, rowId: string, fields: Record<string, unknown>) => {
    const res = await app.inject({ method: 'POST', url: '/v1/sync/push', headers: as.headers, payload: { workspaceId, deviceId: DEVICE, changes: [{ table, rowId, op: 'upsert', hlc: hlc(wall++), fields }] } })
    expect(res.json().results, res.body).toEqual([{ status: 'applied' }])
    return rowId
  }
  const pull = async (as: Person, cursor: number, epoch?: string, limit = 500) => {
    const res = await app.inject({ url: `/v1/sync/pull?cursor=${cursor}&limit=${limit}${epoch === undefined ? '' : `&epoch=${epoch}`}`, headers: as.headers })
    expect(res.statusCode, res.body).toBe(200)
    return res.json() as Page
  }
  /** What a device does: pull on from `at`; start over when told to. Returns where it ends up and what it got. */
  async function sync(as: Person, at: { cursor: number; epoch: string } = { cursor: 0, epoch: '' }) {
    let { cursor, epoch } = at
    const rows: Row[] = []
    let resyncs = 0
    for (let i = 0; i < 50; i++) {
      const page = await pull(as, cursor, epoch)
      if (page.resync) {
        expect(page).toMatchObject({ rows: [], cursor: 0, more: true })
        resyncs++
        rows.length = 0
      }
      rows.push(...page.rows)
      cursor = page.cursor
      epoch = page.epoch
      if (!page.more) return { cursor, epoch, resyncs, ids: rows.map((r) => r.rowId), rows }
    }
    throw new Error('the pull did not end')
  }
  const entry = (as: Person, ws: string, extra: Record<string, unknown> = {}) => push(as, ws, 'time_entry', randomUUID(), { userId: as.user, startAt: 1, endAt: 2, ...extra })
  const epochs = async () => (await db.execute(sql`select scope, epoch from sync_epoch order by scope`)) as unknown as { scope: string; epoch: string }[]

  it('sends the epoch, and tells a device without one to start over', async () => {
    const o = await organization()
    const first = await pull(o.owner, 0, '')
    expect(first).toMatchObject({ resync: true, rows: [], cursor: 0, more: true })
    const next = await pull(o.owner, 0, first.epoch)
    expect(next.resync).toBeUndefined()
    expect(next.epoch).toBe(first.epoch)
  })

  it('delivers older rows to someone who joins after their cursor moved on', async () => {
    const o = await organization()
    const shared = await push(o.owner, o.ws, 'project', randomUUID(), { name: 'Old' })
    const user = randomUUID()
    const outside = await o.who(user, [])
    const own = randomUUID()
    expect((await app.inject({ method: 'POST', url: '/v1/workspaces', headers: outside.headers, payload: { id: own, name: 'Mine' } })).statusCode).toBe(200)
    await push(outside, own, 'project', randomUUID(), { name: 'Later' })
    const before = await sync(outside)
    expect(before.ids).not.toContain(shared)

    await syncMirror(db, user, [`/orgs/${o.org}/roles/member`])
    const joined = await o.who(user, [`/orgs/${o.org}/roles/member`])
    const after = await sync(joined, before)
    expect(after.resyncs).toBe(1)
    expect(after.ids).toContain(shared)

    // The same person with a token from before the join: another set of organizations, another epoch.
    const stale = await sync(outside, after)
    expect(stale.resyncs).toBe(1)
    expect(stale.ids).not.toContain(shared)
    expect((await sync(joined, stale)).ids).toContain(shared)
  })

  it('delivers the rows a widened role reaches, although the process remembers the old role', async () => {
    const o = await organization()
    const member = await o.join('member')
    const theirs = await entry(o.owner, o.ws)
    const before = await sync(member)
    expect(before.ids).not.toContain(theirs)
    // Behind the API's back: no message invalidates anything.
    await db.insert(schema.orgRole).values({ id: randomUUID(), orgId: o.org, key: 'member', name: 'Member', permissions: { 'entry.read': 'org' } })
    const after = await sync(member, before)
    expect(after.resyncs).toBe(1)
    expect(after.ids).toContain(theirs)
    await db.update(schema.orgRole).set({ permissions: {} }).where(eq(schema.orgRole.orgId, o.org))
    const narrowed = await sync(member, after)
    expect(narrowed.resyncs).toBe(1)
    expect(narrowed.ids).not.toContain(theirs)
  })

  it('starts over for a change of one\'s own role', async () => {
    const o = await organization()
    const member = await o.join('member')
    const theirs = await entry(o.owner, o.ws)
    const before = await sync(member)
    await db.update(schema.kcOrgMember).set({ role: 'owner' }).where(and(eq(schema.kcOrgMember.orgId, o.org), eq(schema.kcOrgMember.userId, member.user)))
    const after = await sync(member, before)
    expect(after.ids).toContain(theirs)
  })

  it('starts a manager over when someone moves into their department, or the department goes', async () => {
    const o = await organization()
    const manager = await o.join('manager', ['dev'])
    const worker = await o.join('member', ['ops'])
    const theirs = await entry(worker, o.ws)
    const before = await sync(manager)
    expect(before.ids).not.toContain(theirs)
    await syncMirror(db, worker.user, [o.group('dev')])
    const after = await sync(manager, before)
    expect(after.resyncs).toBe(1)
    expect(after.ids).toContain(theirs)
    await db.delete(schema.kcGroup).where(eq(schema.kcGroup.path, o.group('dev')))
    const gone = await sync(manager, after)
    expect(gone.resyncs).toBe(1)
    expect(gone.ids).not.toContain(theirs)
  })

  it('starts over when a department with rules of its own changes who is in it', async () => {
    const o = await organization()
    await push(o.owner, o.ws, 'org_policy', randomUUID(), { groupPath: 'hr', managerVisibility: 'hide_notes' })
    const worker = await o.join('member', ['hr'])
    const note = await entry(worker, o.ws, { note: 'private' })
    const before = await sync(o.owner)
    expect(before.rows.find((r) => r.rowId === note)!.fields.note!.v).toBe('')
    await db.delete(schema.kcGroupMember).where(eq(schema.kcGroupMember.userId, worker.user))
    const after = await sync(o.owner, before)
    expect(after.resyncs).toBe(1)
    expect(after.rows.find((r) => r.rowId === note)!.fields.note!.v).toBe('private')
  })

  it('starts over when a policy changes what managers see', async () => {
    const o = await organization()
    const worker = await o.join('member')
    const note = await entry(worker, o.ws, { note: 'private' })
    const policy = await push(o.owner, o.ws, 'org_policy', randomUUID(), { groupPath: null, managerVisibility: 'hide_notes' })
    const before = await sync(o.owner)
    expect(before.rows.find((r) => r.rowId === note)!.fields.note!.v).toBe('')
    await push(o.owner, o.ws, 'org_policy', policy, { managerVisibility: 'full' })
    const after = await sync(o.owner, before)
    expect(after.resyncs).toBe(1)
    expect(after.rows.find((r) => r.rowId === note)!.fields.note!.v).toBe('private')
  })

  it('delivers a project and its tags to someone added to its members', async () => {
    const o = await organization()
    const member = await o.join('member')
    const project = await push(o.owner, o.ws, 'project', randomUUID(), { name: 'Secret', visibility: 'members', memberIds: [] })
    const tag = await push(o.owner, o.ws, 'tag', randomUUID(), { name: 't', projectId: project })
    const before = await sync(member)
    expect(before.ids).not.toContain(tag)
    await push(o.owner, o.ws, 'project', project, { memberIds: [member.user] })
    const after = await sync(member, before)
    expect(after.resyncs).toBe(1)
    expect(after.ids).toEqual(expect.arrayContaining([project, tag]))
    await push(o.owner, o.ws, 'tag', tag, { projectId: null })
    expect((await sync(member, after)).resyncs).toBe(1)
  })

  it('delivers the answers to a meeting to someone invited later', async () => {
    const o = await organization()
    const guest = await o.join('member')
    const late = await o.join('member')
    const meeting = await push(o.owner, o.ws, 'meeting', randomUUID(), { userId: o.owner.user, title: 'M', startAt: Date.now(), endAt: Date.now() + 1000, tz: 'UTC', attendeeIds: [guest.user] })
    const answer = await push(guest, o.ws, 'meeting_response', randomUUID(), { userId: guest.user, meetingId: meeting, status: 'accepted' })
    const before = await sync(late)
    expect(before.ids).not.toContain(answer)
    await push(o.owner, o.ws, 'meeting', meeting, { attendeeIds: [guest.user, late.user] })
    const after = await sync(late, before)
    expect(after.resyncs).toBe(1)
    expect(after.ids).toEqual(expect.arrayContaining([meeting, answer]))
  })

  it('does not start anyone over for changes that decide nothing about visibility', async () => {
    const o = await organization()
    const member = await o.join('member')
    const project = await push(o.owner, o.ws, 'project', randomUUID(), { name: 'A' })
    const meeting = await push(o.owner, o.ws, 'meeting', randomUUID(), { userId: o.owner.user, title: 'M', startAt: Date.now(), endAt: Date.now() + 1000, tz: 'UTC', attendeeIds: [member.user] })
    const policy = await push(o.owner, o.ws, 'org_policy', randomUUID(), { groupPath: null, managerVisibility: 'full' })
    const before = await sync(member)
    const stored = await epochs()
    await push(o.owner, o.ws, 'project', project, { name: 'B', memberIds: [member.user] })
    await push(o.owner, o.ws, 'meeting', meeting, { title: 'N' })
    await push(o.owner, o.ws, 'org_policy', policy, { requireTags: false })
    await push(o.owner, o.ws, 'project', randomUUID(), { name: 'new', visibility: 'members', memberIds: [] })
    await entry(member, o.ws)
    await db.update(schema.kcOrgMember).set({ jobId: null }).where(eq(schema.kcOrgMember.orgId, o.org))
    expect(await epochs()).toEqual(stored)
    const after = await sync(member, before)
    expect(after.resyncs).toBe(0)
    expect(after.epoch).toBe(before.epoch)
  })

  it('does not start anyone over when a check against Keycloak finds nothing changed', async () => {
    const o = await organization()
    const member = await o.join('member', ['dev'])
    const [group] = await db.select().from(schema.kcGroup).where(eq(schema.kcGroup.path, o.group('dev')))
    kc.members = [o.owner, member].map((p) => ({ id: p.user, email: `${p.user}@example.test`, name: 'n', enabled: true }))
    kc.roles = { owner: [o.owner.user], admin: [], manager: [], member: [member.user] }
    kc.listDepartments = async () => [{ id: group!.id, path: group!.path, memberIds: [member.user] }]
    try {
      await reconcileOrganization(db, kc, o.org)
      const before = await sync(member)
      const stored = await epochs()
      await reconcileOrganization(db, kc, o.org)
      await reconcileOrganization(db, kc, o.org)
      expect(await epochs()).toEqual(stored)
      expect((await sync(member, before)).resyncs).toBe(0)
    } finally {
      kc.listDepartments = async () => []
    }
  })

  it('behaves as before for a device that sends no epoch', async () => {
    const o = await organization()
    const member = await o.join('member')
    await push(o.owner, o.ws, 'project', randomUUID(), { name: 'A' })
    const first = await pull(member, 0)
    expect(first.resync).toBeUndefined()
    expect(first.rows.filter((r) => r.table !== 'absence_type').length).toBe(1)
    await db.update(schema.kcOrgMember).set({ role: 'admin' }).where(and(eq(schema.kcOrgMember.orgId, o.org), eq(schema.kcOrgMember.userId, member.user)))
    const next = await pull(member, first.cursor)
    expect(next).toMatchObject({ rows: [], cursor: first.cursor, more: false })
    expect(next.resync).toBeUndefined()
  })

  it('restarts a paged pass when the epoch changes in the middle, and then ends', async () => {
    const o = await organization()
    const member = await o.join('member')
    const rows = [] as string[]
    for (let i = 0; i < 5; i++) rows.push(await push(o.owner, o.ws, 'project', randomUUID(), { name: `p${i}` }))
    const start = await pull(member, 0, '', 2)
    const page = await pull(member, 0, start.epoch, 2)
    expect(page.more).toBe(true)
    await db.update(schema.kcOrgMember).set({ role: 'manager' }).where(and(eq(schema.kcOrgMember.orgId, o.org), eq(schema.kcOrgMember.userId, member.user)))
    const restarted = await pull(member, page.cursor, page.epoch, 2)
    expect(restarted.resync).toBe(true)
    expect((await sync(member, { cursor: 0, epoch: restarted.epoch })).ids).toEqual(expect.arrayContaining(rows))
  })

  it('keeps a removed member\'s times for those who may read them, shuts the person out, and gives them back on return', async () => {
    const o = await organization()
    await push(o.owner, o.ws, 'org_policy', randomUUID(), { groupPath: 'hr', managerVisibility: 'hide_notes' })
    const worker = await o.join('member', ['hr'])
    const time = await entry(worker, o.ws, { note: 'private' })
    const pause = await push(worker, o.ws, 'pause', randomUUID(), { userId: worker.user, startAt: 1, endAt: 2 })
    const mine = await sync(worker)
    expect(mine.ids).toEqual(expect.arrayContaining([time, pause]))
    expect((await app.inject({ method: 'DELETE', url: `/v1/orgs/${o.org}/members/${worker.user}`, headers: o.owner.headers })).statusCode).toBe(204)

    const gone = await sync(worker, mine)
    expect(gone.resyncs).toBe(1)
    expect(gone.ids).toEqual([])
    const refused = await app.inject({ method: 'POST', url: '/v1/sync/push', headers: worker.headers, payload: { workspaceId: o.ws, deviceId: DEVICE, changes: [{ table: 'time_entry', rowId: time, op: 'delete', hlc: hlc(wall++) }] } })
    expect([403, 404]).toContain(refused.statusCode)

    const seen = await sync(o.owner)
    expect(seen.ids).toEqual(expect.arrayContaining([time, pause]))
    // The rules of the department they were in still keep the note from others.
    expect(seen.rows.find((r) => r.rowId === time)!.fields.note!.v).toBe('')

    await syncMirror(db, worker.user, [`/orgs/${o.org}/roles/member`])
    const back = await sync(worker, gone)
    expect(back.resyncs).toBe(1)
    expect(back.rows.find((r) => r.rowId === time)!.fields.note!.v).toBe('private')
    expect(back.ids).toContain(pause)
  })

  it('shows others the note again when someone returns whose absence hid it', async () => {
    const o = await organization()
    await push(o.owner, o.ws, 'org_policy', randomUUID(), { groupPath: 'hr', managerVisibility: 'hide_notes' })
    const worker = await o.join('member')
    const time = await entry(worker, o.ws, { note: 'private' })
    await db.delete(schema.kcOrgMember).where(and(eq(schema.kcOrgMember.orgId, o.org), eq(schema.kcOrgMember.userId, worker.user)))
    // Nobody knows any more which departments they were in: the strictest rule applies.
    const away = await sync(o.owner)
    expect(away.rows.find((r) => r.rowId === time)!.fields.note!.v).toBe('')
    await syncMirror(db, worker.user, [`/orgs/${o.org}/roles/member`])
    const back = await sync(o.owner, away)
    expect(back.resyncs).toBe(1)
    expect(back.rows.find((r) => r.rowId === time)!.fields.note!.v).toBe('private')
  })

  it('starts over only the people a change of invitees or of project members concerns', async () => {
    const o = await organization()
    const [stays, added, removed, bystander, newOrganizer] = [await o.join(), await o.join(), await o.join(), await o.join(), await o.join()]
    const meeting = await push(o.owner, o.ws, 'meeting', randomUUID(), { userId: o.owner.user, title: 'M', startAt: Date.now(), endAt: Date.now() + 1000, tz: 'UTC', attendeeIds: [stays.user, removed.user] })
    const project = await push(o.owner, o.ws, 'project', randomUUID(), { name: 'S', visibility: 'members', managerId: stays.user, memberIds: [removed.user] })
    const people = [o.owner, stays, added, removed, bystander, newOrganizer]
    const startedOver = async (change: () => Promise<unknown>) => {
      const before = await Promise.all(people.map((p) => sync(p)))
      await change()
      const after = await Promise.all(people.map((p, i) => sync(p, before[i])))
      return people.filter((_, i) => after[i]!.resyncs > 0).map((p) => p.user).sort()
    }
    const these = (...p: Person[]) => p.map((x) => x.user).sort()
    expect(await startedOver(() => push(o.owner, o.ws, 'meeting', meeting, { attendeeIds: [stays.user, added.user] }))).toEqual(these(added, removed))
    expect(await startedOver(() => push(o.owner, o.ws, 'project', project, { memberIds: [added.user] }))).toEqual(these(added, removed))
    expect(await startedOver(() => push(o.owner, o.ws, 'project', project, { managerId: bystander.user }))).toEqual(these(stays, bystander))
    // Another organizer (only something on the server can do that): the old and the new one.
    expect(
      await startedOver(() => db.execute(sql`update sync_row set fields = jsonb_set(fields, '{userId,v}', to_jsonb(${newOrganizer.user}::text)) where row_id = ${meeting}`)),
    ).toEqual(these(o.owner, newOrganizer))
    expect((await epochs()).map((e) => e.scope)).not.toContain(`o:${o.org}`)
  })

  it('hides a tag from those outside when its members-only project arrives after it', async () => {
    const o = await organization()
    const member = await o.join()
    const project = randomUUID()
    const tag = await push(o.owner, o.ws, 'tag', randomUUID(), { name: 't', projectId: project })
    const before = await sync(member)
    expect(before.ids).toContain(tag)
    await push(o.owner, o.ws, 'project', project, { name: 'S', visibility: 'members', memberIds: [] })
    const after = await sync(member, before)
    expect(after.resyncs).toBe(1)
    expect(after.ids).not.toContain(tag)
  })

  it('keeps epochs only for members, whatever a list of invitees or project members names', async () => {
    const o = await organization()
    const [manager, member] = [await o.join(), await o.join()]
    const project = await push(o.owner, o.ws, 'project', randomUUID(), { name: 'S', visibility: 'members', managerId: manager.user, memberIds: [] })
    const before = (await epochs()).length
    const strangers = Array.from({ length: 100 }, () => randomUUID())
    await push(manager, o.ws, 'project', project, { memberIds: [...strangers, 'not an id', member.user] })
    await push(manager, o.ws, 'project', project, { memberIds: [] })
    const after = await epochs()
    expect(after.filter((e) => strangers.some((s) => e.scope === `u:${s}`) || e.scope === 'u:not an id')).toEqual([])
    expect(after.length).toBe(before)
  })

  it('limits how often a project manager switches who sees a project', async () => {
    const o = await organization()
    const manager = await o.join()
    const project = await push(o.owner, o.ws, 'project', randomUUID(), { name: 'S', visibility: 'open', managerId: manager.user, memberIds: [] })
    const flip = async (as: Person, n: number) => {
      const res = await app.inject({ method: 'POST', url: '/v1/sync/push', headers: as.headers, payload: { workspaceId: o.ws, deviceId: DEVICE, changes: [{ table: 'project', rowId: project, op: 'upsert', hlc: hlc(wall++), fields: { visibility: n % 2 ? 'open' : 'members' } }] } })
      return res.json().results[0] as { status: string; reason?: string }
    }
    // Writing what is there already, again and again, switches nothing and costs nothing.
    for (let n = 0; n < 10; n++) expect(await flip(manager, 1)).toEqual({ status: 'applied' })
    for (let n = 0; n < 6; n++) expect(await flip(manager, n)).toEqual({ status: 'applied' })
    expect(await flip(manager, 6)).toEqual({ status: 'rejected', reason: 'rate_limited' })
    // Other changes of theirs go on, and those who manage all projects are not limited.
    await push(manager, o.ws, 'project', project, { name: 'renamed', memberIds: [o.owner.user] })
    expect(await flip(o.owner, 6)).toEqual({ status: 'applied' })
  })

  it('ends the idle transactions of requests, and of nothing else', async () => {
    const o = await organization()
    const setting = (tx: Db) => tx.execute(sql`select current_setting('idle_in_transaction_session_timeout') as v`).then((r) => (r as unknown as { v: string }[])[0]!.v)
    expect(await withUser(db, { userId: o.owner.user, orgIds: [o.org] }, setting)).toBe('1min')
    expect(await setting(db)).toBe('0')
  })

  it('shows a caller only their own epochs', async () => {
    const o = await organization()
    const other = await organization()
    await o.join('member')
    const seen = await withUser(db, { userId: o.owner.user, orgIds: [o.org, other.org] }, (tx) => tx.execute(sql`select scope from sync_epoch_of()`))
    expect((seen as unknown as { scope: string }[]).map((r) => r.scope).sort()).toEqual([`o:${o.org}`, `u:${o.owner.user}`])
    await expect(withUser(db, { userId: o.owner.user, orgIds: [o.org] }, (tx) => tx.execute(sql`select * from sync_epoch`))).rejects.toThrow()
  })

  it('commits changes of the same people in several organizations side by side without a deadlock', async () => {
    const orgs = [await organization(), await organization()]
    const people = Array.from({ length: 6 }, () => randomUUID())
    for (const o of orgs) for (const p of people) await syncMirror(db, p, [`/orgs/${o.org}/roles/member`])
    const flip = (org: string, order: string[], role: string) =>
      db.transaction(async (tx) => {
        for (const p of order) await tx.update(schema.kcOrgMember).set({ role }).where(and(eq(schema.kcOrgMember.orgId, org), eq(schema.kcOrgMember.userId, p)))
      })
    for (let round = 0; round < 10; round++) {
      const role = round % 2 ? 'member' : 'manager'
      await Promise.all([flip(orgs[0]!.org, people, role), flip(orgs[1]!.org, [...people].reverse(), role)])
    }
    expect((await db.execute(sql`select * from sync_epoch_pending`)).length).toBe(0)
  }, 30_000)
})
