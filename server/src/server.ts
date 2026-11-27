// Entry point: `node src/server.ts` (Node 24 runs the TypeScript directly).

import { buildApp } from './app.ts'
import { listenInternal } from './internal-listener.ts'
import { ConfigError, loadConfig } from './config.ts'
import { connect, enableTenantLogin, migrateDb, tenantUrlFor } from './db/index.ts'
import { gracefulShutdown } from './shutdown.ts'

let config: ReturnType<typeof loadConfig>
try {
  config = loadConfig()
} catch (err) {
  // Fail fast with every problem listed (SPEC §7.1).
  console.error(err instanceof ConfigError ? err.message : err)
  process.exit(1)
}

const { client, db, tenantClient } = connect(
  config.databaseUrl,
  // Off behind a pooler in transaction mode (DB_PREPARE).
  { prepare: config.dbPrepare },
  config.appDatabasePassword ? tenantUrlFor(config.databaseUrl, config.appDatabasePassword) : undefined,
  { ownerMax: config.dbOwnerPoolMax, tenantMax: config.dbTenantPoolMax },
)
// By default the API brings its schema up to date before it listens (a single container needs no separate step).
// With several replicas the schema is migrated once, before they start (`node src/migrate.ts`: the compose `migrate`
// service, the Helm hook Job), and RUN_MIGRATIONS_ON_START=false skips it here (that step also sets up the restricted login).
if (config.runMigrationsOnStart) {
  await migrateDb(db)
  if (config.appDatabasePassword) await enableTenantLogin(db, config.appDatabasePassword)
}

// The member and department mirror is checked against Keycloak now and then, in case an event was missed: every
// replica works through the shared queue, one of them (the lease holder) queues the organizations each interval.
const app = await buildApp(config, { db, reconcileTiming: { autostart: true }, heartbeatTiming: { autostart: true } })
if (!config.appDatabasePassword && config.env === 'production') {
  // Not an error (a custom setup may do without), but the weaker arrangement: requests step down from the owner's session.
  app.log.warn('APP_DATABASE_PASSWORD is not set: requests run through the owner database login with SET ROLE, which a bug in a query could undo. Set it so they use the restricted login (docs/admin-guide.md, "The database logins").')
}

for (const signal of ['SIGINT', 'SIGTERM'] as const) {
  process.once(signal, () => {
    app.log.info({ signal }, 'shutting down')
    gracefulShutdown(app, {
      drainMs: config.shutdownDrainMs,
      stopTimers: () => app.reconciler?.stop(),
      inFlight: () => app.reconciler?.shutdown() ?? null,
      endPools: async () => {
        await tenantClient?.end()
        await client.end()
      },
    }).then(
      () => process.exit(0),
      (err: unknown) => {
        app.log.error({ err }, 'shutdown failed')
        process.exit(1)
      },
    )
  })
}

let internalServer: Awaited<ReturnType<typeof listenInternal>> | null = null
app.addHook('onClose', async () => {
  await new Promise<void>((resolve) => (internalServer ? internalServer.close(() => resolve()) : resolve()))
})

// The development signing key is public: a server that trusts it must not be one that serves other people.
if (config.env !== 'production') {
  if (config.deploymentMode === 'cloud') {
    app.log.fatal('NODE_ENV is not production on a cloud deployment: the development license key would be trusted. Refusing to start.')
    process.exit(1)
  }
  app.log.warn('NODE_ENV is not production: the public development license key is trusted. Never expose this server to other people.')
}

try {
  await app.listen({ host: config.host, port: config.port })
  if (config.internalPort !== null) internalServer = await listenInternal(app, config.internalPort, config.host)
} catch (err) {
  app.log.fatal({ err }, 'could not start')
  process.exit(1)
}
