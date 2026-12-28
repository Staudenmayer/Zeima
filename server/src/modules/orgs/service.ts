// Organization management (SPEC §5.9): what the routes do. Changes go to
// Keycloak first and then to the mirror tables, so a failed call leaves the
// mirror as it was.

import { randomBytes, randomUUID } from 'node:crypto'
import { and, asc, desc, eq, gt, inArray, isNull, lt, sql } from 'drizzle-orm'
import type { Db } from '../../db/index.ts'
import { schema } from '../../db/index.ts'
import type { KeycloakAdmin } from '../../keycloak/admin.ts'
import { isLockTimeout, lockOrgWorkspaces, lockRows, lockXact } from '../../db/locks.ts'
import { HttpProblem } from '../../plugins/errors.ts'
import { covers } from '../../plugins/permissions.ts'
import { ABSENCE_TYPES_SEEDED, seedAbsenceTypes } from '../../sync/absence-types.ts'
import { forgetMembership, permissionsOfRole, roleOf } from './roles.ts'

export interface MemberRow {
  id: string
  email: string | null
  name: string | null
  role: string
  active: boolean
  lastSeenAt: number | null
}

export const slug = (name: string) =>
  name
    .normalize('NFKD')
    .replace(/[^\p{L}\p{N}]+/gu, '-')
    .replace(/[^a-zA-Z0-9-]/g, '')
    .replace(/^-+|-+$/g, '')
    .toLowerCase()
    .slice(0, 40) || 'org'

/**
 * Writes an audit entry. Of an organization that has been deleted meanwhile nothing is written (its log went with it):
 * the row is taken under a share lock, so a deletion cannot slip between the look and the insert.
 */
export async function audit(db: Db, entry: { orgId: string; actorId: string | null; action: string; target?: string | null; detail?: object }) {
  await db.execute(sql`
    insert into audit_log (org_id, actor_id, action, target, detail, at)
    select id, ${entry.actorId}::uuid, ${entry.action}, ${entry.target ?? null}, ${JSON.stringify(entry.detail ?? {})}::jsonb, ${Date.now()}::bigint
    from organization where id = ${entry.orgId} for key share`)
}

/**
 * Runs `work` while the organization's row is held under a share lock, like `audit`: a deletion under way is waited
 * for, and one that comes later waits for the commit. Throws `OrganizationGone` (404) if there is none. For writers of
 * rows that belong to an organization and do not hold its owner lock.
 */
export async function withOrganization<T>(db: Db, orgId: string, work: (tx: Db) => Promise<T>): Promise<T> {
  return db.transaction(async (tx) => {
    const found = await tx.execute(sql`select 1 from organization where id = ${orgId} for key share`)
    if (found.length === 0) throw new OrganizationGone()
    return work(tx as unknown as Db)
  })
}

/**
 * Whether the organization has this job description, holding it under a share lock until the transaction ends: a row
 * that is about to refer to it cannot lose it in between. `tx` must be a transaction.
 */
export async function lockJob(tx: Db, orgId: string, jobId: string): Promise<boolean> {
  const found = await tx.execute(sql`select 1 from org_job where id = ${jobId} and org_id = ${orgId} for key share`)
  return found.length > 0
}

/**
 * The workspace the organization's shared data lives in (one per organization), with its built-in absence types.
 * Throws `OrganizationGone`.
 */
export async function ensureOrgWorkspace(db: Db, orgId: string, name: string): Promise<string> {
  const now = Date.now()
  // Inserted from the organization's row, under a share lock: a deletion under way is waited for, and then nothing is
  // inserted instead of a workspace without an organization.
  await db.execute(sql`
    insert into workspace (id, kind, org_id, name, created_at, updated_at, hlc, origin_device)
    select ${randomUUID()}::uuid, 'org', id, ${name}, ${now}::bigint, ${now}::bigint, ${`${String(now).padStart(15, '0')}-000000-server`}, id
    from organization where id = ${orgId} for key share
    on conflict do nothing`)
  const [row] = await db.select({ id: schema.workspace.id, settings: schema.workspace.settings }).from(schema.workspace).where(and(eq(schema.workspace.orgId, orgId), eq(schema.workspace.kind, 'org')))
  if (!row) throw new OrganizationGone()
  // Looked at here first, so the usual call takes no lock.
  if (!(row.settings as Record<string, unknown>)[ABSENCE_TYPES_SEEDED]) await seedAbsenceTypes(db, row.id)
  return row.id
}

/** Longest wait of a deletion for pushes into the organization's workspace. */
const DELETE_LOCK_TIMEOUT_MS = 5_000

/**
 * Deletes the organization and everything in its shared workspace. It takes the organization lock like every change of
 * its members (a removal or a check against Keycloak finishes first or finds it gone), then the workspace lock.
 * Deleting one that is gone does nothing.
 */
export async function deleteOrganization(db: Db, orgId: string) {
  await withOwnerLock(db, orgId, async (tx) => {
    try {
      // A push into the workspace commits first or finds it gone.
      await lockOrgWorkspaces(tx, orgId, { timeoutMs: DELETE_LOCK_TIMEOUT_MS })
      // Waits for whoever is adding something to the organization right now (`audit`, `ensureOrgWorkspace`).
      await lockRows(tx, sql`select 1 from organization where id = ${orgId} for update`, { timeoutMs: DELETE_LOCK_TIMEOUT_MS })
    } catch (err) {
      if (isLockTimeout(err)) throw new OwnerLockBusy()
      throw err
    }
    const ws = sql`(select id from workspace where org_id = ${orgId})`
    await tx.execute(sql`delete from time_entry_tag where entry_id in (select id from time_entry where workspace_id in ${ws})`)
    for (const table of ['pause', 'time_entry', 'tag', 'project', 'sync_row']) {
      await tx.execute(sql`delete from ${sql.identifier(table)} where workspace_id in ${ws}`)
    }
    await tx.execute(sql`delete from workspace where org_id = ${orgId}`)
    await tx.delete(schema.organization).where(eq(schema.organization.id, orgId))
  }).catch((err: unknown) => {
    if (!(err instanceof OrganizationGone)) throw err
  })
}

export async function createOrganization(
  db: Db,
  kc: KeycloakAdmin,
  creator: { id: string; email: string | null },
  name: string,
): Promise<{ id: string; name: string }> {
  const alias = `${slug(name)}-${randomBytes(3).toString('hex')}`
  const id = await kc.createOrganization({ name, alias })
  try {
    await kc.addMember(id, creator.id)
    await kc.setRole(id, creator.id, 'owner')
    await db.transaction(async (tx) => {
      await tx.insert(schema.organization).values({ id, name, createdAt: Date.now() })
      await tx.insert(schema.kcOrgMember).values({ orgId: id, userId: creator.id, role: 'owner' })
      await ensureOrgWorkspace(tx, id, name)
    })
  } catch (err) {
    await kc.deleteOrganization(id).catch(() => {})
    throw err
  }
  forgetMembership(creator.id)
  await audit(db, { orgId: id, actorId: creator.id, action: 'org.create', target: id, detail: { name } })
  return { id, name }
}

export async function listMembers(db: Db, orgId: string, only?: { userIds: readonly string[] }): Promise<MemberRow[]> {
  const rows = await db
    .select({
      id: schema.kcUser.id,
      email: schema.kcUser.email,
      name: schema.kcUser.displayName,
      role: schema.kcOrgMember.role,
      active: schema.kcUser.active,
      lastSeenAt: schema.kcUser.lastSeenAt,
    })
    .from(schema.kcOrgMember)
    .innerJoin(schema.kcUser, eq(schema.kcUser.id, schema.kcOrgMember.userId))
    .where(and(eq(schema.kcOrgMember.orgId, orgId), only ? inArray(schema.kcOrgMember.userId, [...only.userIds]) : undefined))
    .orderBy(asc(sql`lower(coalesce(${schema.kcUser.displayName}, ${schema.kcUser.email}, ''))`))
  return rows as MemberRow[]
}

/** The profile pictures (data URLs) of these users; those without one are missing from the map. */
export async function avatarsOf(db: Db, userIds: readonly string[]): Promise<Map<string, string>> {
  if (userIds.length === 0) return new Map()
  const rows = await db.select({ id: schema.kcUser.id, avatar: schema.kcUser.avatar }).from(schema.kcUser).where(inArray(schema.kcUser.id, [...userIds]))
  return new Map(rows.flatMap((r) => (r.avatar ? [[r.id, r.avatar] as const] : [])))
}

export async function memberOf(db: Db, orgId: string, userId: string): Promise<MemberRow | null> {
  return (await listMembers(db, orgId, { userIds: [userId] }))[0] ?? null
}

/** Users who share a department group with any of `groupPaths`. */
export async function sharingGroups(db: Db, orgId: string, groupPaths: readonly string[]): Promise<string[]> {
  if (groupPaths.length === 0) return []
  const rows = await db
    .selectDistinct({ userId: schema.kcGroupMember.userId })
    .from(schema.kcGroupMember)
    .innerJoin(schema.kcGroup, eq(schema.kcGroup.id, schema.kcGroupMember.groupId))
    .where(and(eq(schema.kcGroup.orgId, orgId), inArray(schema.kcGroup.path, [...groupPaths])))
  return rows.map((r) => r.userId)
}

/** Seats in use: members plus pending invitations. `limit` is null when unlimited. */
export async function seatUsage(db: Db, orgId: string) {
  const [members] = await db.select({ n: sql<number>`count(*)::int` }).from(schema.kcOrgMember).where(eq(schema.kcOrgMember.orgId, orgId))
  const [pending] = await db
    .select({ n: sql<number>`count(*)::int` })
    .from(schema.orgInvitation)
    .where(and(eq(schema.orgInvitation.orgId, orgId), isNull(schema.orgInvitation.acceptedAt), gt(schema.orgInvitation.createdAt, Date.now() - INVITATION_TTL_MS)))
  return { members: members!.n, pending: pending!.n }
}

export function requireSeat(limit: number | null, usage: { members: number; pending: number }) {
  if (limit !== null && usage.members + usage.pending >= limit) {
    throw new HttpProblem(409, 'seat_limit_reached', `all ${limit} seats are in use; remove a member or invitation, or get more seats`)
  }
}

/**
 * Runs `work` while holding the organization's owner lock. "An organization keeps at least one owner" is a check
 * of the count followed by a change; two owners demoting each other at the same instant would both see two owners
 * and leave none. Changes to who owns an organization take this lock (released at the end of the transaction), so
 * the second one sees the first one's result. Throws `OrganizationGone` (404) if it was deleted meanwhile.
 */
export async function withOwnerLock<T>(db: Db, orgId: string, work: (tx: Db) => Promise<T>, options: { timeoutMs?: number; /** Do not wait at all: a lock that is not free right now is `OwnerLockBusy` (no pooled connection is held waiting). */ noWait?: boolean } = {}): Promise<T> {
  const timeoutMs = options.timeoutMs ?? requestLockTimeoutMs
  return db.transaction(async (tx) => {
    if (options.noWait) {
      const rows = (await tx.execute(sql`select pg_try_advisory_xact_lock(hashtext(${`owners:${orgId}`})) as ok`)) as unknown as { ok: boolean }[]
      if (!rows[0]?.ok) throw new OwnerLockBusy()
    } else {
      try {
        await lockXact(tx, sql`hashtext(${`owners:${orgId}`})`, timeoutMs)
      } catch (err) {
        // Whoever holds the lock is slow (a check against Keycloak, say): nothing was done yet, the caller may try again.
        if (isLockTimeout(err)) throw new OwnerLockBusy()
        throw err
      }
    }
    // Work under this lock waits on Keycloak between statements, for long with many members: longer than a server's usual
    // limit for idle transactions allows. Bounded all the same, so a stuck one ends.
    await tx.execute(sql`set local idle_in_transaction_session_timeout = '15min'`)
    // Looked at under the lock, which a deletion holds too: the organization the caller saw may be gone.
    const found = await tx.execute(sql`select 1 from organization where id = ${orgId}`)
    if (found.length === 0) throw new OrganizationGone()
    return work(tx as unknown as Db)
  })
}

/**
 * Longest a request waits for the organization lock before it answers 503 (nothing has been changed then). A waiting
 * request holds a connection of the owner pool (and the Keycloak call that follows the wait is inside the lock), so the
 * wait is short: a few queued requests must not use up the pool. The reconcile worker has its own wait (RECONCILE_LOCK_TIMEOUT_MS).
 */
export const OWNER_LOCK_TIMEOUT_MS = 5_000
let requestLockTimeoutMs = OWNER_LOCK_TIMEOUT_MS
let lockTimeoutSet = false
/**
 * Sets the request-path wait (the OWNER_LOCK_TIMEOUT_MS setting). It is process-global (withOwnerLock has too many call
 * sites to thread a per-app value through), so `buildApp` sets it once at startup; a second app in the same process with
 * a different value would silently change the first one's wait, so outside tests that throws.
 */
export function setOwnerLockTimeoutMs(ms: number): void {
  if (lockTimeoutSet && ms !== requestLockTimeoutMs && process.env.NODE_ENV !== 'test') {
    throw new Error(`OWNER_LOCK_TIMEOUT_MS is process-wide: already ${requestLockTimeoutMs} ms, cannot be set to ${ms} ms by another app`)
  }
  lockTimeoutSet = true
  requestLockTimeoutMs = ms
}

/** The organization does not exist (any more). */
export class OrganizationGone extends HttpProblem {
  constructor() {
    super(404, 'not_found', 'organization not found')
    this.name = 'OrganizationGone'
  }
}

/** The organization lock was not free in time. A request answers 503 with `Retry-After`; a background check puts the organization back in the queue. */
export class OwnerLockBusy extends HttpProblem {
  constructor() {
    super(503, 'busy', 'the organization is being changed right now; try again shortly', { 'retry-after': '2' })
    this.name = 'OwnerLockBusy'
  }
}

export async function ownerCount(db: Db, orgId: string): Promise<number> {
  const [row] = await db
    .select({ n: sql<number>`count(*)::int` })
    .from(schema.kcOrgMember)
    .where(and(eq(schema.kcOrgMember.orgId, orgId), eq(schema.kcOrgMember.role, 'owner')))
  return row!.n
}

export async function pendingInvitations(db: Db, orgId: string) {
  return db
    .select()
    .from(schema.orgInvitation)
    .where(and(eq(schema.orgInvitation.orgId, orgId), isNull(schema.orgInvitation.acceptedAt)))
    .orderBy(desc(schema.orgInvitation.createdAt))
}

export async function auditEntries(db: Db, orgId: string, opts: { before?: number; limit: number }) {
  return db
    .select()
    .from(schema.auditLog)
    .where(and(eq(schema.auditLog.orgId, orgId), opts.before ? lt(schema.auditLog.id, opts.before) : undefined))
    .orderBy(desc(schema.auditLog.id))
    .limit(opts.limit)
}

/**
 * Gives a user the role of an invitation they have accepted: Keycloak has
 * already made them a member of the organization (they used the invitation
 * link); this adds the role group and the mirror row. Needs a verified
 * email, so nobody can claim an invitation by typing someone else's address.
 */
/** An invitation not answered within this time is void. */
export const INVITATION_TTL_MS = 14 * 86_400_000

export async function acceptInvitations(
  db: Db,
  kc: KeycloakAdmin,
  user: { id: string; email: string | null; emailVerified: boolean },
  options: { noWait?: boolean } = {},
): Promise<{ busy: number }> {
  const result = { busy: 0 }
  if (!user.email || !user.emailVerified) return result
  const email = user.email.toLowerCase()
  const pending = await db
    .select()
    .from(schema.orgInvitation)
    .where(and(eq(schema.orgInvitation.email, email), isNull(schema.orgInvitation.acceptedAt), gt(schema.orgInvitation.createdAt, Date.now() - INVITATION_TTL_MS)))
    .orderBy(desc(schema.orgInvitation.createdAt))
  const handled = new Set<string>()
  for (const invitation of pending) {
    // Under the organization lock, like every other writer of the member copy: a check against Keycloak that read its list
    // before this person joined cannot remove them (it would see them in its snapshot only if they were there before).
    // What the inviter may give is looked at inside it too, so a demotion that just happened counts.
    let joined: string | null
    try {
      joined = await withOwnerLock(db, invitation.orgId, async (tx) => {
      // Someone who is already in keeps the role they have; an invitation never changes it. Newest first, one per organization.
      const [existing] = handled.has(invitation.orgId)
        ? [true]
        : await tx.select({ role: schema.kcOrgMember.role }).from(schema.kcOrgMember).where(and(eq(schema.kcOrgMember.orgId, invitation.orgId), eq(schema.kcOrgMember.userId, user.id)))
      if (existing) {
        await tx.update(schema.orgInvitation).set({ acceptedAt: Date.now() }).where(eq(schema.orgInvitation.id, invitation.id))
        return null
      }
      handled.add(invitation.orgId)
      // The inviter must still be there, and still be allowed to give this role; otherwise the person joins as a member.
      const [inviter] = invitation.invitedBy
        ? await tx.select({ role: schema.kcOrgMember.role }).from(schema.kcOrgMember).where(and(eq(schema.kcOrgMember.orgId, invitation.orgId), eq(schema.kcOrgMember.userId, invitation.invitedBy)))
        : []
      const known = invitation.role === 'member' || (await tx.select({ id: schema.orgRole.id }).from(schema.orgRole).where(and(eq(schema.orgRole.orgId, invitation.orgId), invitation.role.length > 30 ? eq(schema.orgRole.id, invitation.role) : eq(schema.orgRole.key, invitation.role)))).length > 0 || ['admin', 'manager', 'owner'].includes(invitation.role)
      // Looked at again now: what the inviter holds today, not when they invited.
      let mayGive = false
      if (inviter) {
        if (invitation.role === 'member') mayGive = true
        else if (['admin', 'owner'].includes(invitation.role)) mayGive = inviter.role === 'owner'
        else if (inviter.role === 'owner') mayGive = true
        else {
          const inviterPermissions = await permissionsOfRole(tx, invitation.orgId, inviter.role)
          const target = await roleOf(tx, invitation.orgId, invitation.role)
          mayGive = Boolean(target) && covers(inviterPermissions, target!.permissions) && !('role.edit' in target!.permissions || 'role.assign' in target!.permissions)
        }
      }
      const role = mayGive && known ? invitation.role : 'member'
      await kc.addMember(invitation.orgId, user.id)
      await kc.setRole(invitation.orgId, user.id, role)
      // The departments the inviter chose (those that still exist in the organization).
      // Departments are placed by those who manage departments.
      const inviterMayPlace = inviter && (inviter.role === 'owner' || (await permissionsOfRole(tx, invitation.orgId, inviter.role))['group.manage'] === 'org')
      const groups = invitation.groupIds.length && inviterMayPlace
        ? await tx
            .select({ id: schema.kcGroup.id })
            .from(schema.kcGroup)
            .where(and(eq(schema.kcGroup.orgId, invitation.orgId), inArray(schema.kcGroup.id, invitation.groupIds)))
        : []
      for (const g of groups) await kc.addToGroup(user.id, g.id)
      // The invitation was read before the lock: its job description may have been deleted since.
      const jobId = invitation.jobId && (await lockJob(tx, invitation.orgId, invitation.jobId)) ? invitation.jobId : null
      await tx
        .insert(schema.kcOrgMember)
        .values({ orgId: invitation.orgId, userId: user.id, role, jobId })
        .onConflictDoNothing()
      for (const g of groups) await tx.insert(schema.kcGroupMember).values({ groupId: g.id, userId: user.id }).onConflictDoNothing()
      await tx.update(schema.orgInvitation).set({ acceptedAt: Date.now() }).where(eq(schema.orgInvitation.id, invitation.id))
      await audit(tx, { orgId: invitation.orgId, actorId: user.id, action: 'member.join', target: user.id, detail: { role } })
      return role
      // A sign-in does not wait long for a busy organization: the failure is logged by the caller and the invitation stays pending.
    }, options.noWait ? { noWait: true } : { timeoutMs: 5_000 })
    } catch (err) {
      // A sign-in never waits for a busy organization: this invitation stays pending (not marked done) for a later request
      // and the invitations to other organizations go on. Callers that wait (no `noWait`) keep the old behaviour.
      if (options.noWait && err instanceof OwnerLockBusy) {
        result.busy++
        continue
      }
      // Deleted meanwhile: its invitations went with it.
      if (err instanceof OrganizationGone) continue
      throw err
    }
    if (joined === null) continue
    forgetMembership(user.id)
  }
  return result
}
