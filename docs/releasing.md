# Releasing Zeima

## Cutting a release

```sh
scripts/release.sh 1.2.3            # or 1.2.3-rc.1 for a pre-release
scripts/release.sh 1.2.3 --dry-run  # run every check, change nothing
```

The script checks first and stops on any problem: you are on `main`, the tree
is clean and pushed, the tag is free, CI passed for this commit, the updater
signing key secret (`TAURI_SIGNING_PRIVATE_KEY`) is set, and the local test
suites pass (Rust fmt, clippy and tests; app and server type check, lint and
tests; no generated file changed). Missing licence keys
(`ZEIMA_ENTITLEMENT_KEYS`) and missing macOS signing secrets are warnings. It
then asks, sets the version in every file (`node scripts/version.mjs set`),
commits, tags `v1.2.3` and pushes. Options: `--skip-tests`, `--skip-ci`, `--yes`
(no question) and `--watch` (follow the release build and list the attached
files when it ends).

The tag starts `.github/workflows/release.yml`: it checks that the tag matches
the app version, builds the installers for Linux, Windows and macOS (Apple
silicon), attaches them and the example addons to a GitHub release, and
publishes `latest.json` for the updater. Tags with a suffix (`v1.2.3-rc.1`)
are marked as pre-releases.

By hand (what the script does): `node scripts/version.mjs set 1.2.3`,
`git commit -am "chore: release 1.2.3"`, `git tag v1.2.3 && git push --follow-tags`.

A pre-release suffix must be `alpha.N`, `beta.N` or `rc.N`: the script also sets
the Android version (below) and refuses other suffixes.

## The auto-updater

The app checks `latest.json` of the newest release (endpoint in
`src-tauri/tauri.conf.json`) shortly after it starts and from Settings →
About. An update is installed only if its installer is signed with the
**updater key** whose public half is in `tauri.conf.json` (`plugins.updater.pubkey`).

- The private key is **not in the repository**. The key in use was generated
  with `bunx tauri signer generate -w ~/.tauri/zeima-updater.key` (no
  password). Put its contents into the GitHub secret `TAURI_SIGNING_PRIVATE_KEY`
  (and the password, if you set one, into `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`).
- **If this key is lost, installed apps can no longer be updated** (they only
  trust the public key they contain); users would have to install a new
  version by hand. Keep a backup. To rotate: generate a new pair, release one
  version signed with the old key that contains the new public key, then
  switch.
- `src-tauri/tauri.release.conf.json` turns on the updater artifacts; it is
  passed only by the release workflow, so local builds do not need the key.

## Code signing (installers)

Without signing, macOS shows "unidentified developer" and Windows
SmartScreen warns. Signing needs accounts and certificates that are not part of
this repository:

| Platform | What you need | Secrets (release workflow reads them) |
|---|---|---|
| macOS | Apple Developer Program, a "Developer ID Application" certificate exported as `.p12` (base64), an app-specific password | `APPLE_CERTIFICATE`, `APPLE_CERTIFICATE_PASSWORD`, `APPLE_SIGNING_IDENTITY`, `APPLE_ID`, `APPLE_PASSWORD`, `APPLE_TEAM_ID` |
| Windows | An OV/EV code-signing certificate or Azure Trusted Signing; set `bundle.windows.signCommand` in `tauri.release.conf.json` | depends on the provider |
| Linux | nothing (the updater signature is enough) | |

The macOS secrets are already wired in the workflow; unset secrets leave the
build unsigned. See Tauri's guides "Code signing macOS / Windows".

## Entitlement keys

Builds trust the licence issuer keys given in `ZEIMA_ENTITLEMENT_KEYS` at build
time (raw Ed25519 public keys, base64url, comma-separated); debug builds also
trust the public development key. A release build with no key cannot verify
plans, so it behaves as Free. Set it as a repository variable and pass it to
the build step (see `server/README.md`, "Plans and sync").

## Android

The release workflow does not build Android; the APK is built by hand.

`versionName` is the app version. `versionCode` must rise with every release,
pre-releases included, so `version.mjs set` writes both into
`src-tauri/tauri.android.conf.json` (the Tauri CLI passes them to Gradle through
`gen/android/app/tauri.properties`). The code is `MMmmppssss`: major, minor,
patch and a stage of 1000+N for `alpha.N`, 4000+N for `beta.N`, 7000+N for
`rc.N` and 9999 for the release (`1.0.0-alpha.10` is `100001010`).

Prerequisites: the JDK that comes with Android Studio, Android SDK 36, NDK 29
and the Rust Android targets (`rustup target add aarch64-linux-android`).

```sh
export JAVA_HOME=<android-studio>/jbr ANDROID_HOME=~/Android/Sdk
export NDK_HOME=$ANDROID_HOME/ndk/<29.x>
export ZEIMA_ENTITLEMENT_KEYS=<the repository variable>   # without it every plan counts as Free and nothing syncs
export ZEIMA_ADDON_VENDOR_KEYS=<the repository variable>  # optional
bunx tauri android build --apk --target aarch64 --split-per-abi
```

The keys are compiled in as for the desktop builds (`gh variable get <name>`
shows the value).

**Signing.** The release APK comes out unsigned; sign it with `zipalign` and
`apksigner` (SDK build tools). Keep the key outside the repository, with a
backup, and use the same one for every release: Android only updates an app
signed with the same key, so with another one users must uninstall first and
lose their local data.

**Dependency verification.** Gradle checks every download against
`gen/android/gradle/verification-metadata.xml`. After updating dependencies, run
this in `src-tauri/gen/android` (after one APK build, with the same variables
set) and review the diff:

```sh
./gradlew --write-verification-metadata sha256 assembleUniversalRelease -x rustBuildUniversalRelease
```

The file holds `aapt2` hashes for Linux only, so for now build on Linux.

## Addon publisher keys

Addons signed with the vendor's key show "Signed by …" without a server vouching for them. Make a key pair with
`node scripts/addons.mjs keygen <key-id>`, keep the private key offline (it signs the addons you publish), and put the public key in the
repository variable `ZEIMA_ADDON_VENDOR_KEYS` as `key-id=Name=public-key` (several separated by `;`). The release workflow compiles it into
the app, so no server can replace it. Rotating a key means releasing an app version that lists both.

