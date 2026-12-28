# Upgrading a self-hosted installation

What to do, in order, whichever way you run Zeima. Read the release notes of the version you move to
(`docs/release-*.md`) for anything specific.

## Rules that make it safe

- **The database is migrated by a one-shot step before the API starts** (compose: the `migrate` service; Helm: a hook Job; a hand-made single container: the API itself, `RUN_MIGRATIONS_ON_START` defaults to true) (`server/drizzle`). Migrations only add; a new version
  never removes what an older app uses, so a 2.x app keeps syncing with a newer 2.y server. **Going back is a
  restore from backup**, not a downgrade: take the backup first.
- **Keycloak imports its realm only once** (on its first start). Changes to `deploy/keycloak/realm-zeima.json`
  reach a running installation only when you apply them (step 3).
- **Update the server before the apps.** An app talks to older servers as far as it can, but a new server is
  built to keep working with the apps you already have.
- **More than one API copy** is possible; see [Running more than one API replica](admin-guide.md#running-more-than-one-api-replica).

## 1. Back up

```sh
# Docker Compose (service name `postgres`)
docker compose -f deploy/docker-compose.yml exec -T postgres pg_dump -U zeima -Fc zeima    > zeima-api.dump
docker compose -f deploy/docker-compose.yml exec -T postgres pg_dump -U zeima -Fc keycloak > zeima-keycloak.dump

# Kubernetes
kubectl exec -n zeima zeima-postgres-0 -- pg_dump -U zeima -Fc zeima    > zeima-api.dump
kubectl exec -n zeima zeima-postgres-0 -- pg_dump -U zeima -Fc keycloak > zeima-keycloak.dump
```

Keep `deploy/.env` (or the `zeima-secrets` Secret) too: without the secrets a restore does not start. With an
external database use its own backup tooling.

## 2. Update

**Docker Compose** (from a checkout of the new version, or the new bundle):

```sh
git pull                                           # or unpack the new bundle (docs/airgap.md)
docker compose -f deploy/docker-compose.yml --env-file deploy/.env up -d --build
```

The Keycloak image is built from `deploy/keycloak/Dockerfile` (standard image, event listener, theme and realm),
so `--build` is needed. Watch the API start: `docker compose logs -f api` shows the migrations and then
`listening`. `/readyz` answers 200 when the database and Keycloak are reachable.

**Helm:**

```sh
helm upgrade zeima deploy/helm/zeima -n zeima --reuse-values \
  --set api.image.tag=2.1.0 --set keycloak.image.tag=26.8.1
kubectl rollout status deploy/zeima-api deploy/zeima-keycloak -n zeima
```

The generated secrets are kept. Use `--reuse-values` only with a chart of the same major version; after a chart
update compare your values with the new `values.yaml`.

**Keycloak itself** (a new base version): change the version in `deploy/keycloak/Dockerfile` and
`image:` in `deploy/docker-compose.yml` (or `keycloak.image.tag`), take the Keycloak database backup, and read
Keycloak's own upgrade notes. Keycloak migrates its database on start.

## 3. Apply the realm when it changed

If the release notes say the realm changed (new clients, roles for the API's service account, event listener
settings), apply it to the running Keycloak. It changes only what the file describes and leaves users and
sessions alone:

```sh
KEYCLOAK_URL=https://id.example.com KEYCLOAK_PASSWORD=<admin password> \
ZEIMA_API_ADMIN_SECRET=<API_ADMIN_SECRET> ZEIMA_API_URL=https://zeima.example.com \
ZEIMA_WEB_URL=https://zeima.example.com ZEIMA_SWAGGER_ENABLED=false \
ZEIMA_SMTP_HOST=… ZEIMA_SMTP_PORT=… ZEIMA_SMTP_FROM=… ZEIMA_VERIFY_EMAIL=… \
  deploy/keycloak/apply.sh
```

Use the same `ZEIMA_*` values as the Keycloak container: placeholders left unset fall back to the realm file's
development defaults (for example Swagger on). On Kubernetes run it from a machine that can reach `idUrl`.

## 4. Check

- `https://<PUBLIC_URL>/readyz` is 200 and `https://<PUBLIC_URL>/.well-known/zeima-server` answers.
- Sign in with an app; open Organization → Members (this reads the Keycloak copy).
- Optional, from a checkout: `node deploy/e2e/smoke.mjs` (sign-in and sync) and `deploy/e2e/org-smoke.mjs`
  (organizations; needs a test installation, not production data).

## Rolling back

Restore both database dumps into empty databases, start the previous version, and (if you applied a realm change)
apply the previous realm file. Data written between the backup and the rollback is lost, which is why you take
the backup first.

## Changes by version

| Version | What to do |
|---|---|
| Release with organization absence types | Nothing to do. Every organization, also an existing one, gets the five built-in absence types (vacation, sick leave, comp time, training, other); one whose English or German name a type of its own already carries is left out. The `migrate` step (or the API start) adds them after the migrations, one short transaction per organization, so it takes a little longer on installations with many; apps receive them with their next sync. There is no schema change: an older server keeps serving the rows. |
| Release with the mobile apps | Only needed for the Android and iOS apps; desktop sign-ins are unaffected. Update the API; if you set `ALLOWED_CLIENTS` yourself, add `zeima-mobile`; [apply the realm](#3-apply-the-realm-when-it-changed) (`deploy/keycloak/apply.sh` with your usual `ZEIMA_*` values), which creates the client `zeima-mobile`. |
| Release with parallel pushes (`SYNC_PARALLEL_PUSH`) | **Stop all old API replicas before upgrading** (no rolling update from an older release, whatever the setting): compose `stop api`; Helm: scale the API Deployment to 0, then upgrade ([admin guide](admin-guide.md#upgrading-to-parallel-pushes)). New settings: `SYNC_PARALLEL_PUSH` (true), `DB_PREPARE` (true), `POSTGRES_MAX_CONNECTIONS` (100). Remove `RATE_LIMIT_REPLICA_DIVISOR` from `deploy/.env` to let the copies count each other. Migration 0020 runs by itself. The bundled PostgreSQL now allows 100 connections, sized for its 1 GB limit (compose); with more than 3 API copies (compose) or 2 replicas (Helm) raise it and the memory. Migration 0021 runs by itself: updated apps pull everything once and then again whenever what a person may see changes; older apps behave as before. **Removing a member no longer deletes their time entries and pauses** (they are kept for auditing); tell people if your privacy notice says otherwise. |
| 2.0 (security release) | **Before starting:** add `APP_DB_PASSWORD` and `REGISTRATION_ALLOWED` (`true` or `false`: may people register themselves?) to `deploy/.env` (16+ letters and digits; the compose file now refuses to start without it; Helm generates it). **Rebuild Keycloak** (`up -d --build`): its event listener now signs a timestamp, which the API requires, and its calls go to the API's **internal port** (`INTERNAL_PORT`, 3001; compose and Helm set it, a hand-made setup must open it and point `ZEIMA_WEBHOOK_URL` at it). **Defaults changed:** `VERIFY_EMAIL` is on (set `SMTP_*`, or `VERIFY_EMAIL=false` knowingly), `SSO_VERIFY_DOMAINS` is on (a single-company installation can set it `false`), `NODE_ENV`/`DOCS_ENABLED`/`METRICS_ENABLED` default to production/off, `TRUST_PROXY` is a hop count (`1`). **The proxy no longer publishes Keycloak's admin console** (docs/admin-guide.md): open it through a tunnel. The service account no longer has `manage-realm`: apply the realm, and give the role by hand only if you use the company directory. |
| 2.0 | Apply the realm (service account roles: `manage-organizations`, `manage-identity-providers`; the event listener `zeima-webhook`). Set `KEYCLOAK_ADMIN_CLIENT_SECRET` and `KEYCLOAK_WEBHOOK_SECRET`. Migrations 0006–0015 run by themselves. New optional settings: `SSO_*`, `ADDON_REGISTRY_DIR`, `JURISDICTIONS_DIR` (the compose file mounts `deploy/addon-registry` and `deploy/jurisdictions`). |
