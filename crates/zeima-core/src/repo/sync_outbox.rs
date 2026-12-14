//! The sync outbox: turns the change log into the field-level changes the
//! server merges (SPEC §6). The change log holds whole rows; the server needs
//! only the fields that changed, or an edit made on one device would carry the
//! stale values of every other field and overwrite another device's edit. So
//! each logged row is compared with `sync_state`, the last known server
//! version, and only the differences are sent.

use std::collections::BTreeMap;

use serde_json::Value;
use sqlx::Row;

use super::sync_groups::group_payload;
use super::sync_ids::{
    canonical_for_row, canonical_of_local, reference_out, remember, rule, Rule, REFERENCES,
};
use crate::sync::{merge, Actor, Change, Op, Outcome, Reason, RowState};
use crate::{Core, Result};

/// Tables the server accepts (`server/src/modules/sync/routes.ts`). Changes
/// to other tables stay in the log until the server learns them.
pub const SYNCED_TABLES: [&str; 21] = [
    "project",
    "tag",
    "time_entry",
    "pause",
    "activity",
    "cost_center",
    "cost_center_assignment",
    "jurisdiction_selection",
    "work_settings",
    "work_schedule",
    "absence_type",
    "absence",
    "custom_holiday",
    "balance_adjustment",
    "display_settings",
    "work_location",
    "org_policy",
    "office",
    "room",
    "meeting",
    "meeting_response",
];

/// The synced tables as an SQL list. sqlx wants literal SQL, so the list is a
/// macro; a test keeps it equal to `SYNCED_TABLES`.
macro_rules! synced_tables_sql {
    () => {
        "'project', 'tag', 'time_entry', 'pause', 'activity', 'cost_center', 'cost_center_assignment', \
         'jurisdiction_selection', 'work_settings', 'work_schedule', 'absence_type', 'absence', \
         'custom_holiday', 'balance_adjustment', 'display_settings', 'work_location', 'org_policy', 'office', 'room', 'meeting', 'meeting_response'"
    };
}

/// Fields that name this device's own workspace and user. Every device has
/// its own ids for them, so they are not synced; pulled rows get the local
/// values instead.
pub const LOCAL_FIELDS: [&str; 3] = ["id", "workspaceId", "userId"];

/// Upper bound for one push.
pub const BATCH: i64 = 500;

/// A batch of changes to push.
#[derive(Debug, Default)]
pub struct Outbox {
    pub changes: Vec<Change>,
    /// Log rows covered by the batch (including ones that needed no change).
    seqs: Vec<i64>,
    /// The log row each of `changes` came from.
    sources: Vec<i64>,
    /// Rows that now stand for another canonical id (a schedule moved to another start date), noted once the server
    /// has answered, so that a push that fails sends the delete of the old one again.
    renames: Vec<Rename>,
}

impl Outbox {
    pub fn is_empty(&self) -> bool {
        self.seqs.is_empty()
    }
}

#[derive(Debug)]
struct Rename {
    table: String,
    local_id: String,
    canonical: String,
    source: i64,
}

fn parse_state(text: &str) -> Result<RowState> {
    Ok(serde_json::from_str(text)?)
}

async fn load_state(
    conn: &mut sqlx::SqliteConnection,
    table: &str,
    row_id: &str,
) -> Result<Option<RowState>> {
    let text: Option<String> =
        sqlx::query_scalar("SELECT state FROM sync_state WHERE table_name = ? AND row_id = ?")
            .bind(table)
            .bind(row_id)
            .fetch_optional(&mut *conn)
            .await?;
    text.as_deref().map(parse_state).transpose()
}

/// An entry that never had add-on fields, or an absence that never had times, does not say so: it is not a change the
/// server needs (and an approver must send nothing but the decision).
pub(crate) fn is_unset_field(
    name: &str,
    value: &Value,
    known: Option<&BTreeMap<String, crate::sync::Versioned>>,
) -> bool {
    let unset = match name {
        "addonFields" => value.is_null(),
        "clock" => value.as_object().is_some_and(|o| o.values().all(Value::is_null)),
        _ => false,
    };
    unset && known.is_none_or(|k| !k.contains_key(name))
}

/// The held changes of one local row, oldest first, as `(op, hlc, payload as it would be sent)`.
async fn held_changes(
    conn: &mut sqlx::SqliteConnection,
    table: &str,
    local_id: &str,
) -> Result<Vec<(String, String, Value)>> {
    let rows: Vec<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT op, hlc, payload FROM change_log \
         WHERE pushed_at IS NULL AND held_for IS NOT NULL AND table_name = ? AND row_id = ? ORDER BY seq",
    )
    .bind(table)
    .bind(local_id)
    .fetch_all(&mut *conn)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for (op, hlc, text) in rows {
        let mut payload: Value = match text {
            Some(text) if op != "delete" => serde_json::from_str(&text)?,
            _ => Value::Null,
        };
        wire_payload(conn, table, &mut payload).await?;
        out.push((op, hlc, payload));
    }
    Ok(out)
}

/// A logged payload as the server knows it: references by canonical id, grouped fields together.
async fn wire_payload(conn: &mut sqlx::SqliteConnection, table: &str, payload: &mut Value) -> Result<()> {
    for (owner, field, target) in REFERENCES {
        if *owner != table {
            continue;
        }
        if let Some(Value::String(local)) = payload.get(*field).cloned() {
            let canonical = reference_out(conn, target, &local).await?;
            payload[*field] = Value::String(canonical);
        }
    }
    // Fields that must change together travel as one (sync_groups.rs).
    group_payload(table, payload);
    Ok(())
}

/// The fields of `payload` that differ from what the server has.
/// Whether a field names this device's own workspace or user (see
/// `LOCAL_FIELDS`). In a shared workspace the user is the account and is sent.
pub fn is_local_field(name: &str, shared: bool) -> bool {
    LOCAL_FIELDS.contains(&name) && !(shared && name == "userId")
}

fn changed_fields(payload: &Value, state: Option<&RowState>, shared: bool) -> BTreeMap<String, Value> {
    let Some(object) = payload.as_object() else {
        return BTreeMap::new();
    };
    object
        .iter()
        .filter(|(name, _)| !is_local_field(name, shared))
        .filter(|(name, value)| !is_unset_field(name, value, state.map(|s| &s.fields)))
        .filter(|(name, value)| {
            state
                .and_then(|s| s.fields.get(*name))
                .is_none_or(|known| known.v != **value)
        })
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

/// How long a change the server asked to send later waits.
const RETRY_LATER_MS: i64 = 10 * 60_000;

/// Which log rows (`c`) may be sent now (one parameter: the time): not held for another account, not waiting (nor an
/// earlier change of the row), and not a change to a row that only exists because of such a held one (the server has never had it; sending the later change alone would make half a row).
macro_rules! sendable_sql {
    () => {
        "c.pushed_at IS NULL AND c.held_for IS NULL AND NOT EXISTS (SELECT 1 FROM change_log d \
         WHERE d.pushed_at IS NULL AND d.retry_at > ? AND d.table_name = c.table_name AND d.row_id = c.row_id) \
         AND NOT (EXISTS (SELECT 1 FROM change_log h \
         WHERE h.pushed_at IS NULL AND h.held_for IS NOT NULL AND h.table_name = c.table_name AND h.row_id = c.row_id) \
         AND NOT EXISTS (SELECT 1 FROM sync_state s WHERE s.table_name = c.table_name AND s.row_id = coalesce( \
         (SELECT a.canonical_id FROM sync_alias a WHERE a.table_name = c.table_name AND a.local_id = c.row_id), c.row_id)))"
    };
}

/// Changes of one workspace that have not been sent and are the current account's (held ones are never discarded).
pub(crate) async fn unsent_changes(conn: &mut sqlx::SqliteConnection, workspace_id: &str) -> Result<i64> {
    Ok(sqlx::query_scalar(concat!(
        "SELECT count(*) FROM change_log WHERE pushed_at IS NULL AND held_for IS NULL AND workspace_id IS ? \
         AND table_name IN (",
        synced_tables_sql!(),
        ")"
    ))
    .bind(workspace_id)
    .fetch_one(conn)
    .await?)
}

impl Core {
    /// The next batch of unpushed changes, oldest first. Call
    /// [`Core::sync_mark_pushed`] with the server's answers.
    pub async fn sync_outbox(&self, limit: i64) -> Result<Outbox> {
        let rows = sqlx::query(concat!(
            "SELECT seq, table_name, row_id, op, hlc, payload, EXISTS (SELECT 1 FROM sync_pruned p \
             WHERE p.table_name = c.table_name AND p.row_id = c.row_id) AS pruned \
             FROM change_log c WHERE ",
            sendable_sql!(),
            " AND workspace_id IS ? AND table_name IN (",
            synced_tables_sql!(),
            ") ORDER BY seq LIMIT ?"
        ))
        .bind(self.now_ms())
        .bind(&self.ctx().workspace_id)
        .bind(limit)
        .fetch_all(self.pool())
        .await?;

        let mut conn = self.pool().acquire().await?;
        // Several log rows can touch one row; later ones diff against the earlier.
        let mut working: BTreeMap<(String, String), Option<RowState>> = BTreeMap::new();
        let mut outbox = Outbox::default();
        for row in rows {
            let seq: i64 = row.get("seq");
            let table: String = row.get("table_name");
            let row_id: String = row.get("row_id");
            let op: String = row.get("op");
            let hlc: String = row.get("hlc");
            let payload: Option<String> = row.get("payload");
            // A row the account may no longer see: nothing done to it here goes out.
            if row.get::<bool, _>("pruned") {
                outbox.seqs.push(seq);
                continue;
            }
            let local_id = row_id.clone();

            // The server knows rows that every device creates for itself by a
            // canonical id (sync_ids.rs); other rows by their own.
            let mut payload: Value = match (op.as_str(), payload.as_deref()) {
                ("delete", _) | (_, None) => Value::Null,
                (_, Some(text)) => serde_json::from_str(text)?,
            };
            let org = self.ctx().shared.then(|| self.ctx().workspace_id.clone());
            // The canonical id the row stood for until now, if this change moves it to another.
            let mut left = None;
            let row_id = if rule(&table) == Rule::Plain {
                row_id
            } else {
                let moved = outbox
                    .renames
                    .iter()
                    .rev()
                    .find(|r| r.table == table && r.local_id == local_id)
                    .map(|r| r.canonical.clone());
                let before = match moved {
                    Some(moved) => Some(moved),
                    None => canonical_of_local(&mut conn, &table, &local_id).await?,
                };
                if op == "delete" {
                    match before {
                        Some(before) => before,
                        None => canonical_for_row(&mut conn, org.as_deref(), &table, &local_id, None).await?,
                    }
                } else {
                    let canonical =
                        canonical_for_row(&mut conn, org.as_deref(), &table, &local_id, payload.as_object())
                            .await?;
                    // A row without an alias that the server knows by its own id stands for that.
                    let before = match before {
                        Some(before) => Some(before),
                        None => load_state(&mut conn, &table, &local_id)
                            .await?
                            .map(|_| local_id.clone()),
                    };
                    left = before.filter(|b| *b != canonical);
                    if left.is_none() {
                        remember(&mut conn, &table, &local_id, &canonical).await?;
                    }
                    canonical
                }
            };
            // The old row goes first, or both would count (two schedules where one was moved).
            let old = match &left {
                Some(old) => {
                    let known = match working.get(&(table.clone(), old.clone())) {
                        Some(known) => known.clone(),
                        None => load_state(&mut conn, &table, old).await?,
                    };
                    known.filter(RowState::is_live).map(|known| (old.clone(), known))
                }
                None => None,
            };
            // Both go in the same batch.
            if old.is_some() && !outbox.seqs.is_empty() && outbox.changes.len() as i64 + 2 > limit {
                break;
            }
            outbox.seqs.push(seq);
            if left.is_some() {
                outbox.renames.push(Rename {
                    table: table.clone(),
                    local_id: local_id.clone(),
                    canonical: row_id.clone(),
                    source: seq,
                });
            }
            if let Some((old, known)) = old {
                let change = Change {
                    table: table.clone(),
                    row_id: old.clone(),
                    op: Op::Delete,
                    hlc: hlc.clone(),
                    fields: BTreeMap::new(),
                };
                let (next, _) = merge(Some(&known), &change, Actor { manager: true });
                working.insert((table.clone(), old), Some(next));
                outbox.changes.push(change);
                outbox.sources.push(seq);
            }
            wire_payload(&mut conn, &table, &mut payload).await?;

            let key = (table.clone(), row_id.clone());
            if !working.contains_key(&key) {
                let mut known = load_state(&mut conn, &table, &row_id).await?;
                // A held change of another account shows in this device's row, and so in the whole-row payload of a
                // later change: taken as known here, it is not sent as part of that one.
                for (op, hlc, payload) in held_changes(&mut conn, &table, &local_id).await? {
                    let change = Change {
                        table: table.clone(),
                        row_id: row_id.clone(),
                        op: if op == "delete" { Op::Delete } else { Op::Upsert },
                        fields: changed_fields(&payload, known.as_ref(), self.ctx().shared),
                        hlc,
                    };
                    known = Some(merge(known.as_ref(), &change, Actor { manager: true }).0);
                }
                working.insert(key.clone(), known);
            }
            let known = working.get_mut(&key).expect("just inserted");

            let change = if op == "delete" {
                Change {
                    table,
                    row_id,
                    op: Op::Delete,
                    hlc,
                    fields: BTreeMap::new(),
                }
            } else {
                // A row every device names itself that is deleted there comes back whole: sending only what differs
                // could send nothing, and it would stay deleted.
                let base = known
                    .as_ref()
                    .filter(|s| rule(&table) == Rule::Plain || s.is_live());
                let fields = changed_fields(&payload, base, self.ctx().shared);
                if fields.is_empty() {
                    continue;
                }
                Change {
                    table,
                    row_id,
                    op: Op::Upsert,
                    hlc,
                    fields,
                }
            };
            // What the server will hold once it takes the change.
            let (next, _) = merge(known.as_ref(), &change, Actor { manager: true });
            *known = Some(next);
            outbox.changes.push(change);
            outbox.sources.push(seq);
        }
        Ok(outbox)
    }

    /// Changes waiting to be sent. Unlike `pending_changes` this leaves out
    /// the tables that never sync (the user and workspace records), which
    /// would otherwise stay in the count forever.
    pub async fn sync_pending(&self) -> Result<i64> {
        Ok(sqlx::query_scalar(concat!(
            "SELECT count(*) FROM change_log c WHERE ",
            sendable_sql!(),
            " AND table_name IN (",
            synced_tables_sql!(),
            ")"
        ))
        .bind(self.now_ms())
        .fetch_one(self.pool())
        .await?)
    }

    /// Records the server's answer: marks the batch pushed and remembers the
    /// new server state of each row. `results` has one entry per change in
    /// the batch; a rejected change is not remembered (the server did not
    /// take it) but is not retried either: it would be refused again. The exception is `rate_limited`: that change
    /// stays in the outbox and is offered again later.
    pub async fn sync_mark_pushed(&self, outbox: &Outbox, results: &[Outcome]) -> Result<()> {
        if results.len() != outbox.changes.len() {
            return Err(crate::Error::validation(
                "results",
                "the server must answer every change",
            ));
        }
        let mut tx = self.write_tx().await?;
        let mut waiting = Vec::new();
        for ((change, outcome), source) in outbox.changes.iter().zip(results).zip(&outbox.sources) {
            if let Outcome::Rejected {
                reason: Reason::RateLimited,
            } = outcome
            {
                sqlx::query("UPDATE change_log SET retry_at = ? WHERE seq = ?")
                    .bind(self.now_ms() + RETRY_LATER_MS)
                    .bind(source)
                    .execute(&mut *tx)
                    .await?;
                waiting.push(*source);
                continue;
            }
            if let Outcome::Rejected { reason } = outcome {
                // The person should hear that the server did not take it.
                sqlx::query(
                    "INSERT INTO sync_conflict (table_name, row_id, message, at) VALUES (?, ?, ?, ?) \
                     ON CONFLICT (table_name, row_id) DO UPDATE SET message = excluded.message, at = excluded.at",
                )
                .bind(&change.table)
                .bind(&change.row_id)
                .bind(reason.advice())
                .bind(self.now_ms())
                .execute(&mut *tx)
                .await?;
                continue;
            }
            let known = load_state(&mut tx, &change.table, &change.row_id).await?;
            let (next, _) = merge(known.as_ref(), change, Actor { manager: true });
            sqlx::query(
                "INSERT INTO sync_state (table_name, row_id, state) VALUES (?, ?, ?) \
                 ON CONFLICT (table_name, row_id) DO UPDATE SET state = excluded.state",
            )
            .bind(&change.table)
            .bind(&change.row_id)
            .bind(serde_json::to_string(&next)?)
            .execute(&mut *tx)
            .await?;
        }
        for rename in outbox.renames.iter().filter(|r| !waiting.contains(&r.source)) {
            remember(&mut tx, &rename.table, &rename.local_id, &rename.canonical).await?;
        }
        let now = self.now_ms();
        for seq in outbox.seqs.iter().filter(|s| !waiting.contains(s)) {
            sqlx::query("UPDATE change_log SET pushed_at = ? WHERE seq = ?")
                .bind(now)
                .bind(seq)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sql_list_matches_the_synced_tables() {
        let listed: Vec<&str> = synced_tables_sql!()
            .split(',')
            .map(|t| t.trim().trim_matches('\''))
            .collect();
        assert_eq!(listed, SYNCED_TABLES);
    }
}
