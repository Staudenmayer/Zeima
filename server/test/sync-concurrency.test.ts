// Pushes into different workspaces side by side (SYNC_PARALLEL_PUSH), the locks around them, the usage counter and the
// replica count that divides the rate limits. Real PostgreSQL, several apps on one database (see pg.ts).

import { randomBytes, randomUUID } from 'node:crypto'
import { cp, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { and, eq, sql } from 'drizzle-orm'
import { migrate } from 'drizzle-orm/postgres-js/migrator'
import postgres from 'postgres'
import { afterAll, beforeAll, describe, expect, it } from 'vitest'
import type { App, AppOptions } from '../src/app.ts'
import type { Config } from '../src/config.ts'
import { connect, type Db, MIGRATIONS, migrateDb, schema, withUser } from '../src/db/index.ts'
import { lockWorkspace, PUSH_ORDER_LOCK } from '../src/db/locks.ts'
import { reconcileOrganization } from '../src/modules/orgs/reconcile.ts'
import { deleteOrganization, ensureOrgWorkspace } from '../src/modules/orgs/service.ts'
import { WORKSPACE_LIMITS } from '../src/modules/sync/routes.ts'
import { gracefulShutdown } from '../src/shutdown.ts'
import { FakeKeycloak } from './fake-keycloak.ts'
import { syncMirror, testApp, token } from './helpers.ts'
import { createTestDatabase, reachable, testDatabaseName } from './pg.ts'

const id = (n: number) => `00000000-0000-4000-8000-${String(n).padStart(12, '0')}`
const hlc = (wall: number) => `${String(wall).padStart(15, '0')}-000000-a`
const DEVICE = id(900)

type Change = { table: string; rowId: string; op: 'upsert' | 'delete'; hlc: string; fields?: Record<string, unknown> }
type Pulled = { workspaceId: string; table: string; rowId: string; fields: Record<string, unknown>; deleted: string | null }

const upsert = (rowId: string, h: number, fields: Record<string, unknown>, table = 'project'): Change => ({ table, rowId, op: 'upsert', hlc: hlc(h), fields })

function gate() {
  let open!: () => void
  const opened = new Promise<void>((resolve) => (open = resolve))
  return { opened, open }
}
const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms))

describe.skipIf(!(await reachable()))('sync under concurrency', () => {
  let database: Awaited<ReturnType<typeof createTestDatabase>>
  /** A pool large enough that concurrent requests really run side by side (createTestDatabase's has 4). */
  let pool: ReturnType<typeof connect>
  let db: Db
  const apps: App[] = []

  beforeAll(async () => {
    database = await createTestDatabase()
    pool = connect(database.url, { onnotice: () => {}, max: 20 })
    db = pool.db
  })
  afterAll(async () => {
    for (const app of apps) await app.close()
    await pool?.client.end()
    await database?.drop()
  })

  const start = async (parallel: boolean, options: AppOptions = {}, config: Partial<Config> = {}) => {
    const app = await testApp({ db, ...options }, { rateLimitPerMinute: 100_000, syncParallelPush: parallel, ...config })
    apps.push(app)
    return app
  }

  const bearer = async (sub: string, groups: string[] = []) => ({ authorization: `Bearer ${await token({ sub, email: `${sub}@example.test`, groups })}` })
  /** A new person with `n` personal workspaces. */
  const person = async (app: App, n: number) => {
    const user = randomUUID()
    const headers = await bearer(user)
    const workspaces: string[] = []
    for (let i = 0; i < n; i++) {
      const ws = randomUUID()
      const res = await app.inject({ method: 'POST', url: '/v1/workspaces', headers, payload: { id: ws, name: `w${i}` } })
      expect(res.statusCode).toBe(200)
      workspaces.push(ws)
    }
    return { user, headers, workspaces }
  }
  const push = (app: App, headers: Record<string, string>, workspaceId: string, changes: Change[]) =>
    app.inject({ method: 'POST', url: '/v1/sync/push', headers, payload: { workspaceId, deviceId: DEVICE, changes } })
  const pull = async (app: App, headers: Record<string, string>, cursor = 0, limit = 500) => {
    const res = await app.inject({ url: `/v1/sync/pull?cursor=${cursor}&limit=${limit}`, headers })
    expect(res.statusCode, res.body).toBe(200)
    return res.json() as { rows: Pulled[]; cursor: number; more: boolean }
  }

  const query = async <T>(q: ReturnType<typeof sql>) => (await db.execute(q)) as unknown as T[]
  const unstamped = async () => Number((await query<{ n: number }>(sql`select count(*)::int as n from sync_row where seq = 0`))[0]!.n)
  const lastSeq = async () => Number((await query<{ v: string }>(sql`select last_value as v from sync_seq`))[0]!.v)
  /** The counter equals a fresh aggregate of the rows, workspace by workspace, and nothing is counted for the gone. */
  const expectUsageExact = async () => {
    const counted = await query(sql`select workspace_id, rows::text, bytes::text from sync_usage where rows <> 0 or bytes <> 0 order by workspace_id`)
    const fresh = await query(sql`select workspace_id, count(*)::text as rows, sum(pg_column_size(fields))::text as bytes from sync_row group by workspace_id order by workspace_id`)
    expect([...counted]).toEqual([...fresh])
  }

  /** Waits until some backend of this database waits for a lock. */
  const someoneWaits = async (n = 1) => {
    for (let i = 0; i < 400; i++) {
      const [row] = await query<{ n: number }>(sql`select count(*)::int as n from pg_stat_activity where datname = current_database() and wait_event_type = 'Lock'`)
      if (row!.n >= n) return
      await sleep(10)
    }
    throw new Error('nobody waits for a lock')
  }

  it('lets a push into one workspace complete while a push into another is stuck (regression: one lock for all)', async () => {
    const app = await start(true)
    const { headers, workspaces } = await person(app, 2)
    const [w1, w2] = workspaces as [string, string]
    const row = randomUUID()
    expect((await push(app, headers, w1, [upsert(row, 1, { name: 'a' })])).statusCode).toBe(200)
    const holder = postgres(database.url, { max: 1, onnotice: () => {} })
    const release = gate()
    const holding = holder.begin(async (tx) => {
      await tx`select 1 from sync_row where workspace_id = ${w1} and row_id = ${row} for update`
      await release.opened
    })
    let stuck: ReturnType<typeof push> | undefined
    try {
      await sleep(100)
      stuck = push(app, headers, w1, [upsert(row, 2, { name: 'b' })]).then((r) => r)
      await someoneWaits()
      expect((await push(app, headers, w2, [upsert(randomUUID(), 3, { name: 'other' })])).statusCode).toBe(200)
    } finally {
      release.open()
      await holding
      await holder.end()
    }
    expect((await stuck!).statusCode).toBe(200)
  }, 30_000)

  it('numbers rows last: a pull during a paused push misses nothing afterwards', async () => {
    const reached = gate()
    const release = gate()
    let paused = ''
    const app = await start(true, {
      syncBeforeStamp: async (ws) => {
        if (ws !== paused) return
        reached.open()
        await release.opened
      },
    })
    const { headers, workspaces } = await person(app, 2)
    const [w1, w2] = workspaces as [string, string]
    const old = randomUUID(), added = randomUUID(), other = randomUUID()
    await push(app, headers, w1, [upsert(old, 1, { name: 'old' })])
    const { cursor } = await pull(app, headers)

    paused = w1
    const before = await lastSeq()
    const first = push(app, headers, w1, [upsert(added, 2, { name: 'new' }), upsert(old, 2, { name: 'changed' })]).then((r) => r)
    await reached.opened
    // Nothing was drawn from the sequence yet, by the insert (written with seq = 0, not the default) or the update.
    expect(await lastSeq()).toBe(before)
    expect((await push(app, headers, w2, [upsert(other, 3, { name: 'meanwhile' })])).statusCode).toBe(200)
    const during = await pull(app, headers, cursor)
    expect(during.rows.map((r) => r.rowId)).toEqual([other])
    expect(await unstamped()).toBe(0)

    release.open()
    expect((await first).statusCode).toBe(200)
    const after = await pull(app, headers, during.cursor)
    // In the order they were last written in the batch, with the new state.
    expect(after.rows.map((r) => r.rowId)).toEqual([added, old])
    expect(after.rows[1]!.fields.name).toEqual({ v: 'changed', h: hlc(2) })
    expect(await lastSeq()).toBe(before + 3)
    expect(await unstamped()).toBe(0)
  }, 30_000)

  it.each([true, false])('numbers the rows of a batch in the order of their last change (parallel: %s)', async (parallel) => {
    const app = await start(parallel)
    const { headers, workspaces: [ws] } = await person(app, 1)
    const [a, b, c] = ['f0000000-0000-4000-8000-00000000000a', randomUUID(), randomUUID()]
    // The same row spelled in two ways counts once.
    const res = await push(app, headers, ws!.toUpperCase(), [upsert(a, 1, { name: 'a' }), upsert(b, 1, { name: 'b' }), upsert(c, 1, { name: 'c' }), upsert(a.toUpperCase(), 2, { name: 'a2' })])
    expect(res.statusCode, res.body).toBe(200)
    expect((await pull(app, headers)).rows.map((r) => r.rowId)).toEqual([b, c, a])
    // Nothing applied: nothing numbered.
    const before = await lastSeq()
    expect((await push(app, headers, ws!, [upsert(b, 0, { name: 'stale' })])).json().results).toEqual([{ status: 'ignored' }])
    expect(await lastSeq()).toBe(before)
    await db.delete(schema.syncRow).where(eq(schema.syncRow.workspaceId, ws!))
  })

  it.each([true, false])('leaves no committed row without its number, applied or refused (parallel: %s)', async (parallel) => {
    const app = await start(parallel)
    const { headers, workspaces: [ws] } = await person(app, 1)
    const row = randomUUID()
    const batches = [[upsert(row, 2, { name: 'a' })], [upsert(row, 3, { name: 'b' }), upsert(randomUUID(), 3, { name: 'c' })], [upsert(row, 1, { name: 'stale' })], [{ table: 'project', rowId: row, op: 'delete' as const, hlc: hlc(4) }]]
    for (const batch of batches) {
      expect((await push(app, headers, ws!, batch)).statusCode).toBe(200)
      expect(await unstamped()).toBe(0)
    }
  })

  it('numbers a stray unnumbered row along with a push instead of failing every push after it', async () => {
    const app = await start(true)
    const { headers, workspaces: [ws] } = await person(app, 1)
    const stray = randomUUID(), mine = randomUUID()
    // No push leaves such a row behind; written past the API.
    await db.insert(schema.syncRow).values({ workspaceId: ws!, tableName: 'project', rowId: stray, fields: {}, seq: 0 })
    expect((await push(app, headers, ws!, [upsert(mine, 1, { name: 'x' })])).statusCode).toBe(200)
    expect((await pull(app, headers)).rows.map((r) => r.rowId)).toEqual([mine, stray])
    expect(await unstamped()).toBe(0)
  })

  it('fails a push whose own row was not numbered', async () => {
    const app = await start(true)
    const { headers, workspaces: [ws] } = await person(app, 1)
    const mine = randomUUID()
    // A database trigger that quietly keeps the numbering from reaching one row.
    await db.execute(sql.raw(`create function test_skip() returns trigger language plpgsql as $$ begin if old.row_id = '${mine}' and new.seq <> 0 then return null; end if; return new; end $$`))
    await db.execute(sql`create trigger test_skip before update on sync_row for each row execute function test_skip()`)
    try {
      expect((await push(app, headers, ws!, [upsert(mine, 1, { name: 'x' })])).statusCode).toBe(500)
      expect(await db.select().from(schema.syncRow).where(eq(schema.syncRow.rowId, mine))).toEqual([])
    } finally {
      await db.execute(sql`drop trigger test_skip on sync_row`)
      await db.execute(sql`drop function test_skip`)
    }
  })

  it('locks one workspace only: another whose id hashes alike is not held up', async () => {
    // Two ids with the same 32-bit hash, which anybody could search for to hold up another person's pushes.
    const [pair] = await query<{ a: string; b: string }>(sql`
      with ids as (select ('00000000-0000-4000-8000-' || lpad(to_hex(g), 12, '0'))::uuid as id from generate_series(1, 400000) g)
      select (array_agg(id::text))[1] as a, (array_agg(id::text))[2] as b from ids group by hashtext(id::text) having count(*) > 1 limit 1`)
    expect(pair).toBeDefined()
    const reached = gate()
    const release = gate()
    const app = await start(true, {
      syncBeforeStamp: async (ws) => {
        if (ws !== pair!.b) return
        reached.open()
        await release.opened
      },
    })
    const victim = await person(app, 0), other = await person(app, 0)
    for (const [who, ws] of [[victim, pair!.a], [other, pair!.b]] as const) {
      expect((await app.inject({ method: 'POST', url: '/v1/workspaces', headers: who.headers, payload: { id: ws, name: 'w' } })).statusCode).toBe(200)
    }
    const stuck = push(app, other.headers, pair!.b, [upsert(randomUUID(), 1, { name: 'held' })]).then((r) => r)
    await reached.opened
    try {
      expect((await push(app, victim.headers, pair!.a, [upsert(randomUUID(), 1, { name: 'x' })])).statusCode).toBe(200)
    } finally {
      release.open()
    }
    expect((await stuck).statusCode).toBe(200)
  }, 30_000)

  it('does not let anybody lock a workspace they cannot see', async () => {
    const app = await start(true)
    const { user, workspaces: [ws] } = await person(app, 1)
    const as = (userId: string) => withUser(db, { userId, orgIds: [] }, (tx) => lockWorkspace(tx, ws!))
    expect(await as(user)).toBe(true)
    expect(await as(randomUUID())).toBe(false)
  })

  /** Eight pushers into four workspaces through `targets` while a puller follows; what it ends with is what is stored. */
  const stress = async (targets: App[]) => {
    const reader = targets[0]!
    const { headers, workspaces } = await person(reader, 4)
    const rows = workspaces.map(() => Array.from({ length: 6 }, () => randomUUID()))
    const seen = new Map<string, { fields: unknown; deleted: string | null }>()
    let cursor = 0
    let pulls = 0
    let done = false
    const take = async (app: App) => {
      const page = await pull(app, headers, cursor, 7)
      pulls++
      expect(page.cursor).toBeGreaterThanOrEqual(cursor)
      cursor = page.cursor
      for (const r of page.rows) seen.set(`${r.workspaceId}|${r.table}|${r.rowId}`, { fields: r.fields, deleted: r.deleted })
      return page.more
    }
    const puller = (async () => {
      while (!done) {
        if (pulls < 300) await take(targets[pulls % targets.length]!)
        expect(await unstamped()).toBe(0)
        await sleep(5)
      }
    })()
    let clock = 100
    const pusher = async (p: number) => {
      const app = targets[p % targets.length]!
      for (let i = 0; i < 12; i++) {
        const w = (p + i * 3) % workspaces.length
        const changes = [0, 1, 2].map((k) => upsert(rows[w]![(p + i + k * 2) % 6]!, ++clock, { name: `${p}-${i}-${k}` }))
        for (let attempt = 0; ; attempt++) {
          const res = await push(app, headers, workspaces[w]!, changes)
          if (res.statusCode === 200) break
          // Busy is the only answer that may be tried again; a deadlock would be a 500.
          expect(res.statusCode, res.body).toBe(503)
          expect(attempt).toBeLessThan(2)
        }
      }
    }
    try {
      await Promise.all(Array.from({ length: 8 }, (_, p) => pusher(p)))
    } finally {
      done = true
      await puller
    }
    while (await take(reader)) {}
    const stored = await db.select().from(schema.syncRow).where(sql`${schema.syncRow.workspaceId} in ${workspaces}`)
    expect(seen.size).toBe(stored.length)
    for (const r of stored) expect(seen.get(`${r.workspaceId}|${r.tableName}|${r.rowId}`)).toEqual({ fields: r.fields, deleted: r.deleted })
    expect(new Set(stored.map((r) => r.seq)).size).toBe(stored.length)
    expect(await unstamped()).toBe(0)
    await expectUsageExact()
  }

  it('loses no change with 8 pushers, 4 workspaces and a puller that keeps going', async () => {
    await stress([await start(true)])
  }, 60_000)

  it('loses no change and does not deadlock with parallel and one-at-a-time replicas on one database', async () => {
    await stress([await start(false), await start(true)])
  }, 60_000)

  it('keeps sync_seq at CACHE 1', async () => {
    expect((await query<{ c: string }>(sql`select cache_size::text as c from pg_sequences where sequencename = 'sync_seq'`))[0]!.c).toBe('1')
  })

  describe('an organization that changes under pushes', () => {
    const setUp = async (kc: FakeKeycloak, app: App) => {
      const org = randomUUID(), owner = randomUUID(), member = randomUUID()
      await db.insert(schema.organization).values({ id: org, name: 'Race', createdAt: 1 })
      const ownerGroups = [`/orgs/${org}/roles/owner`]
      const memberGroups = [`/orgs/${org}/roles/member`]
      await syncMirror(db, owner, ownerGroups)
      await syncMirror(db, member, memberGroups)
      const ws = await ensureOrgWorkspace(db, org, 'Race')
      kc.members = []
      const ownerHeaders = await bearer(owner, ownerGroups)
      const memberHeaders = await bearer(member, memberGroups)
      const pushes = () =>
        Array.from({ length: 6 }, (_, i) => push(app, memberHeaders, ws, [upsert(randomUUID(), 10 + i, { userId: member, startAt: 1, endAt: 2 }, 'time_entry')]).then((r) => r))
      return { org, owner, member, ws, ownerHeaders, memberHeaders, pushes }
    }

    it.each([true, false])('keeps what was committed of a member removed during their pushes, and nothing after (parallel: %s)', async (parallel) => {
      const kc = new FakeKeycloak()
      const app = await start(parallel, { keycloakAdmin: kc })
      for (let round = 0; round < 6; round++) {
        const o = await setUp(kc, app)
        const early = o.pushes()
        if (round % 2) await sleep(round * 3)
        const removal = app.inject({ method: 'DELETE', url: `/v1/orgs/${o.org}/members/${o.member}`, headers: o.ownerHeaders })
        const late = o.pushes()
        const [removed, ...results] = await Promise.all([removal, ...early, ...late])
        expect(removed.statusCode, removed.body).toBe(204)
        for (const r of results) expect([200, 403, 503], r.body).toContain(r.statusCode)
        // Their times stay for auditing: one row per push that was accepted before the removal.
        expect((await db.select().from(schema.syncRow).where(eq(schema.syncRow.workspaceId, o.ws))).filter((r) => r.tableName !== 'absence_type').length).toBe(results.filter((r) => r.statusCode === 200).length)
        await expectUsageExact()
        expect((await push(app, o.memberHeaders, o.ws, [upsert(randomUUID(), 99, { userId: o.member, startAt: 1, endAt: 2 }, 'time_entry')])).statusCode).toBeOneOf([403, 404])
      }
    }, 60_000)

    it.each([true, false])('is deleted during pushes without a deadlock or leftovers (parallel: %s)', async (parallel) => {
      const kc = new FakeKeycloak()
      const app = await start(parallel, { keycloakAdmin: kc })
      for (let round = 0; round < 6; round++) {
        const o = await setUp(kc, app)
        const early = o.pushes()
        if (round % 2) await sleep(round * 3)
        const deletion = app.inject({ method: 'DELETE', url: `/v1/orgs/${o.org}`, headers: o.ownerHeaders })
        const late = o.pushes()
        const [deleted, ...results] = await Promise.all([deletion, ...early, ...late])
        expect(deleted.statusCode, deleted.body).toBe(204)
        for (const r of results) expect([200, 403, 404, 503], r.body).toContain(r.statusCode)
        const left = await query<{ n: number }>(sql`select (select count(*) from sync_row where workspace_id = ${o.ws})::int
          + (select count(*) from sync_usage where workspace_id = ${o.ws})::int + (select count(*) from workspace where id = ${o.ws})::int as n`)
        expect(left[0]!.n).toBe(0)
      }
    }, 60_000)

    it.each(['removal', 'check', 'deletion'] as const)('goes on while the push lock is held elsewhere: %s', async (what) => {
      const kc = new FakeKeycloak()
      const app = await start(true, { keycloakAdmin: kc })
      const o = await setUp(kc, app)
      kc.members = [{ id: o.owner, email: 'o@example.test', name: 'o', enabled: true }]
      kc.roles = { owner: [o.owner], admin: [], manager: [], member: [] }
      const holder = postgres(database.url, { max: 1, onnotice: () => {} })
      const release = gate()
      const holding = holder.begin(async (tx) => {
        await tx`select pg_advisory_xact_lock(${PUSH_ORDER_LOCK})`
        await release.opened
      })
      try {
        await sleep(100)
        const run = {
          removal: async () => expect((await app.inject({ method: 'DELETE', url: `/v1/orgs/${o.org}/members/${o.member}`, headers: o.ownerHeaders })).statusCode).toBe(204),
          check: async () => expect((await reconcileOrganization(db, kc, o.org, { lockTimeoutMs: 1_000 })).removedMembers).toBe(1),
          deletion: () => deleteOrganization(db, o.org),
        }
        await run[what]()
      } finally {
        release.open()
        await holding
        await holder.end()
      }
    }, 30_000)

    it('keeps a removal waiting until a push into the workspace has committed', async () => {
      const kc = new FakeKeycloak()
      const reached = gate()
      const release = gate()
      let paused = ''
      const app = await start(true, {
        keycloakAdmin: kc,
        syncBeforeStamp: async (ws) => {
          if (ws !== paused) return
          reached.open()
          await release.opened
        },
      })
      const o = await setUp(kc, app)
      paused = o.ws
      const pushed = push(app, o.memberHeaders, o.ws, [upsert(randomUUID(), 1, { userId: o.member, startAt: 1, endAt: 2 }, 'time_entry')]).then((r) => r)
      await reached.opened
      const removal = app.inject({ method: 'DELETE', url: `/v1/orgs/${o.org}/members/${o.member}`, headers: o.ownerHeaders }).then((r) => r)
      try {
        await someoneWaits()
      } finally {
        release.open()
      }
      expect((await pushed).statusCode).toBe(200)
      expect((await removal).statusCode).toBe(204)
      expect((await db.select().from(schema.syncRow).where(eq(schema.syncRow.workspaceId, o.ws))).filter((r) => r.tableName !== 'absence_type').length).toBe(1)
    }, 30_000)

    it('is deleted while a check with a leaver and a turned-away newcomer waits, without a deadlock', async () => {
      const kc = new FakeKeycloak()
      const o = await setUp(kc, await start(true, { keycloakAdmin: kc }))
      const newcomer = randomUUID()
      kc.members = [
        { id: o.owner, email: 'o@example.test', name: 'o', enabled: true },
        { id: newcomer, email: 'n@example.test', name: 'n', enabled: true },
      ]
      kc.roles = { owner: [o.owner], admin: [], manager: [], member: [] }
      const holder = postgres(database.url, { max: 1, onnotice: () => {} })
      const release = gate()
      const holding = holder.begin(async (tx) => {
        await tx`select 1 from workspace where id = ${o.ws} for no key update`
        await release.opened
      })
      const outcome = (p: Promise<unknown>) => p.then(() => 'done', (err) => String((err as { cause?: { code?: string } }).cause?.code ?? (err as { code?: string }).code ?? err))
      let deletion: Promise<string>, check: Promise<string>
      try {
        await sleep(100)
        // The deletion queues for the workspace lock first, the check behind it.
        deletion = outcome(deleteOrganization(db, o.org))
        await someoneWaits(1)
        check = outcome(reconcileOrganization(db, kc, o.org, { seatLimit: async () => 1 }))
        await someoneWaits(2)
      } finally {
        release.open()
        await holding
        await holder.end()
      }
      expect(await deletion!).toBe('done')
      // The check finds its organization gone (it may fail and be retried), but not in a deadlock.
      expect(await check!).not.toContain('40P01')
      expect(await db.select().from(schema.organization).where(eq(schema.organization.id, o.org))).toEqual([])
    }, 30_000)
  })

  describe('the usage counter', () => {
    it('stays equal to the rows through pushes, updates, large values and deletions', async () => {
      const kc = new FakeKeycloak()
      const app = await start(true, { keycloakAdmin: kc })
      const { headers, workspaces: [ws] } = await person(app, 1)
      const small = randomUUID(), packed = randomUUID(), random = randomUUID()
      const noise = () => randomBytes(30_000).toString('base64')
      const ok = async (changes: Change[]) => {
        const res = await push(app, headers, ws!, changes)
        expect(res.json().results, res.body).toEqual(changes.map(() => ({ status: 'applied' })))
        await expectUsageExact()
      }
      // Short, compressed in place, and moved out of line (TOAST).
      await ok([upsert(small, 1, { name: 's' }), upsert(packed, 1, { blob: { text: 'x'.repeat(60_000) } }), upsert(random, 1, { blob: { text: noise() }, more: { text: noise() } })])
      await ok([upsert(small, 2, { blob: { text: noise() } }), upsert(packed, 2, { name: 'renamed' }), upsert(random, 2, { name: 'renamed' })])
      await ok([upsert(random, 3, { blob: { text: 'y' }, more: null }), upsert(small, 3, { blob: { text: 'z'.repeat(50_000) } })])
      await ok([{ table: 'project', rowId: packed, op: 'delete', hlc: hlc(4) }])
      // Many rows in one statement, an upsert that updates, a change of the number alone, and a delete.
      const many = Array.from({ length: 40 }, (_, i) => ({ workspaceId: ws!, tableName: 'tag', rowId: randomUUID(), fields: { n: { v: i % 2 ? noise() : 'x'.repeat(i * 300), h: '1' } } }))
      await db.insert(schema.syncRow).values(many)
      await expectUsageExact()
      await db.insert(schema.syncRow).values(many.map((r) => ({ ...r, fields: { n: { v: 'again', h: '2' } } }))).onConflictDoUpdate({ target: [schema.syncRow.workspaceId, schema.syncRow.tableName, schema.syncRow.rowId], set: { fields: sql`excluded.fields` } })
      await expectUsageExact()
      await db.update(schema.syncRow).set({ seq: sql`nextval('sync_seq')` }).where(eq(schema.syncRow.workspaceId, ws!))
      await expectUsageExact()
      await db.delete(schema.syncRow).where(and(eq(schema.syncRow.workspaceId, ws!), eq(schema.syncRow.tableName, 'tag')))
      await expectUsageExact()

      const org = randomUUID(), member = randomUUID()
      await db.insert(schema.organization).values({ id: org, name: 'Count', createdAt: 1 })
      await syncMirror(db, member, [`/orgs/${org}/roles/member`])
      const orgWs = await ensureOrgWorkspace(db, org, 'Count')
      const memberHeaders = await bearer(member, [`/orgs/${org}/roles/member`])
      const entry = upsert(randomUUID(), 1, { userId: member, startAt: 1, endAt: 2, blob: { text: noise() } }, 'time_entry')
      expect((await push(app, memberHeaders, orgWs, [entry])).json().results).toEqual([{ status: 'applied' }])
      await expectUsageExact()
      expect((await push(app, memberHeaders, orgWs, [{ ...entry, rowId: randomUUID() }])).statusCode).toBe(200)
      await deleteOrganization(db, org)
      await expectUsageExact()
      expect(await db.select().from(schema.syncUsage).where(eq(schema.syncUsage.workspaceId, orgWs))).toEqual([])
    }, 60_000)

    it('goes with its workspace even when the rows are deleted by a cascade', async () => {
      const app = await start(true)
      const { headers, workspaces: [ws] } = await person(app, 1)
      await push(app, headers, ws!, [upsert(randomUUID(), 1, { name: 'a' })])
      await db.transaction(async (tx) => {
        await tx.execute(sql`alter table sync_row drop constraint sync_row_workspace_id_workspace_id_fk`)
        await tx.execute(sql`alter table sync_row add constraint test_cascade foreign key (workspace_id) references workspace(id) on delete cascade not valid`)
        await tx.execute(sql`delete from workspace where id = ${ws!}`)
        await tx.execute(sql`alter table sync_row drop constraint test_cascade`)
        await tx.execute(sql`alter table sync_row add constraint sync_row_workspace_id_workspace_id_fk foreign key (workspace_id) references workspace(id)`)
      })
      await expectUsageExact()
    })

    it('is readable only through sync_usage_of, for workspaces the caller can see', async () => {
      const app = await start(true)
      const ada = await person(app, 1)
      await push(app, ada.headers, ada.workspaces[0]!, [upsert(randomUUID(), 1, { name: 'a' })])
      const usage = (user: string) => withUser(db, { userId: user, orgIds: [] }, async (tx) => (await tx.execute(sql`select rows::int as rows from sync_usage_of(${ada.workspaces[0]!})`)) as unknown as { rows: number }[])
      expect([...(await usage(ada.user))]).toEqual([{ rows: 1 }])
      expect([...(await usage(randomUUID()))]).toEqual([])
      for (const table of ['sync_usage', 'replica_heartbeat']) {
        await expect(withUser(db, { userId: ada.user, orgIds: [] }, (tx) => tx.execute(sql`select 1 from ${sql.identifier(table)}`))).rejects.toMatchObject({ cause: { code: '42501' } })
      }
    })

    it.each([true, false])('stops concurrent pushes at the limit of a full workspace (parallel: %s)', async (parallel) => {
      const app = await start(parallel)
      const { headers, workspaces: [ws] } = await person(app, 1)
      await push(app, headers, ws!, [upsert(randomUUID(), 1, { name: 'a' })])
      const limit = WORKSPACE_LIMITS.personal.rows
      WORKSPACE_LIMITS.personal.rows = 2
      try {
        const results = await Promise.all(Array.from({ length: 6 }, (_, i) => push(app, headers, ws!, [upsert(randomUUID(), 2 + i, { name: 'n' })])))
        const outcomes = results.map((r) => r.json().results[0].reason ?? r.json().results[0].status).sort()
        expect(outcomes).toEqual(['applied', ...Array(5).fill('workspace_full')])
      } finally {
        WORKSPACE_LIMITS.personal.rows = limit
      }
    })

    it('is filled by the migration from the rows already there', async () => {
      // The migrations of the release before, some rows, then the rest.
      const folder = await mkdtemp(join(tmpdir(), 'zeima-migrations-'))
      const admin = postgres(database.url, { max: 1, onnotice: () => {} })
      const name = testDatabaseName('backfill')
      await admin.unsafe(`create database ${name}`)
      const url = new URL(database.url)
      url.pathname = `/${name}`
      const old = connect(url.toString(), { onnotice: () => {}, max: 2 })
      try {
        await cp(MIGRATIONS, folder, { recursive: true })
        const journal = JSON.parse(await readFile(join(folder, 'meta/_journal.json'), 'utf8')) as { entries: { tag: string }[] }
        journal.entries = journal.entries.slice(0, journal.entries.findIndex((e) => e.tag === '0020_sync_scaling'))
        await writeFile(join(folder, 'meta/_journal.json'), JSON.stringify(journal))
        await migrate(old.db, { migrationsFolder: folder })
        const ws = randomUUID()
        await old.client`insert into kc_user (id, email) values (${ws}, 'b@example.test')`
        await old.client`insert into workspace (id, kind, owner_id, name, created_at, updated_at, hlc, origin_device) values (${ws}, 'personal', ${ws}, 'b', 1, 1, 'h', ${ws})`
        await old.client`insert into sync_row (workspace_id, table_name, row_id, fields) select ${ws}, 'tag', gen_random_uuid(), jsonb_build_object('n', repeat('x', g * 500)) from generate_series(1, 20) g`
        await migrateDb(old.db)
        const [counted] = await old.client`select rows::int as rows, bytes::int as bytes from sync_usage where workspace_id = ${ws}`
        const [fresh] = await old.client`select count(*)::int as rows, sum(pg_column_size(fields))::int as bytes from sync_row where workspace_id = ${ws}`
        expect(counted).toEqual(fresh)
        expect(counted!.rows).toBe(20)
      } finally {
        await old.client.end()
        await admin.end()
        await rm(folder, { recursive: true, force: true })
      }
    }, 60_000)
  })

  describe('the replica heartbeat', () => {
    const rows = async () => Number((await query<{ n: number }>(sql`select count(*)::int as n from replica_heartbeat`))[0]!.n)
    const limitOf = async (app: App) => Number((await app.inject('/.well-known/zeima-server')).headers['x-ratelimit-limit'])
    const replica = (config: Partial<Config> = {}, options: AppOptions = {}) => start(true, options, { rateLimitPerMinute: 300, rateLimitReplicaDivisorSet: false, ...config })

    it('divides the limits by the replicas that are alive', async () => {
      await db.delete(schema.replicaHeartbeat)
      const a = await replica()
      expect(a.replicas.divisor()).toBe(1)
      await a.replicas.beat()
      expect(await limitOf(a)).toBe(300)
      const b = await replica()
      await b.replicas.beat()
      await a.replicas.beat()
      expect([a.replicas.divisor(), b.replicas.divisor()]).toEqual([2, 2])
      expect(await limitOf(a)).toBe(150)
      // One that stopped renewing ages out and is pruned.
      await db.insert(schema.replicaHeartbeat).values({ id: randomUUID(), seenAt: new Date(Date.now() - 60_000) })
      await a.replicas.beat()
      expect(a.replicas.divisor()).toBe(2)
      expect(await rows()).toBe(2)
      // Draining removes the row at once; its own limits stay.
      await gracefulShutdown(b, { drainMs: 0 })
      expect(await rows()).toBe(1)
      expect(b.replicas.divisor()).toBe(2)
      await b.replicas.beat()
      expect(await rows()).toBe(1)
      await a.replicas.beat()
      expect(await limitOf(a)).toBe(300)
    })

    it('divides the per-account budgets as well', async () => {
      await db.delete(schema.replicaHeartbeat)
      const a = await replica()
      const { headers } = await person(a, 0)
      await db.execute(sql`insert into replica_heartbeat (id) select gen_random_uuid() from generate_series(1, 599)`)
      await a.replicas.beat()
      expect(a.replicas.divisor()).toBe(600)
      await db.delete(schema.replicaHeartbeat)
      // 600 pulls a minute divided by 600.
      expect((await a.inject({ url: '/v1/sync/pull', headers, remoteAddress: '10.0.0.1' })).statusCode).toBe(200)
      const second = await a.inject({ url: '/v1/sync/pull', headers, remoteAddress: '10.0.0.2' })
      expect(second.statusCode).toBe(429)
      expect(second.json().code).toBe('quota_exceeded')
    })

    it('uses RATE_LIMIT_REPLICA_DIVISOR when it is set, and until a first count succeeds', async () => {
      await db.delete(schema.replicaHeartbeat)
      const pinned = await replica({ rateLimitReplicaDivisor: 5, rateLimitReplicaDivisorSet: true })
      await pinned.replicas.beat()
      expect(pinned.replicas.divisor()).toBe(5)

      const broken = connect(database.url, { onnotice: () => {}, max: 1 })
      await broken.client.end()
      const never = await replica({ rateLimitReplicaDivisor: 3 }, { db: broken.db })
      await never.replicas.beat()
      expect(never.replicas.divisor()).toBe(3)
    })

    it('keeps the last good count while counting fails', async () => {
      await db.delete(schema.replicaHeartbeat)
      await db.execute(sql`insert into replica_heartbeat (id) values (gen_random_uuid())`)
      const own = connect(database.url, { onnotice: () => {}, max: 1 })
      const app = await replica({}, { db: own.db })
      await app.replicas.beat()
      expect(app.replicas.divisor()).toBe(2)
      await own.client.end()
      await app.replicas.beat()
      expect(app.replicas.divisor()).toBe(2)
    })

    it('beats by itself when started, and keeps its count while the database hangs', async () => {
      await db.delete(schema.replicaHeartbeat)
      const app = await replica({ rateLimitReplicaDivisor: 7 }, { heartbeatTiming: { autostart: true, beatMs: 20, aliveMs: 300 } })
      await app.ready()
      for (let i = 0; i < 100 && app.replicas.divisor() !== 1; i++) await sleep(10)
      expect(app.replicas.divisor()).toBe(1)
      await sleep(400)
      expect(app.replicas.divisor()).toBe(1)
      const holder = postgres(database.url, { max: 1, onnotice: () => {} })
      await holder.begin(async (tx) => {
        await tx`lock table replica_heartbeat in access exclusive mode`
        await sleep(500)
        expect(app.replicas.divisor()).toBe(1)
      })
      await holder.end()
    })
  })
})
