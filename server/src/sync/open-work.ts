// A person who is removed from an organization cannot stop their timer there any more (their app drops the workspace,
// their pushes are refused). The server stops it for them, at the time of the removal, as an ordinary change that
// every other device pulls.

import type { FastifyBaseLogger, FastifyInstance } from 'fastify'
import { and, eq, inArray, sql } from 'drizzle-orm'
import { type Db, schema } from '../db/index.ts'
import { isLockTimeout } from '../db/locks.ts'
import { OwnerLockBusy } from '../modules/orgs/service.ts'
import { publishChanges } from '../plugins/bus.ts'
import { isLive, merge, type RowState } from './merge.ts'
import { flatten } from './schema.ts'
import { loadRow, rowKey, saveRow, stampRows } from './store.ts'

/** How long a removal waits for the push lock. */
const PUSH_LOCK_TIMEOUT_MS = 10_000

/** A stamp that beats everything the row holds (a device whose clock is ahead, too) and is not before `now`. */
function stampAbove(state: RowState, now: number): string {
  const newest = [...Object.values(state.fields).map((f) => f.h), state.deleted ?? ''].sort().at(-1)!
  const wall = Number(newest.slice(0, 15)) || 0
  let [at, counter] = now > wall ? [now, 0] : [wall, (Number(newest.slice(16, 22)) || 0) + 1]
  if (counter > 999_999) [at, counter] = [at + 1, 0]
  return `${String(at).padStart(15, '0')}-${String(counter).padStart(6, '0')}-server`
}

/**
 * Ends every running time entry and open pause of these people in the organization's workspace, at `now` (or at its
 * start, if that is later). Returns how many rows it closed.
 *
 * `tx` must hold the organization's workspace lock. This takes the push lock, which comes after every other lock: call
 * it as the LAST step before the commit.
 */
export async function closeOpenWork(tx: Db, orgId: string, userIds: readonly string[], log: Pick<FastifyBaseLogger, 'warn'>): Promise<number> {
  if (userIds.length === 0) return 0
  const people = sql.join(userIds.map((u) => sql`${u.toLowerCase()}`), sql`, `)
  const workspaces = await tx.select({ id: schema.workspace.id }).from(schema.workspace).where(and(eq(schema.workspace.orgId, orgId), eq(schema.workspace.kind, 'org')))
  let closed = 0
  for (const { id: workspaceId } of workspaces) {
    // The conditions are those of the index `sync_row_open` (db/schema.ts).
    const open = await tx
      .select({ table: schema.syncRow.tableName, rowId: schema.syncRow.rowId })
      .from(schema.syncRow)
      .where(
        and(
          eq(schema.syncRow.workspaceId, workspaceId),
          inArray(schema.syncRow.tableName, ['time_entry', 'pause']),
          sql`${schema.syncRow.tableName} IN ('time_entry', 'pause') AND (CASE WHEN ${schema.syncRow.fields} ? 'span' THEN ${schema.syncRow.fields} -> 'span' -> 'v' ->> 'endAt' ELSE ${schema.syncRow.fields} -> 'endAt' ->> 'v' END) IS NULL`,
          sql`lower(${schema.syncRow.fields} -> 'userId' ->> 'v') in (${people})`,
        ),
      )
      .orderBy(schema.syncRow.tableName, schema.syncRow.rowId)
    const written = new Map<string, [string, string]>()
    for (const { table, rowId } of open) {
      const current = await loadRow(tx, workspaceId, table, rowId)
      if (!current || !isLive(current)) continue
      const values = flatten(table, current.fields)
      if (typeof values.startAt !== 'number' || values.endAt != null) continue
      const now = Date.now()
      const endAt = Math.max(now, values.startAt)
      const span = { startAt: values.startAt, endAt, ...(table === 'time_entry' && typeof values.tz === 'string' ? { tz: values.tz } : {}) }
      const { state } = merge(
        current,
        { table, rowId, op: 'upsert', hlc: stampAbove(current, now), fields: { span, updatedAt: now, ...('endAt' in current.fields ? { endAt } : {}) } },
        { manager: true },
      )
      await saveRow(tx, workspaceId, table, rowId, state, true, true)
      written.set(rowKey(table, rowId), [table, rowId.toLowerCase()])
    }
    if (written.size === 0) continue
    try {
      await stampRows(tx, workspaceId, written, log, PUSH_LOCK_TIMEOUT_MS)
    } catch (err) {
      // Nothing was committed; the caller may try again.
      if (isLockTimeout(err)) throw new OwnerLockBusy()
      throw err
    }
    closed += written.size
  }
  return closed
}

/** Tells the devices of the organization's members to pull. Call after the commit. */
export async function announceOrgChanges(app: FastifyInstance, db: Db, orgId: string): Promise<void> {
  const members = await db.select({ id: schema.kcOrgMember.userId }).from(schema.kcOrgMember).where(eq(schema.kcOrgMember.orgId, orgId))
  const users = new Set(members.map((m) => m.id))
  app.hub.notify(users, null)
  publishChanges({ publish: app.publishBus }, users, null)
}
