// CI on Jenkins: the same jobs as .github/workflows/ci.yml, for pull requests and main. Setup: docs/jenkins.md.
// This job runs pull request code, so it uses no credentials of its own.

def platforms() {
  def selected = (env.ZEIMA_CI_PLATFORMS?.trim() ?: 'linux').split(/[\s,]+/) as List
  def unknown = selected.findAll { !(it in ['linux', 'windows', 'macos']) }
  if (unknown) { error "ZEIMA_CI_PLATFORMS: unknown platform(s) ${unknown.join(', ')} (linux, windows, macos)" }
  if (!('linux' in selected)) { error 'ZEIMA_CI_PLATFORMS must contain linux' }
  return selected
}

// Persistent agents: remove everything a previous build left, but keep the Cargo target folders (the build cache).
def freshCheckout() {
  checkout scm
  if (isUnix()) {
    sh 'git reset --hard -q && git clean -xdff -q -e target/'
  } else {
    bat 'git reset --hard -q && git clean -xdff -q -e target/'
  }
}

pipeline {
  agent none

  options {
    skipDefaultCheckout()
    // GitHub: concurrency per ref, cancel-in-progress.
    disableConcurrentBuilds(abortPrevious: true)
    timeout(time: 6, unit: 'HOURS')
    timestamps()
    buildDiscarder(logRotator(numToKeepStr: '30'))
  }

  environment {
    CI = 'true'
    // Release-only global variables: CI builds without them, as ci.yml does.
    ZEIMA_ENTITLEMENT_KEYS = ''
    ZEIMA_ADDON_VENDOR_KEYS = ''
  }

  stages {
    stage('Select platforms') {
      steps {
        script {
          def selected = platforms()
          env.ZEIMA_SELECTED = selected.join(',')
          def skipped = ['windows', 'macos'].findAll { !(it in selected) }
          env.ZEIMA_SKIPPED = skipped.join(', ')
          if (skipped) { currentBuild.description = "NOT TESTED: ${env.ZEIMA_SKIPPED}" }
        }
      }
    }

    // The stage turns yellow; the build stays green so that the commit status of a Linux-only setup can pass.
    stage('Skipped platforms') {
      when { expression { env.ZEIMA_SKIPPED } }
      steps {
        catchError(buildResult: 'SUCCESS', stageResult: 'UNSTABLE') {
          error "SKIPPED: the Rust checks did not run on ${env.ZEIMA_SKIPPED} (ZEIMA_CI_PLATFORMS=${env.ZEIMA_SELECTED})"
        }
      }
    }

    // Independent like GitHub jobs: one failing does not stop the others.
    stage('CI') {
      parallel {
        stage('frontend') {
          agent { label 'zeima-linux' }
          steps {
            script { freshCheckout() }
            sh 'bash ci/jenkins/tools.sh node bun'
            // Cargo.toml and the package.json files must carry the same version.
            sh 'node scripts/version.mjs check'
            sh 'node --test scripts/release-assets.test.mjs scripts/release-finalize.test.mjs'
            sh 'bun install --frozen-lockfile'
            sh 'bun run typecheck'
            sh 'bun run test'
            sh 'bunx vite build'
          }
        }

        stage('server') {
          agent { label 'zeima-linux' }
          steps {
            script { freshCheckout() }
            sh 'bash ci/jenkins/tools.sh node bun rust wasm-bindgen'
            // Row-level security tests (server/test/db.test.ts) need a real Postgres.
            sh 'bash ci/jenkins/postgres.sh start'
            sh 'bun install --frozen-lockfile'
            // The server tests include zeima-core running as WebAssembly.
            sh 'RUSTUP_TOOLCHAIN=stable bun run --cwd packages/core-wasm build'
            sh 'bun run --cwd server lint'
            sh 'bun run --cwd server typecheck'
            // Includes the contract check: packages/api-contract/openapi.json must match the routes.
            sh 'TEST_DATABASE_URL="$(cat .ci-postgres.url)" bun run --cwd server test'
            // TypeScript API types are current.
            sh '''
              bun run --cwd packages/api-contract generate
              git diff --exit-code -- packages/api-contract/src/generated \
                && test -z "$(git ls-files --others --exclude-standard packages/api-contract/src/generated)" \
                || { echo "run: bun run --cwd packages/api-contract generate"; exit 1; }
            '''
            script {
              // A pull request may not break clients of the current API version (SPEC §7).
              if (env.CHANGE_ID) {
                sh '''
                  git rev-parse -q --verify "refs/remotes/origin/$CHANGE_TARGET" >/dev/null || {
                    echo "ERROR: origin/$CHANGE_TARGET was not fetched; add the ref spec in docs/jenkins.md to the job"; exit 1; }
                  if git show "origin/$CHANGE_TARGET:packages/api-contract/openapi.json" > .base-openapi.json 2>/dev/null; then
                    docker run --rm -v "$PWD:/w:ro" docker.io/tufin/oasdiff:v1.11.0 breaking \
                      /w/.base-openapi.json /w/packages/api-contract/openapi.json --fail-on ERR
                  else
                    echo "the base branch has no committed contract yet"
                  fi
                '''
              }
            }
            // Keycloak realm is valid JSON.
            sh 'python3 -m json.tool deploy/keycloak/realm-zeima.json > /dev/null'
            // Docker image builds.
            sh '''
              tag="zeima-api:ci-$(printf '%s' "$BUILD_TAG" | sha256sum | cut -c1-16)"
              docker build -f server/Dockerfile -t "$tag" .
              docker image rm "$tag" >/dev/null
            '''
          }
          post {
            always { sh 'bash ci/jenkins/postgres.sh stop' }
          }
        }

        // The Keycloak event listener (deploy/keycloak/listener): a Maven project.
        stage('keycloak-listener') {
          agent { label 'zeima-linux' }
          steps {
            script { freshCheckout() }
            sh 'bash ci/jenkins/tools.sh java'
            // clean: the target folder survives between builds on this agent.
            sh 'mvn -B -f deploy/keycloak/listener/pom.xml clean verify'
          }
        }

        // Boots the self-hosted stack and runs a real sign-in and sync against it.
        stage('selfhosted') {
          agent { label 'zeima-linux' }
          steps {
            script { freshCheckout() }
            sh 'bash ci/jenkins/tools.sh node'
            sh 'bash ci/jenkins/selfhosted.sh up'
            // Realm changes reach running installations this way; the sign-in must keep working after it.
            sh 'bash ci/jenkins/selfhosted.sh apply-realm'
            sh 'bash ci/jenkins/selfhosted.sh smoke'
          }
          post {
            unsuccessful { sh 'bash ci/jenkins/selfhosted.sh logs' }
            cleanup { sh 'bash ci/jenkins/selfhosted.sh down' }
          }
        }

        stage('rust (linux)') {
          agent { label 'zeima-linux' }
          environment {
            CARGO_PROFILE_DEV_DEBUG = '0'
            RUSTUP_TOOLCHAIN = 'stable'
          }
          steps {
            script { freshCheckout() }
            sh 'bash ci/jenkins/tools.sh linux-deps rust'
            // tauri::generate_context! needs the frontend dist folder to exist.
            sh 'mkdir -p dist'
            sh 'cargo fmt --all --check'
            sh 'cargo clippy --workspace --all-targets --all-features -- -D warnings'
            // The addon host tests load these; elsewhere they skip themselves.
            sh '''
              for addon in csv-export recent-notes day-digest ics-calendar microsoft-calendar jira host-test; do
                bash "addons/build.sh" "$addon"
              done
            '''
            sh 'cargo test --workspace --all-features'
            // The test suite regenerates src/bindings.ts; it must match the commit.
            sh 'git diff --exit-code src/bindings.ts crates/zeima-core/jurisdictions/profile.schema.json crates/zeima-core/addon.schema.json'
            // zeima-core builds without the db feature (WASM-ready).
            sh 'cargo check -p zeima-core --no-default-features'
            // Addon SDK builds for WASM.
            sh 'cargo check -p zeima-addon-sdk --target wasm32-unknown-unknown'
          }
        }

        stage('rust (windows)') {
          when {
            beforeAgent true
            expression { 'windows' in env.ZEIMA_SELECTED.tokenize(',') }
          }
          agent { label 'zeima-windows' }
          environment {
            CARGO_PROFILE_DEV_DEBUG = '0'
            RUSTUP_TOOLCHAIN = 'stable'
          }
          steps {
            script { freshCheckout() }
            bat 'rustup toolchain install stable --profile minimal --no-self-update --component rustfmt --component clippy --target wasm32-unknown-unknown'
            bat 'if not exist dist mkdir dist'
            // Without the Tauri crate: its test exe dies with STATUS_ENTRYPOINT_NOT_FOUND on Windows (see ci.yml).
            bat 'cargo test --workspace --exclude zeima --all-features'
          }
        }

        stage('rust (macos)') {
          when {
            beforeAgent true
            expression { 'macos' in env.ZEIMA_SELECTED.tokenize(',') }
          }
          agent { label 'zeima-macos' }
          environment {
            CARGO_PROFILE_DEV_DEBUG = '0'
            RUSTUP_TOOLCHAIN = 'stable'
          }
          steps {
            script { freshCheckout() }
            sh 'bash ci/jenkins/tools.sh rust'
            sh 'mkdir -p dist'
            sh 'cargo test --workspace --all-features'
          }
        }

        // Known-vulnerable dependencies fail the build (also weekly: ci/jenkins/audit.Jenkinsfile).
        stage('audit') {
          agent { label 'zeima-linux' }
          steps {
            script { freshCheckout() }
            sh 'bash ci/jenkins/tools.sh bun rust cargo-audit'
            sh 'bun install --frozen-lockfile'
            // High and critical advisories fail; moderate ones are listed in the log.
            sh 'bun audit --audit-level=high'
            // Vulnerabilities fail; unmaintained crates only warn. Ignores are in .cargo/audit.toml.
            sh 'RUSTUP_TOOLCHAIN=stable cargo audit'
          }
        }
      }
    }
  }
}
