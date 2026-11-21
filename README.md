# Zeima

Local-first time tracking and work-time management that lives in the system
tray. Tauri 2 + Vue 3, with a Rust core on SQLite.

- Product and technical spec: [docs/SPEC.md](docs/SPEC.md)
- Implementation plan: [docs/PLAN.md](docs/PLAN.md)
- Decisions: [docs/adr/](docs/adr/)
- Demo data for development: [docs/seed-demo-data.md](docs/seed-demo-data.md)

## Layout

| Path | What |
|---|---|
| `crates/zeima-core` | Domain models, validation, SQLite repositories, timer engine. Pure logic builds without the `db` feature. |
| `src-tauri` | Tauri shell: tray, global shortcuts, windows, IPC commands, background heartbeat |
| `src` | Vue frontend. `src/bindings.ts` is generated from Rust; do not edit. |

## Running the server on more than one replica

The API can run as several copies (they share state through PostgreSQL). On one machine: `docker compose -f deploy/docker-compose.yml --env-file deploy/.env up -d --build --scale api=2` with `RATE_LIMIT_REPLICA_DIVISOR=2` in `deploy/.env`. On Kubernetes: the Helm chart runs 2 by default (`api.replicas`). Migrations run once, as a compose `migrate` service or a Helm hook Job. Keycloak stays a single node. The connection budget, the settings that must be set (`RATE_LIMIT_REPLICA_DIVISOR`, a direct `BUS_DATABASE_URL` behind a pooler), shutdown timing and backups (UNLOGGED presence tables are not backed up) are in [docs/admin-guide.md](docs/admin-guide.md#running-more-than-one-api-replica) and [docs/helm.md](docs/helm.md#running-more-than-one-api-replica).

## Development

Requirements: Rust (stable), Bun, and the [Tauri system dependencies](https://tauri.app/start/prerequisites/).

```sh
bun install
bun run tauri dev        # run the app
cargo test --workspace --all-features   # Rust tests; also regenerates src/bindings.ts
bun run test             # frontend unit tests
bun run typecheck
```

### Dev container

`.devcontainer/` sets up Rust, Node 24, Bun and the Tauri libraries, and starts Postgres, Keycloak (with the `zeima` realm) and Mailpit next to it. Open the folder in VS Code and choose "Reopen in Container". Inside, `cargo test --workspace --all-features`, `bun run test`, `bun run --cwd server test` and `bun run --cwd server dev` work as above. The desktop window (`tauri dev`) needs a display, so run that on the host; the container is for the Rust core, the frontend checks and the server.

To run a second copy as a separate device (for testing sync), see "Two instances on one machine" in `docs/setup-server.md` (`ZEIMA_DATA_DIR`).

Data is stored in `zeima.db` in the app data folder (shown under Settings → About).

## Shortcuts (defaults, configurable)

| Shortcut | Action |
|---|---|
| `Ctrl+Shift+T` | Show / hide the window |
| `Ctrl+Shift+Space` | Quick switch: `#ALIAS @tag note` |
| `Ctrl+Shift+P` | Pause / resume |
