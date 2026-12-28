// Run with: node --test scripts/version.test.mjs
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { dirname, join } from 'node:path'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'

const script = join(dirname(fileURLToPath(import.meta.url)), 'version.mjs')
const run = (...args) => execFileSync(process.execPath, [script, ...args], { encoding: 'utf8', stdio: 'pipe' })
const code = (version) => Number(run('android-code', version))

test('the Android versionCode rises with every release', () => {
  const releases = [
    '1.0.0-alpha.9', '1.0.0-alpha.10', '1.0.0-alpha.11', '1.0.0-beta.1', '1.0.0-rc.1', '1.0.0',
    '1.0.1-alpha.1', '1.0.1', '1.1.0', '2.0.0-alpha.1', '20.99.99',
  ]
  const codes = releases.map(code)
  codes.slice(1).forEach((c, i) => assert.ok(c > codes[i], `${releases[i + 1]} (${c}) after ${releases[i]} (${codes[i]})`))
  assert.ok(codes.at(-1) <= 2_100_000_000, "Play's largest versionCode")
})

test('versions without a place in the order are refused', () => {
  for (const version of ['1.0.0-alpha', '1.0.0-nightly.1', '1.0.0-alpha.3000', '1.100.0', '21.0.0']) {
    assert.throws(() => code(version), /no Android versionCode/, version)
  }
})

test('the files in the repository agree', () => {
  run('check')
})
