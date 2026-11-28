#!/usr/bin/env bash
# The throwaway PostgreSQL for the server tests (the `services:` block in ci.yml).
# Usage: bash ci/jenkins/postgres.sh start|stop
# `start` writes the connection URL to .ci-postgres.url. The host port is chosen by Docker (loopback only),
# so builds running side by side on one machine do not clash.
set -euo pipefail
: "${BUILD_TAG:?set by Jenkins}"
name="zeima-ci-pg-$(printf '%s' "$BUILD_TAG" | sha256sum | cut -c1-16)"

case "${1:-}" in
  start)
    docker rm -f -v "$name" >/dev/null 2>&1 || true
    docker run -d --name "$name" --label zeima-ci=1 \
      -e POSTGRES_USER=zeima -e POSTGRES_PASSWORD=zeima -e POSTGRES_DB=postgres \
      -p 127.0.0.1::5432 \
      --health-cmd "pg_isready -h 127.0.0.1 -U zeima" --health-interval 5s --health-timeout 3s --health-retries 20 \
      docker.io/library/postgres:17 >/dev/null
    for _ in $(seq 1 60); do
      status=$(docker inspect --format '{{.State.Health.Status}}' "$name")
      if [[ "$status" == healthy ]]; then
        port=$(docker port "$name" 5432/tcp | head -n1)
        echo "postgres://zeima:zeima@127.0.0.1:${port##*:}/postgres" >.ci-postgres.url
        echo "PostgreSQL is ready on port ${port##*:}"
        exit 0
      fi
      [[ "$status" == unhealthy ]] && break
      sleep 2
    done
    docker logs "$name" >&2
    echo "ERROR: PostgreSQL did not become healthy" >&2
    exit 1 ;;
  stop)
    docker rm -f -v "$name" >/dev/null 2>&1 || true
    rm -f .ci-postgres.url ;;
  *) echo "usage: $0 start|stop" >&2; exit 2 ;;
esac
