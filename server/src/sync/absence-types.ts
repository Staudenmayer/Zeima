// The five built-in absence types of an organization's workspace. The server makes them (an app creates them only in
// the personal workspace): for a new workspace, and once for those that exist already.

import { and, eq, sql } from 'drizzle-orm'
import { type Db, schema } from '../db/index.ts'
import { isLockTimeout, lockWorkspace } from '../db/locks.ts'
import { orgRowId } from './ids.ts'
import { isLive, type RowState } from './merge.ts'
import { rowKey, saveRow, stampRows } from './store.ts'

/**
 * Mirrors BUILTIN_ABSENCE_TYPES in crates/zeima-core/src/repo/work.rs, in its order (apps list them in the order they
 * arrive). `name` is what an app stores; it shows `absences.builtin.<key>` (src/i18n), whose German text is `de`.
 */
export const BUILTIN_ABSENCE_TYPES = [
  { key: 'vacation', name: 'Vacation', de: 'Urlaub', color: '#22c55e', reducesTarget: true, affectsVacation: true },
  { key: 'sick', name: 'Sick leave', de: 'Krankenstand', color: '#ef4444', reducesTarget: true, affectsVacation: false },
  { key: 'comp_time', name: 'Comp time', de: 'Zeitausgleich', color: '#f59e0b', reducesTarget: false, affectsVacation: false },
  { key: 'training', name: 'Training', de: 'Weiterbildung', color: '#3b82f6', reducesTarget: true, affectsVacation: false },
  { key: 'other', name: 'Other', de: 'Sonstiges', color: '#64748b', reducesTarget: true, affectsVacation: false },
] as const

/** Set in `workspace.settings` once the types were made: they are never made again, whatever happens to them. */
export const ABSENCE_TYPES_SEEDED = 'builtinAbsenceTypes'

const WORKSPACE_LOCK_TIMEOUT_MS = 5_000
const PUSH_LOCK_TIMEOUT_MS = 3_000
const BATCH = 500

const log = { warn: (details: unknown, message?: string) => console.warn(message ?? 'absence types', details) }

const fold = (name: unknown) => (typeof name === 'string' ? name.trim().toLowerCase() : '')

/**
 * Adds the built-in types the workspace lacks, once. One that was there before (also deleted), or whose name (English
 * or German) a type of the organization's own carries, is left out. Safe to run concurrently: the workspace lock puts
 * callers (and pushes) one after the other. A lock that does not come free leaves it to the next caller.
 */
export async function seedAbsenceTypes(db: Db, workspaceId: string): Promise<void> {
  try {
    await db.transaction(async (tx) => {
      const t = tx as unknown as Db
      if (!(await lockWorkspace(t, workspaceId, { timeoutMs: WORKSPACE_LOCK_TIMEOUT_MS }))) return
      const [ws] = await t.select({ settings: schema.workspace.settings }).from(schema.workspace).where(eq(schema.workspace.id, workspaceId))
      if (!ws || (ws.settings as Record<string, unknown>)[ABSENCE_TYPES_SEEDED]) return

      const rows = await t
        .select({ rowId: schema.syncRow.rowId, fields: schema.syncRow.fields, deleted: schema.syncRow.deleted })
        .from(schema.syncRow)
        .where(and(eq(schema.syncRow.workspaceId, workspaceId), eq(schema.syncRow.tableName, 'absence_type')))
      const ids = new Set<string>()
      const keys = new Set<unknown>()
      const ownNames = new Set<string>()
      for (const row of rows) {
        const state = { fields: row.fields as RowState['fields'], deleted: row.deleted }
        ids.add(row.rowId.toLowerCase())
        const key = state.fields.key?.v
        if (key) keys.add(key)
        else if (isLive(state)) ownNames.add(fold(state.fields.name?.v))
      }

      const hlc = `${String(Date.now()).padStart(15, '0')}-000000-server`
      const written = new Map<string, [string, string]>()
      for (const { key, name, de, color, reducesTarget, affectsVacation } of BUILTIN_ABSENCE_TYPES) {
        const rowId = orgRowId('absence_type', workspaceId, { key })!
        if (keys.has(key) || ids.has(rowId) || ownNames.has(fold(name)) || ownNames.has(fold(de))) continue
        const values = { id: rowId, key, name, color, reducesTarget, affectsVacation }
        const fields = Object.fromEntries(Object.entries(values).map(([field, v]) => [field, { v, h: hlc }]))
        await saveRow(t, workspaceId, 'absence_type', rowId, { fields, deleted: null }, false, true)
        written.set(rowKey('absence_type', rowId), ['absence_type', rowId])
      }
      await t
        .update(schema.workspace)
        .set({ settings: sql`${schema.workspace.settings} || jsonb_build_object(${ABSENCE_TYPES_SEEDED}::text, true)` })
        .where(eq(schema.workspace.id, workspaceId))
      // Last: it takes the push lock (db/locks.ts).
      if (written.size > 0) await stampRows(t, workspaceId, written, log, PUSH_LOCK_TIMEOUT_MS)
    })
  } catch (err) {
    if (!isLockTimeout(err)) throw err
    log.warn({ workspaceId }, 'absence types not added yet: the server is busy')
  }
}

/** Every organization workspace that has not had its turn, one short transaction each (`migrateDb`). */
export async function seedMissingAbsenceTypes(db: Db): Promise<void> {
  let after = '00000000-0000-0000-0000-000000000000'
  for (;;) {
    const batch = (await db.execute(sql`
      select id from workspace
      where kind = 'org' and not settings ? ${ABSENCE_TYPES_SEEDED} and id > ${after}::uuid
      order by id limit ${BATCH}`)) as unknown as { id: string }[]
    for (const { id } of batch) await seedAbsenceTypes(db, id)
    if (batch.length < BATCH) return
    after = batch.at(-1)!.id
  }
}
