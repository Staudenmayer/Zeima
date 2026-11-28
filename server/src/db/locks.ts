// Locks shared by several modules.
//
// Whoever takes more than one of these takes them in this order: the organization's owner lock (`withOwnerLock`),
// the workspace lock(s), other row locks (`FOR UPDATE`, the `sync_usage` row), the push lock (pushes only). The rows
// of `sync_epoch` come last of all: a deferred trigger locks them at the commit, in one order (0021_sync_resync.sql).
//
// The workspace lock is a row lock on the workspace, not an advisory lock on a hash of its id: personal workspace ids
// are chosen by clients, so somebody could pick one whose hash collides with another person's and hold up their
// pushes. A row lock names exactly one workspace, and row-level security keeps it to those who can see the row.
// `FOR NO KEY UPDATE` excludes itself, updates and the deletion, but not the `FOR KEY SHARE` of foreign key checks.
// Releases before this one do not take it, so their replicas must not run beside this release.
//
// Pull pages by `sync_row.seq`, so numbers must become visible in their own order: `nextval('sync_seq')` runs only
// while the push lock is held, and that lock is released only at commit (the sequence stays at CACHE 1). This holds
// for ONE PostgreSQL primary; a multi-primary database is not supported.

import { type SQL, sql } from 'drizzle-orm'
import type { Db } from './index.ts'

/** Advisory lock that keeps the commit order of pushes equal to the order of their sequence numbers. */
export const PUSH_ORDER_LOCK = 7_240_002

/** `tx` must be a transaction, not the pool (checked at run time, since callers hold it typed as `Db`). */
function requireTransaction(tx: Pick<Db, 'execute'>, who: string): void {
  // Drizzle's transaction object has `rollback`; the pool does not.
  if (typeof (tx as { rollback?: unknown }).rollback !== 'function') throw new TypeError(`${who}: needs a transaction, not the pool`)
}

/**
 * Takes the lock of one workspace for the rest of the transaction; false when there is no such workspace (for this
 * caller: it may never have existed, or have been deleted while this waited). Everything that writes or deletes the
 * workspace's synced rows, or removes people who may write them, holds it, so those happen one after the other.
 */
export async function lockWorkspace(tx: Pick<Db, 'execute'>, workspaceId: string, options: { timeoutMs?: number } = {}): Promise<boolean> {
  requireTransaction(tx, 'lockWorkspace')
  const rows = await withLockTimeout(tx, options.timeoutMs, () => tx.execute(sql`select 1 from workspace where id = ${workspaceId} for no key update`))
  return rows.length > 0
}

/** Takes the lock of every workspace of the organization, in the order of their ids. */
export async function lockOrgWorkspaces(tx: Pick<Db, 'execute'>, orgId: string, options: { timeoutMs?: number } = {}): Promise<void> {
  requireTransaction(tx, 'lockOrgWorkspaces')
  await withLockTimeout(tx, options.timeoutMs, () => tx.execute(sql`select 1 from workspace where org_id = ${orgId} order by id for no key update`))
}

/** Runs a locking query (`... for update`) in `tx`, waiting at most `timeoutMs` for the locks. */
export async function lockRows(tx: Pick<Db, 'execute'>, query: SQL, options: { timeoutMs?: number } = {}): Promise<void> {
  requireTransaction(tx, 'lockRows')
  await withLockTimeout(tx, options.timeoutMs, () => tx.execute(query))
}

/**
 * Takes the push lock for the rest of the transaction. Only pushes take it: while they number their rows (for their
 * whole transaction with SYNC_PARALLEL_PUSH=false), which is the only time `nextval('sync_seq')` runs. `tx` must
 * be a transaction, not the pool (checked at run time, since callers hold it typed as `Db`): setting, taking and
 * resetting the timeout must all run on that one connection. `timeoutMs` undefined or 0 means "no timeout set" (wait
 * as the session does); a negative or non-finite value is rejected.
 */
export async function lockPushOrder(tx: Pick<Db, 'execute'>, options: { timeoutMs?: number } = {}): Promise<void> {
  requireTransaction(tx, 'lockPushOrder')
  const ms = options.timeoutMs
  if (ms !== undefined && (!Number.isFinite(ms) || ms < 0)) throw new RangeError('lockPushOrder: timeoutMs must be a non-negative number')
  await lockXact(tx, sql`${PUSH_ORDER_LOCK}`, ms)
}

/** Takes the advisory lock `key` (an SQL expression) for the rest of the transaction, waiting at most `timeoutMs`. */
export async function lockXact(tx: Pick<Db, 'execute'>, key: SQL, timeoutMs?: number): Promise<void> {
  await withLockTimeout(tx, timeoutMs, () => tx.execute(sql`select pg_advisory_xact_lock(${key})`))
}

/**
 * Runs `take`, which waits at most `timeoutMs` for each lock (error 55P03 after that; undefined or 0 waits as the
 * session does). The previous limit (the session's or the role's) comes back afterwards so the one used here does not
 * reach later statements.
 */
async function withLockTimeout<T>(tx: Pick<Db, 'execute'>, timeoutMs: number | undefined, take: () => PromiseLike<T>): Promise<T> {
  if (!timeoutMs || Math.floor(timeoutMs) < 1) return await take()
  const rows = (await tx.execute(sql`select current_setting('lock_timeout') as v`)) as unknown as { v: string }[]
  const previous = rows[0]?.v ?? '0'
  await tx.execute(sql`select set_config('lock_timeout', ${`${Math.floor(timeoutMs)}ms`}, true)`)
  const result = await take()
  await tx.execute(sql`select set_config('lock_timeout', ${previous}, true)`)
  return result
}

/** Whether `err` (possibly wrapped by the driver layers) is PostgreSQL's "lock timeout" (55P03). */
export function isLockTimeout(err: unknown): boolean {
  for (let e = err as { code?: unknown; cause?: unknown } | undefined, i = 0; e && i < 5; e = e.cause as typeof e, i++) {
    if (e.code === '55P03') return true
  }
  return false
}
