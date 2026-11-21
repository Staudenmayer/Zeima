// A replica that leaves the migrations to the step before the rollout (RUN_MIGRATIONS_ON_START=false) is not ready while
// the newest migration of its build is missing; liveness does not depend on it.

import { mkdirSync, mkdtempSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterAll, beforeAll, describe, expect, it, vi } from 'vitest'
import { latestMigrationWhen, ReadinessError, schemaUpToDate } from '../src/db/index.ts'
import { testApp } from './helpers.ts'
import { createTestDatabase, reachable } from './pg.ts'

const journalFolder = (when: number) => {
  const dir = mkdtempSync(join(tmpdir(), 'journal-'))
  mkdirSync(join(dir, 'meta'))
  writeFileSync(join(dir, 'meta/_journal.json'), JSON.stringify({ entries: [{ idx: 0, tag: '0000_x', when: 1 }, { idx: 1, tag: '0001_y', when }] }))
  return dir
}

describe('the schema guard in /readyz', () => {
  it('is only made when the app does not migrate itself, and fails readiness with a reason while it fails; liveness stays up', async () => {
    let applied = false
    const check = async () => {
      if (!applied) throw new ReadinessError('the database schema is older than this version: the migration step has not run yet')
    }
    const app = await testApp({ db: {} as never, databaseCheck: async () => {}, schemaCheck: check, readiness: {} }, { runMigrationsOnStart: false })
    const early = await app.inject({ method: 'GET', url: '/readyz' })
    expect(early.statusCode).toBe(503)
    expect(early.json().checks).toEqual({ database: 'ok', schema: 'error' })
    expect(early.json().reasons.schema).toContain('migration step has not run')
    expect((await app.inject({ method: 'GET', url: '/healthz' })).statusCode).toBe(200)
    applied = true
    const later = await app.inject({ method: 'GET', url: '/readyz' })
    expect(later.statusCode).toBe(200)
    expect(later.json().checks).toEqual({ database: 'ok', schema: 'ok' })
    await app.close()
  })

  it('reports a database failure as an error without the old-schema reason', async () => {
    const down = async () => {
      throw Object.assign(new Error('connect ECONNREFUSED'), { code: 'ECONNREFUSED' })
    }
    const failing = { execute: down } as never
    await expect(schemaUpToDate(failing)()).rejects.not.toBeInstanceOf(ReadinessError)
    const app = await testApp({ db: {} as never, databaseCheck: down, schemaCheck: schemaUpToDate(failing), readiness: {} }, { runMigrationsOnStart: false })
    const res = await app.inject({ method: 'GET', url: '/readyz' })
    expect(res.statusCode).toBe(503)
    expect(res.json().checks).toEqual({ database: 'error', schema: 'error' })
    expect(res.json().reasons).toBeUndefined()
    await app.close()
  })

  it('is not made when the app migrates on start', async () => {
    const app = await testApp({ db: {} as never, databaseCheck: async () => {}, schemaCheck: async () => Promise.reject(new Error('must not run')), readiness: {} })
    const res = await app.inject({ method: 'GET', url: '/readyz' })
    expect(res.json().checks).toEqual({ database: 'ok' })
    await app.close()
  })

  it('reads the journal of the build', () => {
    expect(latestMigrationWhen()).toBeGreaterThan(1_700_000_000_000)
    expect(latestMigrationWhen(journalFolder(42))).toBe(42)
  })
})

describe.skipIf(!(await reachable()))('schemaUpToDate against a database', () => {
  let database: Awaited<ReturnType<typeof createTestDatabase>>
  beforeAll(async () => {
    database = await createTestDatabase()
  })
  afterAll(async () => {
    await database?.drop()
  })

  it('passes when the newest migration is applied, and the positive answer is kept', async () => {
    const check = schemaUpToDate(database.db)
    await check()
    const spy = vi.spyOn(database.db, 'execute')
    await check()
    expect(spy).not.toHaveBeenCalled()
    spy.mockRestore()
  })

  it('fails with a readable reason while a newer migration than the applied ones is in the journal', async () => {
    const check = schemaUpToDate(database.db, journalFolder(Date.now() + 10 * 365 * 86_400_000))
    await expect(check()).rejects.toThrow(ReadinessError)
    await expect(check()).rejects.toThrow(/migration step has not run/)
  })
})

