// The five built-in absence types of organization workspaces (src/sync/absence-types.ts).

import { randomUUID } from 'node:crypto'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { and, asc, eq } from 'drizzle-orm'
import { afterAll, beforeAll, describe, expect, it } from 'vitest'
import { connect, type Db, migrateDb, schema } from '../src/db/index.ts'
import { createOrganization, ensureOrgWorkspace } from '../src/modules/orgs/service.ts'
import { BUILTIN_ABSENCE_TYPES, seedAbsenceTypes } from '../src/sync/absence-types.ts'
import { orgRowId } from '../src/sync/ids.ts'
import { FakeKeycloak } from './fake-keycloak.ts'
import { replica, syncMirror, token } from './helpers.ts'
import { createTestDatabase, reachable } from './pg.ts'

const KEYS = ['vacation', 'sick', 'comp_time', 'training', 'other']
const DEVICE = randomUUID()
const hlc = (wall: number) => `${String(wall).padStart(15, '0')}-000000-a`
type Row = { workspaceId: string; table: string; rowId: string; fields: Record<string, { v: unknown; h: string }>; deleted: string | null }

it('matches the built-in types of the app and its translations', () => {
  const read = (path: string) => readFileSync(fileURLToPath(new URL(`../../${path}`, import.meta.url)), 'utf8')
  const list = /const BUILTIN_ABSENCE_TYPES[^=]*= &\[([\s\S]*?)\n\];/.exec(read('crates/zeima-core/src/repo/work.rs'))![1]!
  const app = [...list.matchAll(/\("(\w+)", "([^"]+)", "(#\w+)", (true|false), (true|false)\)/g)].map((m) => [m[1], m[2], m[3], m[4] === 'true', m[5] === 'true'])
  expect(BUILTIN_ABSENCE_TYPES.map((t) => [t.key, t.name, t.color, t.reducesTarget, t.affectsVacation])).toEqual(app)
  for (const [file, field] of [['en', 'name'], ['de', 'de']] as const) {
    const texts = read(`src/i18n/${file}.ts`)
    for (const t of BUILTIN_ABSENCE_TYPES) expect(texts).toContain(`${t.key}: '${t[field]}'`)
  }
})

describe.skipIf(!(await reachable()))('built-in absence types of organizations', () => {
  let database: Awaited<ReturnType<typeof createTestDatabase>>
  let db: Db
  let app: Awaited<ReturnType<typeof replica>>

  beforeAll(async () => {
    database = await createTestDatabase()
    db = database.db
    app = await replica(database)
  })
  afterAll(async () => {
    await app?.close()
    await database?.drop()
  })

  const organization = async () => {
    const id = randomUUID()
    await db.insert(schema.organization).values({ id, name: 'Acme', createdAt: 1 })
    return id
  }
  /** A workspace as the release before left it: no types, no mark. */
  const oldOrganization = async () => {
    const org = await organization()
    const ws = randomUUID()
    await db.insert(schema.workspace).values({ id: ws, kind: 'org', orgId: org, name: 'Acme', createdAt: 1, updatedAt: 1, hlc: hlc(1), originDevice: org })
    return { org, ws }
  }
  const typesOf = (ws: string) =>
    db.select().from(schema.syncRow).where(and(eq(schema.syncRow.workspaceId, ws), eq(schema.syncRow.tableName, 'absence_type'))).orderBy(asc(schema.syncRow.seq))
  const value = (row: { fields: unknown }, field: string) => (row.fields as Row['fields'])[field]?.v
  const keysOf = async (ws: string) => (await typesOf(ws)).map((r) => value(r, 'key'))
  const put = (ws: string, rowId: string, values: Record<string, unknown>, deleted: string | null = null) =>
    db.insert(schema.syncRow).values({ workspaceId: ws, tableName: 'absence_type', rowId, fields: Object.fromEntries(Object.entries(values).map(([k, v]) => [k, { v, h: hlc(1) }])), deleted })

  const signIn = async (org: string, role = 'owner') => {
    const user = randomUUID()
    const groups = [`/orgs/${org}/roles/${role}`]
    await syncMirror(db, user, groups)
    return { authorization: `Bearer ${await token({ sub: user, email: `${user}@example.test`, groups })}` }
  }

  /** What a device does: pull on from `at`, starting over when told to. */
  async function sync(headers: Record<string, string>, at = { cursor: 0, epoch: '' }) {
    let { cursor, epoch } = at
    const rows: Row[] = []
    for (let i = 0; i < 20; i++) {
      const res = await app.inject({ url: `/v1/sync/pull?cursor=${cursor}&epoch=${epoch}`, headers })
      expect(res.statusCode, res.body).toBe(200)
      const page = res.json()
      if (page.resync) rows.length = 0
      rows.push(...page.rows)
      cursor = page.cursor
      epoch = page.epoch
      if (!page.more) return { cursor, epoch, rows }
    }
    throw new Error('the pull did not end')
  }

  it('gives a new organization the five types, in order, with canonical ids', async () => {
    const kc = new FakeKeycloak()
    const creator = randomUUID()
    await db.insert(schema.kcUser).values({ id: creator })
    const { id } = await createOrganization(db, kc, { id: creator, email: null }, 'Fresh')
    const [ws] = await db.select().from(schema.workspace).where(eq(schema.workspace.orgId, id))
    const rows = await typesOf(ws!.id)
    expect(rows.map((r) => value(r, 'key'))).toEqual(KEYS)
    for (const r of rows) {
      expect(r.rowId).toBe(orgRowId('absence_type', ws!.id, { key: value(r, 'key') }))
      expect(r.seq).toBeGreaterThan(0)
      expect((r.fields as Row['fields']).name!.h).toMatch(/^\d{15}-000000-server$/)
    }
    expect(Object.fromEntries(Object.keys(rows[0]!.fields as object).map((f) => [f, value(rows[0]!, f)]))).toEqual({
      id: rows[0]!.rowId, key: 'vacation', name: 'Vacation', color: '#22c55e', reducesTarget: true, affectsVacation: true,
    })
    const [usage] = await db.select().from(schema.syncUsage).where(eq(schema.syncUsage.workspaceId, ws!.id))
    expect(usage!.rows).toBe(5)
  })

  it('adds them to existing organizations when the database is brought up to date, once', async () => {
    const a = await oldOrganization()
    const b = await oldOrganization()
    await migrateDb(db)
    expect(await keysOf(a.ws)).toEqual(KEYS)
    expect(await keysOf(b.ws)).toEqual(KEYS)
    const before = await typesOf(a.ws)
    await migrateDb(db)
    await ensureOrgWorkspace(db, a.org, 'Acme')
    await seedAbsenceTypes(db, a.ws)
    expect(await typesOf(a.ws)).toEqual(before)
  })

  it('adds them when someone asks for the workspaces of an organization that still lacks them', async () => {
    const { org, ws } = await oldOrganization()
    const res = await app.inject({ url: '/v1/workspaces', headers: await signIn(org, 'member') })
    expect(res.statusCode, res.body).toBe(200)
    expect(await keysOf(ws)).toEqual(KEYS)
  })

  it('leaves out a type the organization already has under that name, in either language', async () => {
    const { ws } = await oldOrganization()
    await put(ws, randomUUID(), { key: null, name: ' vACATION ' })
    await put(ws, randomUUID(), { key: null, name: 'krankenstand' })
    // A deleted one of the organization's own does not stand in the way.
    await put(ws, randomUUID(), { key: null, name: 'Training' }, hlc(2))
    await migrateDb(db)
    expect((await keysOf(ws)).filter(Boolean)).toEqual(['comp_time', 'training', 'other'])
    expect(await typesOf(ws)).toHaveLength(6)
  })

  it('does not bring back a deleted built-in, also one that left only a tombstone, nor doubles a changed one', async () => {
    const { ws } = await oldOrganization()
    const idOf = (key: string) => orgRowId('absence_type', ws, { key })!
    await put(ws, idOf('vacation'), { key: 'vacation', name: 'Vacation' }, hlc(2))
    await put(ws, idOf('sick'), {}, hlc(2))
    await put(ws, idOf('other'), { key: 'other', name: 'Misc' })
    await migrateDb(db)
    const rows = await typesOf(ws)
    expect(rows).toHaveLength(5)
    expect(rows.find((r) => r.rowId === idOf('vacation'))!.deleted).toBe(hlc(2))
    expect(rows.find((r) => r.rowId === idOf('sick'))!.fields).toEqual({})
    expect(value(rows.find((r) => r.rowId === idOf('other'))!, 'name')).toBe('Misc')
    expect((await keysOf(ws)).slice(-2)).toEqual(['comp_time', 'training'])
  })

  it('makes each type once when two API copies do it at the same time', async () => {
    const other = connect(database.url, { onnotice: () => {}, max: 4 })
    try {
      for (let i = 0; i < 5; i++) {
        const existing = await oldOrganization()
        const fresh = await organization()
        const [, , , a, b] = await Promise.all([
          seedAbsenceTypes(db, existing.ws),
          seedAbsenceTypes(other.db, existing.ws),
          ensureOrgWorkspace(other.db, existing.org, 'Acme'),
          ensureOrgWorkspace(db, fresh, 'Acme'),
          ensureOrgWorkspace(other.db, fresh, 'Acme'),
        ])
        expect(a).toBe(b)
        for (const ws of [existing.ws, a]) expect(await keysOf(ws)).toEqual(KEYS)
      }
    } finally {
      await other.client.end({ timeout: 5 })
    }
  })

  it('hands them to a device that had synced past that point, and takes an admin edit of one', async () => {
    const { org, ws } = await oldOrganization()
    const headers = await signIn(org)
    const push = async (table: string, rowId: string, fields: Record<string, unknown>) => {
      const res = await app.inject({ method: 'POST', url: '/v1/sync/push', headers, payload: { workspaceId: ws, deviceId: DEVICE, changes: [{ table, rowId, op: 'upsert', hlc: hlc(Date.now()), fields }] } })
      expect(res.json().results, res.body).toEqual([{ status: 'applied' }])
    }
    await push('project', randomUUID(), { name: 'Before' })
    const synced = await sync(headers)
    expect(synced.rows.map((r) => r.table)).toEqual(['project'])

    await migrateDb(db)
    const next = await sync(headers, synced)
    expect(next.rows.map((r) => [r.workspaceId, r.table, r.fields.key!.v])).toEqual(KEYS.map((key) => [ws, 'absence_type', key]))
    // For the check against the app's own code (absence-types pull, applied by zeima-core).
    if (process.env.DUMP_PULL) (await import('node:fs')).writeFileSync(process.env.DUMP_PULL, JSON.stringify({ orgId: org, workspaceId: ws, rows: next.rows }))
    await push('absence_type', next.rows[0]!.rowId, { name: 'Holidays' })
  })
})
