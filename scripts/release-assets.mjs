#!/usr/bin/env node
// What tauri-apps/tauri-action v1 does after `tauri build`, for the Jenkins release (ci/jenkins/release.Jenkinsfile):
//
//   node scripts/release-assets.mjs collect <linux|windows|macos> <vX.Y.Z> <out-dir>
//       copies this platform's installers and signatures under their release asset names.
//   node scripts/release-assets.mjs latest-json <vX.Y.Z> <owner/repo> <release.json> <sig-dir> <out> [existing latest.json]
//       writes the updater's latest.json. <release.json> is `gh release view --json assets`, <sig-dir> holds the
//       release's *.sig assets. Entries of the existing latest.json stay unless a newer one replaces them, so a platform
//       that was not (or not successfully) built never drops out.
//   node scripts/release-assets.mjs missing <vX.Y.Z> <release.json> <latest.json>
//       prints the platforms (comma separated) that are not complete on the release: every asset present and a
//       latest.json entry that points at one of them. Assets from earlier runs count.
//   node scripts/release-assets.mjs broken <vX.Y.Z> <release.json> <latest.json>
//       prints why this latest.json must not be published with the release (nothing if it is fine): an entry points at
//       an asset that is gone, or a listed platform lost one of its files.
//
// Run latest-json once, after all platform builds: it rewrites one shared file.
import { copyFileSync, existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = join(dirname(fileURLToPath(import.meta.url)), '..')

// The release text (ci/jenkins/release.sh creates the release with it); tauri-action repeats it as the updater's notes.
export const RELEASE_NOTES = 'See the assets below to download and install.'

// The bundles each platform publishes. The order of the updatable ones matters: the first one present is the platform's
// default (`{os}-{arch}`) entry, as in tauri-action (AppImage before deb and rpm).
export const PLATFORMS = {
  macos: {
    key: 'darwin-aarch64',
    bundleDir: 'target/aarch64-apple-darwin/release/bundle',
    bundles: (n, v) => [
      { bundle: 'app', dir: 'macos', file: `${n}.app.tar.gz`, asset: `${n}_${v}_aarch64.app.tar.gz`, signed: true },
      { bundle: 'dmg', dir: 'dmg', file: `${n}_${v}_aarch64.dmg`, signed: false },
    ],
  },
  linux: {
    key: 'linux-x86_64',
    bundleDir: 'target/release/bundle',
    bundles: (n, v) => [
      { bundle: 'appimage', dir: 'appimage', file: `${n}_${v}_amd64.AppImage`, signed: true },
      { bundle: 'deb', dir: 'deb', file: `${n}_${v}_amd64.deb`, signed: true },
      { bundle: 'rpm', dir: 'rpm', file: `${n}-${v}-1.x86_64.rpm`, signed: true },
    ],
  },
  windows: {
    key: 'windows-x86_64',
    bundleDir: 'target/release/bundle',
    bundles: (n, v) => [{ bundle: 'nsis', dir: 'nsis', file: `${n}_${v}_x64-setup.exe`, signed: true }],
  },
}

/** The files of one platform: where `tauri build` puts them and what they are called on the release. */
export function platformFiles(platform, productName, version) {
  const spec = PLATFORMS[platform]
  if (!spec) throw new Error(`unknown platform "${platform}" (linux, windows, macos)`)
  return spec.bundles(productName, version).flatMap(({ dir, file, asset = file, signed }) =>
    (signed ? ['', '.sig'] : ['']).map((suffix) => ({
      source: `${spec.bundleDir}/${dir}/${file}${suffix}`,
      asset: asset + suffix,
    })),
  )
}

export function collect(platform, productName, version, outDir, base = root) {
  const files = platformFiles(platform, productName, version)
  const missing = files.filter((f) => !existsSync(join(base, f.source))).map((f) => f.source)
  if (missing.length) throw new Error(`the build did not produce:\n${missing.join('\n')}`)
  mkdirSync(outDir, { recursive: true })
  for (const f of files) copyFileSync(join(base, f.source), join(outDir, f.asset))
  return files.map((f) => f.asset)
}

/**
 * @param existing the release's current latest.json (object) or undefined
 * @param assets [{ name, apiUrl }] of the release
 * @param readSignature (asset name of the .sig) => its contents
 */
export function latestJson({ version, notes = RELEASE_NOTES, productName, assets, readSignature, existing, repo, now = new Date() }) {
  const platforms = { ...existing?.platforms }
  const byName = new Map(assets.map((a) => [a.name, a]))
  let found = 0
  // darwin, linux, windows: the order the entries appear in when all three are new.
  for (const platform of ['macos', 'linux', 'windows']) {
    const spec = PLATFORMS[platform]
    let primary = true
    for (const { bundle, file, asset = file, signed } of spec.bundles(productName, version)) {
      if (!signed) continue
      const target = byName.get(asset)
      if (!target || !byName.has(`${asset}.sig`)) continue
      // The API URL of the asset, which is what tauri-action publishes.
      if (!target.apiUrl?.startsWith(`https://api.github.com/repos/${repo}/releases/assets/`)) {
        throw new Error(`unexpected URL for ${asset}: ${target.apiUrl}`)
      }
      const signature = readSignature(`${asset}.sig`)
      if (!signature.trim()) throw new Error(`${asset}.sig is empty`)
      const entry = { signature, url: target.apiUrl }
      if (primary) platforms[spec.key] = entry
      primary = false
      platforms[`${spec.key}-${bundle}`] = entry
      found++
    }
  }
  if (!found) throw new Error('the release has no signed updater asset: latest.json is left as it is')
  return { version, notes, pub_date: now.toISOString(), platforms }
}

/** The platforms a release cannot serve completely, whichever run uploaded their assets. */
export function missingPlatforms({ version, productName, assets, json }) {
  const names = new Set(assets.map((a) => a.name))
  const urls = new Set(assets.map((a) => a.apiUrl))
  return Object.keys(PLATFORMS).filter(
    (platform) =>
      !platformFiles(platform, productName, version).every((f) => names.has(f.asset)) ||
      !urls.has(json.platforms[PLATFORMS[platform].key]?.url),
  )
}

export function brokenReasons({ version, productName, assets, json }) {
  const names = new Set(assets.map((a) => a.name))
  const urls = new Set(assets.map((a) => a.apiUrl))
  const entries = Object.entries(json.platforms ?? {})
  const reasons = entries.filter(([, e]) => !urls.has(e.url)).map(([key]) => `${key} points at a missing asset`)
  if (!entries.length) reasons.push('latest.json has no platforms')
  for (const [platform, { key }] of Object.entries(PLATFORMS)) {
    if (!json.platforms?.[key]) continue
    const gone = platformFiles(platform, productName, version).filter((f) => !names.has(f.asset))
    reasons.push(...gone.map((f) => `${f.asset} is missing`))
  }
  return reasons
}

function main([command, ...args]) {
  const { productName } = JSON.parse(readFileSync(join(root, 'src-tauri/tauri.conf.json'), 'utf8'))
  if (command === 'collect' && args.length === 3) {
    const [platform, tag, outDir] = args
    console.log(collect(platform, productName, tag.replace(/^v/, ''), resolve(outDir)).join('\n'))
  } else if (command === 'missing' && args.length === 3) {
    const [tag, releaseFile, jsonFile] = args
    const { assets } = JSON.parse(readFileSync(releaseFile, 'utf8'))
    const json = JSON.parse(readFileSync(jsonFile, 'utf8'))
    console.log(missingPlatforms({ version: tag.replace(/^v/, ''), productName, assets, json }).join(','))
  } else if (command === 'broken' && args.length === 3) {
    const [tag, releaseFile, jsonFile] = args
    const { assets } = JSON.parse(readFileSync(releaseFile, 'utf8'))
    const json = JSON.parse(readFileSync(jsonFile, 'utf8'))
    console.log(brokenReasons({ version: tag.replace(/^v/, ''), productName, assets, json }).join('; '))
  } else if (command === 'latest-json' && (args.length === 5 || args.length === 6)) {
    const [tag, repo, releaseFile, sigDir, out, existingFile] = args
    const release = JSON.parse(readFileSync(releaseFile, 'utf8'))
    const existing =
      existingFile && existsSync(existingFile) ? JSON.parse(readFileSync(existingFile, 'utf8')) : undefined
    const json = latestJson({
      version: tag.replace(/^v/, ''),
      productName,
      repo,
      assets: release.assets,
      readSignature: (name) => readFileSync(join(sigDir, name), 'utf8'),
      existing,
    })
    writeFileSync(out, JSON.stringify(json, null, 2))
    console.log(`latest.json: ${Object.keys(json.platforms).join(', ')}`)
    const absent = Object.values(PLATFORMS).map((p) => p.key).filter((key) => !json.platforms[key])
    if (absent.length) console.warn(`WARNING: latest.json has no entry for: ${absent.join(', ')}`)
  } else {
    throw new Error('usage: release-assets.mjs collect <platform> <tag> <out-dir> | latest-json <tag> <owner/repo> <release.json> <sig-dir> <out> [existing] | missing|broken <tag> <release.json> <latest.json>')
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    main(process.argv.slice(2))
  } catch (error) {
    console.error(error.message)
    process.exit(1)
  }
}
