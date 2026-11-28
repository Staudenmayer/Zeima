// How many API replicas share the per-minute limits (plugins/quota.ts, plugins/security.ts). Each replica renews its
// row in `replica_heartbeat` every `beatMs` and counts the rows renewed within `aliveMs`, on the database clock. The
// count is kept between beats, so asking costs nothing; while beats fail or hang the last good count stays (a database
// in trouble must not multiply the limits). RATE_LIMIT_REPLICA_DIVISOR, when set, is used instead; it (1 if unset) is
// also what applies until a first beat has succeeded, or without a database.

import { randomUUID } from 'node:crypto'
import { sql } from 'drizzle-orm'
import type { FastifyInstance } from 'fastify'
import fp from 'fastify-plugin'
import type { Config } from '../config.ts'
import type { Db } from '../db/index.ts'
import { CoalescedWarn } from './bus.ts'

export interface HeartbeatTiming {
  /** How often a replica renews its row and counts. Default 10 s. */
  beatMs: number
  /** A row renewed within this counts; an older one is deleted. Default 30 s. */
  aliveMs: number
  /** Starts beating when the app is ready (the server does; a test calls `beat`). */
  autostart: boolean
}

export interface Replicas {
  /** The number the per-minute limits are divided by. */
  divisor(): number
  /** Renews this replica's row and counts the live ones. Never throws. */
  beat(): Promise<void>
  /** Draining: deletes this replica's row and stops beating; the divisor stays as it is. Never throws. */
  leave(): Promise<void>
}

export const heartbeatPlugin = fp(
  async (app: FastifyInstance, { config, db, timing = {} }: { config: Config; db?: Db; timing?: Partial<HeartbeatTiming> }) => {
    const { beatMs, aliveMs, autostart }: HeartbeatTiming = { beatMs: 10_000, aliveMs: 30_000, autostart: false, ...timing }
    const id = randomUUID()
    const warn = new CoalescedWarn(app.log, 60_000)
    const ago = sql`clock_timestamp() - make_interval(secs => ${aliveMs / 1000}::double precision)`
    let counted: number | null = null
    let timer: ReturnType<typeof setTimeout> | null = null
    let beating: Promise<void> = Promise.resolve()
    let leaving: Promise<void> | null = null

    const divisor = () => (config.rateLimitReplicaDivisorSet ? config.rateLimitReplicaDivisor : (counted ?? config.rateLimitReplicaDivisor))

    const once = async () => {
      try {
        await db!.execute(sql`insert into replica_heartbeat (id, seen_at) values (${id}, clock_timestamp())
          on conflict (id) do update set seen_at = excluded.seen_at`)
        await db!.execute(sql`delete from replica_heartbeat where seen_at < ${ago}`)
        const [row] = (await db!.execute(sql`select count(*)::int as n from replica_heartbeat where seen_at >= ${ago}`)) as unknown as { n: number }[]
        if (row && row.n > 0) counted = row.n
      } catch (err) {
        warn.warn('heartbeat: could not count the replicas; keeping the last count', { err })
      }
    }
    // One at a time, and none once this replica has left (its row must stay deleted).
    const beat = () => {
      if (db && !leaving) beating = beating.then(() => (leaving ? undefined : once()))
      return beating
    }
    const schedule = () => {
      void beat().then(() => {
        if (leaving) return
        timer = setTimeout(schedule, beatMs)
        timer.unref()
      })
    }

    const leave = () => {
      if (!leaving) {
        if (timer) clearTimeout(timer)
        leaving = beating.then(async () => {
          try {
            await db?.execute(sql`delete from replica_heartbeat where id = ${id}`)
          } catch (err) {
            // The others drop it once it is older than `aliveMs`.
            app.log.warn({ err }, 'heartbeat: could not remove this replica')
          }
        })
      }
      return leaving
    }

    app.decorate('replicas', { divisor, beat, leave })
    if (db && autostart) app.addHook('onReady', async () => schedule())
    app.addHook('onClose', leave)
  },
  { name: 'heartbeat' },
)

declare module 'fastify' {
  interface FastifyInstance {
    replicas: Replicas
  }
}
