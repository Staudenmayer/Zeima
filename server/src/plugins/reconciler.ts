// Checking the member copy against Keycloak, across API replicas (SPEC §7.2).
//
// Three things ask for a check: the nightly tick, Keycloak's webhook and the manual route. They only write a row into
// a shared queue (drizzle/0018, owner only); workers on every replica do the checks, so at most one check per
// organization runs at a time in the whole deployment and callers never pile up on the owner lock holding pooled
// connections.
//
//   reconcile_request(org, requested_at, not_before, claimed_by, claimed_until, dirty, attempts, last_error)
//       One row per organization that needs a check. Requests coalesce into the row: an unclaimed row only refreshes
//       `requested_at`; a row being worked on gets `dirty`, and exactly one more run follows it. `not_before` only ever
//       moves later (greatest of the old and the new), so a backoff is honoured even by a request that arrives while a
//       run is in progress. Workers (a jittered poll plus an immediate kick for what the replica enqueued itself) claim a
//       row with FOR UPDATE SKIP LOCKED for `claimTtlMs` (renewed while the run lasts, so the claim of a crashed worker
//       lapses and another replica takes the organization), run it, then delete the row, or leave it queued again when dirty.
//   job_lease(name, holder, until, last_run)
//       Leader lease of the nightly tick. Every replica has the timer; only the holder enqueues the organizations (the
//       work itself is shared by all replicas through the queue). The holder renews every third of the TTL and releases
//       at shutdown; `last_run` stops a change of leader from running the same tick twice. No session-level advisory
//       locks (they break under transaction-mode poolers): the lease is plain rows on the database clock.
//       The first tick after a process start does not need the lease: it runs about a minute after boot unless some
//       replica ran a tick within `bootGapMs` (this catches events lost while the replicas were being replaced).
//
// A failed check is never dropped: it is put back with an exponentially growing, jittered delay (`attempts`), logged at
// warn level, counted in `stats`; after `maxAttempts` in a row the queue stops (error log) and the next nightly tick
// queues the organization again. A check that found the organization busy (lock timeout) is put back after a short delay.
// Nothing retries without a delay, so a persistently failing check cannot spin.

import { randomUUID } from 'node:crypto'
import { sql } from 'drizzle-orm'
import type { FastifyInstance } from 'fastify'
import fp from 'fastify-plugin'
import type { Db } from '../db/index.ts'
import { type ReconcileOptions, type ReconcileResult, ReconcileBusy, backoffMs, reconcileRun } from '../modules/orgs/reconcile.ts'
import { announceOrgChanges } from '../sync/open-work.ts'
import { HttpProblem } from './errors.ts'

export interface ReconcileTiming {
  /** Lease TTL of the replica that runs the nightly timer. */
  leaseTtlMs: number
  /** About how often a replica looks at the queue (jittered 0.5x to 1.5x). */
  pollMs: number
  /** Organizations one replica checks at once. */
  concurrency: number
  /** How long a claim holds without being renewed. */
  claimTtlMs: number
  /** Longest wait for the owner lock / workspace lock inside a run. */
  lockTimeoutMs: number
  /** Delay before a busy organization is tried again. */
  busyRetryMs: number
  /** First delay after a failure, doubling up to the cap. */
  retryBaseMs: number
  retryCapMs: number
  /** Failures in a row after which the queue gives up on an organization until the next nightly tick. */
  maxAttempts: number
  /** Delay of the first nightly tick after start (60 s). */
  firstMs: number
  /** The first tick after start is skipped when a tick ran less than this ago (another replica's, 10 min). */
  bootGapMs: number
  /** Time between ticks (RECONCILE_INTERVAL_HOURS); 0 turns the ticks off. */
  everyMs: number
  /** Start the poll, the lease and the ticks (the server does; tests choose). Without it a replica still runs what it enqueues itself. */
  autostart: boolean
}

const LEASE = 'reconcile'
/** The longest delay a Node timer takes. */
export const MAX_TIMER_MS = 2 ** 31 - 1
const jitter = (ms: number) => Math.max(1, Math.round(ms * (0.5 + Math.random())))
const rowsOf = <T>(result: unknown) => result as unknown as T[]
const ms = (n: number) => sql`(${Math.max(0, Math.floor(n))}::double precision * interval '1 millisecond')`
const CLAIMED = sql`(reconcile_request.claimed_until is not null and reconcile_request.claimed_until > now())`

/** The shared queue and lease; every method is one short statement (or one short transaction). */
export class ReconcileQueue {
  private readonly db: Db
  readonly id: string
  private readonly t: Pick<ReconcileTiming, 'leaseTtlMs' | 'claimTtlMs' | 'maxAttempts'>
  constructor(db: Db, id: string, t: Pick<ReconcileTiming, 'leaseTtlMs' | 'claimTtlMs' | 'maxAttempts'>) {
    this.db = db
    this.id = id
    this.t = t
  }

  /** Asks for a check of each organization (coalescing, see above); `delayMs` can only delay, never bring a row forward. */
  async enqueue(orgIds: string[], delayMs = 0): Promise<void> {
    const unique = [...new Set(orgIds)]
    for (let i = 0; i < unique.length; i += 1000) {
      const values = unique.slice(i, i + 1000).map((orgId) => sql`(${orgId}::uuid)`)
      await this.db.execute(sql`
        insert into reconcile_request (org_id, not_before) select v.id, now() + ${ms(delayMs)} from (values ${sql.join(values, sql`, `)}) as v(id)
        on conflict (org_id) do update set
          requested_at = now(),
          dirty = reconcile_request.dirty or ${CLAIMED},
          not_before = greatest(reconcile_request.not_before, excluded.not_before)`)
    }
  }

  /** The nightly tick: every organization. */
  async enqueueAll(): Promise<void> {
    await this.db.execute(sql`
      insert into reconcile_request (org_id) select id from organization
      on conflict (org_id) do update set requested_at = now(), dirty = reconcile_request.dirty or ${CLAIMED}`)
  }

  /** Claims the oldest organization that is due and not claimed (or whose claim lapsed); null when there is none. */
  async claim(): Promise<string | null> {
    const rows = rowsOf<{ org_id: string }>(
      await this.db.execute(sql`
        update reconcile_request set claimed_by = ${this.id}, claimed_until = now() + ${ms(this.t.claimTtlMs)}, dirty = false
        where org_id = (
          select org_id from reconcile_request
          where not_before <= now() and (claimed_until is null or claimed_until < now())
          order by requested_at for update skip locked limit 1)
        returning org_id`),
    )
    return rows[0]?.org_id ?? null
  }

  /** Claims this organization whether or not it is queued or backing off (the manual check); false when somebody else holds a live claim. */
  async claimOrg(orgId: string): Promise<boolean> {
    const rows = rowsOf<unknown>(
      await this.db.execute(sql`
        insert into reconcile_request (org_id, claimed_by, claimed_until) values (${orgId}, ${this.id}, now() + ${ms(this.t.claimTtlMs)})
        on conflict (org_id) do update set claimed_by = ${this.id}, claimed_until = now() + ${ms(this.t.claimTtlMs)}, dirty = false
        where reconcile_request.claimed_until is null or reconcile_request.claimed_until < now()
        returning org_id`),
    )
    return rows.length > 0
  }

  /** Keeps a claim alive; false when it was lost (it lapsed and somebody took it). */
  async renew(orgId: string): Promise<boolean> {
    const rows = rowsOf<unknown>(
      await this.db.execute(sql`update reconcile_request set claimed_until = now() + ${ms(this.t.claimTtlMs)} where org_id = ${orgId} and claimed_by = ${this.id} returning org_id`),
    )
    return rows.length > 0
  }

  /**
   * The run succeeded: the row goes, unless a request arrived meanwhile (dirty), in which case it is queued again. The
   * `not_before` stays as it is (a delay asked for during the run is honoured); the failure count starts over.
   */
  async complete(orgId: string): Promise<'done' | 'again' | 'lost'> {
    return this.db.transaction(async (tx) => {
      const [row] = rowsOf<{ dirty: boolean }>(await tx.execute(sql`select dirty from reconcile_request where org_id = ${orgId} and claimed_by = ${this.id} for update`))
      if (!row) return 'lost'
      if (row.dirty) {
        await tx.execute(sql`update reconcile_request set claimed_by = null, claimed_until = null, dirty = false, attempts = 0, last_error = null, requested_at = now() where org_id = ${orgId}`)
        return 'again'
      }
      await tx.execute(sql`delete from reconcile_request where org_id = ${orgId}`)
      return 'done'
    })
  }

  /** Puts our claim back, due after `delayMs` (or later, if the row already waits longer); the failure count stays. */
  async defer(orgId: string, delayMs: number): Promise<void> {
    await this.db.execute(sql`
      update reconcile_request set claimed_by = null, claimed_until = null, dirty = false, not_before = greatest(not_before, now() + ${ms(delayMs)})
      where org_id = ${orgId} and claimed_by = ${this.id}`)
  }

  /** The run failed: count it and put the row back after `delayMs` (computed from the count by `delayFor`); past `maxAttempts` the row is dropped. */
  async fail(orgId: string, error: string, delayFor: (attempts: number) => number): Promise<{ attempts: number; gaveUp: boolean } | null> {
    return this.db.transaction(async (tx) => {
      const [row] = rowsOf<{ attempts: number }>(await tx.execute(sql`select attempts from reconcile_request where org_id = ${orgId} and claimed_by = ${this.id} for update`))
      if (!row) return null
      const attempts = row.attempts + 1
      if (attempts >= this.t.maxAttempts) {
        await tx.execute(sql`delete from reconcile_request where org_id = ${orgId}`)
        return { attempts, gaveUp: true }
      }
      await tx.execute(sql`
        update reconcile_request set claimed_by = null, claimed_until = null, dirty = false, attempts = ${attempts}, last_error = ${error.slice(0, 500)},
          not_before = greatest(not_before, now() + ${ms(delayFor(attempts))})
        where org_id = ${orgId}`)
      return { attempts, gaveUp: false }
    })
  }

  /** Gives back one claim without a run (the replica was told to stop between claiming and starting). */
  async unclaim(orgId: string): Promise<void> {
    await this.db.execute(sql`update reconcile_request set claimed_by = null, claimed_until = null where org_id = ${orgId} and claimed_by = ${this.id}`)
  }

  /** Lets go of every claim of this replica (shutdown): the rows are due again at once. */
  async releaseClaims(): Promise<void> {
    await this.db.execute(sql`update reconcile_request set claimed_by = null, claimed_until = null where claimed_by = ${this.id}`)
  }

  /** Takes or renews the lease; true when this replica holds it now. */
  async claimLease(): Promise<boolean> {
    const rows = rowsOf<unknown>(
      await this.db.execute(sql`
        insert into job_lease (name, holder, until) values (${LEASE}, ${this.id}, now() + ${ms(this.t.leaseTtlMs)})
        on conflict (name) do update set holder = ${this.id}, until = now() + ${ms(this.t.leaseTtlMs)}
        where job_lease.until < now() or job_lease.holder = ${this.id}
        returning holder`),
    )
    return rows.length > 0
  }

  async releaseLease(): Promise<void> {
    await this.db.execute(sql`update job_lease set until = now() where name = ${LEASE} and holder = ${this.id}`)
  }

  /**
   * Records that a tick runs now, unless one ran less than `gapMs` ago (another leader, before, or this one); true when
   * this tick should run. With `asLeader` the lease must be ours and alive; without it (the first tick after a start)
   * any replica may take it, so a lease left behind by a killed process does not swallow the check.
   */
  async markTick(gapMs: number, asLeader: boolean): Promise<boolean> {
    const rows = rowsOf<unknown>(
      await this.db.execute(sql`
        insert into job_lease (name, holder, until, last_run) values (${LEASE}, ${this.id}, now(), now())
        on conflict (name) do update set last_run = now()
        where (job_lease.last_run is null or job_lease.last_run < now() - ${ms(gapMs)})
          and (${!asLeader} or (job_lease.holder = ${this.id} and job_lease.until > now()))
        returning name`),
    )
    return rows.length > 0
  }
}

export interface ReconcilerStats {
  /** Nightly ticks that queued the organizations from this replica. */
  ticks: number
  /** Checks started here. */
  runs: number
  /** Checks that failed (Keycloak, the database) and were put back with a delay. */
  failures: number
  /** Checks put back because the organization (or its workspace) was busy. */
  busy: number
  /** Organizations dropped after too many failures in a row. */
  gaveUp: number
  /** Sign-outs of switched-off accounts that failed and are retried. */
  logoutFailures: number
  /** People beyond the seats that Keycloak could not remove. */
  removeFailures: number
}

export interface Reconciler {
  readonly queue: ReconcileQueue
  readonly stats: ReconcilerStats
  /** Asks for a check of these organizations (any replica may run it) and starts working at once on this replica. */
  request(orgIds: string[]): Promise<void>
  /** Checks one organization and waits for the result, through the queue's claim so that no worker runs it at the same time. */
  runNow(orgId: string): Promise<ReconcileResult>
  /** Stops claiming and clears the timers (runs in progress go on). Idempotent. */
  stop(): void
  /** `stop`, then waits (at most `limitMs`) for the runs in progress, then lets go of this replica's claims and the lease. Idempotent. */
  shutdown(limitMs?: number): Promise<void>
  isLeader(): boolean
}

export const reconcilerPlugin = fp(
  async (app: FastifyInstance, opts: { timing: ReconcileTiming }) => {
    const t = opts.timing
    const { db, keycloakAdmin: kc } = app
    if (!db || !kc) {
      app.decorate('reconciler', null)
      return
    }
    const queue = new ReconcileQueue(db, `${process.pid}-${randomUUID().slice(0, 8)}`, t)
    const stats: ReconcilerStats = { ticks: 0, runs: 0, failures: 0, busy: 0, gaveUp: 0, logoutFailures: 0, removeFailures: 0 }
    const running = new Set<Promise<unknown>>()
    /** Lease renewals, ticks and queue polls under way: shutdown waits for them so none lands after the lease and claims are released. */
    const background = new Set<Promise<unknown>>()
    const track = <T>(p: Promise<T>): Promise<T> => {
      background.add(p)
      void p.then(
        () => background.delete(p),
        () => background.delete(p),
      )
      return p
    }
    const timers = new Set<ReturnType<typeof setTimeout> | ReturnType<typeof setInterval>>()
    let stopped = false
    let leader = false
    let draining = false
    let again = false
    const log = (msg: string, err?: unknown) => (err ? app.log.warn({ err }, msg) : app.log.info(msg))
    /** A timer that is cleared at shutdown, does not keep the process alive and cannot fire after it. */
    const later = (fn: () => void, delay: number) => {
      if (stopped) return
      // A Node timer longer than 2^31-1 ms fires after 1 ms: a long wait is made of several timers.
      const step = Math.min(delay, MAX_TIMER_MS)
      const timer = setTimeout(() => {
        timers.delete(timer)
        if (stopped) return
        if (delay > step) later(fn, delay - step)
        else fn()
      }, step)
      timer.unref()
      timers.add(timer)
    }

    const runOptions = (orgId: string): ReconcileOptions => ({
      seatLimit: async (id) => (await app.licensing.ofOrg(db, id))?.seats ?? null,
      lockTimeoutMs: t.lockTimeoutMs,
      retryBaseMs: t.retryBaseMs,
      retryCapMs: t.retryCapMs,
      log,
      stats,
      onWorkClosed: (id) => announceOrgChanges(app, db, id).catch((err: unknown) => log(`could not announce the changes of ${id}`, err)),
      requeue: (delayMs) => void queue.enqueue([orgId], delayMs).catch((err: unknown) => log(`could not queue ${orgId} again`, err)),
    })

    /** Runs an organization whose claim we hold, keeping the claim alive, and settles the row. */
    const work = async (orgId: string, caller: 'worker' | 'manual'): Promise<ReconcileResult> => {
      stats.runs++
      const beat = setInterval(() => void queue.renew(orgId).catch(() => {}), Math.max(10, Math.floor(t.claimTtlMs / 3)))
      beat.unref()
      let outcome: 'ok' | 'busy' | 'failed' = 'ok'
      let failure: unknown
      try {
        const r = await reconcileRun(db, kc, orgId, runOptions(orgId))
        if (caller === 'worker' && (r.addedMembers || r.removedMembers || r.rejectedMembers)) app.log.info(`reconciled ${orgId}: +${r.addedMembers} -${r.removedMembers} members, ${r.rejectedMembers} turned away`)
        return r
      } catch (err) {
        failure = err
        outcome = err instanceof ReconcileBusy ? 'busy' : 'failed'
        throw err
      } finally {
        clearInterval(beat)
        await settle(orgId, outcome, failure)
      }
    }

    /** Writes the outcome of a run into the row; a failure here only logs (the claim then lapses and the run is repeated). */
    const settle = async (orgId: string, outcome: 'ok' | 'busy' | 'failed', failure: unknown) => {
      try {
        if (outcome === 'ok') {
          if ((await queue.complete(orgId)) === 'again' && !stopped) kick()
        } else if (outcome === 'busy') {
          stats.busy++
          await queue.defer(orgId, jitter(t.busyRetryMs))
        } else {
          stats.failures++
          const message = failure instanceof Error ? failure.message : String(failure)
          const r = await queue.fail(orgId, message, (attempts) => backoffMs(attempts, t.retryBaseMs, t.retryCapMs))
          if (r?.gaveUp) {
            stats.gaveUp++
            app.log.error({ err: failure, orgId, attempts: r.attempts }, 'could not reconcile; giving up until the next nightly check')
          } else {
            app.log.warn({ err: failure, orgId, attempts: r?.attempts }, 'could not reconcile; will retry with a delay')
          }
        }
      } catch (err) {
        log(`could not settle the check of ${orgId}`, err)
      }
    }

    const drain = async () => {
      if (draining) {
        again = true
        return
      }
      draining = true
      try {
        do {
          again = false
          while (!stopped && running.size < t.concurrency) {
            const orgId = await queue.claim()
            if (!orgId) break
            if (stopped) {
              await queue.unclaim(orgId)
              break
            }
            const p: Promise<unknown> = work(orgId, 'worker').then(
              () => {},
              () => {}, // settled and logged in `work`
            ).finally(() => {
              running.delete(p)
              if (!stopped) kick()
            })
            running.add(p)
          }
        } while (again && !stopped)
      } catch (err) {
        log('could not look at the reconcile queue', err)
      } finally {
        draining = false
      }
    }
    const kick = () => {
      if (!stopped) queueMicrotask(() => void track(drain()).catch(() => {}))
    }

    const pollLoop = () => {
      later(() => void track(drain()).catch(() => {}).finally(pollLoop), jitter(t.pollMs))
    }

    const leaseLoop = () => {
      later(
        () =>
          void track(queue.claimLease())
            .then((ok) => (leader = ok && !stopped))
            .catch((err: unknown) => {
              leader = false
              log('could not renew the reconcile lease', err)
            })
            .finally(leaseLoop),
        jitter(t.leaseTtlMs / 3),
      )
    }

    /** The nightly tick (`boot`: the first one after a start). */
    const tick = async (boot: boolean) => {
      try {
        leader = (await queue.claimLease()) && !stopped
        if (stopped) return
        if (!(await queue.markTick(boot ? t.bootGapMs : t.everyMs / 2, !boot))) return
        await queue.enqueueAll()
        stats.ticks++
        kick()
      } catch (err) {
        log('could not queue the nightly check', err)
      }
    }
    const everyLoop = () => {
      later(() => void track(tick(false)).finally(everyLoop), t.everyMs)
    }

    if (t.autostart && !stopped) {
      pollLoop()
      void track(queue.claimLease()).then((ok) => (leader = ok && !stopped), () => {})
      leaseLoop()
      if (t.everyMs > 0) {
        later(() => void track(tick(true)).finally(everyLoop), t.firstMs)
      }
    }

    const stop = () => {
      stopped = true
      leader = false
      for (const timer of timers) {
        clearTimeout(timer)
        clearInterval(timer)
      }
      timers.clear()
    }

    let closing: Promise<void> | null = null
    const shutdown = (limitMs = 5_000) =>
      (closing ??= (async () => {
        stop()
        if (running.size) {
          let timer: ReturnType<typeof setTimeout> | undefined
          await Promise.race([Promise.allSettled([...running]), new Promise<void>((r) => {
              timer = setTimeout(r, limitMs)
              timer.unref() // the wait for runs never keeps the process alive
            })])
          clearTimeout(timer)
        }
        await Promise.allSettled([...background]) // a lease renewal or tick under way must not land after the release below
        // Claims are released for runs still going as well as finished ones: safe, because the owner lock keeps a run that is still going and the next one
        // apart (the next waits for it, then reads Keycloak afresh). The unclaimed rows are due again at once.
        await queue.releaseClaims().catch((err: unknown) => log('could not release the reconcile claims', err))
        await queue.releaseLease().catch((err: unknown) => log('could not release the reconcile lease', err))
      })())

    const reconciler: Reconciler = {
      queue,
      stats,
      isLeader: () => leader,
      async request(orgIds) {
        await queue.enqueue(orgIds)
        kick()
      },
      async runNow(orgId) {
        const end = Date.now() + Math.min(t.claimTtlMs, 30_000)
        while (!stopped && !(await queue.claimOrg(orgId))) {
          if (Date.now() >= end) throw new HttpProblem(503, 'busy', 'another check of this organization is still running; try again in a moment', { 'retry-after': '2' })
          await new Promise((resolve) => setTimeout(resolve, Math.min(200, t.pollMs)))
        }
        if (stopped) throw new HttpProblem(503, 'unavailable', 'the server is shutting down', { 'retry-after': '5' })
        try {
          return await work(orgId, 'manual')
        } catch (err) {
          if (err instanceof ReconcileBusy) throw new HttpProblem(503, 'busy', 'the organization is being changed right now; try again shortly', { 'retry-after': '2' })
          throw err
        }
      },
      stop,
      shutdown,
    }
    app.decorate('reconciler', reconciler)
    app.addHook('onClose', async () => {
      await shutdown()
    })
  },
  { name: 'reconciler', dependencies: ['bus'] },
)

declare module 'fastify' {
  interface FastifyInstance {
    /** Null without a database or Keycloak admin access. */
    reconciler: Reconciler | null
  }
}
