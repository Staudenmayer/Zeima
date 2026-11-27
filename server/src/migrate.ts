// One-shot entry point: `node src/migrate.ts` brings the database schema up to date, sets up the restricted login
// (APP_DATABASE_PASSWORD) and exits: 0 when done, 1 on any failure. The compose file runs it as the `migrate` service and
// the Helm chart as a hook Job, before the API copies (which then run with RUN_MIGRATIONS_ON_START=false) start or roll out.
// It reads only DATABASE_URL, APP_DATABASE_PASSWORD and DB_PREPARE, so it needs none of the API's other settings. Safe to run again and
// concurrently with other migrating processes (an advisory lock serializes them, `migrateDb`).

import { connect, enableTenantLogin, migrateDb } from './db/index.ts'

const url = process.env.DATABASE_URL
if (!url) {
  console.error('DATABASE_URL is not set')
  process.exit(1)
}
// Migrations want a direct connection to PostgreSQL; DB_PREPARE=false still lets them through a pooler.
const { client, db } = connect(url, { max: 2, onnotice: () => {}, prepare: process.env.DB_PREPARE?.trim() !== 'false' })
try {
  await migrateDb(db)
  const password = process.env.APP_DATABASE_PASSWORD
  if (password) await enableTenantLogin(db, password)
  console.log(password ? 'migrations applied, restricted login set up' : 'migrations applied')
} catch (err) {
  console.error('migration failed:', err)
  process.exitCode = 1
} finally {
  await client.end({ timeout: 5 })
}
