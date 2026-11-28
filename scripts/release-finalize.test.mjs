// The draft/publish decisions of ci/jenkins/release.sh against a fake gh. Linux/macOS with bash and jq.
// node --test scripts/release-finalize.test.mjs
import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { chmodSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { delimiter, dirname, join } from 'node:path'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { latestJson, platformFiles } from './release-assets.mjs'

const script = join(dirname(fileURLToPath(import.meta.url)), '../ci/jenkins/release.sh')
const marker = '<!-- zeima-release: was published -->'
const repo = 'o/r'

// Keeps the release in release.json; every call that changes it is applied to that file.
const fakeGh = `#!/usr/bin/env node
const fs = require('node:fs')
const args = process.argv.slice(2)
const release = JSON.parse(fs.readFileSync('release.json', 'utf8'))
const value = (flag) => args[args.indexOf(flag) + 1]
if (args[1] === 'view') {
  const jq = args.includes('--jq') ? value('--jq').slice(1) : null
  console.log(jq ? String(release[jq]) : JSON.stringify(release))
} else if (args[1] === 'edit') {
  for (const a of args) {
    if (a.startsWith('--draft=')) release.isDraft = a === '--draft=true'
    if (a.startsWith('--latest=')) release.latest = a === '--latest=true'
  }
  if (args.includes('--notes')) release.body = value('--notes')
  fs.writeFileSync('release.json', JSON.stringify(release))
} else if (args[1] === 'download') {
  fs.copyFileSync('published-latest.json', value('--dir') + '/latest.json')
} else if (args[0] === 'api') {
  process.stdout.write(process.env.FAKE_PUBLISHED ?? '')
} else {
  process.exit(9)
}
`

function scenario({ tag = 'v1.2.0', draft = true, body = 'notes', platforms = ['linux', 'windows', 'macos'], assets: change, json = true }, run) {
  const dir = mkdtempSync(join(tmpdir(), 'zeima-finalize-'))
  try {
    const version = tag.slice(1)
    let assets = platforms
      .flatMap((p) => platformFiles(p, 'Zeima', version))
      .map((f, i) => ({ name: f.asset, apiUrl: `https://api.github.com/repos/${repo}/releases/assets/${i}` }))
    if (json) {
      const latest = latestJson({ version, productName: 'Zeima', repo, assets, readSignature: () => 's' })
      writeFileSync(join(dir, 'published-latest.json'), JSON.stringify(latest))
      assets.push({ name: 'latest.json', apiUrl: 'x' })
    }
    if (change) assets = change(assets)
    writeFileSync(join(dir, 'release.json'), JSON.stringify({ isDraft: draft, body, assets }))
    writeFileSync(join(dir, 'gh'), fakeGh)
    chmodSync(join(dir, 'gh'), 0o755)
    const call = (step, env = {}) => {
      const r = spawnSync('bash', [script, step], {
        cwd: dir,
        encoding: 'utf8',
        env: { ...process.env, PATH: dir + delimiter + process.env.PATH, TAG_NAME: tag, GH_REPO: repo, ...env },
      })
      assert.equal(r.status, 0, r.stderr + r.stdout)
      return JSON.parse(readFileSync(join(dir, 'release.json'), 'utf8'))
    }
    run(call, () => readFileSync(join(dir, '.release/result'), 'utf8').trim())
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
}

const publish = { ZEIMA_FINALIZE: 'publish' }
const restore = { ZEIMA_FINALIZE: 'restore' }

test('a complete new release is published as latest', () => {
  scenario({}, (call, result) => {
    const r = call('finalize', publish)
    assert.deepEqual([r.isDraft, r.latest, result()], [false, true, 'published'])
  })
})

test('a partial new release stays a draft unless ALLOW_PARTIAL', () => {
  scenario({ platforms: ['linux'] }, (call, result) => {
    assert.equal(call('finalize', publish).isDraft, true)
    assert.equal(result(), 'draft: missing macos,windows')
    assert.equal(call('finalize', { ...publish, ALLOW_PARTIAL: 'true' }).isDraft, false)
  })
})

test('an unfinished run does not publish a release that never was', () => {
  scenario({}, (call) => assert.equal(call('finalize', { ...restore, ALLOW_PARTIAL: 'true' }).isDraft, true))
})

test('a hidden partial release is published again, also by a later run, and the note goes', () => {
  scenario({ draft: false, platforms: ['linux'] }, (call) => {
    const hidden = call('hide-release')
    assert.equal(hidden.isDraft, true)
    assert.ok(hidden.body.includes(marker))
    // The build died here; the next one hides again (no change) and finishes.
    assert.equal(call('hide-release').body, hidden.body)
    const r = call('finalize', publish)
    assert.deepEqual([r.isDraft, r.body], [false, 'notes'])
  })
})

test('an unfinished run restores an intact release', () => {
  scenario({ body: `notes\n${marker}`, platforms: ['linux'] }, (call) => assert.equal(call('finalize', restore).isDraft, false))
})

test('a half-replaced or absent latest.json keeps the draft and the note', () => {
  const body = `notes\n${marker}`
  const replaced = (assets) => assets.map((a) => (a.name.endsWith('.AppImage') ? { ...a, apiUrl: `${a.apiUrl}9` } : a))
  for (const options of [{ body, assets: replaced }, { body, json: false }]) {
    scenario(options, (call, result) => {
      for (const env of [restore, { ...publish, ALLOW_PARTIAL: 'true' }]) {
        const r = call('finalize', env)
        assert.deepEqual([r.isDraft, r.body], [true, body])
        assert.match(result(), /^draft: /)
      }
    })
  }
})

test('an older version does not take "latest"', () => {
  scenario({}, (call) => assert.equal(call('finalize', { ...publish, FAKE_PUBLISHED: 'v1.10.0\n' }).latest, false))
})

test('pre-releases are left alone', () => {
  scenario({ tag: 'v1.2.0-rc.1', draft: false }, (call) => {
    assert.equal(call('hide-release').isDraft, false)
    assert.equal(call('finalize', publish).body, 'notes')
  })
})
