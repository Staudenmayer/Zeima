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
    expect(env.RATE_LIMIT_REPLICA_DIVISOR).toContain('RATE_LIMIT_REPLICA_DIVISOR:-1')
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
    expect(env).toMatchObject({ SHUTDOWN_DRAIN_MS: '10000', RATE_LIMIT_REPLICA_DIVISOR: '2', DB_OWNER_POOL_MAX: '8', DB_TENANT_POOL_MAX: '10', RUN_MIGRATIONS_ON_START: 'true' }) // helm template acts like a first install
    // The grace period exceeds the preStop sleep, the drain and a few seconds more.
    // preStop 10 + drain 10 + app.close() bound 30 + reconcile wait 5
    expect(pod.terminationGracePeriodSeconds).toBeGreaterThanOrEqual(10 + Number(env.SHUTDOWN_DRAIN_MS) / 1000 + 30 + 5)
    const pdb = find(docs, 'PodDisruptionBudget', 'zeima-api')!
    expect(pdb.spec.minAvailable).toBe(1)
    const known = new Set(Object.keys(EnvSchema.properties))
    for (const n of Object.keys(env)) expect(known.has(n) || n === 'POSTGRES_PASSWORD' || n === 'NODE_ENV', n).toBe(true)
  })

  it('makes no PodDisruptionBudget for one copy, and the divisor follows the replicas', () => {
    expect(find(render(['api.replicas=1']), 'PodDisruptionBudget', 'zeima-api')).toBeUndefined()
    const three = render(['api.replicas=3'])
    expect(envOf(find(three, 'Deployment', 'zeima-api')!.spec.template.spec.containers[0]).RATE_LIMIT_REPLICA_DIVISOR).toBe('3')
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

  it('passes a direct bus connection from a value or a Secret key', () => {
    const viaValue = envOf(find(render(['api.busDatabaseUrl=postgres://u:p@direct:5432/zeima']), 'Deployment', 'zeima-api')!.spec.template.spec.containers[0])
    expect(viaValue.BUS_DATABASE_URL).toBe('postgres://u:p@direct:5432/zeima')
    const viaSecret = find(render(['api.busDatabaseUrlSecretKey=bus-url']), 'Deployment', 'zeima-api')!.spec.template.spec.containers[0].env.find((e: { name: string }) => e.name === 'BUS_DATABASE_URL')
    expect(viaSecret.valueFrom.secretKeyRef.key).toBe('bus-url')
  })
})
