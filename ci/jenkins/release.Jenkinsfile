// Release on Jenkins: .github/workflows/release.yml (docs/jenkins.md). Runs only for semver tags (v1.2.3,
// v1.2.3-rc.1). It holds the signing keys and a token that can publish: keep it in its own job and credentials
// folder, discovering tags only, never branches or pull requests.
//
// Platforms: the PLATFORMS parameter, else the ZEIMA_RELEASE_PLATFORMS environment variable, else linux.
// Signing secrets reach only the `tauri build` step; the GitHub token only the `gh` steps.

def platforms() {
  def value = params.PLATFORMS?.trim() ?: env.ZEIMA_RELEASE_PLATFORMS?.trim() ?: 'linux'
  def selected = value.split(/[\s,]+/) as List
  def unknown = selected.findAll { !(it in ['linux', 'windows', 'macos']) }
  if (unknown) { error "unknown platform(s) ${unknown.join(', ')} (linux, windows, macos)" }
  return selected
}

def selected(String platform) {
  return !params.ADDONS_ONLY && platform in env.ZEIMA_SELECTED.tokenize(',')
}

// A release is built from a clean tree: no earlier bundle can end up on it.
def cleanCheckout() {
  checkout scm
  if (isUnix()) {
    sh 'git reset --hard -q && git clean -xdff -q'
  } else {
    bat 'git reset --hard -q && git clean -xdff -q'
  }
}

// Whether an optional secret-text credential exists (an unset GitHub secret).
def secretExists(String id) {
  try {
    withCredentials([string(credentialsId: id, variable: 'ZEIMA_PROBE')]) {}
    return true
  } catch (Exception e) {
    if (e.message?.contains('Could not find credentials entry')) { return false }
    throw e
  }
}

// Signs the updater artifacts. Without a password credential, CI=true makes Tauri use an empty password.
def updaterKey() {
  def bindings = [string(credentialsId: 'zeima-tauri-signing-key', variable: 'TAURI_SIGNING_PRIVATE_KEY')]
  if (secretExists('zeima-tauri-signing-key-password')) {
    bindings << string(credentialsId: 'zeima-tauri-signing-key-password', variable: 'TAURI_SIGNING_PRIVATE_KEY_PASSWORD')
  }
  return bindings
}

def withGitHub(Closure body) {
  withCredentials([string(credentialsId: 'zeima-github-release-token', variable: 'GH_TOKEN')]) {
    body()
  }
}

// One platform failing must not stop the others (fail-fast: false); what succeeded is still published. The node is
// taken here, inside the catch and its own time limit, so that an agent that is offline or drops fails only its platform.
def platformBuild(String platform, Closure body) {
  int minutes = (env.ZEIMA_PLATFORM_TIMEOUT_MINUTES?.trim() ?: '120') as int
  long started = System.currentTimeMillis()
  // catchInterruptions false: aborting the build still stops everything.
  catchError(buildResult: 'FAILURE', stageResult: 'FAILURE', catchInterruptions: false) {
    int attempts = 0
    try {
      timeout(time: minutes, unit: 'MINUTES') {
        // A lost agent arrives as an interruption, like an abort. Jenkins' agent() condition tells them apart: it
        // "retries" only for a lost agent, and the second attempt just reports that.
        retry(count: 2, conditions: [agent()]) {
          attempts++
          if (attempts == 1) {
            node("zeima-release-${platform}") {
              body()
              stash name: "assets-${platform}", includes: 'release-assets/*'
            }
          }
        }
      }
    } catch (Exception e) {
      // The time limit is an interruption too.
      if (System.currentTimeMillis() - started < minutes * 60000L) { throw e }
      error "${platform}: no result within ${minutes} minutes (is the agent online?)"
    }
    if (attempts > 1) { error "${platform}: the agent was lost during the build" }
    env."ZEIMA_BUILT_${platform}" = 'true'
  }
}

pipeline {
  agent none

  options {
    skipDefaultCheckout()
    // Never cancel a running release; a second one for the same tag waits.
    disableConcurrentBuilds()
    timeout(time: 6, unit: 'HOURS')
    timestamps()
  }

  parameters {
    string(name: 'PLATFORMS', defaultValue: '', description: 'linux, windows, macos (comma separated). Empty: ZEIMA_RELEASE_PLATFORMS, else linux.')
    booleanParam(name: 'ALLOW_PARTIAL', defaultValue: false, description: 'Publish a final release even if a platform is missing on it. Otherwise it stays a draft.')
    booleanParam(name: 'ADDONS_ONLY', defaultValue: false, description: 'Only build the add-ons and attach them to the existing release.')
  }

  environment {
    CI = 'true'
    RUSTUP_TOOLCHAIN = 'stable'
    GH_REPO = "${env.ZEIMA_GITHUB_REPO ?: 'Staudenmayer/zeima'}"
  }

  stages {
    stage('Tag gate') {
      steps {
        script {
          if (!env.TAG_NAME || !(env.TAG_NAME ==~ /v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?(\+[0-9A-Za-z.-]+)?/)) {
            error "Releases are built from semver tags only (v1.2.3, v1.2.3-rc.1), not from '${env.TAG_NAME ?: env.BRANCH_NAME}'."
          }
          env.ZEIMA_SELECTED = platforms().join(',')
        }
      }
    }

    stage('verify') {
      agent { label 'zeima-release-linux' }
      steps {
        script { cleanCheckout() }
        sh 'bash ci/jenkins/tools.sh node'
        sh 'bash ci/jenkins/release.sh check-addon-key'
        // The tag is semver and matches the app version.
        sh 'node scripts/version.mjs check "$TAG_NAME"'
        sh 'node --test scripts/release-assets.test.mjs scripts/release-finalize.test.mjs'
      }
    }

    stage('Skipped platforms') {
      when { expression { !params.ADDONS_ONLY } }
      steps {
        script {
          def skipped = ['linux', 'windows', 'macos'].findAll { !selected(it) }
          if (skipped) {
            currentBuild.description = "NOT BUILT: ${skipped.join(', ')}"
            unstable "SKIPPED: no installers are built for ${skipped.join(', ')} in this run; their users get no update from it."
          }
        }
      }
    }

    // Creates the release once, before the platform builds.
    stage('release') {
      when {
        beforeAgent true
        expression { !params.ADDONS_ONLY }
      }
      agent { label 'zeima-release-linux' }
      steps {
        script {
          cleanCheckout()
          withGitHub { sh 'bash ci/jenkins/release.sh create-release' }
        }
      }
    }

    stage('build') {
      parallel {
        stage('linux') {
          when { expression { selected('linux') } }
          steps {
            script {
              platformBuild('linux') {
                cleanCheckout()
                sh 'bash ci/jenkins/release.sh check-glibc'
                sh 'bash ci/jenkins/tools.sh node bun linux-deps rust'
                sh 'bun install --frozen-lockfile'
                withCredentials(updaterKey()) {
                  sh 'bunx tauri build --config src-tauri/tauri.release.conf.json'
                }
                sh 'node scripts/release-assets.mjs collect linux "$TAG_NAME" release-assets'
              }
            }
          }
        }

        stage('windows') {
          when { expression { selected('windows') } }
          steps {
            script {
              platformBuild('windows') {
                cleanCheckout()
                bat 'node -e "process.exit(process.versions.node.startsWith(\'24.\') ? 0 : 1)"'
                bat 'rustup toolchain install stable --profile minimal --no-self-update'
                bat 'bun install --frozen-lockfile'
                withCredentials(updaterKey()) {
                  // WiX (msi) rejects non-numeric prerelease tags such as -rc.1: NSIS only.
                  bat 'bunx tauri build --bundles nsis --config src-tauri/tauri.release.conf.json'
                }
                bat 'node scripts/release-assets.mjs collect windows "%TAG_NAME%" release-assets'
              }
            }
          }
        }

        // Apple silicon. (The Intel build is disabled, as in release.yml.)
        stage('macos') {
          when { expression { selected('macos') } }
          steps {
            script {
              platformBuild('macos') {
                cleanCheckout()
                sh 'bash ci/jenkins/tools.sh node bun rust-aarch64'
                sh 'bun install --frozen-lockfile'
                // A final macOS release must be signed, unless ZEIMA_ALLOW_UNSIGNED_MACOS=true.
                def signed = secretExists('zeima-apple-certificate')
                if (!signed && !env.TAG_NAME.contains('-') && env.ZEIMA_ALLOW_UNSIGNED_MACOS != 'true') {
                  error 'No Apple signing certificate is set, so this macOS build would be unsigned. Add the zeima-apple-* credentials, or set ZEIMA_ALLOW_UNSIGNED_MACOS=true to release it anyway.'
                }
                def bindings = updaterKey()
                // The APPLE_* values are used only together with a certificate, and only those that exist.
                if (signed) {
                  def apple = [
                    ['zeima-apple-certificate', 'APPLE_CERTIFICATE'],
                    ['zeima-apple-certificate-password', 'APPLE_CERTIFICATE_PASSWORD'],
                    ['zeima-apple-signing-identity', 'APPLE_SIGNING_IDENTITY'],
                    ['zeima-apple-id', 'APPLE_ID'],
                    ['zeima-apple-password', 'APPLE_PASSWORD'],
                    ['zeima-apple-team-id', 'APPLE_TEAM_ID'],
                  ]
                  for (int i = 0; i < apple.size(); i++) {
                    if (secretExists(apple[i][0])) {
                      bindings << string(credentialsId: apple[i][0], variable: apple[i][1])
                    }
                  }
                } else {
                  echo 'No Apple certificate: building unsigned.'
                }
                withCredentials(bindings) {
                  // Tauri treats a set but empty APPLE_CERTIFICATE as "sign" and fails: unset empty values.
                  sh '''#!/usr/bin/env bash
                    set -euo pipefail
                    for v in APPLE_CERTIFICATE APPLE_CERTIFICATE_PASSWORD APPLE_SIGNING_IDENTITY APPLE_ID APPLE_PASSWORD APPLE_TEAM_ID; do
                      if [ -z "${!v:-}" ]; then unset "$v"; fi
                    done
                    if [ -z "${APPLE_CERTIFICATE:-}" ]; then
                      if [[ "$TAG_NAME" != *-* && "${ZEIMA_ALLOW_UNSIGNED_MACOS:-}" != true ]]; then
                        echo "ERROR: the Apple certificate is empty and unsigned final releases are not allowed." >&2
                        exit 1
                      fi
                      unset APPLE_CERTIFICATE_PASSWORD APPLE_SIGNING_IDENTITY APPLE_ID APPLE_PASSWORD APPLE_TEAM_ID
                    fi
                    bunx tauri build --target aarch64-apple-darwin --config src-tauri/tauri.release.conf.json
                  '''
                }
                sh 'node scripts/release-assets.mjs collect macos "$TAG_NAME" release-assets'
              }
            }
          }
        }
      }
    }

    // One stage uploads everything and writes latest.json, so nothing races for that file.
    stage('publish') {
      when {
        beforeAgent true
        expression { env.ZEIMA_BUILT_linux || env.ZEIMA_BUILT_windows || env.ZEIMA_BUILT_macos }
      }
      agent { label 'zeima-release-linux' }
      steps {
        script {
          cleanCheckout()
          sh 'bash ci/jenkins/tools.sh node'
          ['linux', 'windows', 'macos'].each { platform ->
            if (env."ZEIMA_BUILT_${platform}") { unstash "assets-${platform}" }
          }
          boolean uploaded = false
          try {
            withGitHub {
              // A final release is hidden (draft) while assets and latest.json are being replaced.
              sh 'bash ci/jenkins/release.sh hide-release'
              sh 'bash ci/jenkins/release.sh upload-assets'
              sh 'bash ci/jenkins/release.sh fetch-release'
            }
            sh '''
              node scripts/release-assets.mjs latest-json "$TAG_NAME" "$GH_REPO" \
                .release/release.json .release/sigs .release/latest.json .release/existing/latest.json
            '''
            withGitHub { sh 'bash ci/jenkins/release.sh upload-json' }
            uploaded = true
          } finally {
            // Also after a failure or an abort: a release that was published must not stay hidden if it is intact.
            withEnv(["ZEIMA_FINALIZE=${uploaded ? 'publish' : 'restore'}"]) {
              withGitHub { sh 'bash ci/jenkins/release.sh finalize' }
            }
          }
          if (!env.TAG_NAME.contains('-')) {
            def outcome = readFile('.release/result').trim()
            if (outcome != 'published') {
              currentBuild.description = outcome
              unstable("${env.TAG_NAME}: ${outcome}")
            }
          }
        }
      }
    }

    // After the app builds, and only if every selected one succeeded.
    stage('addons') {
      when {
        beforeAgent true
        expression {
          params.ADDONS_ONLY || env.ZEIMA_SELECTED.tokenize(',').every { env."ZEIMA_BUILT_${it}" == 'true' }
        }
      }
      agent { label 'zeima-release-linux' }
      steps {
        script {
          cleanCheckout()
          sh 'bash ci/jenkins/tools.sh node rust'
          sh '''
            for addon in csv-export recent-notes ics-calendar day-digest microsoft-calendar jira; do
              bash addons/build.sh "$addon"
            done
          '''
          withGitHub { sh 'bash ci/jenkins/release.sh upload-addons' }
        }
      }
    }
  }
}
