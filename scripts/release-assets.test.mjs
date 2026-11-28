// node --test scripts/release-assets.test.mjs
import assert from 'node:assert/strict'
import { existsSync, mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { test } from 'node:test'
import { brokenReasons, collect, latestJson, missingPlatforms, platformFiles } from './release-assets.mjs'

const version = '1.2.3-rc.1'
const repo = 'owner/repo'
const url = (id) => `https://api.github.com/repos/${repo}/releases/assets/${id}`
const assetsOf = (...platforms) =>
  platforms
    .flatMap((p) => platformFiles(p, 'Zeima', version))
    .map((f, i) => ({ name: f.asset, apiUrl: url(`${f.asset.length}${i}`) }))
const generate = (assets, existing) =>
  latestJson({ version, notes: 'n', productName: 'Zeima', repo, assets, existing, readSignature: (n) => `sig of ${n}`, now: new Date(0) })

// Copied from the v1.0.0-alpha.7 release that tauri-action published.
const ALPHA_7_ASSETS = [
  'Zeima-1.0.0-alpha.7-1.x86_64.rpm',
  'Zeima-1.0.0-alpha.7-1.x86_64.rpm.sig',
  'Zeima_1.0.0-alpha.7_aarch64.app.tar.gz',
  'Zeima_1.0.0-alpha.7_aarch64.app.tar.gz.sig',
  'Zeima_1.0.0-alpha.7_aarch64.dmg',
  'Zeima_1.0.0-alpha.7_amd64.AppImage',
  'Zeima_1.0.0-alpha.7_amd64.AppImage.sig',
  'Zeima_1.0.0-alpha.7_amd64.deb',
  'Zeima_1.0.0-alpha.7_amd64.deb.sig',
  'Zeima_1.0.0-alpha.7_x64-setup.exe',
  'Zeima_1.0.0-alpha.7_x64-setup.exe.sig',
]

test('asset names are those of the existing releases', () => {
  const names = ['linux', 'windows', 'macos']
    .flatMap((p) => platformFiles(p, 'Zeima', '1.0.0-alpha.7'))
    .map((f) => f.asset)
  assert.deepEqual(names.sort(), [...ALPHA_7_ASSETS].sort())
})

test('completeness counts what is on the release, whichever run uploaded it', () => {
  const missing = (assets, json) => missingPlatforms({ version, productName: 'Zeima', assets, json })
  const all = assetsOf('linux', 'windows', 'macos')
  assert.deepEqual(missing(all, generate(all)), [])
  const linux = assetsOf('linux')
  assert.deepEqual(missing(linux, generate(linux)), ['macos', 'windows'])
  // A kept entry whose asset is gone, and a platform with one installer missing, are not complete.
  const stale = { platforms: { 'windows-x86_64': { signature: 's', url: url(1) } } }
  assert.deepEqual(missing(linux, generate(linux, stale)), ['macos', 'windows'])
  const noDmg = all.filter((a) => !a.name.endsWith('.dmg'))
  assert.deepEqual(missing(noDmg, generate(noDmg)), ['macos'])
})

test('all platforms: the keys and shape tauri-action writes', () => {
  const assets = assetsOf('linux', 'windows', 'macos')
  const json = generate(assets)
  assert.deepEqual(Object.keys(json), ['version', 'notes', 'pub_date', 'platforms'])
  assert.deepEqual(Object.keys(json.platforms), [
    'darwin-aarch64', 'darwin-aarch64-app',
    'linux-x86_64', 'linux-x86_64-appimage', 'linux-x86_64-deb', 'linux-x86_64-rpm',
    'windows-x86_64', 'windows-x86_64-nsis',
  ])
  assert.deepEqual(json.platforms['linux-x86_64'], json.platforms['linux-x86_64-appimage'])
  assert.equal(json.platforms['windows-x86_64'].signature, `sig of Zeima_${version}_x64-setup.exe.sig`)
  assert.equal(json.platforms['darwin-aarch64'].url, assets.find((a) => a.name.endsWith('.app.tar.gz')).apiUrl)
})

test('a platform that is not on the release keeps its published entry', () => {
  const kept = { signature: 'old', url: url(1) }
  const json = generate(assetsOf('linux'), { platforms: { 'windows-x86_64': kept, 'linux-x86_64': kept } })
  assert.deepEqual(json.platforms['windows-x86_64'], kept)
  assert.notEqual(json.platforms['linux-x86_64'].signature, 'old')
  assert.equal(json.platforms['darwin-aarch64'], undefined)
})

test('an asset without its signature gets no entry', () => {
  const json = generate(assetsOf('linux').filter((a) => !a.name.endsWith('.AppImage.sig')))
  assert.equal(json.platforms['linux-x86_64-appimage'], undefined)
  assert.deepEqual(json.platforms['linux-x86_64'], json.platforms['linux-x86_64-deb'])
})

test('nothing signed, or a foreign URL, is an error', () => {
  assert.throws(() => generate([]), /no signed updater asset/)
  assert.throws(() => generate(assetsOf('windows').map((a) => ({ ...a, apiUrl: 'https://example.com/x' }))), /unexpected URL/)
})

test('collect renames the macOS archive and fails on a missing file', () => {
  const base = mkdtempSync(join(tmpdir(), 'zeima-assets-'))
  try {
    for (const f of platformFiles('macos', 'Zeima', version)) {
      mkdirSync(dirname(join(base, f.source)), { recursive: true })
      writeFileSync(join(base, f.source), f.asset)
    }
    const out = join(base, 'out')
    collect('macos', 'Zeima', version, out, base)
    assert.ok(existsSync(join(out, `Zeima_${version}_aarch64.app.tar.gz.sig`)))
    assert.equal(readdirSync(out).length, 3)
    assert.throws(() => collect('linux', 'Zeima', version, out, base), /did not produce/)
  } finally {
    rmSync(base, { recursive: true, force: true })
  }
})

test('a latest.json that points at missing assets is broken', () => {
  const all = assetsOf('linux', 'windows')
  const json = generate(all)
  const broken = (assets) => brokenReasons({ version, productName: 'Zeima', assets, json })
  assert.deepEqual(broken(all), [])
  // A replaced asset has a new id.
  const replaced = all.map((a) => (a.name.endsWith('.exe') ? { ...a, apiUrl: url(999) } : a))
  assert.match(broken(replaced).join(), /windows-x86_64 points at a missing asset/)
  assert.match(broken(all.filter((a) => !a.name.endsWith('.exe.sig'))).join(), /setup.exe.sig is missing/)
})
