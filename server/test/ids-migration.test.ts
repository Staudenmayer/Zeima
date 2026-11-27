// Migration 0022 run by the real migrator on a database filled as the release before it left one.

import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { and, eq, sql } from 'drizzle-orm'
import { migrate } from 'drizzle-orm/postgres-js/migrator'
import { afterAll, beforeAll, describe, expect, it } from 'vitest'
import vectors from '../../packages/shared-fixtures/sync/ids.json' with { type: 'json' }
import { migrateDb, schema } from '../src/db/index.ts'
import { orgRowId } from '../src/sync/ids.ts'
import { createTestDatabase, reachable } from './pg.ts'

const hlc = (wall: number) => `${String(wall).padStart(15, '0')}-000000-a`
const WS = '0192f000-0000-7000-8000-00000000a001', WS2 = '0192f000-0000-7000-8000-00000000a002'
const PERSONAL = '0192f000-0000-7000-8000-00000000a003'
const ORG = '0192f000-0000-7000-8000-00000000b001', ORG2 = '0192f000-0000-7000-8000-00000000b002'
const ADA = '0192f000-0000-7000-8000-00000000c001', BEN = '0192f000-0000-7000-8000-00000000c002'
/** Ids the release before gave: one for everybody's work settings, one per built-in absence type. */
const OLD_SETTINGS = 'b229a678-d8a0-5fa3-957c-15e5d5b6d1d0'
const OLD_VACATION = '30d21bb6-8f8d-55a7-b129-118ca2378b2d', OLD_SICK = '8c7ea59e-8d7b-54c5-8c25-a239c8b1b18c'
const n = (i: number) => `00000000-0000-4000-8000-${String(i).padStart(12, '0')}`

describe.skipIf(!(await reachable()))('migration 0022 on existing data', () => {
  let database: Awaited<ReturnType<typeof createTestDatabase>>
  let old: string
  let before = 0

  const row = (workspaceId: string, tableName: string, rowId: string, values: Record<string, unknown>, at = 1) => ({
    workspaceId,
    tableName,
    rowId,
    fields: Object.fromEntries(Object.entries(values).map(([k, v]) => [k, { v, h: hlc(at) }])),
    deleted: null,
  })

  beforeAll(async () => {
    database = await createTestDatabase({ migrate: false })
    const db = database.db
    // The migrations up to the one before.
    old = mkdtempSync(join(tmpdir(), 'zeima-migrations-'))
    cpSync(fileURLToPath(new URL('../drizzle', import.meta.url)), old, { recursive: true })
    const journal = JSON.parse(readFileSync(join(old, 'meta/_journal.json'), 'utf8')) as { entries: { idx: number }[] }
    writeFileSync(join(old, 'meta/_journal.json'), JSON.stringify({ ...journal, entries: journal.entries.filter((e) => e.idx < 22) }))
    await migrate(db, { migrationsFolder: old })

    await db.execute(sql`insert into organization (id, name, created_at) values (${ORG}, 'a', 1), (${ORG2}, 'b', 1)`)
    await db.execute(sql`insert into kc_user (id) values (${ADA})`)
    for (const [id, kind, owner, org] of [[WS, 'org', null, ORG], [WS2, 'org', null, ORG2], [PERSONAL, 'personal', ADA, null]] as const) {
      await db.insert(schema.workspace).values({ id, kind, ownerId: owner, orgId: org, name: 'w', createdAt: 1, updatedAt: 1, hlc: hlc(1), originDevice: id })
    }
    await db.insert(schema.syncRow).values([
      row(WS, 'work_settings', OLD_SETTINGS, { userId: ADA, vacationDaysPerYear: 30 }),
      row(WS2, 'work_settings', OLD_SETTINGS, { userId: BEN, vacationDaysPerYear: 20 }),
      // Two ids for what is one schedule: the newest write of each field stays.
      row(WS, 'work_schedule', n(1), { userId: ADA, validFrom: '2026-01-01', model: 'fixed', days: [] }, 1),
      row(WS, 'work_schedule', n(2), { userId: ADA.toUpperCase(), validFrom: '2026-01-01', model: 'trust' }, 2),
      row(WS, 'work_schedule', n(3), { model: 'trust' }),
      row(WS, 'jurisdiction_selection', n(4), { profileId: 'AT' }),
      row(WS, 'absence_type', OLD_VACATION, { key: 'vacation', name: 'Vacation' }),
      row(WS, 'absence_type', n(5), { key: null, name: 'Own' }),
      row(WS, 'absence', n(6), { userId: ADA, typeId: OLD_VACATION }),
      row(WS, 'absence', n(7), { userId: ADA, typeId: n(5) }),
      // The type itself never reached this workspace.
      row(WS, 'absence', n(8), { userId: ADA, typeId: OLD_SICK }),
      row(PERSONAL, 'work_settings', OLD_SETTINGS, { vacationDaysPerYear: 25 }),
      row(PERSONAL, 'absence_type', OLD_VACATION, { key: 'vacation' }),
      row(PERSONAL, 'absence', n(9), { typeId: OLD_VACATION }),
      // Every shared vector.
      ...vectors.vectors.filter((v) => v.id && v.workspaceId === WS).map((v, i) => row(WS, v.table, n(100 + i), v.fields as Record<string, unknown>)),
    ])
    before = Number(((await db.execute(sql`select max(seq) as s from sync_row`)) as unknown as { s: string }[])[0]!.s)
    await migrateDb(db)
  })
  afterAll(async () => {
    await database?.drop()
    if (old) rmSync(old, { recursive: true, force: true })
  })

  const rows = (workspaceId: string) => database.db.select().from(schema.syncRow).where(eq(schema.syncRow.workspaceId, workspaceId))
  const find = async (workspaceId: string, table: string, rowId: string) =>
    (await database.db.select().from(schema.syncRow).where(and(eq(schema.syncRow.workspaceId, workspaceId), eq(schema.syncRow.tableName, table), eq(schema.syncRow.rowId, rowId))))[0]
  const value = (r: { fields: unknown } | undefined, field: string) => (r!.fields as Record<string, { v: unknown }>)[field]!.v

  it('moves every row to the id its fields give, as the shared vectors say', async () => {
    for (const workspaceId of [WS, WS2]) {
      for (const r of await rows(workspaceId)) {
        const flat = Object.fromEntries(Object.entries(r.fields as Record<string, { v: unknown }>).map(([k, f]) => [k, f.v]))
        const expected = orgRowId(r.tableName, workspaceId, flat)
        if (expected !== null && r.tableName !== 'absence') expect(r.rowId, `${r.tableName} ${JSON.stringify(flat)}`).toBe(expected)
      }
    }
    for (const v of vectors.vectors.filter((x) => x.id && x.workspaceId === WS)) expect(await find(WS, v.table, v.id!), JSON.stringify(v)).toBeDefined()
    expect(value(await find(WS, 'work_settings', orgRowId('work_settings', WS, { userId: ADA })!), 'vacationDaysPerYear')).toBe(30)
    expect(value(await find(WS2, 'work_settings', orgRowId('work_settings', WS2, { userId: BEN })!), 'vacationDaysPerYear')).toBe(20)
    expect(value(await find(WS, 'jurisdiction_selection', orgRowId('jurisdiction_selection', WS, {})!), 'profileId')).toBe('AT')
  })

  it('merges rows that mean the same and drops only what cannot be attributed', async () => {
    const schedule = await find(WS, 'work_schedule', orgRowId('work_schedule', WS, { userId: ADA, validFrom: '2026-01-01' })!)
    expect(value(schedule, 'model')).toBe('trust')
    expect(value(schedule, 'days')).toEqual([])
    for (const id of [n(1), n(2), n(3), OLD_SETTINGS]) expect((await rows(WS)).map((r) => r.rowId)).not.toContain(id)
  })

  it('keeps every absence pointing at its type', async () => {
    expect(value(await find(WS, 'absence', n(6)), 'typeId')).toBe(orgRowId('absence_type', WS, { key: 'vacation' }))
    expect(value(await find(WS, 'absence', n(7)), 'typeId')).toBe(n(5))
    expect(value(await find(WS, 'absence', n(8)), 'typeId')).toBe(orgRowId('absence_type', WS, { key: 'sick' }))
    const type = await find(WS, 'absence_type', orgRowId('absence_type', WS, { key: 'vacation' })!)
    // The type is handed out before the absence.
    expect(type!.seq).toBeLessThan((await find(WS, 'absence', n(6)))!.seq)
  })

  it('numbers what it moved anew, leaves personal rows, and keeps counters and epochs', async () => {
    for (const r of await rows(WS)) {
      if (r.tableName === 'work_settings' || r.rowId === n(6)) expect(r.seq).toBeGreaterThan(before)
      expect(r.seq).toBeGreaterThan(0)
    }
    expect((await rows(PERSONAL)).map((r) => r.rowId).sort()).toEqual([n(9), OLD_SETTINGS, OLD_VACATION].sort())
    expect((await rows(PERSONAL)).every((r) => r.seq <= before)).toBe(true)
    for (const workspaceId of [WS, WS2, PERSONAL]) {
      const [counted] = (await database.db.execute(sql`select count(*)::int as rows, sum(pg_column_size(fields))::int as bytes from sync_row where workspace_id = ${workspaceId}`)) as unknown as { rows: number; bytes: number }[]
      const [usage] = await database.db.select().from(schema.syncUsage).where(eq(schema.syncUsage.workspaceId, workspaceId))
      expect({ rows: usage!.rows, bytes: usage!.bytes }).toEqual(counted)
    }
    const epochs = (await database.db.select().from(schema.syncEpoch)).map((e) => e.scope)
    expect(epochs).toEqual(expect.arrayContaining([`o:${ORG}`, `o:${ORG2}`]))
  })
})
