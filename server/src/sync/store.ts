// Reading and writing `sync_row`: what a push does, shared with the server's own changes (closing the open work of
// someone who is removed, sync/open-work.ts).

import type { FastifyBaseLogger } from 'fastify'
import { and, eq, sql } from 'drizzle-orm'
import { type Db, schema } from '../db/index.ts'
import { lockPushOrder } from '../db/locks.ts'
import type { RowState } from './merge.ts'

type Tx = Db

/**
 * Numbers the rows this push wrote with `seq = 0`, in the order of `written` (the order of their last change, which is
 * the order pull hands them out in). Call it last, right before the commit: the push lock it takes is held until then,
 * so numbers become visible in their order. Every row of `written` must have been numbered, or the push fails. Another
 * unnumbered row of the workspace (no push commits one, so something else wrote it) is numbered along with them and
 * reported: pull then hands it out, and the workspace is not stuck.
 */
export async function stampRows(tx: Tx, workspaceId: string, written: ReadonlyMap<string, readonly [table: string, rowId: string]>, log: Pick<FastifyBaseLogger, 'warn'>, timeoutMs: number) {
  await lockPushOrder(tx, { timeoutMs })
  // MATERIALIZED: the numbers are drawn once, in order (inline, a nested loop would draw them again for every row it
  // rescans the subquery for). The update finds the rows by `ctid`, ours and locked until the commit: a join on the
  // key is planned from an estimate of next to no unnumbered rows and compares every row with every other.
  const stamped = (await tx.execute(sql`
    with ordered as materialized (
      select r.ctid as at
      from sync_row r
      left join jsonb_array_elements(${JSON.stringify([...written.values()])}::jsonb) with ordinality as k(key, position)
        on k.key ->> 0 = r.table_name and (k.key ->> 1)::uuid = r.row_id
      where r.workspace_id = ${workspaceId} and r.seq = 0
      order by k.position
    ), numbered as materialized (
      select at, nextval('sync_seq') as seq from ordered
    )
    update sync_row s set seq = n.seq
    from numbered n
    where s.ctid = n.at
    returning s.table_name, s.row_id`)) as unknown as { table_name: string; row_id: string }[]
  const missing = new Set(written.keys())
  let extra = 0
  for (const r of stamped) if (!missing.delete(rowKey(r.table_name, r.row_id))) extra++
  if (missing.size > 0) throw new Error(`sync push: ${missing.size} of ${written.size} written rows were not numbered`)
  if (extra > 0) log.warn({ workspaceId, rows: extra }, 'sync push: numbered rows that were committed without a number')
}

/** One row of a workspace, however its id is spelled. */
export const rowKey = (table: string, rowId: string) => `${table}|${rowId.toLowerCase()}`

export async function loadRow(tx: Tx, workspaceId: string, table: string, rowId: string): Promise<RowState | null> {
  const [row] = await tx
    .select()
    .from(schema.syncRow)
    .where(and(eq(schema.syncRow.workspaceId, workspaceId), eq(schema.syncRow.tableName, table), eq(schema.syncRow.rowId, rowId)))
    .for('update')
  return row ? { fields: row.fields as RowState['fields'], deleted: row.deleted } : null
}

/**
 * Writes a row. `unstamped` leaves its number at 0 for `stampRows` (written out on insert too: the column default would
 * take a number from the sequence); otherwise the row takes the next number now, and the caller holds the push lock.
 */
export async function saveRow(tx: Tx, workspaceId: string, table: string, rowId: string, state: RowState, exists: boolean, unstamped: boolean) {
  if (exists) {
    await tx
      .update(schema.syncRow)
      .set({ fields: state.fields, deleted: state.deleted, seq: unstamped ? 0 : sql`nextval('sync_seq')` })
      .where(and(eq(schema.syncRow.workspaceId, workspaceId), eq(schema.syncRow.tableName, table), eq(schema.syncRow.rowId, rowId)))
  } else {
    await tx.insert(schema.syncRow).values({ workspaceId, tableName: table, rowId, fields: state.fields, deleted: state.deleted, ...(unstamped && { seq: 0 }) })
  }
}
