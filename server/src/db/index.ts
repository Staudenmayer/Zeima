// Database access. `withUser` is how request handlers reach the database:
// it runs a transaction as the restricted `zeima_app` role with the caller's
// identity set, so row-level security (drizzle/0001_rls.sql) applies.
// Anything that uses `db` directly runs as the owner and sees everything:
// migrations, the Keycloak mirror, background jobs.

import { readFileSync } from 'node:fs'
import { sql } from 'drizzle-orm'
import { drizzle, type PostgresJsDatabase } from 'drizzle-orm/postgres-js'
import { migrate } from 'drizzle-orm/postgres-js/migrator'
import postgres from 'postgres'
import type { AuthUser } from '../plugins/auth.ts'
import * as schema from './schema.ts'
import { seedMissingAbsenceTypes } from '../sync/absence-types.ts'

export { schema }
export type Db = PostgresJsDatabase<typeof schema>

export const MIGRATIONS = new URL('../../drizzle', import.meta.url).pathname

/** The pool of restricted logins (`zeima_app`) behind a database handle, when there is one. */
const tenantPools = new WeakMap<object, Db>()

/**
 * Opens the database. With `tenantUrl` (a login as `zeima_app`, see `enableTenantLogin`) the requests made through
 * `withUser` use a second pool that connects as that restricted role: they cannot reach anything but what row-level
 * security lets them, and cannot step out of it (a session that merely `SET ROLE`s down from the owner can always
 * `RESET ROLE` up again, and the owner is a superuser in the usual setups).
 */
export function connect(
  url: string,
  options: postgres.Options<Record<string, postgres.PostgresType>> = {},
  tenantUrl?: string,
  pools: { ownerMax?: number; tenantMax?: number } = {},
) {
  const client = postgres(url, { max: pools.ownerMax ?? 10, ...options })
  const db = drizzle(client, { schema }) as Db
  if (!tenantUrl) return { client, db, tenantClient: null }
  const tenantClient = postgres(tenantUrl, { max: pools.tenantMax ?? 10, ...options })
  tenantPools.set(db, drizzle(tenantClient, { schema }) as Db)
  return { client, db, tenantClient }
}

/** Passwords the API accepts for the restricted login: plain characters only, since the role is set up with DDL. */
export const TENANT_PASSWORD = /^[A-Za-z0-9_.~-]{16,128}$/

/** Lets the restricted role log in (run as the owner, after the migrations). */
export async function enableTenantLogin(db: Db, password: string): Promise<void> {
  if (!TENANT_PASSWORD.test(password)) throw new Error('the password of the restricted database login must be 16 to 128 letters, digits and _ . ~ -')
  await db.execute(sql.raw(`alter role zeima_app with login password '${password}'`))
}

/** The connection string of the restricted login, from the owner's. */
export function tenantUrlFor(databaseUrl: string, password: string): string {
  const url = new URL(databaseUrl)
  url.username = 'zeima_app'
  url.password = password
  return url.toString()
}

/** Arbitrary key of the advisory lock that lets only one process migrate a database at a time. */
const MIGRATION_LOCK = 7_240_001

/**
 * Brings the schema up to date. Several API replicas may start together, so
 * one process migrates while the others wait on a database lock (held by a
 * transaction on one pool connection; the migration uses another, so the pool
 * needs at least two).
 */
export async function migrateDb(db: Db) {
  await db.transaction(async (tx) => {
    // This transaction only holds the lock and is idle for as long as the migrations take.
    await tx.execute(sql`set local idle_in_transaction_session_timeout = 0`)
    await tx.execute(sql`select pg_advisory_xact_lock(${MIGRATION_LOCK})`)
    await migrate(db, { migrationsFolder: MIGRATIONS })
  })
  // Data every installation needs that SQL migrations do not make: skipped where it was done.
  await seedMissingAbsenceTypes(db)
}

/** How long a request's transaction may sit idle before PostgreSQL ends it. */
export const REQUEST_IDLE_TIMEOUT = '60s'

export interface Caller {
  userId: string
  orgIds: readonly string[]
}

export function callerOf(user: AuthUser): Caller {
  return { userId: user.id, orgIds: Object.keys(user.orgs) }
}

/** Runs `fn` in a transaction limited to what `caller` may reach. */
export function withUser<T>(db: Db, caller: Caller, fn: (tx: Db) => Promise<T>): Promise<T> {
  const tenant = tenantPools.get(db as object)
  return (tenant ?? db).transaction(async (tx) => {
    // set_config(..., true) is local to the transaction, like SET LOCAL.
    // A request's transaction holds locks others wait for (a push, the workspace): left idle, the server ends it.
    // Set here, per transaction, so it holds with any server and pooler, and for nothing but the API's requests.
    await tx.execute(sql`select set_config('app.user_id', ${caller.userId}, true),
                                set_config('app.org_ids', ${caller.orgIds.join(',')}, true),
                                set_config('idle_in_transaction_session_timeout', ${REQUEST_IDLE_TIMEOUT}, true)`)
    // On the restricted pool the connection already is `zeima_app`; otherwise step down from the owner.
    if (!tenant) await tx.execute(sql`set local role zeima_app`)
    return fn(tx as unknown as Db)
  })
}

/** A readiness check that failed for a reason that is safe to show to anyone who can reach `/readyz`. */
export class ReadinessError extends Error {
  constructor(message: string) {
    super(message)
    this.name = 'ReadinessError'
  }
}

/** The time stamp (`when`) of the newest migration in the journal that ships with this build. */
export function latestMigrationWhen(folder: string = MIGRATIONS): number {
  const journal = JSON.parse(readFileSync(`${folder}/meta/_journal.json`, 'utf8')) as { entries: { when: number; tag: string }[] }
  const last = journal.entries.at(-1)
  if (!last) throw new Error('the migration journal is empty')
  return last.when
}

/**
 * Readiness of a replica that does not migrate itself (RUN_MIGRATIONS_ON_START=false: the migration step runs before the
 * replicas start or roll out): not ready while the newest migration of this build has not been applied, so a rollout that
 * started before (or without) the migration step never serves requests against an old schema. drizzle records each applied
 * migration with its journal time stamp (`created_at`), so the newest applied one is compared with the journal's last
 * entry. A positive answer is kept: the schema only moves forward.
 */
export function schemaUpToDate(db: Db, folder: string = MIGRATIONS): () => Promise<void> {
  const wanted = latestMigrationWhen(folder)
  let ok = false
  return async () => {
    if (ok) return
    let applied: number | null = null
    try {
      const rows = (await db.execute(sql`select max(created_at)::text as at from drizzle.__drizzle_migrations`)) as unknown as { at: string | null }[]
      applied = rows[0]?.at == null ? null : Number(rows[0].at)
    } catch (err) {
      // The table does not exist (the migration step has not run at all): same as nothing applied. Any other error
      // (a refused connection, a timeout) is a database failure, not an old schema: it is rethrown as itself, so
      // readiness reports it as an error without the schema reason.
      const code = (err as { code?: string; cause?: { code?: string } })?.code ?? (err as { cause?: { code?: string } })?.cause?.code
      if (code !== '42P01' && code !== '3F000') throw err // undefined_table, invalid_schema_name (no drizzle schema yet)
    }
    if (applied === null || applied < wanted) throw new ReadinessError('the database schema is older than this version: the migration step has not run yet')
    ok = true
  }
}
