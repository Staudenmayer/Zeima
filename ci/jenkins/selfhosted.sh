#!/usr/bin/env bash
# The `selfhosted` job of ci.yml: boot deploy/docker-compose.yml, apply the realm, sign in and sync.
# Usage: bash ci/jenkins/selfhosted.sh up|apply-realm|smoke|logs|down
#
# Needs `127.0.0.1 id.localhost` in /etc/hosts of the agent (the GitHub job adds it with sudo; here it is part of
# provisioning). Every build has its own compose project, network, volumes, image tags and loopback ports.
set -euo pipefail
: "${BUILD_TAG:?set by Jenkins}"
project="zeima-ci-$(printf '%s' "$BUILD_TAG" | sha256sum | cut -c1-16)"
export ZEIMA_VERSION="$project"
state=.ci-selfhosted.env

export KEYCLOAK_ADMIN_PASSWORD=ci-admin-password

compose() {
  docker compose -p "$project" -f deploy/docker-compose.yml -f ci/jenkins/compose.jenkins.yml --env-file deploy/.env "$@"
}

load() {
  # shellcheck disable=SC1090
  source "./$state"
  export PUBLIC_URL ID_URL HTTP_PORT HTTPS_PORT
}

case "${1:-}" in
  up)
    grep -Eq '^[[:space:]]*127\.0\.0\.1[[:space:]]([^#]*[[:space:]])?id\.localhost([[:space:]#]|$)' /etc/hosts || {
      echo "ERROR: add '127.0.0.1 id.localhost' to /etc/hosts on the agent" >&2
      exit 1
    }
    # Two free loopback ports, held open together so they differ.
    read -r http https < <(python3 -c 'import socket
s=[socket.socket() for _ in range(2)]
for x in s: x.bind(("127.0.0.1",0))
print(*[x.getsockname()[1] for x in s])')
    cat >"$state" <<STATE
PUBLIC_URL=https://localhost:$https
ID_URL=https://id.localhost:$https
HTTP_PORT=127.0.0.1:$http
HTTPS_PORT=127.0.0.1:$https
STATE
    load
    cat >deploy/.env <<ENV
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
HTTP_PORT=$HTTP_PORT
HTTPS_PORT=$HTTPS_PORT
ENV
    compose up -d --build
    # Wait for sign-in and the API.
    for _ in $(seq 1 60); do
      if curl -skf "$ID_URL/realms/zeima/.well-known/openid-configuration" >/dev/null &&
        curl -skf "$PUBLIC_URL/readyz" >/dev/null; then
        exit 0
      fi
      sleep 5
    done
    compose logs
    exit 1 ;;
  apply-realm)
    load
    # CONTAINER_NETWORK: the project's own network, where Keycloak is reachable by its service name.
    KEYCLOAK_URL=http://keycloak:8080 \
      KEYCLOAK_PASSWORD="$KEYCLOAK_ADMIN_PASSWORD" \
      CONTAINER_NETWORK="${project}_default" \
      ZEIMA_API_ADMIN_SECRET=ci-api-admin-secret \
      ZEIMA_API_URL="$PUBLIC_URL" \
      ZEIMA_WEB_URL="$PUBLIC_URL" \
      ZEIMA_SWAGGER_ENABLED=false \
      ZEIMA_VERIFY_EMAIL=false \
      deploy/keycloak/apply.sh ;;
  smoke)
    load
    admin=$(compose port keycloak 8080)
    # NODE_TLS_REJECT_UNAUTHORIZED=0: Caddy's local CA.
    KEYCLOAK_ADMIN_URL="http://127.0.0.1:${admin##*:}" NODE_TLS_REJECT_UNAUTHORIZED=0 node deploy/e2e/smoke.mjs ;;
  logs)
    if [[ -f "$state" ]]; then load; compose logs --tail 200; fi ;;
  down)
    if [[ -f "$state" && -f deploy/.env ]]; then
      load
      compose down -v --remove-orphans --timeout 20 || true
    fi
    for image in api keycloak caddy; do docker image rm "zeima-$image:$project" >/dev/null 2>&1 || true; done
    rm -f "$state" deploy/.env ;;
  *) echo "usage: $0 up|apply-realm|smoke|logs|down" >&2; exit 2 ;;
esac
