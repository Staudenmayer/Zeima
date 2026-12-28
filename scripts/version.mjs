#!/usr/bin/env node
// Keeps the app version in one place per ecosystem and checks they agree.
//
//   node scripts/version.mjs check [vX.Y.Z]   fail if the files disagree
//                                             (or with the given tag)
//   node scripts/version.mjs set X.Y.Z        write the version everywhere
//
// Sources: [workspace.package] in Cargo.toml (src-tauri/tauri.conf.json has no
// "version", so Tauri and the in-app "About" use the Cargo one), the
// package.json files, and src-tauri/tauri.android.conf.json (version and
// versionCode: the Tauri CLI writes the APK's gen/android/app/tauri.properties
// only when the config has a "version"). Cargo.lock and bun.lock are refreshed
// by `set`.
//
//   node scripts/version.mjs android-code X.Y.Z   print the versionCode
import { execSync } from 'node:child_process'
import { readFileSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = join(dirname(fileURLToPath(import.meta.url)), '..')
const SEMVER =
  /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-((?:0|[1-9]\d*|\d*[a-zA-Z-][0-9a-zA-Z-]*)(?:\.(?:0|[1-9]\d*|\d*[a-zA-Z-][0-9a-zA-Z-]*))*))?(?:\+[0-9a-zA-Z-]+(?:\.[0-9a-zA-Z-]+)*)?$/
const packageJsons = [
  'package.json',
  'server/package.json',
  'packages/api-contract/package.json',
  'packages/core-wasm/package.json',
  'packages/shared-fixtures/package.json',
]
const cargoToml = join(root, 'Cargo.toml')
const tauriConf = join(root, 'src-tauri/tauri.conf.json')

const androidConf = join(root, 'src-tauri/tauri.android.conf.json')

// Android's versionCode, which must rise with every release: MMmmppssss (major,
// minor, patch, stage). The stage puts alpha.N < beta.N < rc.N < the release.
const STAGES = { alpha: 1000, beta: 4000, rc: 7000 }
const RELEASE_STAGE = 9999

function androidVersionCode(version) {
  const m = version.match(/^(\d+)\.(\d+)\.(\d+)(?:-(alpha|beta|rc)\.(\d+))?$/)
  const fail = () => {
    throw new Error(`no Android versionCode for "${version}": use X.Y.Z or X.Y.Z-(alpha|beta|rc).N, with X <= 20, Y and Z <= 99, N <= 2999`)
  }
  if (!m) fail()
  const [major, minor, patch] = [m[1], m[2], m[3]].map(Number)
  const n = Number(m[5] ?? 0)
  if (major > 20 || minor > 99 || patch > 99 || n > 2999) fail()
  const stage = m[4] ? STAGES[m[4]] + n : RELEASE_STAGE
  return major * 100_000_000 + minor * 1_000_000 + patch * 10_000 + stage
}

const WORKSPACE_VERSION = /(\[workspace\.package\][^[]*?\nversion\s*=\s*")([^"]*)(")/

function read(file) {
  return readFileSync(join(root, file), 'utf8')
}

function versions() {
  const found = {}
  found['Cargo.toml'] = read('Cargo.toml').match(WORKSPACE_VERSION)?.[2]
  for (const file of packageJsons) found[file] = JSON.parse(read(file)).version
  const tauri = JSON.parse(readFileSync(tauriConf, 'utf8'))
  if (tauri.version !== undefined) {
    found['src-tauri/tauri.conf.json'] = tauri.version
  }
  found['src-tauri/tauri.android.conf.json'] = JSON.parse(readFileSync(androidConf, 'utf8')).version
  return found
}

const [cmd, arg] = process.argv.slice(2)

if (cmd === 'check') {
  const found = versions()
  const expected = arg ? arg.replace(/^v/, '') : found['Cargo.toml']
  const errors = []
  if (!SEMVER.test(expected ?? '')) errors.push(`"${expected}" is not a semantic version`)
  for (const [file, version] of Object.entries(found)) {
    if (version !== expected) errors.push(`${file} has ${version}, expected ${expected}`)
  }
  if (!errors.length) {
    const code = JSON.parse(readFileSync(androidConf, 'utf8')).bundle?.android?.versionCode
    const wanted = androidVersionCode(expected)
    if (code !== wanted) errors.push(`src-tauri/tauri.android.conf.json has versionCode ${code}, expected ${wanted}`)
  }
  if (errors.length) {
    console.error(errors.join('\n'))
    console.error('Run: node scripts/version.mjs set <version>')
    process.exit(1)
  }
  console.log(`All versions are ${expected}`)
} else if (cmd === 'set') {
  const version = (arg ?? '').replace(/^v/, '')
  if (!SEMVER.test(version)) {
    console.error('Usage: node scripts/version.mjs set X.Y.Z[-prerelease]')
    process.exit(1)
  }
  const versionCode = androidVersionCode(version) // fails before anything is written
  const android = JSON.parse(readFileSync(androidConf, 'utf8'))
  android.version = version
  android.bundle.android.versionCode = versionCode
  writeFileSync(androidConf, JSON.stringify(android, null, 2) + '\n')
  writeFileSync(cargoToml, read('Cargo.toml').replace(WORKSPACE_VERSION, `$1${version}$3`))
  for (const file of packageJsons) {
    const json = JSON.parse(read(file))
    json.version = version
    writeFileSync(join(root, file), JSON.stringify(json, null, 2) + '\n')
  }
  // Refresh the workspace crates' entries in Cargo.lock without upgrading anything.
  execSync('cargo update --workspace --offline', { cwd: root, stdio: 'inherit' })
  // Same for the workspaces' versions in bun.lock (CI installs with --frozen-lockfile).
  execSync('bun install --lockfile-only', { cwd: root, stdio: 'inherit' })
  console.log(`Set version ${version}`)
} else if (cmd === 'android-code') {
  try {
    console.log(androidVersionCode((arg ?? '').replace(/^v/, '')))
  } catch (err) {
    console.error(err.message)
    process.exit(1)
  }
} else {
  console.error('Usage: node scripts/version.mjs check [tag] | set X.Y.Z | android-code X.Y.Z')
  process.exit(1)
}
