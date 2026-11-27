// biome-ignore-all lint/suspicious/noTemplateCurlyInString: the compose file's own interpolation is what is asserted
import { execFileSync, spawnSync } from 'node:child_process'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { parse, parseAllDocuments } from 'yaml'
import { EnvSchema } from '../src/config.ts'

// Running the API as several copies (M5): the compose file and the Helm chart must migrate once, drain on shutdown, probe the
// right paths and tell the API how many copies there are.
const root = join(import.meta.dirname, '../..')
const chart = join(root, 'deploy/helm/zeima')
const haveHelm = spawnSync('helm', ['version']).status === 0
const composeText = readFileSync(join(root, 'deploy/docker-compose.yml'), 'utf8')
const compose = parse(composeText) as { services: Record<string, Record<string, unknown>> }

describe('the compose file with several API copies', () => {
  const api = compose.services.api!
  const migrate = compose.services.migrate!

  it('migrates in a one-shot service that the API waits for, and the API does not migrate itself', () => {
    expect(migrate.command).toEqual(['node', 'server/src/migrate.ts'])
    expect(migrate.restart).toBe('no')
    expect(migrate.image).toBe(api.image)
    expect((api.depends_on as Record<string, { condition: string }>).migrate!.condition).toBe('service_completed_successfully')
    expect((api.environment as Record<string, string>).RUN_MIGRATIONS_ON_START).toBe('false')
    // The restricted login's password is set up by the migration step.
    expect(Object.keys(migrate.environment as object)).toEqual(expect.arrayContaining(['DATABASE_URL', 'APP_DATABASE_PASSWORD']))
  })

  it('can be scaled: no container name, no published ports, time to drain', () => {
    expect(api.container_name).toBeUndefined()
    expect(api.ports).toBeUndefined()
    expect(api.stop_grace_period).toBe('60s') // drain 10 + close up to 30 + reconcile wait 5 = 55
    const env = api.environment as Record<string, string>
    // Empty unless the operator sets it: the copies then count each other.
    expect(env.RATE_LIMIT_REPLICA_DIVISOR).toBe('${RATE_LIMIT_REPLICA_DIVISOR:-}')
    expect(env.SYNC_PARALLEL_PUSH).toBe('${SYNC_PARALLEL_PUSH:-true}')
    expect(env.DB_PREPARE).toBe('${DB_PREPARE:-true}')
    expect(env.SHUTDOWN_DRAIN_MS).toBe('10000')
    for (const [name, service] of Object.entries(compose.services)) if (name !== 'caddy') expect(service.ports, name).toBeUndefined()
    expect(compose.services.caddy!.ports).toBeDefined()
  })

  it('has Caddy find every API container and drop one only when connecting to it fails, never because of a 503 (the API answers 503 for busy)', () => {
    for (const file of ['Caddyfile', 'Caddyfile.airgap']) {
      const caddy = readFileSync(join(root, 'deploy', file), 'utf8')
      const directives = caddy.split('\n').filter((l) => !l.trim().startsWith('#')).join('\n')
      expect(caddy, file).toMatch(/dynamic a api 3000/)
      expect(directives, file).not.toMatch(/unhealthy_status/)
      expect(directives, file).toMatch(/max_fails 1/)
      expect(directives, file).toMatch(/fail_duration \d+s/)
      expect(directives, file).toMatch(/dial_timeout 1s/)
      expect(directives, file).toMatch(/lb_try_duration \d+s/)
      expect(directives, file).toMatch(/lb_try_interval \d+ms/)
      expect(caddy, file).not.toMatch(/reverse_proxy api:3000/)
    }
  })

  it('sizes the database for several copies and lets an external one be used', () => {
    const command = compose.services.postgres!.command as string[]
    const settings = Object.fromEntries(command.filter((c) => c.includes('=')).map((c) => [c.slice(0, c.indexOf('=')), c.slice(c.indexOf('=') + 1)]))
    expect(settings).toEqual({
      max_connections: '${POSTGRES_MAX_CONNECTIONS:-100}',
      shared_buffers: '256MB',
      work_mem: '4MB',
      maintenance_work_mem: '64MB',
      effective_cache_size: '512MB',
    })
    expect(compose.services.postgres!.shm_size).toBe('256m')
    expect(compose.services.postgres!.mem_limit).toBe('1g')
    // The documented budget, with the defaults: three API copies, Keycloak and the migration step leave 10 % free.
    const pool = (service: string, name: string) => Number(/:-(\d+)\}/.exec((compose.services[service]!.environment as Record<string, string>)[name]!)![1])
    const copy = pool('api', 'DB_OWNER_POOL_MAX') + pool('api', 'DB_TENANT_POOL_MAX') + 2
    const used = (copies: number) => copies * copy + pool('keycloak', 'KC_DB_POOL_MAX_SIZE') + 2
    expect(used(3)).toBeLessThanOrEqual(90)
    expect(used(4)).toBeGreaterThan(90)
    // No server-wide limit for idle transactions: it would hit Keycloak, whichever address it is given (KC_DB_URL).
    expect(composeText).not.toMatch(/- idle_in_transaction_session_timeout=/)
    const keycloak = compose.services.keycloak!.environment as Record<string, string>
    expect(keycloak.KC_DB_POOL_MAX_SIZE).toBe('${KC_DB_POOL_MAX_SIZE:-20}')
    expect(keycloak.KC_DB_URL).toMatch(/^\$\{KC_DB_URL:-jdbc:postgresql:/)
    expect((api.environment as Record<string, string>).DATABASE_URL).toMatch(/^\$\{DATABASE_URL:-postgres:/)
    expect((migrate.environment as Record<string, string>).DATABASE_URL).toMatch(/^\$\{MIGRATION_DATABASE_URL:-\$\{DATABASE_URL:-postgres:/)
    // The override leaves the bundled database out: nothing depends on it, and the migration step can get out.
    const text = readFileSync(join(root, 'deploy/docker-compose.external-db.yml'), 'utf8')
    const external = parse(text.replace(/!(reset|override) ?/g, '')) as typeof compose
    expect(external.services.postgres!.profiles).toEqual(['bundled-db'])
    expect(text.match(/depends_on: !(reset|override)/g)).toHaveLength(3)
    expect(external.services.migrate!.networks).toContain('default')
    expect(Object.keys(external.services.api!.depends_on as object)).not.toContain('postgres')
  })

  it('sets only settings the API knows', () => {
    const known = new Set(Object.keys(EnvSchema.properties))
    for (const name of Object.keys({ ...(api.environment as object), ...(migrate.environment as object) })) expect(known.has(name) || name === 'NODE_ENV', name).toBe(true)
  })
})

describe.skipIf(!haveHelm)('the Helm chart with several API copies', () => {
  const render = (sets: string[] = []) => {
    const out = execFileSync('helm', ['template', 'zeima', chart, '--set', 'publicUrl=https://zeima.example.com', '--set', 'idUrl=https://id.zeima.example.com', '--set', 'smtp.host=mail.example.com', '--set', 'keycloak.registrationAllowed=true', ...sets.flatMap((s) => ['--set', s])], { encoding: 'utf8' })
    return parseAllDocuments(out).map((d) => d.toJS() as { kind: string; metadata: { name: string; annotations?: Record<string, string> }; spec: Record<string, any> } | null).filter((d) => d !== null)
  }
  const find = (docs: ReturnType<typeof render>, kind: string, name: string) => docs.find((d) => d.kind === kind && d.metadata.name === name)
  const envOf = (container: { env: { name: string; value?: string }[] }) => Object.fromEntries(container.env.map((e) => [e.name, e.value]))

  it('runs 2 copies by default with a budget, a spread, a rolling update, a drain and the right probes', () => {
    const docs = render()
    const dep = find(docs, 'Deployment', 'zeima-api')!
    expect(dep.spec.replicas).toBe(2)
    expect(dep.spec.strategy.rollingUpdate).toEqual({ maxUnavailable: 0, maxSurge: 1 })
    const pod = dep.spec.template.spec
    expect(pod.terminationGracePeriodSeconds).toBe(60)
    expect(pod.topologySpreadConstraints[0]).toMatchObject({ topologyKey: 'kubernetes.io/hostname', whenUnsatisfiable: 'ScheduleAnyway' })
    const c = pod.containers[0]
    expect(c.lifecycle.preStop.exec.command).toEqual(['sleep', '10'])
    expect(c.readinessProbe.httpGet.path).toBe('/readyz')
    expect(c.livenessProbe.httpGet.path).toBe('/healthz')
    const env = envOf(c)
    expect(env.RATE_LIMIT_REPLICA_DIVISOR).toBeUndefined()
    expect(env).toMatchObject({ SYNC_PARALLEL_PUSH: 'true', DB_PREPARE: 'true', SHUTDOWN_DRAIN_MS: '10000', DB_OWNER_POOL_MAX: '8', DB_TENANT_POOL_MAX: '10', RUN_MIGRATIONS_ON_START: 'true' }) // helm template acts like a first install
    // The grace period exceeds the preStop sleep, the drain and a few seconds more.
    // preStop 10 + drain 10 + app.close() bound 30 + reconcile wait 5
    expect(pod.terminationGracePeriodSeconds).toBeGreaterThanOrEqual(10 + Number(env.SHUTDOWN_DRAIN_MS) / 1000 + 30 + 5)
    const pdb = find(docs, 'PodDisruptionBudget', 'zeima-api')!
    expect(pdb.spec.minAvailable).toBe(1)
    const known = new Set(Object.keys(EnvSchema.properties))
    for (const n of Object.keys(env)) expect(known.has(n) || n === 'POSTGRES_PASSWORD' || n === 'NODE_ENV', n).toBe(true)
  })

  it('makes no PodDisruptionBudget for one copy, and fixes the divisor only when told to', () => {
    expect(find(render(['api.replicas=1']), 'PodDisruptionBudget', 'zeima-api')).toBeUndefined()
    const three = render(['api.replicas=3'])
    expect(envOf(find(three, 'Deployment', 'zeima-api')!.spec.template.spec.containers[0]).RATE_LIMIT_REPLICA_DIVISOR).toBeUndefined()
    expect(find(three, 'PodDisruptionBudget', 'zeima-api')).toBeDefined()
    expect(envOf(find(render(['api.replicas=3', 'api.rateLimitReplicaDivisor=5']), 'Deployment', 'zeima-api')!.spec.template.spec.containers[0]).RATE_LIMIT_REPLICA_DIVISOR).toBe('5')
  })

  it('migrates in a hook Job before the upgrade and does not migrate in the copies then', () => {
    const upgrade = execFileSync('helm', ['template', 'zeima', chart, '--is-upgrade', '--set', 'publicUrl=https://zeima.example.com', '--set', 'idUrl=https://id.zeima.example.com', '--set', 'smtp.host=mail.example.com', '--set', 'keycloak.registrationAllowed=true'], { encoding: 'utf8' })
    const docs = parseAllDocuments(upgrade).map((d) => d.toJS() as any).filter(Boolean)
    const job = docs.find((d) => d.kind === 'Job' && d.metadata.name === 'zeima-migrate')
    expect(job.metadata.annotations['helm.sh/hook']).toBe('pre-upgrade')
    expect(job.metadata.annotations['helm.sh/hook-delete-policy']).toBe('before-hook-creation,hook-succeeded')
    expect(Number(job.metadata.annotations['helm.sh/hook-weight'])).toBeLessThan(0)
    expect(job.spec.template.spec.containers[0].command).toEqual(['node', 'server/src/migrate.ts'])
    expect(job.spec.template.spec.restartPolicy).toBe('Never')
    const api = docs.find((d) => d.kind === 'Deployment' && d.metadata.name === 'zeima-api')
    expect(envOf(api.spec.template.spec.containers[0]).RUN_MIGRATIONS_ON_START).toBe('false')
  })

  it('also runs the Job before a first install when the database and the Secret are yours', () => {
    const job = find(render(['postgres.enabled=false', 'externalDatabase.host=db.example.com', 'secrets.existingSecret=mine']), 'Job', 'zeima-migrate')!
    expect(job.metadata.annotations!['helm.sh/hook']).toBe('pre-install,pre-upgrade')
    // With the bundled database the Job cannot run before the first install, so there the copies migrate.
    expect(find(render(), 'Job', 'zeima-migrate')!.metadata.annotations!['helm.sh/hook']).toBe('pre-upgrade')
  })

  it('can switch parallel pushes off, and treats values missing from reused ones as the defaults', () => {
    const apiEnv = (sets: string[]) => envOf(find(render(sets), 'Deployment', 'zeima-api')!.spec.template.spec.containers[0])
    expect(apiEnv(['api.syncParallelPush=false']).SYNC_PARALLEL_PUSH).toBe('false')
    expect(apiEnv(['api.syncParallelPush=null', 'api.dbPrepare=null'])).toMatchObject({ SYNC_PARALLEL_PUSH: 'true', DB_PREPARE: 'true' })
    const database = find(render(['postgres.maxConnections=null']), 'StatefulSet', 'zeima-postgres')!
    const settings = (c: { args: string[] }) => c.args.filter((a) => a !== '-c')
    // The same settings as the compose file, with the memory they are sized for.
    const container = database.spec.template.spec.containers[0]
    expect(settings(container)).toEqual((compose.services.postgres!.command as string[]).filter((c) => c.includes('=')).map((c) => c.replace('${POSTGRES_MAX_CONNECTIONS:-100}', '100')))
    expect(container.resources.limits.memory).toBe('1Gi')
    expect(container.volumeMounts).toContainEqual({ name: 'shm', mountPath: '/dev/shm' })
    expect(database.spec.template.spec.volumes).toContainEqual({ name: 'shm', emptyDir: { medium: 'Memory', sizeLimit: '256Mi' } })
    // The chart's defaults fit that: the replicas, the surge copy, Keycloak and the migration Job.
    const docs = render()
    const api = find(docs, 'Deployment', 'zeima-api')!
    const env = apiEnv([])
    const keycloak = envOf(find(docs, 'Deployment', 'zeima-keycloak')!.spec.template.spec.containers[0])
    const copies = api.spec.replicas + api.spec.strategy.rollingUpdate.maxSurge
    expect(copies * (Number(env.DB_OWNER_POOL_MAX) + Number(env.DB_TENANT_POOL_MAX) + 2) + Number(keycloak.KC_DB_POOL_MAX_SIZE) + 2).toBeLessThanOrEqual(90)
  })

  it('sends the API and Keycloak to an external database, past a pooler where a direct address is needed', () => {
    const external = ['postgres.enabled=false', 'externalDatabase.host=pooler', 'externalDatabase.port=6432']
    const plain = render(external)
    const envIn = (docs: ReturnType<typeof render>, name: string) => envOf(find(docs, 'Deployment', name)!.spec.template.spec.containers[0])
    expect(envIn(plain, 'zeima-api').DATABASE_URL).toContain('@pooler:6432/zeima')
    expect(envIn(plain, 'zeima-api').BUS_DATABASE_URL).toBeUndefined()
    expect(envIn(plain, 'zeima-keycloak').KC_DB_URL).toBe('jdbc:postgresql://pooler:6432/keycloak')
    expect(find(plain, 'StatefulSet', 'zeima-postgres')).toBeUndefined()
    const pooled = render([...external, 'externalDatabase.directHost=primary', 'externalDatabase.directPort=5432', 'api.dbPrepare=false'])
    expect(envIn(pooled, 'zeima-api')).toMatchObject({ DB_PREPARE: 'false', BUS_DATABASE_URL: 'postgres://zeima:$(POSTGRES_PASSWORD)@primary:5432/zeima' })
    expect(envIn(pooled, 'zeima-api').DATABASE_URL).toContain('@pooler:6432/')
    expect(envIn(pooled, 'zeima-keycloak').KC_DB_URL).toBe('jdbc:postgresql://primary:5432/keycloak')
    expect(envOf(find(pooled, 'Job', 'zeima-migrate')!.spec.template.spec.containers[0]).DATABASE_URL).toContain('@primary:5432/')
  })

  it('passes a direct bus connection from a value or a Secret key', () => {
    const viaValue = envOf(find(render(['api.busDatabaseUrl=postgres://u:p@direct:5432/zeima']), 'Deployment', 'zeima-api')!.spec.template.spec.containers[0])
    expect(viaValue.BUS_DATABASE_URL).toBe('postgres://u:p@direct:5432/zeima')
    const viaSecret = find(render(['api.busDatabaseUrlSecretKey=bus-url']), 'Deployment', 'zeima-api')!.spec.template.spec.containers[0].env.find((e: { name: string }) => e.name === 'BUS_DATABASE_URL')
    expect(viaSecret.valueFrom.secretKeyRef.key).toBe('bus-url')
  })
})
