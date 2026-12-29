# Zeima

Zeima is a local-first time tracking and work-time management app that lives in
the system tray. It is built with Tauri 2 and Vue 3 on a Rust core that stores
data in SQLite, and it works for one person without an account or network. Sync
and organization features use a separate API server.

Status: alpha, version 1.0.0-alpha.6.

![Zeima dashboard, from the introduction film](docs/assets/zeima-poster.jpg)

## Features

**Tracking**

- Tray icon and menu with the current activity, pause and recent combinations
- Global shortcuts and a quick-switch window for starting or switching a timer
- Timesheet with a day timeline and manual entries
- Activities, projects, tags, project time budgets and cost centers
- Auto-pause rules for lunch, idle time, lock or suspend, and the end of the day

**Work time**

- Work schedules and flexitime balance
- Absences and public holidays
- Country profiles for Austria, Germany and Switzerland (best-effort defaults,
  not legal advice)

**Reports and export**

- Dashboard and filterable reports
- CSV and XLSX export
- Monthly timesheet to print or save as PDF, then sign

**Addons** (sandboxed WebAssembly, with declared permissions)

- ICS calendar (read-only calendar feeds)
- Custom CSV export, day digest and recent notes

**Organizations**

- Roles, departments, presence and work locations
- Absence approvals and meetings
- Single sign-on through Keycloak
- Cloud or self-hosted server

**General**

- English and German user interface
- No screenshots, keystroke logging or app and URL tracking

## Editions

From [SPEC section 2](docs/SPEC.md#2-editions--monetization):

| Capability | Free (local) | Pro (personal sync) | Team / Org |
|---|---|---|---|
| Timer, projects, tags, manual entries | Yes | Yes | Yes |
| Work hours, auto-pause, absences, holidays | Yes | Yes | Yes |
| Dashboard, reports, CSV/XLSX/PDF export | Yes | Yes | Yes |
| Cost centers | Yes | Yes | Org-managed |
| Calendar integration (personal, read) | Yes | Yes | Yes |
| Local addons | Yes | Yes | Admin allowlist |
| Encrypted backup, multi-device sync | No | Yes | Yes |
| Users, groups, roles, shared data | No | No | Yes |
| Presence, work locations, meetings, approvals | No | No | Yes |
| SSO through Keycloak | No | No | Enterprise add-on |
| Hosting | Local only | Cloud | Cloud or self-hosted |

## Shortcuts

Defaults; they can be changed in the app.

| Shortcut | Action |
|---|---|
| `Ctrl+Shift+T` | Show or hide the window |
| `Ctrl+Shift+Space` | Open quick switch |
| `Ctrl+Shift+P` | Pause or resume |

In quick switch, plain text searches activities, `@` picks a project and `#`
picks a tag. For example, `dev @INT #review` followed by Enter starts
Development on project INT with the tag review. See
[SPEC section 5.1](docs/SPEC.md#51-tracking-timeular-style).
| `Ctrl+Shift+T` | Show or hide the window |
| `Ctrl+Shift+Space` | Open quick switch |
| `Ctrl+Shift+P` | Pause or resume |

In quick switch, plain text searches activities, `@` picks a project and `#`
picks a tag. For example, `dev @INT #review` followed by Enter starts
Development on project INT with the tag review. See
[SPEC section 5.1](docs/SPEC.md#51-tracking-timeular-style).

## Development

Requirements: Rust (stable), Bun, Node 24 for the server, and the
[Tauri system dependencies](https://tauri.app/start/prerequisites/).
Requirements: Rust (stable), Bun, Node 24 for the server, and the
[Tauri system dependencies](https://tauri.app/start/prerequisites/).

```sh
bun install
bun run tauri dev                        # run the app
cargo test --workspace --all-features    # Rust tests; also regenerates src/bindings.ts
bun run test                             # frontend unit tests
bun run tauri dev                        # run the app
cargo test --workspace --all-features    # Rust tests; also regenerates src/bindings.ts
bun run test                             # frontend unit tests
bun run typecheck
bun run --cwd server dev                 # API server
bun run --cwd server test                # server tests
```

Shortcuts: `bun run dev:desktop` runs the desktop app; `bun run dev:android` runs it
on a connected device or starts an emulator (see `scripts/android-dev.sh`).
`bun run dev:android:tablet` runs it on a tablet emulator instead (not both at once).

`src/bindings.ts` is generated from Rust; do not edit it.

The server tests that run the core as WebAssembly need it built first with
`bun run --cwd packages/core-wasm build`. This needs the
`wasm32-unknown-unknown` target and `wasm-bindgen-cli` 0.2.100.

### Local server stack

```sh
docker compose -f deploy/compose.dev.yml up -d    # Postgres, Keycloak, Mailpit
DEFAULT_PLAN=pro bun run --cwd server dev         # Pro plan for everyone, development only
```

Connecting the app and signing in are described in
[docs/setup-server.md](docs/setup-server.md).
bun run --cwd server dev                 # API server
bun run --cwd server test                # server tests
```

`src/bindings.ts` is generated from Rust; do not edit it.

The server tests that run the core as WebAssembly need it built first with
`bun run --cwd packages/core-wasm build`. This needs the
`wasm32-unknown-unknown` target and `wasm-bindgen-cli` 0.2.100.

### Local server stack

```sh
docker compose -f deploy/compose.dev.yml up -d    # Postgres, Keycloak, Mailpit
DEFAULT_PLAN=pro bun run --cwd server dev         # Pro plan for everyone, development only
```

Connecting the app and signing in are described in
[docs/setup-server.md](docs/setup-server.md).

### Dev container

`.devcontainer/` sets up Rust, Node 24, Bun and the Tauri libraries, and starts
Postgres, Keycloak (with the `zeima` realm) and Mailpit next to it. Open the
folder in VS Code and choose "Reopen in Container". Inside,
`cargo test --workspace --all-features`, `bun run test`,
`bun run --cwd server test` and `bun run --cwd server dev` work as above. The
desktop window (`tauri dev`) needs a display, so run that on the host; the
container is for the Rust core, the frontend checks and the server.
`.devcontainer/` sets up Rust, Node 24, Bun and the Tauri libraries, and starts
Postgres, Keycloak (with the `zeima` realm) and Mailpit next to it. Open the
folder in VS Code and choose "Reopen in Container". Inside,
`cargo test --workspace --all-features`, `bun run test`,
`bun run --cwd server test` and `bun run --cwd server dev` work as above. The
desktop window (`tauri dev`) needs a display, so run that on the host; the
container is for the Rust core, the frontend checks and the server.

### Addons

`addons/build.sh <folder>` builds one addon and packs it for "Install from
file" as `addons/dist/<id>-<version>.zip`. It needs the
`wasm32-unknown-unknown` target and `zip`.

```sh
addons/build.sh csv-export
```

See [docs/addons.md](docs/addons.md) for writing and signing addons.

### Website

```sh
cd website
npm install
npm run dev
```

### Data location and a second instance

Data is stored in `zeima.db` in the app data folder (shown under Settings →
About). To run a second copy as a separate device, for example to test sync, set
`ZEIMA_DATA_DIR`; see
[Two instances on one machine](docs/setup-server.md#two-instances-on-one-machine-testing-sync).

## Repository layout

| Path | Contents |
|---|---|
| `src` | Vue frontend |
| `src-tauri` | Tauri shell: tray, shortcuts, windows, IPC commands, background tasks |
| `crates/zeima-core` | Domain models, SQLite repositories, timer engine, work-time rules |
| `crates/zeima-core-wasm` | WebAssembly wrapper around the core's pure logic |
| `crates/zeima-addon-sdk` | Rust SDK for addons |
| `server` | API for sync, organizations and licensing |
| `packages/api-contract` | OpenAPI document and generated TypeScript client |
| `packages/core-wasm` | Build of the core for Node (`@zeima/core-wasm`) |
| `packages/shared-fixtures` | Test data and rules shared across components |
| `addons` | First-party addons, a test fixture and the build script |
| `deploy` | Compose files, Helm chart, Keycloak setup, air-gap tooling |
| `website` | Marketing website |
| `docs` | Specification, guides and decision records |
| `scripts` | Release, versioning and signing helpers |
| `vendor` | Patched third-party code ([notes](vendor/README-ZEIMA.md)) |

## Self-hosting

Start with the [admin guide](docs/admin-guide.md). See also
[Kubernetes with Helm](docs/helm.md), [offline installation](docs/airgap.md),
[upgrading](docs/upgrading.md) and the
[cloud deployment checklist](docs/deployment-cloud.md).

The API can run as several replicas sharing PostgreSQL; Keycloak stays a single
node. With Compose, use `--scale api=2`; the Helm chart runs 2 replicas by
default. Read the required settings in the
[admin guide](docs/admin-guide.md#running-more-than-one-api-replica) or the
[Helm guide](docs/helm.md#running-more-than-one-api-replica) first.

## Documentation

| Document | About |
|---|---|
| [SPEC.md](docs/SPEC.md) | Product and technical specification |
| [PLAN.md](docs/PLAN.md) | Implementation plan |
| [addons.md](docs/addons.md) | Writing addons |
| [country-profiles.md](docs/country-profiles.md) | Country-specific work-time rules and holidays |
| [setup-server.md](docs/setup-server.md) | Keys, secrets and a local server |
| [seed-demo-data.md](docs/seed-demo-data.md) | Demo data for development |
| [admin-guide.md](docs/admin-guide.md) | Running a self-hosted server |
| [helm.md](docs/helm.md) | Kubernetes installation |
| [airgap.md](docs/airgap.md) | Installation without internet access |
| [upgrading.md](docs/upgrading.md) | Upgrading a self-hosted installation |
| [deployment-cloud.md](docs/deployment-cloud.md) | Cloud deployment checklist |
| [keycloak.md](docs/keycloak.md) | Keycloak realm and theme |
| [releasing.md](docs/releasing.md) | Cutting a release |
| [release-2.0.md](docs/release-2.0.md) | Release notes and checks for 2.0 |
| [ADR 0001](docs/adr/0001-local-first-sqlite-rust-owned-db.md) | Local-first SQLite owned by Rust |
| [ADR 0002](docs/adr/0002-fastify-openapi-keycloak-server.md) | Fastify, OpenAPI and Keycloak server |
| [ADR 0003](docs/adr/0003-addons-extism-json-contract.md) | Extism addons with a JSON contract |
| [server/README.md](server/README.md) | API development and configuration |

## License

Proprietary, all rights reserved. See [LICENSE](LICENSE). Third-party
components remain under their own licenses.
