// Workspaces and sync (SPEC §6).
//
//   GET  /v1/workspaces       the workspaces the caller can use
//   POST /v1/workspaces       create the caller's personal workspace (idempotent)
//   POST /v1/sync/push        send changes; each is merged field by field (src/sync/merge.ts)
//   GET  /v1/sync/pull        rows changed since a cursor, in the workspaces the caller can see
//
// Access is checked twice: row-level security limits every query to the
// caller's workspaces, and the handlers apply the rules in the merge and the
// permission table. Sync state is kept in `sync_row` (see db/schema.ts).
//
// Pushes into one workspace run one after the other (the workspace lock). With
// SYNC_PARALLEL_PUSH (the default) pushes into different workspaces run side by
// side: a push writes its rows with `seq = 0`, which nobody else ever sees, and
// numbers them just before it commits, under the cluster-wide push lock. With
// the setting off it holds that lock for its whole transaction, as before.

import type { FastifyPluginAsyncTypebox } from '@fastify/type-provider-typebox'
import type { FastifyBaseLogger } from 'fastify'
import { and, asc, eq, getTableColumns, gt, inArray, sql } from 'drizzle-orm'
import { Type } from 'typebox'
import { callerOf, type Db, schema, withUser } from '../../db/index.ts'
import { isLockTimeout, lockPushOrder, lockWorkspace } from '../../db/locks.ts'

/** How long a push waits for the cluster-wide push lock. */
const PUSH_LOCK_TIMEOUT_MS = 3_000
/** How long a push waits for the other pushes into its workspace. */
const WORKSPACE_LOCK_TIMEOUT_MS = 5_000
import type { AuthUser } from '../../plugins/auth.ts'
import { can } from '../../plugins/authz.ts'
import { SECURITY } from '../../plugins/auth.ts'
import { HttpProblem, problems } from '../../plugins/errors.ts'
import { perReplica, Quota, SHARED_QUOTAS, SharedQuota } from '../../plugins/quota.ts'
import { typesAcceptable } from '../../sync/schema.ts'
import { ensureOrgWorkspace, OrganizationGone } from '../orgs/service.ts'
import { publishChanges } from '../../plugins/bus.ts'
import { checkOrgWrite, visibleToCaller } from './orgrules.ts'
import { visibilityOf } from '../orgs/roles.ts'
import { type Change, hlcWallMs, type Json, MAX_CLOCK_AHEAD_MS, merge, type Outcome, type RowState } from '../../sync/merge.ts'

/** Tables that sync, all scoped to a workspace. */
// Keep in step with SYNCED_TABLES in crates/zeima-core/src/repo/sync_outbox.rs.
export const SYNCED_TABLES = [
  'project',
  'tag',
  'time_entry',
  'pause',
  'activity',
  'cost_center',
  'cost_center_assignment',
  'jurisdiction_selection',
  'work_settings',
  'work_schedule',
  'absence_type',
  'absence',
  'custom_holiday',
  'balance_adjustment',
  'display_settings',
  'work_location',
  'org_policy',
  'office',
  'room',
  'meeting',
  'meeting_response',
] as const

const Uuid = Type.String({ format: 'uuid' })
const Hlc = Type.String({ pattern: '^[0-9]{15}-[0-9]{6}-[A-Za-z0-9._:-]{1,64}$', description: '`{wall_ms:015}-{counter:06}-{node}`' })

const ChangeSchema = Type.Object({
  table: Type.Union(SYNCED_TABLES.map((t) => Type.Literal(t))),
  rowId: Uuid,
  op: Type.Union([Type.Literal('upsert'), Type.Literal('delete')]),
  hlc: Hlc,
  fields: Type.Optional(Type.Record(Type.String(), Type.Any(), { description: 'Only the fields that changed' })),
})

const OutcomeSchema = Type.Union([
  Type.Object({ status: Type.Literal('applied') }),
  Type.Object({ status: Type.Literal('ignored') }),
  Type.Object({ status: Type.Literal('rejected'), reason: Type.String() }),
])

const WorkspaceSchema = Type.Object({
  id: Uuid,
  kind: Type.Union([Type.Literal('personal'), Type.Literal('org')]),
  name: Type.String(),
  orgId: Type.Union([Uuid, Type.Null()]),
})

const FieldsSchema = Type.Record(Type.String(), Type.Object({ v: Type.Any(), h: Type.String() }))

/** Personal workspaces one account may have (the app uses one). */
export const MAX_PERSONAL_WORKSPACES = 5
const MAX_CHANGES = 500
/** What one account may push in a minute: far more than a person produces, far less than it takes to fill a disk. */
const PUSH_REQUESTS_PER_MINUTE = 120
const PUSH_CHANGES_PER_MINUTE = 5_000
const PULL_REQUESTS_PER_MINUTE = 600
const MAX_PULL = 500
/** Bytes one account may push in a minute, and the most one request, one field and one change may carry. */
const PUSH_BYTES_PER_MINUTE = 8 * 1024 * 1024
const MAX_PUSH_BODY = 2 * 1024 * 1024
const MAX_FIELD_BYTES = 64 * 1024
const MAX_CHANGE_BYTES = 256 * 1024
/** Field names of every synced table are plain camel-case words. */
const FIELD_NAME = /^[A-Za-z][A-Za-z0-9]{0,63}$/

/** What one account may write in a day: far more than a person produces, far less than a disk. */
const PUSH_BYTES_PER_DAY = 100 * 1024 * 1024

/**
 * How often an hour one account without `project.write` (a project's manager) may switch a project between open and
 * members only: each switch makes every device of the organization pull everything again.
 */
export const VISIBILITY_SWITCHES_PER_HOUR = 6

/** Whether a change carries only plausible fields: sane names, and values and totals within bounds. */
export function fieldsAcceptable(fields: Record<string, unknown> | undefined, table = ''): boolean {
  if (!fields) return true
  if (!typesAcceptable(table, fields)) return false
  let total = 0
  for (const [name, value] of Object.entries(fields)) {
    if (!FIELD_NAME.test(name)) return false
    const size = JSON.stringify(value ?? null).length
    total += size
    if (size > MAX_FIELD_BYTES || total > MAX_CHANGE_BYTES) return false
  }
  return true
}

/** Whether going from `current` to `next` turns an existing project from open into members only, or back. */
function switchesVisibility(table: string, current: RowState | null, next: RowState): boolean {
  if (table !== 'project' || !current) return false
  return (next.fields.visibility?.v === 'members') !== (current.fields.visibility?.v === 'members')
}

/** May the caller change rows of this workspace as a manager would (lock, edit locked)? */
function isManager(user: AuthUser, ws: { kind: string; orgId: string | null }): boolean {
  if (ws.kind === 'personal') return true
  // Whoever may edit locked entries of others (some of them) acts as a manager here.
  const scope = ws.orgId ? user.orgs[ws.orgId]?.permissions['entry.write_locked'] : undefined
  return scope !== undefined
}

type Tx = Db

/** What one workspace may hold: rows and bytes. A person produces a few thousand rows a year; these are generous. */
export const WORKSPACE_LIMITS = { personal: { rows: 200_000, bytes: 256 * 1024 * 1024 }, org: { rows: 2_000_000, bytes: 1024 * 1024 * 1024 } }
/** The rows and bytes a workspace holds, from the counter the database keeps (drizzle/0020_sync_scaling.sql). */
async function usageOf(tx: Tx, workspaceId: string) {
  const rows = (await tx.execute(sql`select rows, bytes from sync_usage_of(${workspaceId})`)) as unknown as { rows: string; bytes: string }[]
  return { rows: Number(rows[0]?.rows ?? 0), bytes: Number(rows[0]?.bytes ?? 0) }
}

/** Waits for a lock; one that does not come free tells the device to try again instead of piling up. */
async function orBusy<T>(lock: Promise<T>): Promise<T> {
  try {
    return await lock
  } catch (err) {
    if (isLockTimeout(err)) throw new HttpProblem(503, 'busy', 'the server is busy; try again shortly', { 'retry-after': '2' })
    throw err
  }
}

/**
 * Numbers the rows this push wrote with `seq = 0`, in the order of `written` (the order of their last change, which is
 * the order pull hands them out in). Call it last, right before the commit: the push lock it takes is held until then,
 * so numbers become visible in their order. Every row of `written` must have been numbered, or the push fails. Another
 * unnumbered row of the workspace (no push commits one, so something else wrote it) is numbered along with them and
 * reported: pull then hands it out, and the workspace is not stuck.
 */
async function stampRows(tx: Tx, workspaceId: string, written: ReadonlyMap<string, readonly [table: string, rowId: string]>, log: FastifyBaseLogger) {
  await orBusy(lockPushOrder(tx, { timeoutMs: PUSH_LOCK_TIMEOUT_MS }))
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
const rowKey = (table: string, rowId: string) => `${table}|${rowId.toLowerCase()}`

async function loadRow(tx: Tx, workspaceId: string, table: string, rowId: string): Promise<RowState | null> {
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
async function saveRow(tx: Tx, workspaceId: string, table: string, rowId: string, state: RowState, exists: boolean, unstamped: boolean) {
  if (exists) {
    await tx
      .update(schema.syncRow)
      .set({ fields: state.fields, deleted: state.deleted, seq: unstamped ? 0 : sql`nextval('sync_seq')` })
      .where(and(eq(schema.syncRow.workspaceId, workspaceId), eq(schema.syncRow.tableName, table), eq(schema.syncRow.rowId, rowId)))
  } else {
    await tx.insert(schema.syncRow).values({ workspaceId, tableName: table, rowId, fields: state.fields, deleted: state.deleted, ...(unstamped && { seq: 0 }) })
  }
}

export interface SyncRoutesOptions {
  /** How many replicas share the per-minute budgets, asked at every spend. */
  rateDivisor?: () => number
  /** SYNC_PARALLEL_PUSH. */
  parallelPush?: boolean
  /** For tests: runs in a parallel push after its rows are written and before they are numbered. */
  beforeStamp?: (workspaceId: string) => Promise<void>
}

export const syncRoutes: FastifyPluginAsyncTypebox<SyncRoutesOptions> = async (app, { rateDivisor = () => 1, parallelPush = true, beforeStamp }) => {
  // Per-minute budgets live in this process (see RATE_LIMIT_REPLICA_DIVISOR); a budget is never below what one
  // largest legitimate request costs, or that request could never be made.
  const pushRequests = new Quota(() => perReplica(PUSH_REQUESTS_PER_MINUTE, rateDivisor()))
  const pushChanges = new Quota(() => perReplica(PUSH_CHANGES_PER_MINUTE, rateDivisor(), MAX_CHANGES))
  const pushBytes = new Quota(() => perReplica(PUSH_BYTES_PER_MINUTE, rateDivisor(), MAX_PUSH_BODY))
  const pullRequests = new Quota(() => perReplica(PULL_REQUESTS_PER_MINUTE, rateDivisor()))
  // The day's budget is in the database, so it holds across all replicas (fixed UTC-day window). Failure: a push
  // needs the database anyway, so an error of the counter fails the request like any database error; no fail-open.
  let pushBytesDay: SharedQuota | null = null
  const visibilitySwitches = new Quota(() => perReplica(VISIBILITY_SWITCHES_PER_HOUR, rateDivisor()), 60 * 60_000)
  const db = () => {
    if (!app.db) throw new HttpProblem(503, 'unavailable', 'the database is not configured')
    return app.db
  }

  app.get(
    '/workspaces',
    {
      schema: {
        tags: ['sync'],
        summary: 'The workspaces the caller can use',
        description: 'A second device finds the personal workspace here and syncs into it instead of creating another.',
        security: SECURITY,
        response: { 200: Type.Array(WorkspaceSchema), ...problems(401, 403) },
      },
    },
    async (request) => {
      // Organizations made before shared workspaces existed get theirs here.
      const orgIds = Object.keys(request.user!.orgs)
      if (orgIds.length) {
        const known = await db().select({ id: schema.organization.id, name: schema.organization.name }).from(schema.organization).where(inArray(schema.organization.id, orgIds))
        for (const org of known) {
          // One that was deleted a moment ago needs none.
          await ensureOrgWorkspace(db(), org.id, org.name).catch((err: unknown) => {
            if (!(err instanceof OrganizationGone)) throw err
          })
        }
      }
      return withUser(db(), callerOf(request.user!), async (tx) => {
        const rows = await tx.select().from(schema.workspace).orderBy(asc(schema.workspace.createdAt), asc(schema.workspace.id))
        return rows.map((w) => ({ id: w.id, kind: w.kind as 'personal' | 'org', name: w.name, orgId: w.orgId }))
      })
    },
  )

  app.post(
    '/workspaces',
    {
      schema: {
        tags: ['sync'],
        summary: 'Create the personal workspace (idempotent)',
        description: 'The first sync of a local workspace uploads it as the caller\'s personal workspace with this id.',
        security: SECURITY,
        body: Type.Object({ id: Uuid, name: Type.String({ minLength: 1, maxLength: 200 }) }),
        response: { 200: WorkspaceSchema, ...problems(401, 403, 409) },
      },
    },
    async (request) => {
      const user = request.user!
      const { id, name } = request.body
      await app.licensing.require(db(), user, 'sync')
      return withUser(db(), callerOf(user), async (tx) => {
        const [existing] = await tx.select().from(schema.workspace).where(eq(schema.workspace.id, id))
        if (existing) {
          if (existing.kind !== 'personal' || existing.ownerId !== user.id) {
            throw new HttpProblem(409, 'conflict', 'that workspace id is taken')
          }
          return { id, kind: 'personal' as const, name: existing.name, orgId: null }
        }
        // The app uses one personal workspace; a few more are allowed (a reinstall), not an unlimited number.
        const [owned] = await tx.select({ n: sql<number>`count(*)::int` }).from(schema.workspace).where(and(eq(schema.workspace.ownerId, user.id), eq(schema.workspace.kind, 'personal')))
        if ((owned?.n ?? 0) >= MAX_PERSONAL_WORKSPACES) throw new HttpProblem(409, 'conflict', 'that workspace id is taken')
        const now = Date.now()
        try {
          await tx.insert(schema.workspace).values({
            id,
            kind: 'personal',
            ownerId: user.id,
            name,
            createdAt: now,
            updatedAt: now,
            hlc: `${String(now).padStart(15, '0')}-000000-server`,
            originDevice: id,
          })
        } catch (err) {
          // Someone else owns this id; row-level security hid it from the lookup above.
          if ((err as { cause?: { code?: string } }).cause?.code === '23505') {
            throw new HttpProblem(409, 'conflict', 'that workspace id is taken')
          }
          throw err
        }
        return { id, kind: 'personal' as const, name, orgId: null }
      })
    },
  )

  app.post(
    '/sync/push',
    {
      bodyLimit: MAX_PUSH_BODY,
      schema: {
        tags: ['sync'],
        summary: 'Send changes to a workspace',
        description:
          'Each change is merged field by field (last write wins by HLC). The response has one result per change, in order. ' +
          'Rejected changes are not applied; the reason says why.',
        security: SECURITY,
        body: Type.Object({
          workspaceId: Uuid,
          deviceId: Uuid,
          changes: Type.Array(ChangeSchema, { maxItems: MAX_CHANGES }),
        }),
        response: { 200: Type.Object({ results: Type.Array(OutcomeSchema) }), ...problems(401, 403, 404, 503) },
      },
    },
    async (request) => {
      const user = request.user!
      const { workspaceId, changes } = request.body
      pushRequests.spend(user.id, 1, 'pushes')
      pushChanges.spend(user.id, changes.length, 'changes')
      // The size of what was parsed, not the header (a chunked request has none).
      const size = Math.max(1, JSON.stringify(request.body).length)
      pushBytes.spend(user.id, size, 'bytes')
      pushBytesDay ??= new SharedQuota(db(), SHARED_QUOTAS.pushDay.name, PUSH_BYTES_PER_DAY, SHARED_QUOTAS.pushDay.windowSec)
      await pushBytesDay.spend(user.id, size, 'bytes today', 'the day')
      await app.licensing.require(db(), user, 'sync')
      return withUser(db(), callerOf(user), async (tx) => {
        // One push at a time per workspace (merges, limits and the rules below read what they are about to change): a
        // row lock, held across every API replica until the commit. It finds nothing in a workspace the caller cannot
        // see, or one deleted while this push waited.
        const locked = await orBusy(lockWorkspace(tx, workspaceId, { timeoutMs: WORKSPACE_LOCK_TIMEOUT_MS }))
        const [ws] = locked ? await tx.select().from(schema.workspace).where(eq(schema.workspace.id, workspaceId)) : []
        if (!ws) throw new HttpProblem(404, 'not_found', 'no such workspace')
        // Without parallel pushes the rows are numbered as they are written, so the push lock is held from here to the
        // commit (see db/locks.ts).
        if (!parallelPush) await orBusy(lockPushOrder(tx, { timeoutMs: PUSH_LOCK_TIMEOUT_MS }))
        // Membership is read again under the locks: a person removed a moment ago must not write rows that stay behind.
        if (ws.kind === 'org' && ws.orgId) {
          const member = await tx.execute(sql`select 1 from kc_org_member where org_id = ${ws.orgId} and user_id = ${user.id}`)
          if (member.length === 0) throw new HttpProblem(403, 'forbidden', 'you are not a member of this organization')
        }
        const actor = { manager: isManager(user, ws) }
        const orgActor = ws.kind === 'org' && ws.orgId ? { user, orgId: ws.orgId } : null

        const results: Outcome[] = []
        const limits = ws.kind === 'org' ? WORKSPACE_LIMITS.org : WORKSPACE_LIMITS.personal
        const usage = await usageOf(tx, workspaceId)
        // The rows written, each once, in the order of their last change.
        const written = new Map<string, [string, string]>()
        const horizon = Date.now() + MAX_CLOCK_AHEAD_MS
        // Order matters inside a batch (a later change may depend on an earlier one).
        for (const change of changes) {
          // A stamp from the far future would win every later write to its fields.
          if (hlcWallMs(change.hlc) > horizon) {
            results.push({ status: 'rejected', reason: 'clock_ahead' })
            continue
          }
          if (!fieldsAcceptable(change.fields, change.table)) {
            results.push({ status: 'rejected', reason: 'forbidden_field' })
            continue
          }
          const current = await loadRow(tx, workspaceId, change.table, change.rowId)
          // A full workspace takes no new rows (changes to rows it has still go through).
          if (current === null && change.op === 'upsert' && (usage.rows >= limits.rows || usage.bytes >= limits.bytes)) {
            results.push({ status: 'rejected', reason: 'workspace_full' })
            continue
          }
          const mergeable: Change = { ...change, fields: change.fields as Record<string, Json> | undefined }
          // Someone who may not change the lock writes `locked` as it already is (a new entry says `false`): that
          // changes nothing, and must not carry a stamp that would outrank the manager's later decision.
          if (!actor.manager && mergeable.table === 'time_entry' && mergeable.fields && 'locked' in mergeable.fields) {
            const effective = current?.fields.locked?.v === true
            if ((mergeable.fields.locked === true) === effective) {
              const { locked: _ignored, ...rest } = mergeable.fields
              mergeable.fields = rest
            }
          }
          if (orgActor) {
            const refused = user.orgs[orgActor.orgId] ? await checkOrgWrite(tx, orgActor, orgActor.orgId, mergeable, current) : ({ status: 'rejected', reason: 'forbidden' } as const)
            if (refused) {
              results.push(refused)
              continue
            }
          }
          const { state, outcome } = merge(current, mergeable, actor)
          // Counted only for a switch that takes effect; the app keeps a refused one and sends it again later.
          if (outcome.status === 'applied' && orgActor && switchesVisibility(change.table, current, state) && !can({ user, orgId: orgActor.orgId }, 'project.write', { orgId: orgActor.orgId }) && !visibilitySwitches.take(user.id)) {
            results.push({ status: 'rejected', reason: 'rate_limited' })
            continue
          }
          if (outcome.status === 'applied') {
            if (current === null) usage.rows += 1
            usage.bytes += JSON.stringify(change.fields ?? {}).length
            await saveRow(tx, workspaceId, change.table, change.rowId, state, current !== null, parallelPush)
            const key = rowKey(change.table, change.rowId)
            written.delete(key)
            written.set(key, [change.table, change.rowId.toLowerCase()])
          }
          results.push(outcome)
        }
        if (parallelPush && written.size > 0) {
          await beforeStamp?.(workspaceId)
          await stampRows(tx, workspaceId, written, request.log)
        }
        return { results, wsOwner: ws.ownerId, wsOrg: ws.orgId }
      }).then(async ({ results, wsOwner, wsOrg }) => {
        // After the commit, so a device that pulls at once sees the changes.
        if (results.some((r) => r.status === 'applied')) {
          const users = new Set<string>()
          if (wsOwner) users.add(wsOwner)
          if (wsOrg) {
            const members = await db().select({ id: schema.kcOrgMember.userId }).from(schema.kcOrgMember).where(eq(schema.kcOrgMember.orgId, wsOrg))
            for (const m of members) users.add(m.id)
          }
          app.hub.notify(users, request.body.deviceId)
          // The devices of these users that are connected to other replicas.
          publishChanges({ publish: app.publishBus }, users, request.body.deviceId)
        }
        return { results }
      })
    },
  )

  app.get(
    '/sync/pull',
    {
      schema: {
        tags: ['sync'],
        summary: 'Rows changed since a cursor',
        description:
          'Returns the merged state of rows changed after `cursor`, oldest first, across all workspaces the caller can see. ' +
          'Merge each field into the local row with the same rule as push. Pass the returned `cursor` next time; `more` says to ask again. ' +
          'Pass the returned `epoch` too (an empty one on first use). It changes whenever what the caller may see has changed, and rows older than the cursor may have become visible or ' +
          'invisible: the answer is then empty with `resync: true`, and the caller pulls everything again from cursor 0 with the new epoch. ' +
          'During the pass the caller may leave `epoch` out (pages then keep coming) and compare the answers\' `epoch` itself. After the last page of a pass in which every answer had the ' +
          'same epoch, rows of organization workspaces it did not deliver are no longer visible. Without `epoch` no answer says `resync`.',
        security: SECURITY,
        querystring: Type.Object({
          cursor: Type.Integer({ minimum: 0, default: 0 }),
          limit: Type.Integer({ minimum: 1, maximum: MAX_PULL, default: MAX_PULL }),
          epoch: Type.Optional(Type.String({ maxLength: 128, description: 'The `epoch` of the last answer; empty if there is none yet' })),
        }),
        response: {
          200: Type.Object({
            rows: Type.Array(
              Type.Object({
                workspaceId: Uuid,
                table: Type.String(),
                rowId: Uuid,
                fields: FieldsSchema,
                deleted: Type.Union([Type.String(), Type.Null()]),
              }),
            ),
            cursor: Type.Integer(),
            more: Type.Boolean(),
            epoch: Type.String({ description: 'Opaque; send it with the next pull' }),
            resync: Type.Optional(Type.Boolean({ description: 'The sent `epoch` is out of date: start again at cursor 0 with this one' })),
          }),
          ...problems(401, 403),
        },
      },
    },
    async (request) => {
      const { cursor, limit } = request.query
      pullRequests.spend(request.user!.id, 1, 'pulls')
      await app.licensing.require(db(), request.user!, 'sync')
      const user = request.user!
      const tokenOrgIds = user.tokenOrgIds ?? Object.keys(user.orgs)
      return withUser(db(), { userId: user.id, orgIds: tokenOrgIds }, async (tx) => {
        // First of all (see `visibilityOf`): the epoch, and memberships and rights no older than it.
        const { orgs, epoch } = await visibilityOf(tx, user.id, tokenOrgIds)
        if (request.query.epoch !== undefined && request.query.epoch !== epoch) {
          return { rows: [], cursor: 0, more: true, resync: true, epoch }
        }
        // Row-level security follows the memberships of now, not those the request started with.
        await tx.execute(sql`select set_config('app.org_ids', ${Object.keys(orgs).join(',')}, true)`)
        // The next rows of each visible workspace through its (workspace_id, seq) index, merged: a busy server does
        // not walk everybody's changes to find this caller's. ONE statement, so the list of workspaces and their rows
        // come from one snapshot (a workspace that appeared between two could be skipped by the cursor for good).
        const next = tx
          .select(getTableColumns(schema.syncRow))
          .from(schema.syncRow)
          .where(and(eq(schema.syncRow.workspaceId, schema.workspace.id), gt(schema.syncRow.seq, cursor)))
          // The workspace is fixed here, so this is the order of `seq`; naming it makes the planner use that index
          // rather than walk the one over `seq` alone.
          .orderBy(asc(schema.syncRow.workspaceId), asc(schema.syncRow.seq))
          .limit(limit + 1)
          .as('next')
        const rows = await tx
          .select({
            workspaceId: next.workspaceId,
            tableName: next.tableName,
            rowId: next.rowId,
            fields: next.fields,
            deleted: next.deleted,
            seq: next.seq,
            orgId: schema.workspace.orgId,
            kind: schema.workspace.kind,
          })
          .from(schema.workspace)
          .crossJoinLateral(next)
          .orderBy(asc(next.seq))
          .limit(limit + 1)
        const page = rows.slice(0, limit)
        const orgWorkspaces = new Map(page.filter((r) => r.kind === 'org').map((r) => [r.workspaceId, r.orgId!]))
        const candidates = page.map((r) => ({ ...r, table: r.tableName, fields: r.fields as RowState['fields'] }))
        // What this person may see of the rows, some of them trimmed (see orgrules.ts).
        const visible = orgWorkspaces.size ? await visibleToCaller(tx, { ...user, orgs }, orgWorkspaces, candidates) : candidates
        return {
          rows: visible.map((r) => ({
            workspaceId: r.workspaceId,
            table: r.tableName,
            rowId: r.rowId,
            fields: r.fields,
            deleted: r.deleted,
          })),
          cursor: page.length ? page[page.length - 1]!.seq : cursor,
          more: rows.length > limit,
          epoch,
        }
      })
    },
  )
}
