// Brings the mirror tables (`kc_user`, `kc_org_member`, `kc_group`,
// `kc_group_member`) in line with Keycloak, which is the source of truth
// (SPEC §7.2). Runs at night, and when Keycloak says something changed
// (`POST /v1/internal/keycloak-events`), for one organization at a time.

import { and, eq, inArray, isNull, notInArray, sql } from 'drizzle-orm'
import type { Db } from '../../db/index.ts'
import { schema } from '../../db/index.ts'
import type { KeycloakAdmin } from '../../keycloak/admin.ts'
import { ORG_ROLES, type RoleKey } from '../../plugins/permissions.ts'
import { isLockTimeout, lockOrgWorkspaces } from '../../db/locks.ts'
import { forgetAccounts } from '../../plugins/identity.ts'
import { forgetMemberships } from './roles.ts'
import { OrganizationGone, OwnerLockBusy, withOwnerLock } from './service.ts'
import { closeOpenWork } from '../../sync/open-work.ts'

export interface ReconcileResult {
  members: number
  addedMembers: number
  removedMembers: number
  groups: number
  /** People who joined (through single sign-on) beyond the seats and were taken out again. */
  rejectedMembers: number
  /** People whose account was disabled and who were signed out. */
  signedOut: number
}

export interface ReconcileOptions {
  /** The seats the organization has; null is unlimited. Without it nobody is turned away. */
  seatLimit?: (orgId: string) => Promise<number | null>
  /** Longest wait for each of the organization and workspace locks; past it the run ends with `ReconcileBusy` (nothing was changed). Without it: the request-path limit of `withOwnerLock`. */
  lockTimeoutMs?: number
  /** Asks for another check of this organization after `delayMs` (a failed sign-out is retried that way). */
  requeue?: (delayMs: number) => void
  /** Delay of the first retry of a failed sign-out, and the longest delay (doubling, jittered). */
  retryBaseMs?: number
  retryCapMs?: number
  /** After the commit of a check that stopped the timers of people it removed: their organization should pull. */
  onWorkClosed?: (orgId: string) => Promise<void>
  /** Counters of what went wrong, for the replica's stats. */
  stats?: { logoutFailures: number; removeFailures: number }
  log?: (msg: string, err?: unknown) => void
}

/** The organization (or its workspace) was busy for longer than `lockTimeoutMs`: nothing was changed, the check should be tried again soon. */
export class ReconcileBusy extends Error {
  constructor() {
    super('the organization is busy')
    this.name = 'ReconcileBusy'
  }
}

/** Delay before retry number `attempts` (1 is the first): base, doubled each time, capped, with jitter (0.5x to 1x so a herd spreads out). */
export function backoffMs(attempts: number, baseMs: number, capMs: number): number {
  const raw = Math.min(capMs, baseMs * 2 ** Math.max(0, attempts - 1))
  return Math.max(1, Math.round(raw * (0.5 + Math.random() / 2)))
}

/** The role a person has, if any: the highest built-in one (owner > admin > manager > member), else one of the organization's own. */
function roleOf(userId: string, roles: Record<RoleKey, string[]>): RoleKey | null {
  const builtin = ORG_ROLES.find((r) => roles[r]?.includes(userId))
  if (builtin) return builtin
  return Object.entries(roles).find(([, ids]) => ids.includes(userId))?.[0] ?? null
}

// Checks made in this process while one is running for the same organization wait for it and share one more run (which
// reads Keycloak after all of them asked). That is only for callers that call this function directly; the API goes
// through the shared queue (plugins/reconciler.ts), which does the same across replicas and calls `reconcileRun`.
const flights = new Map<string, { done: Promise<void>; queued?: Promise<ReconcileResult> }>()

export function reconcileOrganization(db: Db, kc: KeycloakAdmin, orgId: string, opts: ReconcileOptions = {}): Promise<ReconcileResult> {
  const flight = flights.get(orgId)
  if (flight) {
    flight.queued ??= flight.done.then(() => reconcileOrganization(db, kc, orgId, opts))
    return flight.queued
  }
  const result = reconcileRun(db, kc, orgId, opts)
  flights.set(orgId, { done: result.then(() => {}, () => {}).then(() => void flights.delete(orgId)) })
  return result
}

/** One check of one organization, now. Throws `ReconcileBusy` when the locks were not free in `lockTimeoutMs`. */
export async function reconcileRun(db: Db, kc: KeycloakAdmin, orgId: string, opts: ReconcileOptions = {}): Promise<ReconcileResult> {
  try {
    return await reconcileOnce(db, kc, orgId, opts)
  } catch (err) {
    // Not there (looked at under the organization lock): deleted, or Keycloak announced a new organization before the
    // API stored it (it is still being created). There is nothing to compare; the creation fills the copy itself.
    if (err instanceof OrganizationGone) return { members: 0, addedMembers: 0, removedMembers: 0, groups: 0, rejectedMembers: 0, signedOut: 0 }
    if (err instanceof OwnerLockBusy || isLockTimeout(err)) throw new ReconcileBusy()
    throw err
  }
}

async function reconcileOnce(db: Db, kc: KeycloakAdmin, orgId: string, opts: ReconcileOptions): Promise<ReconcileResult> {
  // Asked before the lock is taken: nothing inside it may need a second connection from the pool.
  const limit = opts.seatLimit ? await opts.seatLimit(orgId) : null
  // Keycloak is read and the mirror written under the organization lock that the routes changing members and roles
  // take, so a change made in between is not undone by a list read before it. The lock is held for those two steps only.
  const lockTimeoutMs = opts.lockTimeoutMs
  const done = await withOwnerLock(db, orgId, async (tx) => {
    // The mirror is read BEFORE Keycloak: `kc_user.active` belongs to the person, not to the organization, so another
    // organization's check or writer (which hold their own owner lock, not this one) may change it any time. What is stored
    // now is the baseline of this check; its write below only replaces exactly that value. A change committed after this
    // read, whatever it is, makes the write lose (the newer value stays); a change committed before it is already in
    // Keycloak when the list is read. Reading it after the list would let a disable that committed in between become the
    // baseline, and the older list (person still enabled) would win over it.
    const snapshot = await readMirror(tx, orgId)
    const memberCount = snapshot.before.length
    const knownBefore = new Set(snapshot.before.map((b) => b.userId))
    // People who are not in the organization yet have no baseline (null): if the person exists already (another
    // organization) the value stored stays, and a follow-up check settles it.
    const stored = new Map<string, string>(snapshot.before.map((b) => [b.userId, b.version]))
    const [listed, roles, departments] = await Promise.all([kc.listMembers(orgId), kc.listRoleMembers(orgId), kc.listDepartments(orgId)])
    // Nobody at all, of an organization that has members, is far more likely a fault of Keycloak (or of what it was
    // asked) than everybody leaving: removing them would stop their timers and cut their access. Nothing is removed
    // (no member, department or membership of one); the roles Keycloak names for members and its departments are
    // still taken over. The ways of removing someone that name the person (the member routes, SCIM) are not affected.
    const suspect = listed.length === 0 && memberCount > 0
    /** The `active` each listed person has after the write (the list's value, or the newer stored one when the compare failed). */
    const effective = new Map<string, boolean>()
    let staleList = false

    // People who joined without an invitation (single sign-on, SCIM) may only take seats that are free.
    const rejected = await turnAwayBeyondSeats(tx, kc, orgId, listed.filter((u) => !knownBefore.has(u.id)), memberCount, limit, opts)
    const users = listed.filter((u) => !rejected.has(u.id))
    // Members Keycloak does not know of a role for are plain members.
    const rows = users.map((u) => ({ user: u, role: roleOf(u.id, roles) ?? 'member' }))

    const ids = users.map((u) => u.id)
    const idSet = suspect ? knownBefore : new Set(ids)
    const gone = [...knownBefore].filter((id) => !idSet.has(id))
    const leaving = gone
    const closed = await tx.transaction(async (tx) => {
      // Pushes finish first or see the memberships gone (only taken when somebody leaves).
      if (gone.length > 0) await lockOrgWorkspaces(tx, orgId, { timeoutMs: lockTimeoutMs })
      // Written after that lock: an audit row locks the organization's row, which a deletion holding the lock wants.
      for (const userId of rejected) {
        await tx.insert(schema.auditLog).values({ orgId, actorId: null, action: 'member.rejected', target: userId, detail: { reason: 'seat_limit', limit }, at: Date.now() })
      }
      for (const { user, role } of rows) {
        const seenVersion = stored.get(user.id) ?? null
        const [written] = await tx
          .insert(schema.kcUser)
          .values({ id: user.id, email: user.email, displayName: user.name, active: user.enabled })
          .onConflictDoUpdate({
            target: schema.kcUser.id,
            // A name from a token is better than none; do not blank it. `active` is a compare-and-set against the row VERSION
            // (xmin) read above, not the value: a re-enable and a disable that both committed since would leave the value
            // equal to the baseline (false -> true -> false) and the stale list would win. Any update of the row loses.
            set: {
              email: user.email,
              active: sql`case when ${schema.kcUser}.xmin::text = ${seenVersion}::text then ${user.enabled}::boolean else ${schema.kcUser.active} end`,
              ...(user.name ? { displayName: user.name } : {}),
            },
          })
          .returning({ active: schema.kcUser.active })
        effective.set(user.id, written!.active)
        if (written!.active !== user.enabled) staleList = true // a newer change won over this list
        await tx
          .insert(schema.kcOrgMember)
          .values({ orgId, userId: user.id, role })
          .onConflictDoUpdate({ target: [schema.kcOrgMember.orgId, schema.kcOrgMember.userId], set: { role } })
      }
      if (suspect) {
        for (const userId of knownBefore) {
          const role = roleOf(userId, roles)
          if (role) await tx.update(schema.kcOrgMember).set({ role }).where(and(eq(schema.kcOrgMember.orgId, orgId), eq(schema.kcOrgMember.userId, userId)))
        }
      }
      // Only the leavers of the snapshot (which the workspace lock above was taken for) are removed and announced; their
      // times stay on the server.
      // Someone who joined after the Keycloak read cannot be in the snapshot of this check: the writers that add members
      // (invitations, SCIM create, role and department changes) take the owner lock, so they come before or after this
      // whole run. The few writes that remain outside the lock are listed in the README; none of them adds or removes members.
      if (gone.length > 0) await tx.delete(schema.kcOrgMember).where(and(eq(schema.kcOrgMember.orgId, orgId), inArray(schema.kcOrgMember.userId, gone)))

      // Departments: the same ids and paths as Keycloak, with their members.
      const groupIds = departments.map((d) => d.id)
      if (!suspect) await tx.delete(schema.kcGroup).where(and(eq(schema.kcGroup.orgId, orgId), groupIds.length ? notInArray(schema.kcGroup.id, groupIds) : undefined))
      for (const d of departments) {
        await tx
          .insert(schema.kcGroup)
          .values({ id: d.id, orgId, path: d.path })
          .onConflictDoUpdate({ target: schema.kcGroup.id, set: { path: d.path } })
        // Only what differs is written: every written row makes devices pull everything again (`sync_epoch`).
        const members = d.memberIds.filter((m) => idSet.has(m))
        if (!suspect) await tx.delete(schema.kcGroupMember).where(and(eq(schema.kcGroupMember.groupId, d.id), members.length ? notInArray(schema.kcGroupMember.userId, members) : undefined))
        if (members.length) await tx.insert(schema.kcGroupMember).values(members.map((userId) => ({ groupId: d.id, userId }))).onConflictDoNothing()
      }
      // Last before the commit: it takes the push lock.
      return closeOpenWork(tx as unknown as Db, orgId, gone, { warn: (details: unknown, message?: string) => opts.log?.(message ?? 'sync', details) })
    })
    return { users, rejected, idSet, leaving, snapshot, departments, rows, effective, staleList, closed, suspect }
  }, { timeoutMs: lockTimeoutMs })
  // Announced after the commit, and only what changed: new, removed, another role, other departments.
  const { users: listedUsers, rejected, idSet, leaving, snapshot, departments, rows, effective, staleList, closed, suspect } = done
  // The account state as stored after the write (a newer change made elsewhere wins over this check's older list).
  const users = listedUsers.map((u) => ({ ...u, enabled: effective.get(u.id) ?? u.enabled }))
  const knownNow = new Set(snapshot.before.map((b) => b.userId))
  const wasActive = new Set(snapshot.before.filter((b) => b.active).map((b) => b.userId))
  const roleBefore = new Map(snapshot.before.map((b) => [b.userId, b.role]))
  const groupsBefore = snapshot.groups
  const groupsAfter = new Map<string, string[]>()
  for (const d of departments) for (const m of d.memberIds) if (idSet.has(m)) groupsAfter.set(m, [...(groupsAfter.get(m) ?? []), JSON.stringify(d.path)])
  const sameGroups = (a: string[] = [], b: string[] = []) => a.length === b.length && [...a].sort().every((p, i) => p === [...b].sort()[i])
  const changed = new Set(leaving)
  for (const { user, role } of rows) {
    if (!knownNow.has(user.id) || roleBefore.get(user.id) !== role || !sameGroups(groupsBefore.get(user.id), groupsAfter.get(user.id))) changed.add(user.id)
  }
  if (suspect) {
    opts.log?.(`Keycloak listed no member of ${orgId}, which has some: nobody was removed`, new Error('empty member list'))
    for (const id of knownNow) changed.add(id)
  }
  forgetMemberships(orgId, changed)
  if (closed > 0) await opts.onWorkClosed?.(orgId)
  let signedOut = 0
  const accountsChanged: string[] = []
  const toSignOut = new Set<string>()
  for (const u of users) {
    // Switched off or on since the mirror was last current: the replicas look at the account again.
    if (knownNow.has(u.id) ? u.enabled !== wasActive.has(u.id) : !u.enabled) accountsChanged.push(u.id)
    // A disabled account stops working now, not when its token runs out.
    if (!u.enabled && wasActive.has(u.id)) toSignOut.add(u.id)
  }
  forgetAccounts(accountsChanged) // a mass switch-off is one message, not one per person
  // The write lost against a newer change: what Keycloak says now is read by one more check (logout_pending stays).
  if (staleList) opts.requeue?.(1_000)
  signedOut = await signOutAccounts(db, kc, orgId, users, leaving, toSignOut, opts)
  const now = new Set(users.map((u) => u.id))
  return {
    rejectedMembers: rejected.size,
    signedOut,
    members: suspect ? knownNow.size : users.length,
    addedMembers: [...now].filter((id) => !knownNow.has(id)).length,
    removedMembers: leaving.length,
    groups: departments.length,
  }
}

/** Remembers that this account's sessions could not be ended (attempts + 1, due after a growing delay); returns the delay. */
async function rememberFailedLogout(db: Db, userId: string, baseMs: number, capMs: number): Promise<number> {
  const [row] = (await db.execute(sql`select attempts from logout_pending where user_id = ${userId}`)) as unknown as { attempts: number }[]
  const attempts = (row?.attempts ?? 0) + 1
  const delay = backoffMs(attempts, baseMs, capMs)
  const due = sql`now() + ${delay}::double precision * interval '1 millisecond'`
  await db
    .insert(schema.logoutPending)
    .values({ userId, attempts, notBefore: due })
    .onConflictDoUpdate({ target: schema.logoutPending.userId, set: { attempts, notBefore: due } })
  return delay
}

/**
 * Ends the sessions of an account that was just switched off (SCIM, outside a check). A failure is remembered like the
 * ones in a check (retried by the next check of an organization the person is in); returns the delay after which that
 * retry is due, or null when it worked.
 */
export async function signOutNow(db: Db, kc: KeycloakAdmin, userId: string, opts: Pick<ReconcileOptions, 'retryBaseMs' | 'retryCapMs' | 'log'> = {}): Promise<number | null> {
  try {
    await kc.logoutUser(userId)
    return null
  } catch (err) {
    opts.log?.(`could not sign out ${userId}; will retry`, err)
  }
  try {
    return await rememberFailedLogout(db, userId, opts.retryBaseMs ?? 5_000, opts.retryCapMs ?? 900_000)
  } catch (err) {
    opts.log?.(`could not record the sign-out of ${userId}`, err)
    return null
  }
}

/**
 * Ends the sessions of the accounts that were switched off: the ones that just changed (`fresh`) and the ones an
 * earlier run could not sign out (`logout_pending`, when their retry is due). A failure is remembered with a backoff and
 * the organization is queued again for then; a success, a reactivated account or one that left every organization
 * clears the memory. Returns how many were signed out.
 */
async function signOutAccounts(
  db: Db,
  kc: KeycloakAdmin,
  orgId: string,
  users: { id: string; enabled: boolean }[],
  leaving: string[],
  fresh: Set<string>,
  opts: ReconcileOptions,
): Promise<number> {
  const log = opts.log ?? (() => {})
  const base = opts.retryBaseMs ?? 5_000
  const cap = opts.retryCapMs ?? 900_000
  const enabled = users.filter((u) => u.enabled).map((u) => u.id)
  const disabled = users.filter((u) => !u.enabled).map((u) => u.id)
  let due: string[] = [...fresh]
  try {
    // Switched on again (nothing to end) or gone from every organization (the removal ended their access): forget them.
    if (enabled.length > 0) await db.delete(schema.logoutPending).where(inArray(schema.logoutPending.userId, enabled))
    if (leaving.length > 0) {
      await db.execute(sql`delete from logout_pending where user_id in (${sql.join(leaving.map((l) => sql`${l}`), sql`, `)}) and not exists (select 1 from kc_org_member m where m.user_id = logout_pending.user_id)`)
    }
    if (disabled.length > 0) {
      const rows = (await db.execute(
        sql`select user_id from logout_pending where user_id in (${sql.join(disabled.map((d) => sql`${d}`), sql`, `)}) and not_before <= now()`,
      )) as unknown as { user_id: string }[]
      due = [...new Set([...due, ...rows.map((r) => r.user_id)])]
    }
  } catch (err) {
    log(`could not read the pending sign-outs of ${orgId}`, err)
  }
  let signedOut = 0
  let nextRetry = 0
  for (const userId of due) {
    // Looked at again right before the call: the account may have been switched on after the list this run read
    // (a reactivation committed in between must not end the person's sessions).
    try {
      const [now] = await db.select({ active: schema.kcUser.active }).from(schema.kcUser).where(eq(schema.kcUser.id, userId))
      if (now?.active) {
        await db.delete(schema.logoutPending).where(eq(schema.logoutPending.userId, userId))
        continue
      }
    } catch (err) {
      log(`could not check the account of ${userId} before signing it out`, err)
    }
    const ok = await kc.logoutUser(userId).then(
      () => true,
      (err: unknown) => {
        log(`could not sign out ${userId} (organization ${orgId}); will retry`, err)
        return false
      },
    )
    try {
      if (ok) {
        signedOut++
        await db.delete(schema.logoutPending).where(eq(schema.logoutPending.userId, userId))
        continue
      }
      if (opts.stats) opts.stats.logoutFailures++
      const delay = await rememberFailedLogout(db, userId, base, cap)
      nextRetry = nextRetry === 0 ? delay : Math.min(nextRetry, delay)
    } catch (err) {
      log(`could not record the sign-out of ${userId}`, err)
    }
  }
  if (nextRetry > 0) opts.requeue?.(nextRetry)
  return signedOut
}

interface Mirror {
  before: { userId: string; active: boolean; role: RoleKey; /** `kc_user.xmin` as read: the row version the compare-and-set of `active` is made against. */ version: string }[]
  /** Departments (their paths as JSON) of each person of the organization. */
  groups: Map<string, string[]>
}

/** What the mirror holds for an organization now: its members with account state and role, and their departments. */
async function readMirror(db: Db, orgId: string): Promise<Mirror> {
  const before = await db
    .select({ userId: schema.kcOrgMember.userId, active: schema.kcUser.active, role: schema.kcOrgMember.role, version: sql<string>`${schema.kcUser}.xmin::text` })
    .from(schema.kcOrgMember)
    .innerJoin(schema.kcUser, eq(schema.kcUser.id, schema.kcOrgMember.userId))
    .where(eq(schema.kcOrgMember.orgId, orgId))
  const groups = new Map<string, string[]>()
  for (const g of await db
    .select({ userId: schema.kcGroupMember.userId, path: schema.kcGroup.path })
    .from(schema.kcGroupMember)
    .innerJoin(schema.kcGroup, eq(schema.kcGroup.id, schema.kcGroupMember.groupId))
    .where(eq(schema.kcGroup.orgId, orgId))) {
    groups.set(g.userId, [...(groups.get(g.userId) ?? []), JSON.stringify(g.path)])
  }
  return { before, groups }
}

/**
 * Takes the newcomers beyond the free seats out of the organization (in Keycloak; the mirror never saw them).
 * A pending invitation holds a seat for its address, so the invitee is let in; anyone else needs a free one.
 */
async function turnAwayBeyondSeats(
  db: Db,
  kc: KeycloakAdmin,
  orgId: string,
  newcomers: { id: string; email: string | null }[],
  members: number,
  limit: number | null,
  opts: ReconcileOptions = {},
): Promise<Set<string>> {
  const out = new Set<string>()
  if (limit === null || newcomers.length === 0) return out
  const pending = await db
    .select({ email: schema.orgInvitation.email })
    .from(schema.orgInvitation)
    .where(and(eq(schema.orgInvitation.orgId, orgId), isNull(schema.orgInvitation.acceptedAt)))
  const invited = new Set(pending.map((p) => p.email.toLowerCase()))
  let free = limit - members - pending.length
  for (const u of newcomers) {
    if (u.email && invited.has(u.email.toLowerCase())) continue
    if (free > 0) {
      free--
      continue
    }
    try {
      await kc.removeMember(orgId, u.id)
      out.add(u.id)
    } catch {
      // Keycloak is busy: the person stays for now and the next check tries again.
      if (opts.stats) opts.stats.removeFailures++
    }
  }
  return out
}

/** Organizations the user belongs to (mirror), for an event about one person. */
export async function orgsOfUser(db: Db, userId: string): Promise<string[]> {
  const rows = await db.select({ orgId: schema.kcOrgMember.orgId }).from(schema.kcOrgMember).where(eq(schema.kcOrgMember.userId, userId))
  return rows.map((r) => r.orgId)
}

