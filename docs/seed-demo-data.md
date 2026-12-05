# Demo data for development

Two scripts fill a development setup with data, so every feature can be tried
without typing it in. They are for development only; do not run them against a
real installation.

| Script | Fills | Needs |
|---|---|---|
| `crates/zeima-core/examples/seed.rs` | the local database: projects, tags, cost centers, three weeks of entries, absences, a holiday | the app closed |
| `server/scripts/seed-org.ts` | an organization: people, departments, shared data, entries, absences, meetings | the dev stack running, and an organization you own |

Both only add data. Run the local one twice and everything exists twice. The
organization one gives every row a fixed id, so running it again updates the
same rows.

## 1. Local database

The app encrypts its database (SQLCipher, see below), and the seed tool and the `sqlite3` command cannot open an
encrypted file. For development, a **debug build** of the app (`bun run tauri dev`) keeps the database in plain SQLite
when it is started with

```bash
ZEIMA_INSECURE_PLAINTEXT_DB=1 bun run tauri dev
```

`deploy/dev/seed.sh` sets this variable itself. Release builds ignore it (the code is not compiled in), so there is no
way to switch encryption off in a shipped app. The flag does not decrypt a database that is already encrypted: for a
data folder that has been used without it, start the app once with a fresh `ZEIMA_DATA_DIR`, or see "Looking inside an
encrypted database" below.

Close the app, then from the repository root:

```bash
DB=~/.local/share/com.zeima.zeima/zeima.db      # the app's data folder on Linux
cp "$DB" "$DB.backup"                            # optional
cargo run -p zeima-core --features db --example seed -- "$DB"
```

It writes through the app's own code, so the change log and sync state stay
consistent. It adds:

- activities that are missing (Development, Meeting, Review, Planning,
  Support, Documentation, Admin);
- 3 cost centers, one inactive;
- 5 projects: monthly and weekly budgets, a client, a paused one, an archived one;
- 5 tags in two groups;
- entries for the last three weeks (weekdays), with tags, billable settings and
  some cost centers (today only the first three entries);
- 4 absences (sick, half day, vacation, training) and one custom holiday.

Pass `absences` as a second argument to add only the absences and the holiday:

```bash
cargo run -p zeima-core --features db --example seed -- "$DB" absences
```

Meetings are not part of this script: they exist only in an organization's
workspace (see below).

### Looking inside an encrypted database

The key is a random 256-bit value in the OS keychain (service `com.zeima.zeima`, account `db-key`; a test instance with
`ZEIMA_DATA_DIR` has its own service name). Read it and open the file with the SQLCipher command line tool
(`sqlcipher`, not `sqlite3`):

```bash
# The stored value is "1<newline><64 hex characters>" (the keychain wrapper's chunk header): take the second line.
KEY=$(secret-tool lookup service com.zeima.zeima username db-key | sed -n 2p)     # Linux; macOS: Keychain Access, Windows: Credential Manager
sqlcipher ~/.local/share/com.zeima.zeima/zeima.db
sqlite> PRAGMA key = "x'<KEY>'";
sqlite> SELECT count(*) FROM sqlite_master;
```

Treat the key like a password and do not paste it into tickets. The daily backups in `backups/` use the same key.

## 2. Organization

Prerequisites:

- the dev stack of `deploy/compose.dev.yml` is up: API on `:3000`, Keycloak on
  `:8080`, Postgres;
- `server/.env` exists (copy `server/.env.example`), including
  `KEYCLOAK_ADMIN_CLIENT_SECRET`;
- you own an organization, and the app has synced it at least once.

Find the two ids the script needs in the app's database (a plain one, started with `ZEIMA_INSECURE_PLAINTEXT_DB=1`; otherwise use `sqlcipher` as shown above):

```bash
sqlite3 ~/.local/share/com.zeima.zeima/zeima.db \
  "select value from local_meta where key = 'account_user_id';   -- OWNER_ID
   select org_id from workspace where kind = 'org';              -- ORG_ID"
```

Run it from `server/`:

```bash
cd server
ORG_ID=<organization id> OWNER_ID=<your user id> \
  node --env-file=.env scripts/seed-org.ts
```

| Variable | Default | Meaning |
|---|---|---|
| `ORG_ID` | – (required) | the organization to fill |
| `OWNER_ID` | – (required) | your user id; you are invited to the meetings |
| `KEYCLOAK_ADMIN_PASSWORD` | `admin` | password of Keycloak's `admin` user (creates the people) |
| `ID_URL` | `http://localhost:8080` | Keycloak |
| `PUBLIC_URL` | `http://localhost:3000` | the API |

It takes a few minutes: the API limits requests per minute, and the script
waits and carries on when it is told to.

What it creates:

- **People** (password `Zeima-seed-1`, sign in with `seed-<name>@example.com`):
  `ada` (admin), `max` (manager), `grace`, `linus`, `margaret`, `alan`,
  `katherine` (members). Departments: Engineering (ada, max, grace, linus),
  Operations (margaret, alan), Sales (katherine).
- **Job descriptions** the admin defines (Developer, Operations lead, …), and each person has one.
- **Shared data** (by the admin): activities (the organization's existing ones
  are reused by name, only missing ones are added), 4 cost centers, 5 tags,
  6 projects (one visible to its members only), 3 absence types.
- **Entries:** about three weeks per person, roughly 385 in total.
- **Absences:** pending, approved and rejected requests; an admin decides.
- **Rooms** (by `ada`): Blue room, Green room and Board room, with seats.
- **Meetings** (by `max`, inviting you and others): a daily standup, weekly
  planning (Blue room), a Tuesday/Thursday design sync (Green room), a
  retrospective every second Friday (Board room), a customer demo, a quarterly
  review (Board room) and a cancelled workshop; plus attendee answers. No room
  is booked twice.

Your own entries and meetings in the organization are not created: the script
cannot act as you. Create those in the app. The app pulls the rest the next time
it syncs (within a minute, or restart it).

## Starting over

- Local: close the app and put the `.backup` copy back.
- Organization: delete the organization in the app (owners) and create a new
  one, or remove the `seed-*` users in Keycloak's admin console. The script
  does not delete anything.

## Troubleshooting

- `set ORG_ID and OWNER_ID`: both variables are required.
- `KEYCLOAK_ADMIN_CLIENT_SECRET is not set`: the script uses the server's own
  configuration; check `server/.env`.
- `could not sign in to Keycloak as admin`: set `KEYCLOAK_ADMIN_PASSWORD`.
- Entries without an activity in the app: an older version of the script added
  copies of activities the organization already had. Run the current script
  again; it removes the copies.
- `no such workspace` while syncing: the server lost the workspace the app
  remembers (for example after resetting the dev database). Remove the
  `sync_workspace` and `sync_joined` rows from `local_meta` in the app's
  database; the next sync creates the workspace again.
