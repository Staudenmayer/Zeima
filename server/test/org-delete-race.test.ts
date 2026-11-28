// An organization deleted while something else changes it: one waits for the other, and nobody runs into a row that is
// gone (a foreign key error, answered as 500). Real PostgreSQL.

import { randomUUID } from 'node:crypto'
import { eq, sql } from 'drizzle-orm'
import { afterAll, beforeAll, describe, expect, it } from 'vitest'
import type { App } from '../src/app.ts'
import { connect, type Db, migrateDb, schema } from '../src/db/index.ts'
import { reconcileOrganization } from '../src/modules/orgs/reconcile.ts'
import { deleteOrganization, ensureOrgWorkspace, withOwnerLock } from '../src/modules/orgs/service.ts'
import { FakeKeycloak } from './fake-keycloak.ts'
import { syncMirror, testApp, token } from './helpers.ts'
import { createTestDatabase, reachable } from './pg.ts'

function gate() {
  let open!: () => void
  const opened = new Promise<void>((resolve) => (open = resolve))
  return { opened, open }
}
const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms))

describe.skipIf(!(await reachable()))('deleting an organization while it is being changed', () => {
  let database: Awaited<ReturnType<typeof createTestDatabase>>
  let pool: ReturnType<typeof connect>
  let db: Db
  const apps: App[] = []

  beforeAll(async () => {
    database = await createTestDatabase()
    pool = connect(database.url, { onnotice: () => {}, max: 12 })
    db = pool.db
  })
  afterAll(async () => {
    for (const app of apps) await app.close()
    await pool?.client.end()
    await database?.drop()
  })

  /** Waits until `count` are waiting for the organization lock; `latest`, the one expected to join them, must not end first. */
  async function untilQueued(org: string, count: number, latest: Promise<unknown>) {
    let ended = false
    const end = () => {
      ended = true
    }
    latest.then(end, end)
    for (;;) {
      // An advisory lock with a bigint key is listed in two halves.
      const [row] = (await db.execute(sql`
        select count(*)::int as n from pg_locks
        where locktype = 'advisory' and not granted and objsubid = 1
          and database = (select oid from pg_database where datname = current_database())
          and ((classid::bigint << 32) | objid::bigint) = hashtext(${`owners:${org}`})::bigint`)) as unknown as { n: number }[]
      if (row!.n >= count) return
      if (ended) throw new Error('ended without waiting for the organization lock')
      await sleep(10)
    }
  }

  async function setUp() {
    const kc = new FakeKeycloak()
    const app = await testApp({ db, keycloakAdmin: kc }, { rateLimitPerMinute: 100_000 })
    apps.push(app)
    const org = randomUUID(), owner = randomUUID(), member = randomUUID()
    await db.insert(schema.organization).values({ id: org, name: 'Race', createdAt: 1 })
    const groups = [`/orgs/${org}/roles/owner`]
    await syncMirror(db, owner, groups)
    await syncMirror(db, member, [`/orgs/${org}/roles/member`])
    await ensureOrgWorkspace(db, org, 'Race')
    kc.members = [
      { id: owner, email: 'o@example.test', name: 'o', enabled: true },
      { id: member, email: 'm@example.test', name: 'm', enabled: true },
    ]
    kc.roles = { owner: [owner], admin: [], manager: [], member: [member] }
    const headers = { authorization: `Bearer ${await token({ sub: owner, groups })}` }
    const call = (method: 'DELETE' | 'POST' | 'GET', url: string, payload?: object) => app.inject({ method, url, headers, ...(payload && { payload }) }).then((r) => r)
    const gone = async () => (await db.select().from(schema.organization).where(eq(schema.organization.id, org))).length === 0
    /** Makes the next call of this Keycloak method wait until released. */
    const hold = <K extends 'removeMember' | 'listMembers' | 'createRole'>(method: K) => {
      const reached = gate(), release = gate()
      const real = (kc[method] as (...args: unknown[]) => Promise<unknown>).bind(kc)
      ;(kc as unknown as Record<string, unknown>)[method] = async (...args: unknown[]) => {
        const result = await real(...args)
        reached.open()
        await release.opened
        return result
      }
      return { reached, release }
    }
    return { kc, app, org, owner, member, call, gone, hold }
  }

  it('waits for a removal under way; both succeed', async () => {
    const o = await setUp()
    const { reached, release } = o.hold('removeMember')
    const removal = o.call('DELETE', `/v1/orgs/${o.org}/members/${o.member}`)
    await reached.opened
    const deletion = o.call('DELETE', `/v1/orgs/${o.org}`)
    await untilQueued(o.org, 1, deletion)
    release.open()
    const [removed, deleted] = await Promise.all([removal, deletion])
    expect([removed.statusCode, deleted.statusCode], `${removed.body} ${deleted.body}`).toEqual([204, 204])
    expect(await o.gone()).toBe(true)
  })

  it('waits for a check against Keycloak under way; neither fails', async () => {
    const o = await setUp()
    o.kc.members.push({ id: randomUUID(), email: 'n@example.test', name: 'n', enabled: true })
    const { reached, release } = o.hold('listMembers')
    const check = reconcileOrganization(db, o.kc, o.org).then(() => 'done', (err) => String(err.cause?.code ?? err))
    await reached.opened
    const deletion = deleteOrganization(db, o.org).then(() => 'done', (err) => String(err.cause?.code ?? err))
    await untilQueued(o.org, 1, deletion)
    release.open()
    expect(await Promise.all([check, deletion])).toEqual(['done', 'done'])
    expect(await o.gone()).toBe(true)
  })

  it('waits for a role being created', async () => {
    const o = await setUp()
    const { reached, release } = o.hold('createRole')
    const creation = o.call('POST', `/v1/orgs/${o.org}/roles`, { name: 'Lead', permissions: {} })
    await reached.opened
    const deletion = o.call('DELETE', `/v1/orgs/${o.org}`)
    await untilQueued(o.org, 1, deletion)
    release.open()
    const [created, deleted] = await Promise.all([creation, deletion])
    expect([created.statusCode, deleted.statusCode], `${created.body} ${deleted.body}`).toEqual([201, 204])
    expect(await o.gone()).toBe(true)
  })

  /** Holds the organization lock, queues `first` and then `second` on it, and lets them run. */
  async function queued<A, B>(org: string, first: () => Promise<A>, second: () => Promise<B>) {
    const release = gate(), held = gate()
    const holder = withOwnerLock(db, org, async () => {
      held.open()
      await release.opened
    })
    await held.opened
    let a: Promise<A>, b: Promise<B>
    try {
      // PostgreSQL grants the lock in the order it was asked for, so the second starts once the first is in the queue.
      a = first()
      await untilQueued(org, 1, a)
      b = second()
      await untilQueued(org, 2, b)
    } finally {
      release.open()
      await holder
    }
    return Promise.all([a, b])
  }

  it.each([
    ['a removal', (o: Awaited<ReturnType<typeof setUp>>) => o.call('DELETE', `/v1/orgs/${o.org}/members/${o.member}`)],
    ['an invitation', (o: Awaited<ReturnType<typeof setUp>>) => o.call('POST', `/v1/orgs/${o.org}/invitations`, { email: 'x@example.test' })],
    ['a new department', (o: Awaited<ReturnType<typeof setUp>>) => o.call('POST', `/v1/orgs/${o.org}/groups`, { name: 'dev' })],
    ['a new role', (o: Awaited<ReturnType<typeof setUp>>) => o.call('POST', `/v1/orgs/${o.org}/roles`, { name: 'Lead', permissions: {} })],
  ])('answers 404 to %s that waited behind the deletion, without calling Keycloak', async (_name, request) => {
    const o = await setUp()
    const [deleted, later] = await queued(o.org, () => o.call('DELETE', `/v1/orgs/${o.org}`), () => request(o))
    expect(deleted.statusCode, deleted.body).toBe(204)
    expect(later.statusCode, later.body).toBe(404)
    expect(o.kc.calls.filter((c) => !JSON.stringify(c).includes('deleteOrganization'))).toEqual([])
  })

  it('keeps the order of the queue when the first is slow to reach the lock', async () => {
    const o = await setUp()
    const [deleted, later] = await queued(
      o.org,
      () => sleep(500).then(() => o.call('DELETE', `/v1/orgs/${o.org}`)),
      () => o.call('POST', `/v1/orgs/${o.org}/roles`, { name: 'Lead', permissions: {} }),
    )
    expect([deleted.statusCode, later.statusCode], `${deleted.body} ${later.body}`).toEqual([204, 404])
  })

  it('lets a check that waited behind the deletion find nothing to do', async () => {
    const o = await setUp()
    const [, result] = await queued(o.org, () => deleteOrganization(db, o.org), () => reconcileOrganization(db, o.kc, o.org))
    expect(result).toMatchObject({ members: 0, removedMembers: 0 })
  })

  it('answers busy while the organization lock is held, and changes nothing', async () => {
    const o = await setUp()
    const release = gate(), held = gate()
    const holder = withOwnerLock(db, o.org, async () => {
      held.open()
      await release.opened
    })
    await held.opened
    try {
      const res = await o.call('DELETE', `/v1/orgs/${o.org}`)
      expect(res.statusCode, res.body).toBe(503)
      expect(res.headers['retry-after']).toBeDefined()
      expect(await o.gone()).toBe(false)
    } finally {
      release.open()
      await holder
    }
  }, 20_000)

  it('does not break a list of workspaces asked for during the deletion', async () => {
    for (let round = 0; round < 8; round++) {
      const o = await setUp()
      const lists = Array.from({ length: 4 }, () => o.call('GET', '/v1/workspaces'))
      const deletion = o.call('DELETE', `/v1/orgs/${o.org}`)
      const [deleted, ...answers] = await Promise.all([deletion, ...lists, o.call('GET', '/v1/workspaces')])
      expect(deleted.statusCode, deleted.body).toBe(204)
      for (const a of answers) expect([200, 403, 503], a.body).toContain(a.statusCode)
      expect(await db.select().from(schema.workspace).where(eq(schema.workspace.orgId, o.org))).toEqual([])
    }
  }, 30_000)

  it('keeps the transactions that wait on purpose under a server that ends idle ones', async () => {
    const o = await setUp()
    const name = new URL(database.url).pathname.slice(1)
    await db.execute(sql.raw(`alter database ${name} set idle_in_transaction_session_timeout = '50ms'`))
    const strict = connect(database.url, { onnotice: () => {}, max: 3 })
    try {
      // Waiting on something outside the database, as with Keycloak.
      await withOwnerLock(strict.db, o.org, async (tx) => {
        await sleep(300)
        await tx.execute(sql`select 1`)
      })
      // The lock of the migrations is idle while they run: here they are held up until well past the limit.
      const blocker = connect(database.url, { onnotice: () => {}, max: 1 })
      const release = gate(), held = gate()
      const holding = blocker.db.transaction(async (tx) => {
        await tx.execute(sql`set local idle_in_transaction_session_timeout = 0`)
        await tx.execute(sql`lock table drizzle.__drizzle_migrations in access exclusive mode`)
        held.open()
        await release.opened
      })
      await held.opened
      const migrating = migrateDb(strict.db)
      await sleep(300)
      release.open()
      await holding
      await migrating
      await blocker.client.end()
    } finally {
      await strict.client.end()
      await db.execute(sql.raw(`alter database ${name} reset idle_in_transaction_session_timeout`))
    }
  }, 20_000)
})
