#!/usr/bin/env bash
# Run the GitHub CI jobs (.github/workflows/ci.yml) locally, with podman.
#
# Usage: scripts/ci-local.sh [job...]
#   jobs: frontend server keycloak selfhosted rust audit | all
#   no args = every job except selfhosted (heavy); "all" includes it.
# Env:   PG_PORT       host port for the server job's Postgres (default 55432)
#        BASE_BRANCH   set (e.g. main) to run the oasdiff breaking-change check
#                      against origin/$BASE_BRANCH (CI runs it on PRs only)
set -uo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.." || exit 1
ROOT=$PWD
PG_PORT=${PG_PORT:-55432}
PG_NAME="zeima-ci-pg-$$"
TMP=$(mktemp -d)
ENV_BACKUP=""
ALL_JOBS=(frontend server keycloak selfhosted rust audit)

usage() { sed -n '2,9p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; }

log() { printf '\n==> %s\n' "$*"; }

cleanup() {
  podman rm -f "$PG_NAME" >/dev/null 2>&1
  if [[ -f deploy/.env.ci-local-run ]]; then
    PATH="$TMP/bin:$PATH" podman compose -f deploy/docker-compose.yml -f deploy/compose.ci.yml \
      --env-file deploy/.env down -v >/dev/null 2>&1
    rm -f deploy/.env.ci-local-run
    if [[ -n "$ENV_BACKUP" ]]; then mv -f "$ENV_BACKUP" deploy/.env; else rm -f deploy/.env; fi
  fi
  rm -rf "$TMP"
}
trap cleanup EXIT
trap 'exit 130' INT TERM

# ---- preflight --------------------------------------------------------------
need() { # need <tool> <hint>
  command -v "$1" >/dev/null 2>&1 || { echo "missing: $1  ($2)"; MISSING=1; }
}
preflight() {
  MISSING=0
  need bun "curl -fsSL https://bun.sh/install | bash"
  case $1 in
    frontend) need node "sudo dnf install nodejs" ;;
    server)
      need podman "sudo dnf install podman"; need python3 "sudo dnf install python3"
      need cargo "https://rustup.rs"
      need wasm-bindgen "cargo install wasm-bindgen-cli --version 0.2.100 --locked"
      rustup target list --installed 2>/dev/null | grep -qx wasm32-unknown-unknown \
        || { echo "missing: wasm32 target  (rustup target add wasm32-unknown-unknown)"; MISSING=1; } ;;
    keycloak) need mvn "sudo dnf install maven"; need java "sudo dnf install java-21-openjdk-devel" ;;
    selfhosted)
      need podman "sudo dnf install podman"; need node "sudo dnf install nodejs"; need curl "sudo dnf install curl"
      podman compose version >/dev/null 2>&1 || { echo "missing: podman compose  (sudo dnf install podman-compose)"; MISSING=1; }
      grep -Eq '^127\.0\.0\.1[[:space:]].*\bid\.localhost\b' /etc/hosts \
        || { echo "missing: /etc/hosts entry  (echo '127.0.0.1 id.localhost' | sudo tee -a /etc/hosts)"; MISSING=1; } ;;
    rust)
      need cargo "https://rustup.rs"; need rustup "https://rustup.rs"
      rustup target list --installed 2>/dev/null | grep -qx wasm32-unknown-unknown \
        || { echo "missing: wasm32 target  (rustup target add wasm32-unknown-unknown)"; MISSING=1; }
      pkg-config --exists webkit2gtk-4.1 2>/dev/null \
        || echo "warning: webkit2gtk-4.1 not found (sudo dnf install webkit2gtk4.1-devel libappindicator-gtk3-devel librsvg2-devel libxdo-devel)" ;;
    audit) need cargo "https://rustup.rs"; need cargo-audit "cargo install cargo-audit --locked" ;;
  esac
  return "$MISSING"
}

# ---- jobs (each runs in a subshell with set -e) ---------------------------------
job_frontend() {
  node scripts/version.mjs check
  bun install --frozen-lockfile
  bun run typecheck
  bun run test
  bunx vite build
}

job_server() {
  log "start Postgres 17 on port $PG_PORT"
  podman run -d --name "$PG_NAME" -p "127.0.0.1:$PG_PORT:5432" \
    -e POSTGRES_USER=zeima -e POSTGRES_PASSWORD=zeima -e POSTGRES_DB=postgres \
    docker.io/library/postgres:17 >/dev/null
  local i
  for i in $(seq 1 40); do
    podman exec "$PG_NAME" pg_isready -U zeima >/dev/null 2>&1 && break
    [[ $i -eq 40 ]] && { echo "Postgres did not become ready"; return 1; }
    sleep 2
  done
  export TEST_DATABASE_URL="postgres://zeima:zeima@localhost:$PG_PORT/postgres"
  bun install --frozen-lockfile
  bun run --cwd packages/core-wasm build
  (cd server && bun run lint && bun run typecheck && bun run test)
  bun run --cwd packages/api-contract generate
  git diff --exit-code -- packages/api-contract/src/generated
  [[ -z "$(git ls-files --others --exclude-standard packages/api-contract/src/generated)" ]] \
    || { echo "untracked generated files; run: bun run --cwd packages/api-contract generate"; return 1; }
  if [[ -n "${BASE_BRANCH:-}" ]]; then
    log "oasdiff breaking-change check against origin/$BASE_BRANCH"
    if git show "origin/$BASE_BRANCH:packages/api-contract/openapi.json" >"$TMP/base-openapi.json" 2>/dev/null; then
      # :z relabels for SELinux (Fedora); the temp dir copy keeps the repo clean.
      cp packages/api-contract/openapi.json "$TMP/openapi.json"
      podman run --rm -v "$TMP:/w:ro,z" docker.io/tufin/oasdiff:v1.11.0 breaking \
        /w/base-openapi.json /w/openapi.json --fail-on ERR
    else
      echo "origin/$BASE_BRANCH has no committed contract (run git fetch?); skipping"
    fi
  else
    echo "skipping oasdiff check (set BASE_BRANCH=main to enable)"
  fi
  python3 -m json.tool deploy/keycloak/realm-zeima.json >/dev/null
  podman build -f server/Dockerfile -t zeima-api:ci .
}

job_keycloak() { mvn -B -f deploy/keycloak/listener/pom.xml verify; }

job_selfhosted() {
  # apply.sh honours CONTAINER=podman; the shim covers any other bare `docker`.
  mkdir -p "$TMP/bin"
  printf '#!/bin/sh\nexec podman "$@"\n' >"$TMP/bin/docker"
  chmod +x "$TMP/bin/docker"
  export PATH="$TMP/bin:$PATH"
  export PUBLIC_URL=https://localhost:8443 ID_URL=https://id.localhost:8443
  export KEYCLOAK_ADMIN_PASSWORD=ci-admin-password NODE_TLS_REJECT_UNAUTHORIZED=0
  export KEYCLOAK_ADMIN_URL=http://127.0.0.1:18080
  if [[ -f deploy/.env ]]; then
    ENV_BACKUP="$TMP/env.backup"; cp -p deploy/.env "$ENV_BACKUP"
    echo "backed up deploy/.env (restored on exit)"
  fi
  touch deploy/.env.ci-local-run
  cat >deploy/.env <<ENVEOF
DOMAIN=localhost
PUBLIC_URL=$PUBLIC_URL
ID_URL=$ID_URL
POSTGRES_PASSWORD=ci-postgres-password
KEYCLOAK_DB_PASSWORD=ci-keycloak-db-password
KEYCLOAK_ADMIN_PASSWORD=$KEYCLOAK_ADMIN_PASSWORD
API_ADMIN_SECRET=ci-api-admin-secret
APP_DB_PASSWORD=ci-app-db-password-0123456789
VERIFY_EMAIL=false
REGISTRATION_ALLOWED=true
HTTP_PORT=8088
HTTPS_PORT=8443
ENVEOF
  podman compose -f deploy/docker-compose.yml -f deploy/compose.ci.yml --env-file deploy/.env up -d --build
  local i ready=0
  for i in $(seq 1 60); do
    if curl -skf "$ID_URL/realms/zeima/.well-known/openid-configuration" >/dev/null \
      && curl -skf "$PUBLIC_URL/readyz" >/dev/null; then ready=1; break; fi
    sleep 5
  done
  if [[ $ready -ne 1 ]]; then
    podman compose -f deploy/docker-compose.yml logs --tail 200
    return 1
  fi
  CONTAINER=podman KEYCLOAK_URL=http://keycloak:8080 KEYCLOAK_PASSWORD=$KEYCLOAK_ADMIN_PASSWORD \
    CONTAINER_NETWORK=zeima_default ZEIMA_API_ADMIN_SECRET=ci-api-admin-secret \
    ZEIMA_API_URL=$PUBLIC_URL ZEIMA_WEB_URL=$PUBLIC_URL \
    ZEIMA_SWAGGER_ENABLED=false ZEIMA_VERIFY_EMAIL=false deploy/keycloak/apply.sh
  node deploy/e2e/smoke.mjs
}

job_rust() {
  export CARGO_PROFILE_DEV_DEBUG=0
  mkdir -p dist
  cargo fmt --all --check
  cargo clippy --workspace --all-targets --all-features -- -D warnings
  local a
  for a in csv-export recent-notes day-digest ics-calendar microsoft-calendar jira host-test; do
    bash addons/build.sh "$a"
  done
  cargo test --workspace --all-features
  git diff --exit-code src/bindings.ts crates/zeima-core/jurisdictions/profile.schema.json crates/zeima-core/addon.schema.json
  cargo check -p zeima-core --no-default-features
  cargo check -p zeima-addon-sdk --target wasm32-unknown-unknown
}

job_audit() {
  bun install --frozen-lockfile
  bun audit --audit-level=high
  cargo audit
}

# ---- main -------------------------------------------------------------------
jobs=()
for arg in "$@"; do
  case $arg in
    -h|--help) usage; exit 0 ;;
    all) jobs=("${ALL_JOBS[@]}") ;;
    frontend|server|keycloak|selfhosted|rust|audit) jobs+=("$arg") ;;
    *) echo "unknown job: $arg" >&2; usage >&2; exit 2 ;;
  esac
done
if [[ ${#jobs[@]} -eq 0 ]]; then
  for j in "${ALL_JOBS[@]}"; do [[ $j != selfhosted ]] && jobs+=("$j"); done
fi

results=()
failed=0
for job in "${jobs[@]}"; do
  log "job: $job"
  if ! preflight "$job"; then
    results+=("$job|FAIL (missing tools)"); failed=1; continue
  fi
  if ( set -e; "job_$job" ); then results+=("$job|pass")
  else results+=("$job|FAIL"); failed=1; fi
done

printf '\n%-12s %s\n%-12s %s\n' JOB RESULT ------------ ------------------
for r in "${results[@]}"; do printf '%-12s %s\n' "${r%%|*}" "${r#*|}"; done
exit "$failed"
