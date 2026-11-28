//! Following the server's change feed (SPEC §6.3).
//!
//! A pull returns the rows changed after a cursor that the account may see.
//! What it may see changes too (joining an organization, another role or
//! department, a project's members, an organization's rules, an invitation to
//! a meeting): rows older than the cursor appear or disappear without
//! changing. The server names each such state with an *epoch*. When the one
//! this device sends is out of date, it answers `resync`, and the device pulls
//! everything again from the start: a *pass*.
//!
//! During a pass the device sends no epoch, so every request brings rows and
//! the pass ends however often the epoch changes. It compares the epochs of the
//! answers instead. When all of them were the pass's own, rows of organization
//! workspaces that did not come are no longer visible to the account and are
//! removed here; otherwise nothing is removed and another pass follows. An
//! answer without an epoch (an older server) abandons the pass.
//!
//! Never removed: the account's own rows, rows with changes not yet sent, rows
//! the server never had, and anything in the personal workspace. A row that a
//! kept row refers to is only marked deleted. Nothing of this is written to the
//! change log, and nothing done to a removed row later is sent.
//!
//! Changes not yet sent belong to the account that made them. When another one
//! takes over the device they are held back until theirs returns.

use std::future::Future;

use serde::Deserialize;
use sqlx::{Row, SqliteConnection};

use super::sync_ids::canonical_of_local;
use super::sync_outbox::{unsent_changes, SYNCED_TABLES};
use crate::{Core, RemoteRow, Result};

/// `local_meta`: the position in the change feed.
const CURSOR_KEY: &str = "sync_cursor";
/// `local_meta`: the epoch of the last answer; empty or missing: none.
const EPOCH_KEY: &str = "sync_epoch";
/// `local_meta`: the epoch of the full pass under way; empty or missing: none.
const RESYNC_KEY: &str = "sync_resync";
/// `local_meta`: the latest other epoch an answer of the pass under way had; empty or missing: none.
const OVERTAKEN_KEY: &str = "sync_overtaken";
/// `local_meta`: when a device that has a position but never had an epoch asks for its first full pass.
const UPGRADE_KEY: &str = "sync_upgrade_at";
/// Such first passes are spread over this long, so the devices of a server that was just upgraded do not all pull
/// everything in the same minute.
const UPGRADE_SPREAD_MS: i64 = 10 * 60_000;
/// `local_meta`: the account ([`SyncAccount`]) the feed position and the unheld unsent changes belong to.
const ACCOUNT_KEY: &str = "sync_account";
/// `local_meta`: `<server>|<server workspace id>` of the personal workspace, as looked up for this account.
pub const SYNC_WORKSPACE_KEY: &str = "sync_workspace";

/// Pages per run, so one run cannot go on forever.
const MAX_PAGES: usize = 20;
/// A full pass runs on: the sooner it ends, the less likely the epoch changes under it. Below the server's limit of
/// pulls per minute; a longer pass goes on in the next run.
const MAX_RESYNC_PAGES: usize = 500;
/// Times a run starts a pass over before it leaves the rest to the next run.
const MAX_RESTARTS: usize = 3;

/// Who syncs: the account the sign-in token names, at the server it is used with.
#[derive(Debug, Clone, Copy)]
pub struct SyncAccount<'a> {
    /// The API's address.
    pub api: &'a str,
    /// The token's subject.
    pub user: &'a str,
    /// The token's issuer (empty if it names none).
    pub issuer: &'a str,
}

/// An address without what may change while it still means the same place: the scheme and a closing slash.
fn place(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    rest.trim_end_matches('/').to_ascii_lowercase()
}

impl<'a> SyncAccount<'a> {
    /// A noted account, `<api>|<user>` or `<api>|<user>|<issuer>`.
    fn parse(text: &'a str) -> Self {
        let mut parts = text.splitn(3, '|');
        Self {
            api: parts.next().unwrap_or_default(),
            user: parts.next().unwrap_or_default(),
            issuer: parts.next().unwrap_or_default(),
        }
    }

    fn text(&self) -> String {
        format!("{}|{}|{}", self.api, self.user, self.issuer)
    }

    /// Whether both are one person's account: the same subject, from the same issuer or at the same server. So an
    /// account stays itself when the API or the sign-in server moves (or goes from http to https); only if both
    /// move at once, or another server names the same subject, is it taken for somebody else.
    fn is(&self, other: &SyncAccount<'_>) -> bool {
        self.user == other.user
            && (place(self.api) == place(other.api)
                || (!self.issuer.is_empty() && place(self.issuer) == place(other.issuer)))
    }
}

/// One answer of `GET /v1/sync/pull`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct PullPage {
    pub rows: Vec<RemoteRow>,
    pub cursor: i64,
    pub more: bool,
    /// Missing from servers that do not know epochs.
    #[serde(default)]
    pub epoch: Option<String>,
    /// The epoch sent is out of date: start again at cursor 0 with `epoch`.
    #[serde(default)]
    pub resync: bool,
}

/// The workspaces of the account as the server lists them.
pub struct FeedWorkspaces {
    /// The server's id of the personal workspace this device syncs into.
    pub personal: String,
    /// The organizations' workspaces, each with a handle that acts in it as the account.
    pub shared: Vec<(String, Core)>,
    /// Listed, but not kept on this device (another personal workspace of the account).
    pub others: Vec<String>,
}

impl FeedWorkspaces {
    fn knows(&self, id: &str) -> bool {
        self.personal == id || self.shared.iter().any(|(w, _)| w == id) || self.others.iter().any(|w| w == id)
    }
}

/// The server, as a pull needs it.
pub trait Feed: Send {
    type Error: From<crate::Error> + Send;

    /// `epoch` `None`: send none.
    fn page(
        &mut self,
        cursor: i64,
        epoch: Option<&str>,
    ) -> impl Future<Output = std::result::Result<PullPage, Self::Error>> + Send;

    /// Lists the workspaces again and records them on this device.
    fn workspaces(&mut self)
        -> impl Future<Output = std::result::Result<FeedWorkspaces, Self::Error>> + Send;

    /// Rows of an organization's workspace that are news to the person (not history being loaded).
    fn news(&mut self, _workspace: &Core, _rows: &[RemoteRow]) {}
}

async fn put(conn: &mut SqliteConnection, key: &str, value: &str) -> Result<()> {
    sqlx::query(
        "INSERT INTO local_meta (key, value) VALUES (?, ?) \
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
    )
    .bind(key)
    .bind(value)
    .execute(conn)
    .await?;
    Ok(())
}

/// Forgets where this device stands in the feed: the next pull starts a full pass.
pub(crate) async fn reset_feed(conn: &mut SqliteConnection) -> Result<()> {
    put(conn, CURSOR_KEY, "0").await?;
    forget_epoch(conn).await
}

/// Keeps the cursor but lets the server start a full pass: for when this device's set of workspaces changed, which
/// the epoch it holds says nothing about. A pass under way is abandoned (it must not remove anything).
pub(crate) async fn forget_epoch(conn: &mut SqliteConnection) -> Result<()> {
    put(conn, EPOCH_KEY, "").await?;
    end_pass(conn).await
}

async fn end_pass(conn: &mut SqliteConnection) -> Result<()> {
    put(conn, RESYNC_KEY, "").await?;
    put(conn, OVERTAKEN_KEY, "").await?;
    sqlx::query("DELETE FROM sync_seen").execute(conn).await?;
    Ok(())
}

/// Starts a full pass for `epoch`: from the beginning, with nothing seen yet.
async fn begin_pass(conn: &mut SqliteConnection, epoch: &str) -> Result<()> {
    put(conn, CURSOR_KEY, "0").await?;
    end_pass(conn).await?;
    put(conn, EPOCH_KEY, epoch).await?;
    put(conn, RESYNC_KEY, epoch).await
}

impl Core {
    /// Position in the server's change feed.
    pub async fn sync_cursor(&self) -> Result<i64> {
        Ok(self
            .get_meta(CURSOR_KEY)
            .await?
            .and_then(|c| c.parse().ok())
            .unwrap_or(0))
    }

    pub async fn set_sync_cursor(&self, cursor: i64) -> Result<()> {
        self.set_meta(CURSOR_KEY, &cursor.to_string()).await
    }

    /// Forgets the position in the feed (another server or account).
    pub async fn sync_reset_feed(&self) -> Result<()> {
        let mut tx = self.pool().begin().await?;
        reset_feed(&mut tx).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Notes which account (at which server) this device syncs with now; call it before anything is pushed. Unsent
    /// changes that are somebody else's are held back: those of a workspace recorded for another account, and
    /// otherwise those made before the account changed. Changes held for this account are released. When the account
    /// or the server changed, the feed position and the remembered personal workspace are forgotten too (returns
    /// true). `previous_user` is the account last used, for devices that have not noted one here yet.
    pub async fn sync_use_account(
        &self,
        account: SyncAccount<'_>,
        previous_user: Option<&str>,
    ) -> Result<bool> {
        let noted = self.get_meta(ACCOUNT_KEY).await?;
        let previous = noted
            .clone()
            .or_else(|| previous_user.map(|user| SyncAccount { user, ..account }.text()));
        let changed = previous.as_deref().is_some_and(|p| {
            let p = SyncAccount::parse(p);
            !p.is(&account) || place(p.api) != place(account.api)
        });
        let record = format!("{}|{}", account.api, account.user);
        let mut tx = self.pool().begin().await?;
        let pending: Vec<Option<String>> = sqlx::query_scalar(
            "SELECT DISTINCT workspace_id FROM change_log WHERE pushed_at IS NULL AND held_for IS NULL",
        )
        .fetch_all(&mut *tx)
        .await?;
        for workspace in pending {
            let recorded: Option<String> = match &workspace {
                Some(id) => {
                    sqlx::query_scalar("SELECT value FROM local_meta WHERE key = ?")
                        .bind(format!("org_owner:{id}"))
                        .fetch_optional(&mut *tx)
                        .await?
                }
                None => None,
            };
            // A workspace's record names no issuer: the noted account says it, if it is the same one.
            let recorded = recorded.map(|r| match &noted {
                Some(n) if n.starts_with(&format!("{r}|")) => n.clone(),
                _ => r,
            });
            let owner = recorded.or_else(|| previous.clone());
            if let Some(owner) = owner.filter(|o| !SyncAccount::parse(o).is(&account)) {
                sqlx::query(
                    "UPDATE change_log SET held_for = ? \
                     WHERE workspace_id IS ? AND pushed_at IS NULL AND held_for IS NULL",
                )
                .bind(owner)
                .bind(&workspace)
                .execute(&mut *tx)
                .await?;
            }
        }
        // What is not held now is this account's: say so for every workspace.
        sqlx::query("UPDATE local_meta SET value = ? WHERE key LIKE 'org\\_owner:%' ESCAPE '\\'")
            .bind(&record)
            .execute(&mut *tx)
            .await?;
        let held: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT held_for FROM change_log WHERE pushed_at IS NULL AND held_for IS NOT NULL",
        )
        .fetch_all(&mut *tx)
        .await?;
        for owner in held.iter().filter(|o| SyncAccount::parse(o).is(&account)) {
            sqlx::query("UPDATE change_log SET held_for = NULL WHERE held_for = ? AND pushed_at IS NULL")
                .bind(owner)
                .execute(&mut *tx)
                .await?;
        }
        if changed {
            reset_feed(&mut tx).await?;
            put(&mut tx, SYNC_WORKSPACE_KEY, "").await?;
        }
        put(&mut tx, ACCOUNT_KEY, &account.text()).await?;
        tx.commit().await?;
        Ok(changed)
    }

    /// Deletes unsent changes of this account that belong to a workspace that is neither on this device nor in
    /// `listed`: held ones released after the account lost that organization. Returns how many.
    pub async fn sync_discard_orphans(&self, listed: &[&str]) -> Result<usize> {
        let mut tx = self.pool().begin().await?;
        let gone: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT workspace_id FROM change_log WHERE pushed_at IS NULL AND held_for IS NULL \
             AND workspace_id IS NOT NULL AND workspace_id NOT IN (SELECT id FROM workspace)",
        )
        .fetch_all(&mut *tx)
        .await?;
        let mut count = 0;
        for workspace in gone.iter().filter(|w| !listed.contains(&w.as_str())) {
            count += usize::try_from(unsent_changes(&mut tx, workspace).await?).unwrap_or(0);
            sqlx::query(
                "DELETE FROM change_log WHERE workspace_id = ? AND pushed_at IS NULL AND held_for IS NULL",
            )
            .bind(workspace)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(count)
    }

    /// Brings the server's changes in, page by page. Returns how many local rows changed or were removed. `self` is
    /// the personal workspace.
    pub async fn sync_pull<F: Feed>(
        &self,
        feed: &mut F,
        mut workspaces: FeedWorkspaces,
    ) -> std::result::Result<usize, F::Error> {
        let mut applied = 0;
        let (mut pages, mut restarts, mut relisted) = (0, 0, false);
        loop {
            let resyncing = self.get_meta(RESYNC_KEY).await?.is_some_and(|e| !e.is_empty());
            if pages >= if resyncing { MAX_RESYNC_PAGES } else { MAX_PAGES } {
                break;
            }
            pages += 1;
            let cursor = self.sync_cursor().await?;
            let epoch = if resyncing {
                None
            } else {
                self.sync_epoch_to_send(cursor).await?
            };
            let page = feed.page(cursor, epoch.as_deref()).await?;
            if page.resync {
                let Some(epoch) = page.epoch else { break };
                if restarts == MAX_RESTARTS {
                    break;
                }
                restarts += 1;
                // The list first: the pass must cover every workspace it is going to tidy up.
                workspaces = feed.workspaces().await?;
                self.sync_begin_resync(&epoch).await?;
                continue;
            }
            // A row of a workspace this device does not know yet must not be passed by: the cursor stays until the
            // workspace is here. Listing again is tried once; after that the next run goes on.
            if page.rows.iter().any(|r| !workspaces.knows(&r.workspace_id)) {
                if relisted {
                    break;
                }
                relisted = true;
                workspaces = feed.workspaces().await?;
                continue;
            }
            let of = |id: &str| -> Vec<RemoteRow> {
                page.rows
                    .iter()
                    .filter(|r| r.workspace_id == id)
                    .cloned()
                    .collect()
            };
            applied += self.sync_apply(&of(&workspaces.personal)).await?.applied;
            for (id, scope) in &workspaces.shared {
                let rows = of(id);
                if rows.is_empty() {
                    continue;
                }
                // A full pass repeats history: only what changed in a row this device knows is news. The first load
                // of a new device is history altogether.
                let news = if resyncing {
                    self.sync_changed_rows(&rows).await?
                } else if cursor > 0 {
                    rows.clone()
                } else {
                    Vec::new()
                };
                applied += scope.sync_apply(&rows).await?.applied;
                if !news.is_empty() {
                    feed.news(scope, &news);
                }
            }
            applied += self.sync_commit_page(&page, &workspaces.shared).await?;
            if !page.more {
                break;
            }
        }
        Ok(applied)
    }

    /// Rows this device knows in another state.
    async fn sync_changed_rows(&self, rows: &[RemoteRow]) -> Result<Vec<RemoteRow>> {
        let mut changed = Vec::new();
        for row in rows {
            let known: Option<String> =
                sqlx::query_scalar("SELECT state FROM sync_state WHERE table_name = ? AND row_id = ?")
                    .bind(&row.table)
                    .bind(&row.row_id)
                    .fetch_optional(self.pool())
                    .await?;
            if let Some(text) = known {
                let state: crate::sync::RowState = serde_json::from_str(&text)?;
                if state.fields != row.fields || state.deleted != row.deleted {
                    changed.push(row.clone());
                }
            }
        }
        Ok(changed)
    }

    /// The epoch to ask with outside a pass: the stored one, empty if there is none. A device that already has a
    /// position but never had an epoch (it was just updated) first goes on without one for a random while.
    async fn sync_epoch_to_send(&self, cursor: i64) -> Result<Option<String>> {
        if let Some(epoch) = self.get_meta(EPOCH_KEY).await? {
            return Ok(Some(epoch));
        }
        if cursor == 0 {
            return Ok(Some(String::new()));
        }
        let at = match self
            .get_meta(UPGRADE_KEY)
            .await?
            .and_then(|t| t.parse::<i64>().ok())
        {
            Some(at) => at,
            None => {
                // The random part of a new id: no two devices alike.
                let random = uuid::Uuid::now_v7().as_u128() as u64;
                let at = self.now_ms() + (random % UPGRADE_SPREAD_MS as u64) as i64;
                self.set_meta(UPGRADE_KEY, &at.to_string()).await?;
                at
            }
        };
        Ok((self.now_ms() >= at).then(String::new))
    }

    async fn sync_begin_resync(&self, epoch: &str) -> Result<()> {
        let mut tx = self.pool().begin().await?;
        begin_pass(&mut tx, epoch).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Moves the cursor past an applied page, all or nothing. During a pass the page's rows are noted as seen, and its
    /// last page removes what did not come, if every answer had the pass's epoch; otherwise the next pass is set up.
    /// Returns how many rows were removed.
    async fn sync_commit_page(&self, page: &PullPage, shared: &[(String, Core)]) -> Result<usize> {
        let mut tx = self.pool().begin().await?;
        let pass = meta(&mut tx, RESYNC_KEY).await?;
        let mut removed = 0;
        let mut cursor = Some(page.cursor);
        match (pass, page.epoch.as_deref()) {
            (Some(pass), Some(epoch)) => {
                if epoch != pass {
                    put(&mut tx, OVERTAKEN_KEY, epoch).await?;
                }
                for row in &page.rows {
                    if shared.iter().any(|(id, _)| *id == row.workspace_id) {
                        sqlx::query(
                            "INSERT OR IGNORE INTO sync_seen (workspace_id, table_name, row_id) VALUES (?, ?, ?)",
                        )
                        .bind(&row.workspace_id)
                        .bind(&row.table)
                        .bind(&row.row_id)
                        .execute(&mut *tx)
                        .await?;
                    }
                }
                if !page.more {
                    if let Some(latest) = meta(&mut tx, OVERTAKEN_KEY).await? {
                        // What this pass delivered may predate the latest change: once more, from the start.
                        begin_pass(&mut tx, &latest).await?;
                        cursor = None;
                    } else {
                        removed = prune_unseen(&mut tx, shared, self.now_ms()).await?;
                        end_pass(&mut tx).await?;
                    }
                }
            }
            // A server that does not know epochs: its rows cannot count towards the pass.
            (Some(_), None) => forget_epoch(&mut tx).await?,
            (None, _) => {}
        }
        if let Some(cursor) = cursor {
            put(&mut tx, CURSOR_KEY, &cursor.to_string()).await?;
        }
        tx.commit().await?;
        Ok(removed)
    }
}

/// A `local_meta` value; empty counts as none.
async fn meta(conn: &mut SqliteConnection, key: &str) -> Result<Option<String>> {
    let value: Option<String> = sqlx::query_scalar("SELECT value FROM local_meta WHERE key = ?")
        .bind(key)
        .fetch_optional(conn)
        .await?;
    Ok(value.filter(|v| !v.is_empty()))
}

/// Removes from the organizations' workspaces what a complete pass did not deliver (see the module's notes). Returns
/// the number of rows removed or marked deleted.
async fn prune_unseen(conn: &mut SqliteConnection, shared: &[(String, Core)], now: i64) -> Result<usize> {
    // (table, local id)
    let mut gone: Vec<(&str, String)> = Vec::new();
    for (workspace, scope) in shared {
        for table in SYNCED_TABLES {
            let columns: Vec<String> = sqlx::query_scalar("SELECT name FROM pragma_table_info(?)")
                .bind(table)
                .fetch_all(&mut *conn)
                .await?;
            let has = |c: &str| columns.iter().any(|n| n == c);
            if !has("id") || !has("workspace_id") {
                continue;
            }
            let others = if has("user_id") {
                " AND (user_id IS NULL OR user_id != ?2)"
            } else {
                ""
            };
            // Table names come from SYNCED_TABLES.
            let mut query = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
                "SELECT id FROM {table} AS t WHERE workspace_id = ?1{others} AND NOT EXISTS \
                 (SELECT 1 FROM change_log c WHERE c.pushed_at IS NULL AND c.table_name = '{table}' AND c.row_id = t.id)"
            )))
            .bind(workspace);
            if has("user_id") {
                query = query.bind(&scope.ctx().user_id);
            }
            let ids: Vec<String> = query.fetch_all(&mut *conn).await?;
            for id in ids {
                let canonical = canonical_of_local(conn, table, &id)
                    .await?
                    .unwrap_or_else(|| id.clone());
                // Known to the server, and not delivered by this pass.
                let stale: bool = sqlx::query_scalar(
                    "SELECT EXISTS (SELECT 1 FROM sync_state WHERE table_name = ?1 AND row_id = ?2) \
                     AND NOT EXISTS (SELECT 1 FROM sync_seen WHERE workspace_id = ?3 AND table_name = ?1 AND row_id = ?2)",
                )
                .bind(table)
                .bind(&canonical)
                .bind(workspace)
                .fetch_one(&mut *conn)
                .await?;
                if stale {
                    gone.push((table, id));
                }
            }
        }
    }
    if gone.is_empty() {
        return Ok(0);
    }
    let total = gone.len();

    // Which columns refer to which table. (A reference that cascades goes with the row.)
    let references: Vec<(String, String, String)> = sqlx::query(
        "SELECT m.name AS child, f.\"from\" AS col, f.\"table\" AS parent \
         FROM sqlite_master m, pragma_foreign_key_list(m.name) f \
         WHERE m.type = 'table' AND f.on_delete != 'CASCADE'",
    )
    .fetch_all(&mut *conn)
    .await?
    .iter()
    .map(|r| (r.get("child"), r.get("col"), r.get("parent")))
    .collect();
    // Delete what nothing refers to, until nothing more comes free (children before parents, whatever the order).
    loop {
        let mut kept = Vec::new();
        let before = gone.len();
        for (table, id) in gone {
            let mut referenced = false;
            for (child, column, _) in references.iter().filter(|(_, _, parent)| parent == table) {
                // Names come from the database's own schema.
                referenced = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
                    "SELECT EXISTS (SELECT 1 FROM \"{child}\" WHERE \"{column}\" = ?)"
                )))
                .bind(&id)
                .fetch_one(&mut *conn)
                .await?;
                if referenced {
                    break;
                }
            }
            if referenced {
                kept.push((table, id));
                continue;
            }
            forget_pruned(conn, table, &id).await?;
            sqlx::query(sqlx::AssertSqlSafe(format!("DELETE FROM {table} WHERE id = ?")))
                .bind(&id)
                .execute(&mut *conn)
                .await?;
        }
        gone = kept;
        if gone.len() == before {
            break;
        }
    }
    // Something that stays refers to these: keep them as deleted rows, hidden but whole. Should they become visible
    // again, the server's version brings them back.
    for (table, id) in gone {
        forget_pruned(conn, table, &id).await?;
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE {table} SET deleted_at = coalesce(deleted_at, ?) WHERE id = ?"
        )))
        .bind(now)
        .bind(&id)
        .execute(&mut *conn)
        .await?;
    }
    sqlx::query("DELETE FROM daily_summary")
        .execute(&mut *conn)
        .await?;
    Ok(total)
}

/// Notes a row as no longer visible and forgets what is remembered of the server's version of it, so that it is taken
/// as new if it comes again. Call while the row is still there.
async fn forget_pruned(conn: &mut SqliteConnection, table: &str, local_id: &str) -> Result<()> {
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT OR IGNORE INTO sync_pruned (workspace_id, table_name, row_id) \
         SELECT workspace_id, ?1, id FROM {table} WHERE id = ?2"
    )))
    .bind(table)
    .bind(local_id)
    .execute(&mut *conn)
    .await?;
    let canonical = canonical_of_local(conn, table, local_id)
        .await?
        .unwrap_or_else(|| local_id.to_string());
    for sql in [
        "DELETE FROM sync_state WHERE table_name = ? AND row_id = ?",
        "DELETE FROM sync_conflict WHERE table_name = ? AND row_id = ?",
    ] {
        sqlx::query(sql)
            .bind(table)
            .bind(&canonical)
            .execute(&mut *conn)
            .await?;
    }
    sqlx::query("DELETE FROM sync_alias WHERE table_name = ? AND local_id = ?")
        .bind(table)
        .bind(local_id)
        .execute(&mut *conn)
        .await?;
    Ok(())
}
