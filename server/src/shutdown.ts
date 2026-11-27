// Graceful shutdown (SIGTERM / SIGINT), in the order a rolling update needs:
//   1. draining: /readyz answers 503 so the load balancer stops sending new work, the reconcile workers and timers
//      stop claiming (what runs goes on), and the replica's heartbeat row is deleted;
//   2. over the drain window, WebSockets are closed with 1012 at random moments (devices reconnect elsewhere, spread out);
//   3. HTTP is closed (app.close drains in-flight requests, then its onClose hooks run: the bus connection is unlistened and closed).
//      A request on the organization lock waits up to 5 s and one on Keycloak up to 10 s, so this is bounded in practice;
//      `closeLimitMs` (30 s) makes it a rule: past it the shutdown fails (the caller logs it and exits) rather than hang
//      until the orchestrator kills the process;
//   4. a reconcile still running is waited for (bounded), then this replica's claims and the leader lease are released
//      (the reconciler's onClose hook already did this when app.close ran; the call is idempotent);
//   5. the database pools are ended.

import type { FastifyInstance } from 'fastify'

export interface ShutdownOptions {
  /** Milliseconds between the start of draining and closing the HTTP server. */
  drainMs: number
  /** Clears the reconcile timers. */
  stopTimers?: () => void
  /** The reconcile run in progress, if any. */
  inFlight?: () => Promise<unknown> | null
  /** Longest wait for that run. */
  inFlightLimitMs?: number
  /** Longest wait for `app.close()`; past it the shutdown rejects (the process then exits with an error). Default 30 s. */
  closeLimitMs?: number
  /** Ends the database pools. */
  endPools?: () => Promise<unknown>
}

const sleep = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms))

export async function gracefulShutdown(app: FastifyInstance, options: ShutdownOptions): Promise<void> {
  app.lifecycle.draining = true
  options.stopTimers?.()
  // The others take over this replica's share of the rate limits. Not awaited: a slow database must not delay the
  // drain (app.close waits for it).
  void app.replicas?.leave()
  const { drainMs } = options
  if (drainMs > 0) {
    // Close the sockets within the first 80% of the window, leaving the rest for them to reconnect elsewhere.
    void app.closeSocketsSpread(drainMs * 0.8).catch(() => {})
    await sleep(drainMs)
  }
  const limit = options.closeLimitMs ?? 30_000
  let timer: ReturnType<typeof setTimeout> | undefined
  try {
    await Promise.race([
      app.close(),
      new Promise<never>((_, reject) => {
        timer = setTimeout(() => reject(new Error(`app.close() did not finish within ${limit} ms`)), limit)
      }),
    ])
  } finally {
    clearTimeout(timer)
  }
  const running = options.inFlight?.()
  if (running) {
    await Promise.race([running.catch(() => {}), sleep(options.inFlightLimitMs ?? 5_000)])
  }
  await options.endPools?.()
}
