// The edge rate limit (deploy/Caddyfile, deploy/caddy/Dockerfile, deploy/docker-compose.yml, deploy/.env.example) must
// agree with itself: the variables Caddy reads are the ones the compose file passes and the example file describes.

import { existsSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'

const root = join(import.meta.dirname, '../../deploy')
const read = (p: string) => readFileSync(join(root, p), 'utf8')
const caddyfile = read('Caddyfile')
const compose = read('docker-compose.yml')
const example = read('.env.example')

describe('the Caddyfile', () => {
  it('limits requests per client address on the API site and on the sign-in site', () => {
    expect(caddyfile).toMatch(/order rate_limit before reverse_proxy/)
    const zones = [...caddyfile.matchAll(/zone (\w+) \{\s*key \{http\.request\.remote\.host\}\s*events (?:\{\$(\w+):(\d+)\}|(\d+))\s*window \{\$(\w+):(\w+)\}/g)]
    expect(zones.map((z) => [z[1], z[2] ?? z[4], z[3] ?? z[4], z[5], z[6]])).toEqual([
      ['events_per_address', '3000', '3000', 'RATE_LIMIT_EDGE_WINDOW', '1m'],
      ['api_per_address', 'RATE_LIMIT_EDGE_EVENTS', '600', 'RATE_LIMIT_EDGE_WINDOW', '1m'],
      ['id_per_address', 'RATE_LIMIT_EDGE_ID_EVENTS', '300', 'RATE_LIMIT_EDGE_WINDOW', '1m'],
    ])
  })

  it('does not count the probes, nor the sign-in service static files, and exempts /v1/sync/events only for a WebSocket upgrade', () => {
    expect(caddyfile).toMatch(/@uncounted path \/healthz \/readyz\n\thandle @uncounted \{\n\t\timport api_upstream/)
    expect(caddyfile).toMatch(/@static path \/resources\/\* \/robots\.txt\n\thandle @static \{[\s\S]*?reverse_proxy keycloak:8080/)
    // The exemption of the live connection needs the upgrade headers; any other request to that path is counted, in a zone of its own.
    expect(caddyfile).toMatch(/@socket \{\n\t\tpath \/v1\/sync\/events\n\t\theader Connection \*Upgrade\*\n\t\theader Upgrade websocket\n\t\}\n\thandle @socket \{\n\t\timport api_upstream/)
    expect(caddyfile).not.toMatch(/@uncounted path[^\n]*sync\/events/)
    expect(caddyfile).toMatch(/handle \/v1\/sync\/events \{\s*rate_limit \{\s*zone events_per_address/)
    // The counted handles come after the uncounted ones, so the exempt requests never reach the limiter.
    for (const exempt of ['handle @uncounted', 'handle @socket']) expect(caddyfile.indexOf(exempt)).toBeLessThan(caddyfile.indexOf('zone events_per_address'))
    expect(caddyfile.indexOf('zone events_per_address')).toBeLessThan(caddyfile.indexOf('zone api_per_address'))
  })

  it('has its variables passed by the compose file with the same defaults, and described in .env.example', () => {
    for (const [name, def] of [['RATE_LIMIT_EDGE_EVENTS', '600'], ['RATE_LIMIT_EDGE_ID_EVENTS', '300'], ['RATE_LIMIT_EDGE_WINDOW', '1m']] as const) {
      expect(caddyfile, name).toContain(`{$${name}:${def}}`)
      expect(compose, name).toContain(`${name}: \${${name}:-${def}}`)
      expect(example, name).toMatch(new RegExp(`^#${name}=${def}\\b`, 'm'))
    }
  })
})

describe('the Caddy image', () => {
  const dockerfile = read('caddy/Dockerfile')
  it('is built from deploy/caddy with the module pinned, and every base image on an exact version and digest', () => {
    expect(compose).toMatch(/caddy:\n(?: {4}#.*\n)* {4}build:\n {6}context: \.\/caddy\n/)
    expect(existsSync(join(root, 'caddy/Dockerfile'))).toBe(true)
    expect(dockerfile).toMatch(/xcaddy build v\d+\.\d+\.\d+ --with github\.com\/mholt\/caddy-ratelimit@[0-9a-f]{40}/)
    const froms = [...dockerfile.matchAll(/^FROM (\S+)/gm)].map((m) => m[1]!)
    expect(froms.length).toBe(2)
    for (const f of froms) expect(f, f).toMatch(/:\d+\.\d+\.\d+(-builder)?@sha256:[0-9a-f]{64}$/)
    // One version everywhere: builder, xcaddy, runtime.
    expect(new Set([...dockerfile.matchAll(/\b(2\.\d+\.\d+)\b/g)].map((m) => m[1])).size).toBe(1)
    expect(compose).toContain(`image: zeima-caddy:${dockerfile.match(/\b(2\.\d+\.\d+)\b/)![1]}`)
  })
})
