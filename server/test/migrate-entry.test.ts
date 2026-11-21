import { spawnSync } from 'node:child_process'
import { join } from 'node:path'
import postgres from 'postgres'
import { afterAll, beforeAll, describe, expect, it } from 'vitest'
import { loadConfig } from '../src/config.ts'
import { reachable } from './pg.ts'

// `node src/migrate.ts` is the one-shot migration step (compose `migrate`, Helm hook Job).
const ADMIN_URL = process.env.TEST_DATABASE_URL ?? 'postgres://zeima:zeima@localhost:5432/postgres'
const up = await reachable()
const serverDir = join(import.meta.dirname, '..')
const run = (env: Record<string, string>) =>
  spawnSync('node', ['src/migrate.ts'], { cwd: serverDir, env: { PATH: process.env.PATH ?? '', ...env }, encoding: 'utf8', timeout: 60_000 })

describe('RUN_MIGRATIONS_ON_START', () => {
  it('is on by default and can be switched off', () => {
    expect(loadConfig({}).runMigrationsOnStart).toBe(true)
    expect(loadConfig({ RUN_MIGRATIONS_ON_START: 'false' }).runMigrationsOnStart).toBe(false)
  })
})

describe.skipIf(!up)('the migrate entry point', () => {
  const name = `zeima_migrate_${process.pid}_${Date.now()}`
  const admin = postgres(ADMIN_URL, { max: 1, onnotice: () => {} })
  const url = new URL(ADMIN_URL)
  url.pathname = `/${name}`
  beforeAll(async () => {
    await admin.unsafe(`create database ${name}`)
  })
  afterAll(async () => {
    await admin.unsafe(`drop database if exists ${name} with (force)`).catch(() => {})
    await admin.end()
  })

  it('migrates an empty database, again without harm, and exits 0', async () => {
    const first = run({ DATABASE_URL: url.toString() })
    expect(first.status, first.stderr).toBe(0)
    const db = postgres(url.toString(), { max: 1, onnotice: () => {} })
    const count = async () => (await db`select count(*)::int as n from drizzle.__drizzle_migrations`)[0]!.n as number
    const n = await count()
    expect(n).toBeGreaterThan(10)
    const again = run({ DATABASE_URL: url.toString() })
    expect(again.status, again.stderr).toBe(0)
    expect(await count()).toBe(n)
    await db.end()
  }, 120_000)

  it('exits non-zero when it cannot reach the database, has no address, or the login password is unusable', () => {
    const bad = new URL(url)
    bad.port = '1' // nothing listens there
    expect(run({ DATABASE_URL: bad.toString() }).status).toBe(1)
    expect(run({}).status).toBe(1)
    // Too short: refused before anything is changed.
    const short = run({ DATABASE_URL: url.toString(), APP_DATABASE_PASSWORD: 'short' })
    expect(short.status).toBe(1)
    expect(short.stderr).toContain('restricted database login')
  }, 120_000)
})
