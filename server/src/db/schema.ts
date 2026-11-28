// Server database schema (Drizzle, PostgreSQL).
//
// Two groups of tables:
//  - Synced tables mirror the client's SQLite schema
//    (crates/zeima-core/migrations): the same columns and names, with uuid ids
//    and jsonb in place of text ids and JSON text. Times stay unix ms (bigint)
//    so the client and server compare values without conversion.
//  - Server-only tables: organizations, the Keycloak mirror (`kc_*`),
//    devices, entitlements and the audit log.
//
// Row-level security is added in the migration after the tables
// (drizzle/0001_rls.sql). Keep the two in sync when adding a table.

import { sql } from 'drizzle-orm'
import {
  bigint,
  bigserial,
  boolean,
  check,
  index,
  integer,
  jsonb,
  pgSequence,
  pgTable,
  primaryKey,
  text,
  timestamp,
  uniqueIndex,
  uuid,
} from 'drizzle-orm/pg-core'

const ms = (name: string) => bigint(name, { mode: 'number' })

/** Columns every synced row carries (SPEC §4). */
const synced = () => ({
  createdAt: ms('created_at').notNull(),
  updatedAt: ms('updated_at').notNull(),
  /** Tombstone: deleted rows stay so other devices learn about the delete. */
  deletedAt: ms('deleted_at'),
  /** Hybrid logical clock of the last write; decides field-level conflicts. */
  hlc: text('hlc').notNull(),
  originDevice: uuid('origin_device').notNull(),
})

// ---------------------------------------------------------------- server only

export const organization = pgTable('organization', {
  /** Same id as the Keycloak organization. */
  id: uuid('id').primaryKey(),
  name: text('name').notNull(),
  createdAt: ms('created_at').notNull(),
})

/** Mirror of the Keycloak user, refreshed from tokens and webhooks. */
export const kcUser = pgTable('kc_user', {
  /** Keycloak `sub`. */
  id: uuid('id').primaryKey(),
  email: text('email'),
  displayName: text('display_name'),
  locale: text('locale'),
  /** Profile picture as a small `data:image/…;base64,…` URL (the app shrinks it before sending). */
  avatar: text('avatar'),
  active: boolean('active').notNull().default(true),
  lastSeenAt: ms('last_seen_at'),
})

export const kcGroup = pgTable(
  'kc_group',
  {
    id: uuid('id').primaryKey(),
    orgId: uuid('org_id')
      .notNull()
      .references(() => organization.id, { onDelete: 'cascade' }),
    /** Full Keycloak path, e.g. `/orgs/<orgId>/groups/dev/backend`. */
    path: text('path').notNull(),
  },
  (t) => [uniqueIndex('kc_group_path').on(t.path)],
)

export const kcGroupMember = pgTable(
  'kc_group_member',
  {
    groupId: uuid('group_id')
      .notNull()
      .references(() => kcGroup.id, { onDelete: 'cascade' }),
    userId: uuid('user_id')
      .notNull()
      .references(() => kcUser.id, { onDelete: 'cascade' }),
  },
  (t) => [primaryKey({ columns: [t.groupId, t.userId] })],
)

/**
 * A role of an organization: what its holders may do (action → scope). The
 * built-in roles (`key` owner, admin, manager, member) have a row only once
 * an admin has changed them; the others are the organization's own. A
 * person's role is a Keycloak group named by `key` or, for the own ones, by `id`.
 */
export const orgRole = pgTable(
  'org_role',
  {
    id: uuid('id').primaryKey(),
    orgId: uuid('org_id')
      .notNull()
      .references(() => organization.id, { onDelete: 'cascade' }),
    /** `admin`, `manager` or `member` for a built-in role that was changed; null for the organization's own. */
    key: text('key'),
    name: text('name').notNull(),
    description: text('description').notNull().default(''),
    permissions: jsonb('permissions').$type<Record<string, string>>().notNull().default({}),
  },
  (t) => [
    uniqueIndex('org_role_name').on(t.orgId, sql`lower(${t.name})`),
    uniqueIndex('org_role_key').on(t.orgId, t.key).where(sql`${t.key} IS NOT NULL`),
  ],
)

/** A job description the organization defines; people are given one (shown in the directory). */
export const orgJob = pgTable(
  'org_job',
  {
    id: uuid('id').primaryKey(),
    orgId: uuid('org_id')
      .notNull()
      .references(() => organization.id, { onDelete: 'cascade' }),
    name: text('name').notNull(),
    /** What the job is, in a sentence or two. */
    description: text('description').notNull().default(''),
  },
  (t) => [uniqueIndex('org_job_name').on(t.orgId, sql`lower(${t.name})`)],
)

/**
 * Who is present in an organization (SPEC 5.10). UNLOGGED (created that way in drizzle/0017): the rows are worth
 * nothing after a crash, devices report again within a minute. Only the owner role reaches it (no grant to
 * `zeima_app`): the API checks that the caller is a member of the organization before it reads or writes.
 */
export const presence = pgTable(
  'presence',
  {
    orgId: uuid('org_id')
      .notNull()
      .references(() => organization.id, { onDelete: 'cascade' }),
    userId: uuid('user_id')
      .notNull()
      .references(() => kcUser.id, { onDelete: 'cascade' }),
    state: text('state').notNull(),
    projectId: uuid('project_id'),
    since: ms('since').notNull(),
    seen: ms('seen').notNull(),
  },
  (t) => [primaryKey({ columns: [t.orgId, t.userId] }), index('presence_user').on(t.userId)],
)

/** How many sockets a person has open on a replica (UNLOGGED, owner only). */
export const wsConn = pgTable(
  'ws_conn',
  {
    replicaId: text('replica_id').notNull(),
    userId: uuid('user_id').notNull(),
    n: integer('n').notNull(),
  },
  (t) => [primaryKey({ columns: [t.replicaId, t.userId] }), index('ws_conn_user').on(t.userId)],
)

/** The API replicas that are alive: each one refreshes its row every few seconds (UNLOGGED, owner only). */
export const replica = pgTable('replica', {
  id: text('id').primaryKey(),
  heartbeatAt: timestamp('heartbeat_at', { withTimezone: true }).notNull().defaultNow(),
})

/**
 * Leader lease of a periodic job (owner only, no grant to `zeima_app`): the replica named in `holder` runs it until
 * `until` (database clock) unless it renews; `last_run` is when it last ran, so a change of leader does not run it twice.
 */
export const jobLease = pgTable('job_lease', {
  name: text('name').primaryKey(),
  holder: text('holder').notNull(),
  until: timestamp('until', { withTimezone: true }).notNull(),
  lastRun: timestamp('last_run', { withTimezone: true }),
})

/**
 * Organizations whose member copy must be checked against Keycloak (owner only). One row per organization: requests
 * coalesce into it. A worker claims a row (`claimed_by`, until `claimed_until`, so a crashed worker's claim expires),
 * runs, and deletes it; a request that arrives during the run sets `dirty` and one more run follows. `not_before`
 * delays a retry (a later request never shortens it) and `attempts` counts the failures in a row.
 */
export const reconcileRequest = pgTable('reconcile_request', {
  orgId: uuid('org_id').primaryKey(),
  requestedAt: timestamp('requested_at', { withTimezone: true }).notNull().defaultNow(),
  notBefore: timestamp('not_before', { withTimezone: true }).notNull().defaultNow(),
  claimedBy: text('claimed_by'),
  claimedUntil: timestamp('claimed_until', { withTimezone: true }),
  dirty: boolean('dirty').notNull().default(false),
  attempts: integer('attempts').notNull().default(0),
  lastError: text('last_error'),
})

/**
 * Spent budget of the quotas that must hold across all API replicas (owner only, logged: a restart of the database
 * must not give a day's budget back). One row per key and fixed window; `window_start` is computed on the database
 * clock, `used` is raised by one atomic upsert that refuses to pass the limit (plugins/quota.ts, `SharedQuota`).
 */
export const quotaCounter = pgTable(
  'quota_counter',
  {
    key: text('key').notNull(),
    windowStart: timestamp('window_start', { withTimezone: true }).notNull(),
    used: bigint('used', { mode: 'number' }).notNull(),
  },
  (t) => [primaryKey({ columns: [t.key, t.windowStart] })],
)

/** Accounts that were switched off and whose sessions Keycloak has not yet ended (owner only); retried with a backoff. */
export const logoutPending = pgTable('logout_pending', {
  userId: uuid('user_id')
    .primaryKey()
    .references(() => kcUser.id, { onDelete: 'cascade' }),
  attempts: integer('attempts').notNull().default(0),
  notBefore: timestamp('not_before', { withTimezone: true }).notNull().defaultNow(),
})

export const kcOrgMember = pgTable(
  'kc_org_member',
  {
    orgId: uuid('org_id')
      .notNull()
      .references(() => organization.id, { onDelete: 'cascade' }),
    userId: uuid('user_id')
      .notNull()
      .references(() => kcUser.id, { onDelete: 'cascade' }),
    role: text('role').notNull(),
    /** The job description the person has (the organization defines them). */
    jobId: uuid('job_id').references(() => orgJob.id, { onDelete: 'set null' }),
    /**
     * When someone who had been removed came back (database clock, unix ms; set by a trigger, 0022): changes they made
     * before it are refused. Null for everyone who joined for the first time.
     */
    joinedAt: ms('joined_at'),
  },
  (t) => [
    primaryKey({ columns: [t.orgId, t.userId] }),
    // Requests look up a person's memberships.
    index('kc_org_member_user').on(t.userId),
  ],
)

/** Who was removed from an organization (kept by a trigger on `kc_org_member`, 0022): tells a rejoin from a first join. Owner only. */
export const kcOrgRemoved = pgTable(
  'kc_org_removed',
  {
    orgId: uuid('org_id')
      .notNull()
      .references(() => organization.id, { onDelete: 'cascade' }),
    userId: uuid('user_id').notNull(),
  },
  (t) => [primaryKey({ columns: [t.orgId, t.userId] })],
)

/** An invitation that has been sent and not yet accepted; the role is given when the invitee signs in. */
export const orgInvitation = pgTable(
  'org_invitation',
  {
    id: uuid('id').primaryKey().defaultRandom(),
    orgId: uuid('org_id')
      .notNull()
      .references(() => organization.id, { onDelete: 'cascade' }),
    /** Lower case. */
    email: text('email').notNull(),
    role: text('role').notNull(),
    invitedBy: uuid('invited_by'),
    /** Departments the person is put into when they join. */
    groupIds: uuid('group_ids').array().notNull().default(sql`'{}'::uuid[]`),
    /** The job description they get when they join. */
    jobId: uuid('job_id').references(() => orgJob.id, { onDelete: 'set null' }),
    createdAt: ms('created_at').notNull(),
    acceptedAt: ms('accepted_at'),
  },
  (t) => [
    uniqueIndex('org_invitation_pending').on(t.orgId, t.email).where(sql`${t.acceptedAt} IS NULL`),
  ],
)

export const device = pgTable(
  'device',
  {
    /** The client's per-install `device_id`. */
    id: uuid('id').primaryKey(),
    userId: uuid('user_id')
      .notNull()
      .references(() => kcUser.id, { onDelete: 'cascade' }),
    name: text('name').notNull(),
    platform: text('platform').notNull(),
    appVersion: text('app_version'),
    createdAt: ms('created_at').notNull(),
    lastSeenAt: ms('last_seen_at'),
  },
  (t) => [index('device_user').on(t.userId)],
)

/** What a user or an organization may use (licensing, SPEC §6). */
export const entitlement = pgTable(
  'entitlement',
  {
    id: uuid('id').primaryKey(),
    userId: uuid('user_id').references(() => kcUser.id, { onDelete: 'cascade' }),
    orgId: uuid('org_id').references(() => organization.id, { onDelete: 'cascade' }),
    plan: text('plan').notNull(),
    seats: integer('seats'),
    features: jsonb('features').notNull().default({}),
    validUntil: ms('valid_until'),
    /** A vendor-signed license token (self-hosted); served to clients as it is. */
    token: text('token'),
    /** Subscription details from the billing provider (cloud). */
    billing: jsonb('billing'),
    updatedAt: ms('updated_at').notNull(),
  },
  (t) => [check('entitlement_subject', sql`(${t.userId} IS NULL) <> (${t.orgId} IS NULL)`)],
)

/** Which addons an organization lets its people use (the apps enforce it). */
export const orgAddonPolicy = pgTable('org_addon_policy', {
  orgId: uuid('org_id')
    .primaryKey()
    .references(() => organization.id, { onDelete: 'cascade' }),
  /** `open`: any addon; `allowlist`: only the ones in `allowed`. */
  mode: text('mode').notNull().default('open'),
  /** Only addons signed by a publisher the app trusts. */
  requireSigned: boolean('require_signed').notNull().default(false),
  allowed: text('allowed').array().notNull().default(sql`'{}'::text[]`),
  updatedAt: ms('updated_at').notNull(),
})

/** A key an identity provider uses to provision the people of one organization (SCIM). Only a hash is kept. */
export const scimToken = pgTable(
  'scim_token',
  {
    id: uuid('id').primaryKey().defaultRandom(),
    orgId: uuid('org_id')
      .notNull()
      .references(() => organization.id, { onDelete: 'cascade' }),
    name: text('name').notNull(),
    /** SHA-256 of the token, hex. */
    hash: text('hash').notNull().unique(),
    /** The first characters, to tell the keys apart in a list. */
    hint: text('hint').notNull(),
    createdBy: uuid('created_by'),
    createdAt: ms('created_at').notNull(),
    lastUsedAt: ms('last_used_at'),
  },
  (t) => [index('scim_token_org').on(t.orgId)],
)

export const auditLog = pgTable(
  'audit_log',
  {
    id: bigserial('id', { mode: 'number' }).primaryKey(),
    orgId: uuid('org_id').references(() => organization.id, { onDelete: 'cascade' }),
    actorId: uuid('actor_id'),
    action: text('action').notNull(),
    target: text('target'),
    detail: jsonb('detail').notNull().default({}),
    at: ms('at').notNull(),
  },
  (t) => [index('audit_log_org_at').on(t.orgId, t.at)],
)

// --------------------------------------------------------------------- synced

/**
 * A workspace is owned by one user (`kind = 'personal'`) or by an
 * organization (`kind = 'org'`). Row-level security keys on these two columns.
 */
export const workspace = pgTable(
  'workspace',
  {
    id: uuid('id').primaryKey(),
    kind: text('kind').notNull(),
    ownerId: uuid('owner_id').references(() => kcUser.id),
    orgId: uuid('org_id').references(() => organization.id),
    name: text('name').notNull(),
    settings: jsonb('settings').notNull().default({}),
    ...synced(),
  },
  (t) => [
    check('workspace_kind', sql`${t.kind} IN ('personal', 'org')`),
    check(
      'workspace_owner',
      sql`(${t.kind} = 'personal' AND ${t.ownerId} IS NOT NULL AND ${t.orgId} IS NULL)
          OR (${t.kind} = 'org' AND ${t.orgId} IS NOT NULL AND ${t.ownerId} IS NULL)`,
    ),
    // One shared workspace per organization.
    uniqueIndex('workspace_one_per_org').on(t.orgId).where(sql`${t.kind} = 'org'`),
  ],
)

const workspaceId = () =>
  uuid('workspace_id')
    .notNull()
    .references(() => workspace.id)

export const project = pgTable(
  'project',
  {
    id: uuid('id').primaryKey(),
    workspaceId: workspaceId(),
    name: text('name').notNull(),
    alias: text('alias'),
    color: text('color').notNull(),
    parentId: uuid('parent_id'),
    client: text('client'),
    budgetMinutes: integer('budget_minutes'),
    budgetPeriod: text('budget_period').notNull().default('total'),
    budgetWarnPct: integer('budget_warn_pct').notNull().default(80),
    billableDefault: boolean('billable_default').notNull().default(false),
    status: text('status').notNull().default('active'),
    ...synced(),
  },
  (t) => [
    uniqueIndex('project_alias_unique')
      .on(t.workspaceId, sql`lower(${t.alias})`)
      .where(sql`${t.alias} IS NOT NULL AND ${t.deletedAt} IS NULL`),
    check('project_budget_period', sql`${t.budgetPeriod} IN ('total', 'monthly', 'weekly')`),
    check('project_status', sql`${t.status} IN ('active', 'paused', 'archived')`),
  ],
)

export const tag = pgTable(
  'tag',
  {
    id: uuid('id').primaryKey(),
    workspaceId: workspaceId(),
    name: text('name').notNull(),
    color: text('color').notNull(),
    projectId: uuid('project_id').references(() => project.id),
    groupName: text('group_name'),
    ...synced(),
  },
  (t) => [
    uniqueIndex('tag_name_unique')
      .on(t.workspaceId, sql`coalesce(${t.projectId}::text, '')`, sql`lower(${t.name})`)
      .where(sql`${t.deletedAt} IS NULL`),
  ],
)

export const timeEntry = pgTable(
  'time_entry',
  {
    id: uuid('id').primaryKey(),
    workspaceId: workspaceId(),
    userId: uuid('user_id')
      .notNull()
      .references(() => kcUser.id),
    projectId: uuid('project_id').references(() => project.id),
    startAt: ms('start_at').notNull(),
    endAt: ms('end_at'),
    tz: text('tz').notNull(),
    note: text('note').notNull().default(''),
    billable: boolean('billable').notNull().default(false),
    source: text('source').notNull(),
    sourceRef: text('source_ref'),
    locked: boolean('locked').notNull().default(false),
    ...synced(),
  },
  (t) => [
    index('time_entry_range')
      .on(t.userId, t.startAt)
      .where(sql`${t.deletedAt} IS NULL`),
    // At most one running entry per user.
    uniqueIndex('time_entry_one_running')
      .on(t.userId)
      .where(sql`${t.endAt} IS NULL AND ${t.deletedAt} IS NULL`),
    check('time_entry_range_ok', sql`${t.endAt} IS NULL OR ${t.endAt} >= ${t.startAt}`),
  ],
)

/** Tags of an entry; sync treats the tag set as one field of the entry. */
export const timeEntryTag = pgTable(
  'time_entry_tag',
  {
    entryId: uuid('entry_id')
      .notNull()
      .references(() => timeEntry.id, { onDelete: 'cascade' }),
    tagId: uuid('tag_id')
      .notNull()
      .references(() => tag.id),
  },
  (t) => [primaryKey({ columns: [t.entryId, t.tagId] })],
)

export const pause = pgTable(
  'pause',
  {
    id: uuid('id').primaryKey(),
    workspaceId: workspaceId(),
    userId: uuid('user_id')
      .notNull()
      .references(() => kcUser.id),
    startAt: ms('start_at').notNull(),
    endAt: ms('end_at'),
    kind: text('kind').notNull(),
    ruleId: text('rule_id'),
    accepted: boolean('accepted'),
    resumeEntryId: uuid('resume_entry_id').references(() => timeEntry.id),
    ...synced(),
  },
  (t) => [
    index('pause_range')
      .on(t.userId, t.startAt)
      .where(sql`${t.deletedAt} IS NULL`),
    uniqueIndex('pause_one_open')
      .on(t.userId)
      .where(sql`${t.endAt} IS NULL AND ${t.deletedAt} IS NULL`),
    check('pause_range_ok', sql`${t.endAt} IS NULL OR ${t.endAt} >= ${t.startAt}`),
  ],
)

// ----------------------------------------------------------------------- sync

/** Orders changes for pull cursors; one sequence for all workspaces. */
export const syncSeq = pgSequence('sync_seq')

/** Numbers the bumps of `sync_epoch`: every bump gets a value never used before. */
export const syncEpochSeq = pgSequence('sync_epoch_seq')

/**
 * Changes whenever what a person may see of an organization's rows may have changed (drizzle/0021_sync_resync.sql): one
 * row per person (`u:<id>`) and per organization (`o:<id>`), none until the first change. A device whose epoch differs
 * pulls everything again. Owner only: requests read their own through `sync_epoch_of`; triggers write it.
 */
export const syncEpoch = pgTable('sync_epoch', {
  scope: text('scope').primaryKey(),
  epoch: bigint('epoch', { mode: 'number' }).notNull(),
})

/**
 * The scopes a transaction will bump when it commits (empty in every committed state). Bumping at the commit, all at
 * once and in one order, keeps the locks on `sync_epoch` short and free of deadlocks. Owner only.
 */
export const syncEpochPending = pgTable(
  'sync_epoch_pending',
  {
    txid: bigint('txid', { mode: 'number' }).notNull(),
    scope: text('scope').notNull(),
  },
  (t) => [primaryKey({ columns: [t.txid, t.scope] })],
)

/**
 * The merged state of every synced row, as the sync merge keeps it
 * (src/sync/merge.ts): each field with the HLC that set it, and the latest
 * delete. This is the source of truth for pull. The typed tables above are
 * filled from it for server-side reports and are not read by sync.
 */
export const syncRow = pgTable(
  'sync_row',
  {
    workspaceId: workspaceId(),
    tableName: text('table_name').notNull(),
    rowId: uuid('row_id').notNull(),
    /** `{ [field]: { v, h } }` */
    fields: jsonb('fields').notNull().default({}),
    deleted: text('deleted'),
    /** Set to the next sequence value whenever the state changes. */
    seq: bigint('seq', { mode: 'number' })
      .notNull()
      .default(sql`nextval('sync_seq')`),
  },
  (t) => [
    primaryKey({ columns: [t.workspaceId, t.tableName, t.rowId] }),
    index('sync_row_seq').on(t.seq),
    // Pull reads each visible workspace on its own (modules/sync/routes.ts).
    index('sync_row_workspace_seq').on(t.workspaceId, t.seq),
    // The rows a push has written but not numbered yet (SYNC_PARALLEL_PUSH); empty in every committed state.
    index('sync_row_unstamped').on(t.workspaceId).where(sql`${t.seq} = 0`),
    // Running time entries and open pauses, by person: stopped when someone is removed (sync/open-work.ts).
    index('sync_row_open')
      .on(t.workspaceId, sql`lower(${t.fields} -> 'userId' ->> 'v')`)
      .where(sql`${t.tableName} IN ('time_entry', 'pause') AND (CASE WHEN ${t.fields} ? 'span' THEN ${t.fields} -> 'span' -> 'v' ->> 'endAt' ELSE ${t.fields} -> 'endAt' ->> 'v' END) IS NULL`),
  ],
)

/**
 * What each workspace holds (rows, and bytes as `pg_column_size(fields)` of the stored values), kept by statement
 * triggers on `sync_row` (drizzle/0020_sync_scaling.sql). Owner only: requests read it through `sync_usage_of`.
 */
export const syncUsage = pgTable('sync_usage', {
  workspaceId: uuid('workspace_id')
    .primaryKey()
    .references(() => workspace.id, { onDelete: 'cascade' }),
  rows: bigint('rows', { mode: 'number' }).notNull().default(0),
  bytes: bigint('bytes', { mode: 'number' }).notNull().default(0),
})

/** The API replicas that are running, one row each, renewed every few seconds (plugins/heartbeat.ts). */
export const replicaHeartbeat = pgTable('replica_heartbeat', {
  id: uuid('id').primaryKey(),
  seenAt: timestamp('seen_at', { withTimezone: true }).notNull().defaultNow(),
})
