// Per-key budgets over a sliding minute, for what the per-address rate limit cannot see: one signed-in
// account (or one SCIM key) using up storage, CPU or connections.
//
// Two kinds, and which one a budget is matters once there are several API replicas:
//  - `Quota`: counts in this process's memory (a window that starts at the key's first spend). Each replica has its
//    own, so the cluster-wide cap is the limit times the replicas. Right for per-minute anti-flood budgets; their
//    limits are divided by the number of live replicas (`perReplica`, plugins/heartbeat.ts).
//  - `SharedQuota`: counts in the table `quota_counter`, one atomic statement on the database clock, so the budget
//    holds across every replica. For the long-window budgets (a day of pushed bytes) and the single sign-on changes.

import { sql } from 'drizzle-orm'
import type { Db } from '../db/index.ts'
import type { FastifyBaseLogger } from 'fastify'
import { CoalescedWarn } from './bus.ts'
import { HttpProblem } from './errors.ts'

/**
 * A per-minute limit for one of `replicas` API processes, so that all of them together allow about `max`: the limit
 * divided by the divisor, rounded up, never below `floor` (default 1; budgets whose single request costs a lot pass
 * that cost, or one legitimate request could never go through).
 */
export const perReplica = (max: number, divisor = 1, floor = 1) => Math.max(floor, Math.ceil(max / Math.max(1, divisor)))

export class Quota {
  private readonly buckets = new Map<string, { used: number; resetAt: number }>()
  private readonly max: () => number
  private readonly windowMs: number

  /** `max` as a function is asked at every spend: a limit divided among replicas changes with their number. */
  constructor(max: number | (() => number), windowMs = 60_000) {
    this.max = typeof max === 'function' ? max : () => max
    this.windowMs = windowMs
  }

  /** Spends `cost` from the key's budget; false if that would go over it. */
  take(key: string, cost = 1, now = Date.now()): boolean {
    let bucket = this.buckets.get(key)
    if (!bucket || bucket.resetAt <= now) {
      bucket = { used: 0, resetAt: now + this.windowMs }
      this.buckets.set(key, bucket)
      if (this.buckets.size > 10_000) this.sweep(now)
    }
    if (bucket.used + cost > this.max()) return false
    bucket.used += cost
    return true
  }

  /** Seconds until the key's budget starts again. */
  retryAfter(key: string, now = Date.now()): number {
    const bucket = this.buckets.get(key)
    return bucket ? Math.max(1, Math.ceil((bucket.resetAt - now) / 1000)) : 1
  }

  /** Spends or throws the 429 the clients already know how to wait out. */
  spend(key: string, cost = 1, what = 'requests'): void {
    if (!this.take(key, cost)) {
      throw new HttpProblem(429, 'quota_exceeded', `this account has used its budget of ${what} for the minute; try again shortly`, { 'retry-after': String(this.retryAfter(key)) })
    }
  }

  private sweep(now: number) {
    for (const [key, bucket] of this.buckets) if (bucket.resetAt <= now) this.buckets.delete(key)
  }
}

/** The budgets kept in the database: key prefix and window length in seconds (the sweeper needs both). */
export const SHARED_QUOTAS = {
  pushDay: { name: 'push-day', windowSec: 24 * 60 * 60 },
  ssoChanges: { name: 'sso-changes', windowSec: 60 },
} as const

/**
 * A budget kept in the database, shared by every API replica. The window is a FIXED one aligned to the epoch of the
 * database clock (a day is a UTC day, a minute a clock minute), not one that starts at the key's first spend like
 * `Quota`'s: replicas share no "first spend" without a read-modify-write, and a fixed window needs one statement.
 * The check and the charge are that one statement (an upsert whose update refuses to pass the limit), so concurrent
 * spends on any replicas cannot over-consume.
 *
 * Failure: `spend` throws what the database throws, so the request fails as it does when the database is down
 * (right for a push, which needs the database anyway). With `failOpen` a database error instead falls back to a
 * per-process `Quota` with the same limit (a coalesced warning says so): an unreachable counter table must not lock
 * people out of a feature that is not otherwise broken.
 */
export class SharedQuota {
  private readonly local: Quota | null
  private readonly warnOnce: CoalescedWarn | null
  private readonly db: Db
  private readonly name: string
  private readonly max: number
  private readonly windowSec: number

  constructor(db: Db, name: string, max: number, windowSec: number, options: { failOpen?: boolean; log?: Pick<FastifyBaseLogger, 'warn'>; localMax?: number | (() => number) } = {}) {
    this.db = db
    this.name = name
    this.max = max
    this.windowSec = windowSec
    this.warnOnce = options.log ? new CoalescedWarn(options.log, 60_000) : null
    this.local = options.failOpen ? new Quota(options.localMax ?? max, windowSec * 1000) : null
  }

  /** Spends `cost`; `retryAfter` (seconds to the end of the window, database clock) is set when over the limit. */
  async take(key: string, cost = 1): Promise<{ ok: true } | { ok: false; retryAfter: number }> {
    const full = `${this.name}:${key}`
    try {
      // A spend that can never fit must not create the row (the insert half of the upsert has no limit check).
      if (cost <= this.max) {
        const rows = (await this.db.execute(sql`
          insert into quota_counter (key, window_start, used)
          values (${full}, to_timestamp(floor(extract(epoch from now()) / ${this.windowSec}::numeric) * ${this.windowSec}::numeric), ${cost})
          on conflict (key, window_start) do update set used = quota_counter.used + ${cost}
            where quota_counter.used + ${cost} <= ${this.max}
          returning used`)) as unknown as unknown[]
        if (rows.length > 0) return { ok: true }
      }
      const [left] = (await this.db.execute(sql`
        select ceil(${this.windowSec}::numeric - mod(extract(epoch from now()), ${this.windowSec}::numeric)) as left`)) as unknown as { left: string }[]
      return { ok: false, retryAfter: Math.max(1, Number(left?.left ?? this.windowSec)) }
    } catch (err) {
      if (!this.local) throw err
      this.warnOnce?.warn(`quota ${this.name}: the shared counter failed; counting in this process only`, { err })
      return this.local.take(key, cost) ? { ok: true } : { ok: false, retryAfter: this.local.retryAfter(key) }
    }
  }

  /** Spends or throws the same 429 as `Quota.spend`. */
  async spend(key: string, cost = 1, what = 'requests', period = 'the day'): Promise<void> {
    const r = await this.take(key, cost)
    if (!r.ok) {
      throw new HttpProblem(429, 'quota_exceeded', `this account has used its budget of ${what} for ${period}; try again shortly`, { 'retry-after': String(r.retryAfter) })
    }
  }
}

/**
 * Deletes the windows that ended more than one whole window ago (that is: everything older than the previous and the
 * current window, so a spend near a boundary never meets a deleted row). `windowSec` per name prefix, as the keys are
 * stored `<name>:<key>`. Idempotent, takes only row locks on rows nobody spends against, safe on every replica at once.
 */
export async function sweepQuotaCounters(db: Db, windows: Record<string, number> = Object.fromEntries(Object.values(SHARED_QUOTAS).map((w) => [w.name, w.windowSec]))): Promise<number> {
  let removed = 0
  for (const [name, windowSec] of Object.entries(windows)) {
    const rows = (await db.execute(sql`
      delete from quota_counter
      where key like ${`${name.replace(/[\\%_]/g, '\\$&')}:%`}
        and window_start < to_timestamp(floor(extract(epoch from now()) / ${windowSec}::numeric) * ${windowSec}::numeric) - make_interval(secs => ${windowSec})
      returning 1`)) as unknown as unknown[]
    removed += rows.length
  }
  return removed
}
