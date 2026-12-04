// Drops the throwaway databases of this run once every test file is done (see testDatabaseName in pg.ts).
//
// DROP DATABASE waits for a forced checkpoint of the whole cluster. Dropped from each file's afterAll, while the other
// files keep writing, those checkpoints queue behind each other and the hooks time out. Here they run once the load is
// gone and side by side, so waiting drops share a checkpoint.

import { randomBytes } from 'node:crypto'
import postgres from 'postgres'
import type { TestProject } from 'vitest/node'

const ADMIN_URL = process.env.TEST_DATABASE_URL ?? 'postgres://zeima:zeima@localhost:5432/postgres'

declare module 'vitest' {
  export interface ProvidedContext {
    /** Part of the name of every database this run creates, so the teardown drops these and no other run's. */
    pgTestRun: string
  }
}

export default function setup(project: TestProject) {
  const run = randomBytes(4).toString('hex')
  project.provide('pgTestRun', run)

  return async () => {
    const list = postgres(ADMIN_URL, { max: 1, connect_timeout: 2, onnotice: () => {} })
    // No PostgreSQL reachable: the database tests were skipped and created nothing.
    const rows = await list<{ datname: string }[]>`select datname from pg_database where starts_with(datname, ${`zt_${run}_`})`.catch(() => [])
    await list.end({ timeout: 5 })
    if (rows.length === 0) return
    // All at once: drops that wait together share one checkpoint (in batches of 8 each batch waits for its own, ~20x
    // slower). The test files are done, so the connections are free.
    const admin = postgres(ADMIN_URL, { max: Math.min(rows.length, 50), onnotice: () => {} })
    try {
      // FORCE: a connection a failed test left open must not keep its database around.
      const results = await Promise.allSettled(rows.map(({ datname }) => admin.unsafe(`drop database if exists "${datname}" with (force)`)))
      for (const [i, result] of results.entries()) {
        if (result.status === 'rejected') console.warn(`test database ${rows[i]!.datname} not dropped:`, result.reason)
      }
    } finally {
      await admin.end({ timeout: 5 })
    }
  }
}
