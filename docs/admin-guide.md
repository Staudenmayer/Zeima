# Running a Zeima server

For the people who install and look after a self-hosted installation. Setting up is covered by the
guides it points to; this page is the map and the day-to-day.

## Choose how to run it

| | Guide | Good for |
|---|---|---|
| Docker Compose (API, Keycloak, PostgreSQL, Caddy with automatic certificates) | [`deploy/docker-compose.yml`](../deploy/docker-compose.yml), [`deploy/.env.example`](../deploy/.env.example) | One machine, up to a few hundred people |
| Kubernetes | [helm.md](helm.md) | Where a cluster already is |
| No internet | [airgap.md](airgap.md) | Closed networks |

All three run the same pieces: **Caddy/ingress** (HTTPS) → **API** (`server/`, Node) and **Keycloak** (sign-in,
organizations, roles) → **PostgreSQL**. The API is at `PUBLIC_URL`, sign-in at `ID_URL`; both must be addresses the
people's machines can reach, and `ID_URL` must not change (tokens carry it).

## Decide: may people register themselves?

The stack asks you to decide (`REGISTRATION_ALLOWED` in `deploy/.env`, `keycloak.registrationAllowed` in Helm): `true` for a service open to
the public (with `VERIFY_EMAIL` on), `false` for a private installation whose people come in through single sign-on, a company directory, SCIM
or an administrator. With `false`, a new colleague needs an account first (create it in Keycloak, or let them in by SSO or the directory); an
invitation to an address with no account cannot be answered by registering.

## First day

1. Install, then open `PUBLIC_URL/.well-known/zeima-server`: it should answer with JSON.
2. In the app: Settings → Account → Server → your `PUBLIC_URL`, then Sign in and register the first person.
3. Make that person the platform administrator in Keycloak (`ID_URL/admin`, user `admin`, realm `zeima` → Users →
   Role mapping → realm role `platform-admin`). Platform administrators upload licenses and set up a company directory.
4. Upload your license (`PUT /v1/license`, `server/README.md`): until then the server offers the Free plan.
5. Mail: invitations and password resets are sent by Keycloak (`SMTP_*` in `.env`). Test one invitation.

## Settings

Everything is an environment variable, checked at start-up; the API refuses to start on a wrong value and says which.
[`server/.env.example`](../server/.env.example) lists them all with their meaning. The ones an administrator usually
touches:

| Variable | Meaning |
|---|---|
| `PUBLIC_URL`, `KEYCLOAK_URL`, `KEYCLOAK_INTERNAL_URL` | The addresses (the internal one is how the API reaches Keycloak inside the network). |
| `KEYCLOAK_ADMIN_CLIENT_SECRET` | Lets the API manage organizations. Without it organization routes answer 503. |
| `KEYCLOAK_WEBHOOK_SECRET` | Lets Keycloak tell the API about changes at once; otherwise the nightly check does it. |
| `RECONCILE_INTERVAL_HOURS` | How often the API checks its copy of members against Keycloak (24). With several replicas one queue is shared, see `server/README.md`. |
| `RATE_LIMIT_PER_MINUTE`, `RATE_LIMIT_REPLICA_DIVISOR` | Requests per minute and address the API lets through (300), and the number of API replicas the per-minute limits are divided by. The limits are counted in each replica's memory and each takes 1/N. Leave the divisor **unset**: every replica writes a heartbeat to the database every 10 s and N is the number seen in the last 30 s. A set value is used as it is (the count is ignored). While counting fails the last count stays; until a first count has succeeded, 1 applies. The daily push budget and the single sign-on changes budget are kept in the database and hold across all replicas whatever the divisor is. |
| `SYNC_PARALLEL_PUSH` | Pushes into different workspaces run side by side (default `true`). `false`: one push at a time for the whole installation. Neither value allows old replicas beside new ones: see [Upgrading to parallel pushes](#upgrading-to-parallel-pushes). |
| `DB_PREPARE` | `false` when `DATABASE_URL` goes through a pooler in transaction mode (default `true`). See [An external database](#an-external-database). |
| `RUN_MIGRATIONS_ON_START` | Whether the API migrates the database when it starts (default `true`; compose and Helm set `false` and migrate in a one-shot step, see "Running more than one API replica"). |
| `OWNER_LOCK_TIMEOUT_MS`, `MAX_EVENT_LOOP_DELAY_MS` | How long a request waits for an organization's lock before 503 `busy` (5000 ms; a waiting request holds an owner-pool connection), and the event-loop delay past which the API answers 503 `overloaded` (1000 ms). |
| `SHUTDOWN_DRAIN_MS`, `DB_OWNER_POOL_MAX`, `DB_TENANT_POOL_MAX`, `BUS_DATABASE_URL` | Drain time at shutdown (10 000 ms), the sizes of the two database pools (10 and 10), and the direct connection of the replica bus when `DATABASE_URL` is behind a pooler. Same section. |
| `ENTITLEMENT_PUBLIC_KEYS` | Vendor keys whose licenses are accepted. |
| `SSO_ALLOW_PRIVATE_URLS` | Allow single sign-on providers on a private network (set it on an internal installation). |
| `ADDON_REGISTRY_DIR`, `JURISDICTIONS_DIR` | Addons and country profiles you offer ([addons.md](addons.md), [country-profiles.md](country-profiles.md)). |
| `DOCS_ENABLED`, `METRICS_ENABLED` | The API reference at `/docs` and Prometheus metrics; both **off** by default. |
| `NODE_ENV` | `production` by default; only a development setup sets `development` (it trusts a public development key for licenses). |
| `TRUST_PROXY` | How many reverse proxies are in front (`1` for Caddy or one ingress), or their addresses. Not `true`: that believes any `X-Forwarded-For`. |
| `INTERNAL_PORT` | Port for Keycloak's events and the metrics; those are 404 on the public port. Compose and Helm set 3001. Keep it off the proxy. |
| `APP_DATABASE_PASSWORD` | Lets requests run through a restricted database login. In the compose file set it as `APP_DB_PASSWORD` (required); Helm generates it. |
| `SSO_VERIFY_DOMAINS` | On by default: an organization must prove it owns the email domains it signs people in for. |
| `REQUIRE_MFA` | Compose (Helm: `keycloak.requireMfa`): every **new** account must set up an authenticator app (TOTP) at its first sign-in, and sign-in then asks for the code. Existing accounts are not changed: in Keycloak's console (realm *zeima* → Users) add the required action *Configure OTP* to them, in particular to owners and administrators. People who sign in through your own single sign-on should be held to MFA by that identity provider; leave this off for them. Apply it to an existing installation with `deploy/keycloak/apply.sh`. |
| `VERIFY_EMAIL`, `REGISTRATION_ALLOWED` | Compose settings for Keycloak: confirm addresses (on by default), and whether people can create their own accounts. |

## People and sign-in

- **Organizations, roles, departments** are managed by the organization's owners and admins in the app (Organization).
- **Single sign-on** for an organization (Entra ID, Google Workspace, OIDC, SAML), **SCIM** provisioning and a **company
  directory (LDAP / Active Directory)** are described in [keycloak.md](keycloak.md).
- **Seats**: an organization's license has a number of seats; people who join by SSO or SCIM beyond it are turned away
  (the activity log says `member.rejected`).
- **A disabled account** is signed out within seconds.

## Addons and rules

Offer addons from your own signed registry and, per organization, limit which ones may run
([addons.md](addons.md), "Signing and the registry").

## Two rules the apps apply to your addresses

The app only trusts a server whose sign-in service is on the **same site** as the address the person typed (`id.example.com` for
`zeima.example.com`, or `login.example.com` for `time.example.com`), over https. A server that sends people to a sign-in
service on another website is refused with a message saying so; use two names under one domain.

## Keycloak's administration console

The proxy publishes only the realm on the sign-in host (`/realms/zeima`, `/resources`): **not** the administration console, and not
the master realm, whose bootstrap `admin` login would otherwise be exposed to the internet. Reach the console from inside
the network:

- **Docker Compose**: add `ports: ["127.0.0.1:8080:8080"]` to the `keycloak` service (a `docker-compose.override.yml` does it), restart it, and
  open `http://localhost:8080/admin` through an SSH tunnel: `ssh -L 8080:localhost:8080 <server>`. Remove the override when you are done.
- **Kubernetes**: `kubectl port-forward -n zeima svc/zeima-keycloak 8080:8080`, then `http://localhost:8080/admin`.

Helm: `exposeKeycloakAdmin=true` publishes everything again (put it behind a VPN or an IP allowlist if you do).

## The database logins

Requests run through the restricted login `zeima_app` (no superuser, row-level security applies and cannot be stepped out of);
the API makes the login and sets its password from `APP_DATABASE_PASSWORD` when it starts. The owner login (`DATABASE_URL`) stays for
migrations and the few server-side jobs. With your own PostgreSQL, the API's owner user needs `CREATEROLE` (or create the
role `zeima_app` yourself with `LOGIN`).

## Managed machines

The desktop app keeps everything in a local SQLite database and daily backups in its data folder (`~/.local/share/com.zeima.zeima`, `%APPDATA%\com.zeima.zeima`,
`~/Library/Application Support/com.zeima.zeima`). On Unix they are readable by the person only (`0700`/`0600`), and the database and its backups are **encrypted at rest** (SQLCipher, AES-256) with a random key
that the app keeps in the operating system's keychain (account `db-key`). A copied data folder is useless without that key. Keep full-disk encryption
(BitLocker, FileVault, LUKS) on as well: it also covers the exports and everything the app does not encrypt. Secrets (sign-in tokens, addon accounts) are in the
keychain, not in the database.

- **Losing the key loses the data.** The database and every backup are encrypted with the same key. If the keychain entry is deleted (a reset keychain, a new
  operating-system account, a restored disk image without the keychain), the app cannot read them. It then offers to quit or to start fresh; "Start fresh"
  moves the unreadable database aside as `zeima.db.unreadable-<time>` (never deleted) and starts empty.
- **A locked or missing keychain.** If the keychain cannot be reached, an encrypted database is not opened (unlock the keychain and restart). A new or old
  unencrypted database starts unencrypted, with a warning in the log, and is encrypted at a later start once the keychain works.
- **Exports stay plaintext.** CSV, Excel and JSON exports are ordinary files; encryption at rest covers only the database and its backups.
- Databases and backups from versions before encryption are converted automatically on the first start.

## Running more than one API replica

One API copy is enough for most installations. More copies keep the service up while one restarts (a rollout, a crash, a node
drain). They share everything through PostgreSQL, so no copy is special:

| Shared through PostgreSQL | Notes |
|---|---|
| The replica bus (`LISTEN/NOTIFY`) | After a push, the other copies tell their connected devices to pull; cache invalidations reach all copies. |
| Presence | Three UNLOGGED tables; a crashed copy's people vanish within 45 s. |
| The reconcile queue and its lease | Any copy works on the member checks; one copy (the lease holder) queues the nightly tick. |
| The daily quotas | The 24 h push budget and the single sign-on changes budget are counted in the database. |
| The replica count | A heartbeat row per copy (`replica_heartbeat`), which divides the per-minute limits. |

What is **per copy**: the per-minute anti-flood limits (in memory) and the connection pools. What stays **single**: **Keycloak**
runs as one node (compose and the chart do not cluster it). While it restarts nobody can sign in anew, but devices that are
already signed in should keep syncing while their access token is valid (not tested here); `/readyz` reports Keycloak without failing on it.

**Settings that must be right with more than one copy**

- `RATE_LIMIT_REPLICA_DIVISOR` stays unset: the copies count each other (compose and Helm leave it unset).
- `BUS_DATABASE_URL` (only when `DATABASE_URL` goes through a pooler such as PgBouncer): a **direct session connection** to
  PostgreSQL. `LISTEN` does not work in a transaction-mode pooler, and the copies would stop hearing each other.
- `SHUTDOWN_DRAIN_MS` (10 000) together with the container's stop grace period: see below.
- No sticky sessions are needed. A WebSocket (`/v1/sync/events`) stays on the copy that accepted it; when that copy goes away the
  app reconnects to another one. The proxy or ingress in front must allow long-lived connections (hours).

**Database connections.** One copy holds: `DB_OWNER_POOL_MAX` + `DB_TENANT_POOL_MAX` + 1 (listen) + 1 (notify). Keycloak adds its
own pool (`KC_DB_POOL_MAX_SIZE`; compose and the chart set 20). Count the extra copy a rolling update starts (`surge`, 1 with
Helm, 0 with compose). The sum must stay below PostgreSQL's `max_connections` minus about 10 %:

    (replicas + surge) x (DB_OWNER_POOL_MAX + DB_TENANT_POOL_MAX + 2) + KC_DB_POOL_MAX_SIZE  <=  0.9 x max_connections

The bundled PostgreSQL allows 100 (`POSTGRES_MAX_CONNECTIONS`, Helm `postgres.maxConnections`). The one-shot migration step
uses up to 2 more while it runs. With compose's pools (10 and 10) 3 copies fit (3 x 22 + 20 = 86, plus the migration 88
<= 90). The Helm chart uses 8 and 10 (a request that changes members or roles holds an owner-pool connection while it
waits up to 5 s for the organization lock, `OWNER_LOCK_TIMEOUT_MS`): its 2 replicas plus the surge copy fit
(3 x 20 + 20 + 2 = 82); a third replica does not.

**More copies** need more connections. Raise the limit to 200 (7 copies with compose, `7 x 22 + 20 = 174 <= 180`; 7
replicas with the chart, `8 x 20 + 20 = 180`) **and give PostgreSQL 2 GB of memory or more**: in compose raise `mem_limit`
of the `postgres` service in an override file. The compose file sets the bundled PostgreSQL up for its 1 GB limit:
`shared_buffers=256MB`, `work_mem=4MB`, `maintenance_work_mem=64MB`, `effective_cache_size=512MB` and `shm_size: 256m`
(the Helm chart's PostgreSQL has the same). The API ends a request's transaction that sits idle for 60 s (and one that
holds the organization lock while Keycloak is asked after 15 minutes); it sets this on its own transactions, not on the
server, so Keycloak is not affected. With your own PostgreSQL, do not set `idle_in_transaction_session_timeout` for
Keycloak's database or user: Keycloak holds its migration lock in an idle transaction.

**Pushes.** Pushes into the same workspace run one after the other; pushes into different workspaces run side by side and queue
only for the moment in which their changes are numbered, right before the commit. A push that waits more than 5 s for its
workspace, or 3 s for the numbering, answers 503 `busy` with `Retry-After`. The order of the numbers relies on **one writable
PostgreSQL primary**; a multi-primary database is not supported.

**Migrations.** The schema is brought up to date once, by a one-shot step, not by every copy: the compose service `migrate`
(the API depends on it finishing successfully) and, on Kubernetes, a Helm hook Job. The copies then run with
`RUN_MIGRATIONS_ON_START=false`. The default of that setting is `true`, so a hand-made setup with a single API container
behaves as before; a database lock keeps several migrating starters apart. The migration step also sets the password of the
restricted `zeima_app` login (`APP_DATABASE_PASSWORD`), and fails (non-zero exit) if either does not work; the API then does
not start, and the old copies keep running. **Expand, then contract:** during a rollout the old copies run against the new
schema, so a migration must work with the previous release: add columns as nullable or with a default, add tables and indexes,
and only in a LATER release (once no old copy runs) remove or rename anything and make columns required. **Exception:** the
release that adds parallel pushes needs [all old copies stopped](#upgrading-to-parallel-pushes).

**On one machine (compose).**

```sh
docker compose -f deploy/docker-compose.yml --env-file deploy/.env up -d --build --scale api=2
```

Caddy finds every `api` container through the service name (DNS, refreshed every 3 seconds) and balances over them; only
Caddy publishes ports. A stopping copy keeps answering during `SHUTDOWN_DRAIN_MS` but adds `Connection: close` to every response, so Caddy's
keep-alive connections to it move to the other copy; then it closes its port and Caddy retries a request that could not connect on the other copy. The compose file sets `stop_grace_period: 60s`: drain 10 s + closing
connections (up to 30 s, then the API gives up and exits with an error) + the wait for running checks (5 s) + the preStop-like margin. Use the same `--scale` on every later `up`, or Compose goes back to one copy. Tried with two copies behind this Caddy: both
answered, a graceful stop of one cost at most one request a 503 (the one that reached it while draining; the apps retry), and
killing one outright lost no request but a few waited about 3 seconds for the other copy. Caddy marks a copy unhealthy only when connecting to it fails (never because of an HTTP status: the API answers 503 `busy` or
`overloaded` for healthy reasons, and counting those would take every copy out at once), and it does not poll `/readyz` (Caddy 2.11 cannot do
active checks with DNS-discovered upstreams). Restarting the copies one at a time
(`docker compose restart api` restarts them all at once) is a manual `docker restart <container>` per copy; the compose file
does not automate a rolling restart.

**On Kubernetes (Helm).** `api.replicas` defaults to 2. The chart adds a PodDisruptionBudget (`minAvailable: 1`, only with more
than one replica), a soft spread over nodes (`api.podAntiAffinity: required` forces one copy per node), a rolling update that
never removes a copy before its replacement is ready (`maxUnavailable: 0`, `maxSurge: 1`), a 10-second `preStop` sleep, a 60-second
`terminationGracePeriodSeconds`, readiness on `/readyz` (database only; 503 while draining) and liveness on `/healthz` (never
touches the database or Keycloak). Grace period > preStop sleep (10) + `SHUTDOWN_DRAIN_MS` (10) + `app.close()` (waits for requests under way: an owner-lock wait up to 5 s, a Keycloak call up to 10 s; cut off at 30 s) + reconcile wait (5): 55 worst case; raise them
together. A copy that does not migrate itself (`RUN_MIGRATIONS_ON_START=false`) is not ready until the newest migration of its image is applied. Details: [helm.md](helm.md#running-more-than-one-api-replica).

**Backups.** `pg_dump` (or your platform's snapshots) of the `zeima` and `keycloak` databases is the whole backup. The tables that
only hold live state, **presence** (`presence`, `ws_conn`, `replica`), are `UNLOGGED` on purpose: they are not written to the
write-ahead log, so they are not replicated to a standby, and they are empty after a crash or a failover. That is harmless: the
apps and replicas rewrite them as they report again. Everything else (the reconcile queue, leases and quota counters included) is logged,
replicated and part of a normal backup.

### Upgrading to parallel pushes

A new installation needs nothing. **Upgrading from a release without `SYNC_PARALLEL_PUSH`: stop all old API replicas before
upgrading.** No rolling update from it, whatever the setting says: the old and the new release lock differently, so a member
removed or an organization deleted on one is not protected from pushes on the other, and they can deadlock.

- **Compose:** `docker compose -f deploy/docker-compose.yml --env-file deploy/.env stop api`, then `up -d --build` (with your
  `--scale api=N`).
- **Kubernetes:** `kubectl scale deploy/<release>-api --replicas=0`, wait until the pods are gone, then `helm upgrade`, and check
  with `kubectl get deploy` that the replicas are back (scale them up if not).

Later releases can be rolled out as usual. The migration of this release indexes `sync_row` and fills the usage counter while
it holds writes to that table off; on a large database it takes a while, during which the API is down.

## An external database

Use your own PostgreSQL (managed, or a cluster with failover) if it has **one writable primary**; multi-primary setups are not
supported. Create the databases `zeima` and `keycloak` with an owner each; the API's owner needs `CREATEROLE` (see "The database
logins") and its database. Size `max_connections` with the rule above.

- **Compose:** add `-f deploy/docker-compose.external-db.yml` (Compose 2.24 or later) and set `DATABASE_URL`, `KC_DB_URL` and
  `KEYCLOAK_DB_PASSWORD` (and `KC_DB_USERNAME` if not `keycloak`) in `deploy/.env`. The bundled PostgreSQL then does not start;
  `POSTGRES_PASSWORD` still needs some value.
- **Helm:** `postgres.enabled=false` and `externalDatabase.*` ([helm.md](helm.md#your-own-database)); the API and Keycloak both use it.
- **PgBouncer in transaction mode** (API only): set `DB_PREPARE=false`, and give direct connections to PostgreSQL to the replica
  bus (`BUS_DATABASE_URL`) and the migrations (compose: `MIGRATION_DATABASE_URL`; Helm: `externalDatabase.directHost` and
  `directPort`, which Keycloak and the bus use as well). The pooler must accept the `zeima_app` login. Not tested here with a
  real PgBouncer.

## Looking after it

| | |
|---|---|
| **Health** | `GET /healthz` (alive), `GET /readyz` (the database answers and the process is not shutting down; Keycloak is reported, not required). Keycloak: port 9000 `/health/ready`. |
| **Metrics** | Prometheus at `/metrics`, on the **internal port** only (`api:3001` inside the network; not through the proxy). Off unless `METRICS_ENABLED=true` (Helm: `api.metricsEnabled`). |
| **Logs** | The API logs JSON to stdout (`LOG_LEVEL`). `docker compose logs api keycloak`. |
| **Backups** | `pg_dump` of the `zeima` and `keycloak` databases, and your secrets ([upgrading.md](upgrading.md#1-back-up)). Test a restore once. Desktop apps keep their own daily backups. |
| **Upgrades** | [upgrading.md](upgrading.md). Update the server before the apps. |
| **More copies** | See [Running more than one API replica](#running-more-than-one-api-replica). |
| **Keycloak's way out** | With Helm the egress policies do this (public addresses only; `networkPolicy.egressAllowCidrs` for internal mail, directory or database servers). With Docker Compose the database is on a network without a way out, but Keycloak and the API can reach anything the host can: block private ranges and `169.254.169.254` for their containers in your host firewall (for example in the `DOCKER-USER` chain). The API also refuses provider addresses on private networks. |
| **Rate limits** | Cluster-wide, in the database: 100 MiB of pushed data per person and day (UTC day) and 30 single sign-on changes per person and minute. Per API replica, in memory: the per-minute budgets and `RATE_LIMIT_PER_MINUTE` (divided by the number of live replicas, see `RATE_LIMIT_REPLICA_DIVISOR`). At the edge, Caddy limits each client address (`RATE_LIMIT_EDGE_EVENTS` per `RATE_LIMIT_EDGE_WINDOW`, default 600 per minute for the API; `RATE_LIMIT_EDGE_ID_EVENTS`, default 300, for the sign-in service; probes, a WebSocket upgrade of `/v1/sync/events` and the sign-in service's static files are not counted; other requests to `/v1/sync/events` are counted in a zone of their own, 3000 per window). It needs the module `caddy-ratelimit`, so the compose file **builds its own Caddy image** from `deploy/caddy/Dockerfile` (`up -d --build`; needs internet once, air-gapped bundles contain the built image). Behind another proxy or load balancer every client would share its address: see the notes at the top of `deploy/Caddyfile` (trusted proxies, key on `{client_ip}`). Many people behind one office address: raise the limits. Not the edge's job: the in-app limit runs after authentication on protected routes, so it does not count requests whose token fails verification (guessing tokens costs the attacker nothing in-app); the edge limit does. Behind Helm there is no Caddy: set limits on the Ingress (see [helm.md](helm.md)). |
| **Certificates** | Caddy renews its own. With your own certificates ([airgap.md](airgap.md)) renew the files and `docker compose restart caddy`. |

## When something is wrong

| Symptom | Look at |
|---|---|
| The app says it cannot find the server | `/.well-known/zeima-server`; `PUBLIC_URL` must be what people type; certificate trusted by their machines. |
| Sign-in loops or tokens are refused | `ID_URL` differs from what Keycloak calls itself (`KC_HOSTNAME`); clock drift between machines. |
| Organization pages answer 503 | `KEYCLOAK_ADMIN_CLIENT_SECRET` is not set, or does not match the realm's `zeima-api-admin` secret (`apply.sh` fixes the realm side). |
| Invitations do not arrive | Keycloak's SMTP settings; the Keycloak log shows the send error. |
| Someone who joined by SSO is missing | The seat limit: `member.rejected` in the organization's activity. |
| A new member appears late | The webhook secret is not set or does not match, so only the nightly check catches it. |
