// A throwaway PostgreSQL database for a test file (see db.test.ts).

import postgres from 'postgres'
import { inject } from 'vitest'
import { connect, type Db, migrateDb } from '../src/db/index.ts'

const ADMIN_URL = process.env.TEST_DATABASE_URL ?? 'postgres://zeima:zeima@localhost:5432/postgres'

export async function reachable() {
  const admin = postgres(ADMIN_URL, { max: 1, connect_timeout: 2, onnotice: () => {} })
  const ok = await admin`select 1`.then(() => true, () => false)
  await admin.end()
  return ok
}

/**
 * The name for a throwaway database. Create every test database under such a name and do not drop it yourself: DROP
 * DATABASE waits for a checkpoint of the whole cluster, which under the load of the other test files takes longer than
 * a hook may. The global teardown (global-setup.ts) drops all databases of the run once the files are done.
 */
export function testDatabaseName(label: string) {
  const run = inject('pgTestRun')
  if (!run) throw new Error('test/global-setup.ts did not run (vitest.config.ts globalSetup)')
  return `zt_${run}_${label}_${process.pid}_${Date.now().toString(36)}${Math.floor(Math.random() * 1e6).toString(36)}`
}

export async function createTestDatabase(options: { migrate?: boolean } = {}): Promise<{ db: Db; url: string; drop: () => Promise<void> }> {
  const name = testDatabaseName('db')
  const admin = postgres(ADMIN_URL, { max: 1, onnotice: () => {} })
  await admin.unsafe(`create database ${name}`)
  await admin.end()
  const url = new URL(ADMIN_URL)
  url.pathname = `/${name}`
  // Small pools: many test files run at once against one PostgreSQL (max_connections).
  const conn = connect(url.toString(), { onnotice: () => {}, max: 4 })
  if (options.migrate !== false) await migrateDb(conn.db)
  return {
    db: conn.db,
    url: url.toString(),
    /** Closes the pool. The database itself goes in the global teardown (see testDatabaseName). */
    drop: async () => {
      await conn.client.end({ timeout: 5 })
    },
  }
}
