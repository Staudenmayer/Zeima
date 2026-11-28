# Zeima on Kubernetes (Helm)

The chart `deploy/helm/zeima` runs the same stack as `deploy/docker-compose.yml`: the API, Keycloak (with the
Zeima event listener, theme and realm) and PostgreSQL, behind an ingress. It is for self-hosted
installations; the cloud edition is described in [deployment-cloud.md](deployment-cloud.md).

## Images

There is no public registry yet: build the two images and push them to yours.

```sh
docker build -f server/Dockerfile -t registry.example.com/zeima/api:2.0.0 .
docker build -t registry.example.com/zeima/keycloak:26.8.1 deploy/keycloak   # includes theme and realm
docker push registry.example.com/zeima/api:2.0.0
docker push registry.example.com/zeima/keycloak:26.8.1
```

For a cluster without internet access see [airgap.md](airgap.md).

## Install

You need two host names that point at the ingress: one for the API (`publicUrl`), one for sign-in
(`idUrl`). Tokens carry `idUrl` as their issuer, so it must be the address people really use.

```sh
helm install zeima deploy/helm/zeima -n zeima --create-namespace \
  --set publicUrl=https://zeima.example.com \
  --set idUrl=https://id.zeima.example.com \
  --set api.image.repository=registry.example.com/zeima/api --set api.image.tag=2.0.0 \
  --set keycloak.image.repository=registry.example.com/zeima/keycloak \
  --set ingress.className=nginx --set ingress.tlsSecretName=zeima-tls \
  --set smtp.host=smtp.example.com --set smtp.port=587 --set smtp.starttls=true \
  --set keycloak.registrationAllowed=false \
  --set keycloak.verifyEmail=true
```

or put the values in a file (`values.yaml` documents all of them) and use `-f`. The notes printed at the end tell
you how to read Keycloak's admin password. Then enter `https://zeima.example.com` in the app (Settings → Account →
Server).

## What the chart makes

| Object | Notes |
|---|---|
| `<release>-api` | Deployment (`api.replicas`, default 2; see below), Service, PodDisruptionBudget (more than one replica), probes on `/healthz` and `/readyz`; runs as non-root with a read-only file system. |
| `<release>-migrate` | Job, a Helm hook that runs the database migrations before the API rolls out (see "Migrations"). |
| `<release>-keycloak` | Deployment (one replica, `start --import-realm`), Service, probes on port 9000. |
| `<release>-postgres` | StatefulSet with a volume, and a second database for Keycloak. Switch off with `postgres.enabled=false` and fill `externalDatabase`. |
| `<release>` | Ingress for both host names. |
| `<release>-secrets` | The six secrets, generated on the first install and **kept when you upgrade**. Use `secrets.existingSecret` for your own (below). |
| NetworkPolicies | Default deny, then: the ingress controller reaches the API (3000) and Keycloak (8080), only Keycloak reaches the API's internal port (3001), only the API and Keycloak reach PostgreSQL. Needs a network plugin that enforces them. `networkPolicy.enabled=false` switches them off; `networkPolicy.ingressFrom` narrows where the ingress controller runs. |

## Running more than one API replica

`api.replicas` is 2 by default (1 is fine for a trial). The copies share through PostgreSQL: the replica bus (live pushes between
copies), presence, the reconcile queue and its lease, and the daily quotas. They need no session affinity and no leader
election of their own. **Keycloak stays a single node** (`<release>-keycloak`, one replica): while it restarts, new sign-ins
wait, but signed-in devices should keep syncing while their token is valid (not tested here).

| Value | What it does |
|---|---|
| `api.replicas`, `api.rateLimitReplicaDivisor` | Per-minute anti-flood limits are counted per copy and divided by the number of live copies (counted through the database). Setting the divisor fixes the number instead; leave it empty. |
| `api.syncParallelPush` | `true`: pushes into different workspaces run side by side. **Upgrading from a chart without this value: stop all old API replicas first** (scale the API Deployment to 0), whatever the value ([admin guide](admin-guide.md#upgrading-to-parallel-pushes)). |
| `postgres.maxConnections` | `max_connections` of the bundled PostgreSQL (100). For 200, give PostgreSQL 2 GB of memory or more (`postgres.resources`). The bundled one runs with `shared_buffers=256MB`, `work_mem=4MB`, `maintenance_work_mem=64MB`, `effective_cache_size=512MB`, 256Mi of shared memory and a 1Gi memory limit. |
| `api.dbPrepare`, `externalDatabase.directHost`, `directPort` | For a pooler in transaction mode: `dbPrepare=false`, and the direct address of PostgreSQL for the migration Job, Keycloak and the replica bus. |
| `api.strategy` | Rolling update, `maxUnavailable: 0`, `maxSurge: 1`. |
| `api.podDisruptionBudget` | `minAvailable: 1`, made when replicas > 1. |
| `api.topologySpreadConstraints`, `api.podAntiAffinity` | Soft spread by node name; `preferred` or `required` anti-affinity on top. |
| `api.terminationGracePeriodSeconds`, `api.preStopSleepSeconds`, `api.shutdownDrainMs` | 60, 10, 10000. On a stop the pod sleeps (the endpoint is removed from the Service), then the API answers `/readyz` 503 (and `Connection: close` on every response) for `SHUTDOWN_DRAIN_MS`, closes connections (waits for requests under way, at most 30 s, then exits with an error) and waits up to 5 s for running checks. Worst case: preStop 10 + drain 10 + close 30 + reconcile wait 5 = 55 s, so the grace period is 60. Raise them together. |
| `api.dbOwnerPoolMax`, `api.dbTenantPoolMax`, `keycloak.dbPoolMax` | 8, 10 and 20: the connection budget. The owner pool also holds the connection of a request that waits for the organization lock (up to 5 s, `OWNER_LOCK_TIMEOUT_MS`) and makes its Keycloak call. |
| `api.busDatabaseUrl`, `api.busDatabaseUrlSecretKey` | Only when the database is reached through a pooler: a **direct session connection** for the replica bus (never a transaction-mode pooler: `LISTEN` does not work there). Use the Secret form (`busDatabaseUrlSecretKey`, a key of your `secrets.existingSecret`). The plain `busDatabaseUrl` value is **discouraged**: it is stored in the Helm release and shown by `helm get values`. |

**Connection budget.** One copy holds `dbOwnerPoolMax + dbTenantPoolMax + 1 (listen) + 1 (notify)` connections; Keycloak holds up to
`keycloak.dbPoolMax`. Keep `(replicas + maxSurge) x (owner + tenant + 2) + keycloak pool` below PostgreSQL's `max_connections` minus
about 10 %. The defaults (3 x 20 + 20 = 80, plus 2 of the migration Job) fit the bundled PostgreSQL
(`postgres.maxConnections`, 100); for a third replica raise it (200 has room for 7, with 2 GB of memory or more). A cloud database with a small `max_connections` or many replicas needs smaller pools, or more connections. The code
defaults of the pools (10 and 10) suit one copy; the chart's smaller owner pool is for two or more.

**Rate limits at the Ingress.** The chart has no Caddy, so the per-address edge limit of the compose setup does not exist there. The in-app
limit (`RATE_LIMIT_PER_MINUTE`) runs after the authentication hook on protected routes, so requests whose token fails verification
are not counted by it: a flood of bad tokens is only stopped at the Ingress. Set limits there, for example with ingress-nginx in
`ingress.annotations`: `nginx.ingress.kubernetes.io/limit-rpm: "600"` (requests per minute and client address),
`nginx.ingress.kubernetes.io/limit-burst-multiplier: "5"` and `nginx.ingress.kubernetes.io/limit-connections: "50"`. A WebSocket upgrade
counts as one request, so these do not hurt the live connection. (Moving the authentication hook behind the limit is a possible follow-up.)

**Ingress.** No sticky sessions. The real-time connection `/v1/sync/events` is a WebSocket held open for hours: raise your
controller's proxy timeouts (ingress-nginx: annotations `nginx.ingress.kubernetes.io/proxy-read-timeout: "3600"` and
`proxy-send-timeout: "3600"` in `ingress.annotations`), and make sure it passes `Upgrade` (ingress-nginx does).

**Migrations.** The schema is migrated once, by the hook Job `<release>-migrate` (`api.migrationJob.enabled`), before the new copies
roll out; the copies run with `RUN_MIGRATIONS_ON_START=false`. On **upgrades** it is a `pre-upgrade` hook. On the **first install** a
`pre-install` hook would run before the bundled PostgreSQL and the generated Secret exist, so there it is only a pre-install hook
when you use `postgres.enabled=false` and `secrets.existingSecret`; with the bundled database the copies migrate at their first start
(a database lock serializes them) and every later upgrade uses the Job. A failed Job fails `helm upgrade` and leaves the old copies
running (read it with `kubectl logs job/<release>-migrate`; it is kept when it fails, deleted when it succeeds). **During a rollout the old
copies still serve against the new schema**, so write migrations expand-first: add columns nullable or with a default, add tables and
indexes; remove, rename or tighten only in a later release. **Exception:** upgrading to the release with parallel pushes needs
the API scaled to 0 first ([admin guide](admin-guide.md#upgrading-to-parallel-pushes)).

The copies refuse readiness (`/readyz` answers 503 with `checks.schema: error` and a `reasons.schema` text) while the newest migration of
their image is not applied, whenever they do not migrate themselves (`RUN_MIGRATIONS_ON_START=false`): a rollout that started
before the Job finished, or without it, never serves against an old schema. `/healthz` does not depend on it, so the pods are not
restarted for it.

Notes on the migration Job:

- A `pre-upgrade` Job reads the Secret that exists BEFORE the upgrade. Changing the application's database password
  (`APP_DATABASE_PASSWORD`, `secrets.*`) in the same upgrade therefore stalls the rollout: the Job sets up the login with the old
  value and the new copies then fail to sign in. Rotate the password in a release step of its own (upgrade with the new Secret,
  let the Job run, then roll out), not together with other changes.
- Argo CD does not run Helm hooks as Helm does: it maps `pre-install`/`pre-upgrade` to its own PreSync phase and treats every sync
  as install-like (no `--is-upgrade`, so the chart renders the first-install variant). Run the Job as a PreSync hook
  (`argocd.argoproj.io/hook: PreSync`, with sync waves ordering it before the Deployment), or run `node server/src/migrate.ts`
  yourself before syncing; the schema guard above keeps the copies out of service until it has run either way.

**Backups.** The presence tables are `UNLOGGED` on purpose: they are neither backed up nor replicated and are empty after a crash. Everything
else in the `zeima` and `keycloak` databases is, and the dump or snapshot of those two is the whole backup.

### Secrets

Leave `secrets.*` empty and the chart generates them. To manage them yourself, make a Secret with the keys
`postgres-password`, `app-db-password`, `keycloak-db-password`, `keycloak-admin-password`, `api-admin-secret`, `webhook-secret` (and
`smtp-password` if you use authenticated mail) and set `secrets.existingSecret`. The realm is read only on
Keycloak's first start: choose `api-admin-secret` before the first install, or apply the realm again with
`deploy/keycloak/apply.sh` (see [upgrading.md](upgrading.md)).

### Decide: registration

`keycloak.registrationAllowed` has no default; the chart does not install until you set it to `true` or `false` (may people create their own accounts?).
See docs/admin-guide.md.

### Outgoing traffic

Besides default-deny for incoming traffic, the API and Keycloak may only send to DNS, each other, the database and **public** addresses (https;
and the mail port for Keycloak). Private ranges, link-local and the cloud metadata address are blocked, so a provider address cannot be used to
reach your internal services. List anything inside your network they must reach (a mail relay, a directory, an external database, an identity
provider on a private network) in `networkPolicy.egressAllowCidrs`; `networkPolicy.restrictEgress=false` turns it off.

### The sign-in host

The ingress publishes only `/realms/zeima` and `/resources` on the sign-in host (`idUrl`): not Keycloak's administration console or the master
realm. Reach the console with `kubectl port-forward -n <ns> svc/<release>-keycloak 8080:8080`, or set `exposeKeycloakAdmin=true` (behind a VPN or an
IP allowlist). `keycloak.verifyEmail` is on by default, so the install needs `smtp.host`; the API's `trustProxy` is `1`, which is right for
one ingress controller.

### Your own database

Create two databases with an owner each (default names `zeima` and `keycloak`, set in `externalDatabase`), then:

```sh
--set postgres.enabled=false --set externalDatabase.host=db.example.com
```

and give the passwords in the Secret. The API's user must own its database: it creates tables and policies. The API and Keycloak
both connect there. The database must have one writable primary (multi-primary is not supported). Behind PgBouncer in transaction
mode, `externalDatabase.host`/`port` name the pooler, `externalDatabase.directHost`/`directPort` PostgreSQL itself, and
`api.dbPrepare=false`.

### Addons and country profiles

```sh
# the addon registry (docs/addons.md): a volume the API reads
helm upgrade zeima deploy/helm/zeima -n zeima --reuse-values --set addonRegistry.enabled=true
node scripts/addons.mjs publish ./registry --publisher acme=Acme="<public key>" hours-1.0.0.zip
kubectl cp ./registry/. zeima/$(kubectl get pod -n zeima -l app.kubernetes.io/name=zeima-api -o name | cut -d/ -f2):/data/addon-registry
```

The volume is mounted read-only in the API pod, so copy into it from a pod that mounts it for writing (a one-off
`kubectl run` with the claim `<release>-addon-registry`), or set `addonRegistry.existingClaim` to a volume you fill another
way. Country profiles are small: put them in the values (`jurisdictions.files."LU.toml"`, with `--set-file`) or in a
ConfigMap you manage (`jurisdictions.existingConfigMap`); the API restarts when they change.

## Operations

- **Logs/metrics**: the API logs JSON to stdout. Prometheus metrics (`/metrics`) are off by default because the ingress would publish them; set `api.metricsEnabled=true` when your ingress blocks that path or only the cluster scrapes it.
- **Backups**: back up PostgreSQL (both databases) and keep `<release>-secrets`. Zeima has no other state except the
  addon registry volume.
- **Upgrades**: see [upgrading.md](upgrading.md).
- **Licenses**: `ENTITLEMENT_PUBLIC_KEYS` via `api.entitlementPublicKeys`; licenses are uploaded to the API as described
  in `server/README.md`.
