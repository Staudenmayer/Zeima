//! Moves an organization's rows that every device names itself to their ids with workspace and person
//! (`sync_ids.rs`), once, after migration `0029`. What is remembered of the server's rows and the aliases move with
//! them, so changes not sent yet go out under the new ids, nothing is duplicated and references still hold.
//!
//! Older versions wrote other people's rows over the account's own. Such copies are removed (the pull brings the right
//! ones), and no change of a row the server knows as someone else's is sent.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value};
use sqlx::{AssertSqlSafe, Connection, Row, SqliteConnection, SqlitePool};

use super::sync_ids::{canonical_for, org_canonical_for, remember};
use crate::sync::RowState;
use crate::Result;

const FLAG: &str = "sync_rekey";
const BUILTIN_KEYS: [&str; 5] = ["vacation", "sick", "comp_time", "training", "other"];

/// (table, column of the person, column that tells rows of a person apart, its field). Absence types come first:
/// absences point at them.
const TABLES: [(&str, &str, &str, &str); 5] = [
    ("absence_type", "NULL", "t.key", "key"),
    ("work_settings", "t.user_id", "NULL", ""),
    ("work_schedule", "t.user_id", "t.valid_from", "validFrom"),
    ("jurisdiction_selection", "t.user_id", "NULL", ""),
    ("display_settings", "t.user_id", "NULL", ""),
];

/// What is remembered of a server row. What cannot be read is forgotten (the pull brings it again): the app must open.
async fn load_state(conn: &mut SqliteConnection, table: &str, row_id: &str) -> Result<Option<RowState>> {
    let text: Option<String> =
        sqlx::query_scalar("SELECT state FROM sync_state WHERE table_name = ? AND row_id = ?")
            .bind(table)
            .bind(row_id)
            .fetch_optional(&mut *conn)
            .await?;
    let Some(text) = text else { return Ok(None) };
    let state = serde_json::from_str(&text).ok();
    if state.is_none() {
        sqlx::query("DELETE FROM sync_state WHERE table_name = ? AND row_id = ?")
            .bind(table)
            .bind(row_id)
            .execute(&mut *conn)
            .await?;
    }
    Ok(state)
}

fn text_of<'a>(state: &'a RowState, field: &str) -> Option<&'a str> {
    state.fields.get(field).and_then(|f| f.v.as_str())
}

/// Changes the payload of this account's and held unsent changes of `table`.
async fn rewrite_payloads(
    conn: &mut SqliteConnection,
    table: &str,
    workspace: &str,
    field: &str,
    from: &str,
    to: &str,
) -> Result<()> {
    let rows: Vec<(i64, String)> = sqlx::query_as(
        "SELECT seq, payload FROM change_log \
         WHERE pushed_at IS NULL AND payload IS NOT NULL AND table_name = ? AND workspace_id = ?",
    )
    .bind(table)
    .bind(workspace)
    .fetch_all(&mut *conn)
    .await?;
    for (seq, text) in rows {
        let Ok(mut payload) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        if payload.get(field).and_then(Value::as_str) != Some(from) {
            continue;
        }
        payload[field] = Value::String(to.to_string());
        sqlx::query("UPDATE change_log SET payload = ? WHERE seq = ?")
            .bind(payload.to_string())
            .bind(seq)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

pub(crate) async fn rekey_org_rows(pool: &SqlitePool) -> Result<()> {
    // As when applying pulled rows, foreign keys are off: an absence may name a type that only the next pull brings.
    let mut conn = pool.acquire().await?;
    sqlx::query("PRAGMA foreign_keys = OFF")
        .execute(&mut *conn)
        .await?;
    let result = rekey(&mut conn).await;
    let _ = sqlx::query("PRAGMA foreign_keys = ON").execute(&mut *conn).await;
    result
}

async fn rekey(conn: &mut SqliteConnection) -> Result<()> {
    let mut tx = conn.begin_with(crate::db::BEGIN_WRITE).await?;
    let pending: Option<String> = sqlx::query_scalar("SELECT value FROM local_meta WHERE key = ?")
        .bind(FLAG)
        .fetch_optional(&mut *tx)
        .await?;
    if pending.is_none() {
        return Ok(());
    }
    let account: Option<String> =
        sqlx::query_scalar("SELECT lower(value) FROM local_meta WHERE key = 'account_user_id'")
            .fetch_optional(&mut *tx)
            .await?;
    // Applied at the end: one old id can stand behind rows of several workspaces.
    let mut forgotten: Vec<(&str, String)> = Vec::new();
    let mut known: Vec<(&str, String, RowState)> = Vec::new();
    // (workspace, old canonical id of an absence type) → (its local id, its new canonical id)
    let mut types: BTreeMap<(String, String), (String, String)> = BTreeMap::new();

    for (table, user_column, key_column, key_field) in TABLES {
        let keyed = if table == "absence_type" {
            " AND t.key IS NOT NULL"
        } else {
            ""
        };
        // Deleted rows first: of two rows with one id, the live one keeps the alias. Names are fixed above.
        let rows =
            sqlx::query(AssertSqlSafe(format!(
            "SELECT t.id, t.workspace_id, {user_column} AS person, {key_column} AS part, t.hlc AS stamp, \
             {settings} AS settings, a.canonical_id AS alias \
             FROM {table} t JOIN workspace w ON w.id = t.workspace_id AND w.kind = 'org' \
             LEFT JOIN sync_alias a ON a.table_name = '{table}' AND a.local_id = t.id \
             WHERE 1{keyed} ORDER BY t.deleted_at IS NULL, t.created_at, t.id",
            settings = if table == "work_settings" { "t.settings_json" } else { "NULL" },
        )))
            .fetch_all(&mut *tx)
            .await?;
        // How many rows here each old id may stand for (counted before the loop changes aliases): its alias, its own
        // id, and the id the version before derived for it. What is remembered under an id of several is nobody's.
        let mut claims: BTreeMap<String, usize> = BTreeMap::new();
        for row in &rows {
            let id: String = row.get("id");
            let mut fields = Map::new();
            if let Some(part) = row.get::<Option<String>, _>("part") {
                fields.insert(key_field.to_string(), Value::String(part));
            }
            let mut ids = BTreeSet::from([canonical_for(table, &id, Some(&fields)), id]);
            ids.extend(row.get::<Option<String>, _>("alias"));
            for old in ids {
                *claims.entry(old).or_default() += 1;
            }
        }
        for row in rows {
            let id: String = row.get("id");
            let workspace: String = row.get("workspace_id");
            let person: Option<String> = row.get("person");
            let part: Option<String> = row.get("part");
            let stamp: String = row.get("stamp");
            let settings: Option<String> = row.get("settings");
            let alias: Option<String> = row.get("alias");
            let old = alias.clone().unwrap_or_else(|| id.clone());
            // Without an alias, what is remembered under the row's id may be another row's.
            let claimed: bool = alias.is_none()
                && sqlx::query_scalar(
                    "SELECT EXISTS (SELECT 1 FROM sync_alias WHERE table_name = ? AND canonical_id = ?)",
                )
                .bind(table)
                .bind(&id)
                .fetch_one(&mut *tx)
                .await?;
            let state = if claimed {
                None
            } else {
                load_state(&mut tx, table, &old).await?
            };
            let owner = person.as_deref().map(str::to_ascii_lowercase);
            let theirs = state
                .as_ref()
                .and_then(|s| text_of(s, "userId"))
                .map(str::to_ascii_lowercase);
            // The account's own row, which the server knows as someone else's.
            let mismatched = owner.is_some() && owner == account && theirs.is_some() && theirs != owner;
            // It holds their values: a pull wrote them over it.
            let json_user = settings
                .as_deref()
                .and_then(|t| serde_json::from_str::<Value>(t).ok())
                .and_then(|v| {
                    v.get("userId")
                        .and_then(Value::as_str)
                        .map(str::to_ascii_lowercase)
                });
            // (Told by the stamp, which only that pull can have given it, so also where the account is not known.)
            let pulled_over = owner.is_some()
                && theirs.is_some()
                && theirs != owner
                && state
                    .as_ref()
                    .is_some_and(|s| s.fields.values().any(|f| f.h == stamp));
            let foreign = (json_user.is_some() && json_user != owner) || pulled_over;

            if foreign || mismatched {
                let dropped = sqlx::query(
                    "DELETE FROM change_log WHERE pushed_at IS NULL AND table_name = ? AND row_id = ?",
                )
                .bind(table)
                .bind(&id)
                .execute(&mut *tx)
                .await?
                .rows_affected();
                if dropped > 0 {
                    sqlx::query(
                        "INSERT OR REPLACE INTO sync_conflict (table_name, row_id, message, at) VALUES (?, ?, ?, 0)",
                    )
                    .bind(table)
                    .bind(&id)
                    .bind("A change that was not sent yet could have carried another person's values, so it was not sent. Check these settings and save them again.")
                    .execute(&mut *tx)
                    .await?;
                }
            }
            for sql in [
                "DELETE FROM sync_alias WHERE table_name = ? AND local_id = ?",
                "DELETE FROM sync_pruned WHERE table_name = ? AND row_id = ?",
            ] {
                sqlx::query(sql).bind(table).bind(&id).execute(&mut *tx).await?;
            }
            if foreign {
                if state.is_some() {
                    forgotten.push((table, old));
                }
                sqlx::query(AssertSqlSafe(format!("DELETE FROM {table} WHERE id = ?")))
                    .bind(&id)
                    .execute(&mut *tx)
                    .await?;
                continue;
            }

            // A derived id kept as a local one would stand in the way of the personal row of that id.
            let local = if id.as_bytes().get(14) == Some(&b'5') {
                let new = crate::ids::new_id();
                sqlx::query(AssertSqlSafe(format!("UPDATE {table} SET id = ? WHERE id = ?")))
                    .bind(&new)
                    .bind(&id)
                    .execute(&mut *tx)
                    .await?;
                rewrite_payloads(&mut tx, table, &workspace, "id", &id, &new).await?;
                for sql in [
                    "UPDATE change_log SET row_id = ?1 WHERE table_name = ?2 AND row_id = ?3",
                    "UPDATE sync_conflict SET row_id = ?1 WHERE table_name = ?2 AND row_id = ?3",
                ] {
                    sqlx::query(sql)
                        .bind(&new)
                        .bind(table)
                        .bind(&id)
                        .execute(&mut *tx)
                        .await?;
                }
                if table == "absence_type" {
                    sqlx::query("UPDATE absence SET type_id = ? WHERE workspace_id = ? AND type_id = ?")
                        .bind(&new)
                        .bind(&workspace)
                        .bind(&id)
                        .execute(&mut *tx)
                        .await?;
                    rewrite_payloads(&mut tx, "absence", &workspace, "typeId", &id, &new).await?;
                }
                new
            } else {
                id.clone()
            };

            // What the server had under the old id is this row's only if it names the same person. (What names nobody
            // may be the personal workspace's: it is forgotten, and the pull brings it again.)
            let server = state
                .clone()
                .filter(|_| theirs.is_some() && theirs == owner && claims.get(&old) == Some(&1));
            // The start date the server knows, so that a date changed here and not sent yet removes the old one.
            let mut fields = Map::new();
            if !key_field.is_empty() {
                let value = server
                    .as_ref()
                    .and_then(|s| text_of(s, key_field))
                    .map(str::to_string)
                    .or(part);
                if let Some(value) = value {
                    fields.insert(key_field.to_string(), Value::String(value));
                }
            }
            let canonical = org_canonical_for(table, &workspace, owner.as_deref(), &local, Some(&fields));
            if state.is_some() {
                forgotten.push((table, old.clone()));
            }
            if let Some(state) = server {
                known.push((table, canonical.clone(), state));
            }
            remember(&mut tx, table, &local, &canonical).await?;
            if table == "absence_type" {
                types.insert((workspace, old), (local, canonical));
            }
        }
    }

    // Absences whose type is still named by an old shared id: that of a type moved above, or of a built-in one that
    // never reached this workspace (or sits in another one here).
    let workspaces: Vec<String> = sqlx::query_scalar("SELECT id FROM workspace WHERE kind = 'org'")
        .fetch_all(&mut *tx)
        .await?;
    for workspace in &workspaces {
        for key in BUILTIN_KEYS {
            let mut fields = Map::new();
            fields.insert("key".into(), Value::String(key.into()));
            let old = canonical_for("absence_type", "", Some(&fields));
            if !types.contains_key(&(workspace.clone(), old.clone())) {
                let canonical = org_canonical_for("absence_type", workspace, None, "", Some(&fields));
                let local: Option<String> = sqlx::query_scalar(
                    "SELECT id FROM absence_type WHERE workspace_id = ? AND key = ? ORDER BY deleted_at IS NOT NULL",
                )
                .bind(workspace)
                .bind(key)
                .fetch_optional(&mut *tx)
                .await?;
                // Without a row here yet, the one that is pulled takes the canonical id.
                types.insert(
                    (workspace.clone(), old),
                    (local.unwrap_or_else(|| canonical.clone()), canonical),
                );
            }
        }
    }
    for ((workspace, old), (local, canonical)) in &types {
        sqlx::query(
            "UPDATE absence SET type_id = ?1 WHERE workspace_id = ?2 AND type_id = ?3 \
             AND NOT EXISTS (SELECT 1 FROM absence_type t WHERE t.id = ?3 AND t.workspace_id = ?2)",
        )
        .bind(local)
        .bind(workspace)
        .bind(old)
        .execute(&mut *tx)
        .await?;
        rewrite_payloads(&mut tx, "absence", workspace, "typeId", old, local).await?;
        let states: Vec<(String, String)> = sqlx::query_as(
            "SELECT s.row_id, s.state FROM sync_state s JOIN absence a ON a.id = s.row_id \
             WHERE s.table_name = 'absence' AND a.workspace_id = ?",
        )
        .bind(workspace)
        .fetch_all(&mut *tx)
        .await?;
        for (row_id, text) in states {
            let Ok(mut state) = serde_json::from_str::<RowState>(&text) else {
                sqlx::query("DELETE FROM sync_state WHERE table_name = 'absence' AND row_id = ?")
                    .bind(&row_id)
                    .execute(&mut *tx)
                    .await?;
                continue;
            };
            let Some(field) = state.fields.get_mut("typeId") else {
                continue;
            };
            if field.v.as_str() != Some(old) {
                continue;
            }
            field.v = Value::String(canonical.clone());
            sqlx::query("UPDATE sync_state SET state = ? WHERE table_name = 'absence' AND row_id = ?")
                .bind(serde_json::to_string(&state)?)
                .bind(&row_id)
                .execute(&mut *tx)
                .await?;
        }
    }

    for (table, row_id) in forgotten {
        sqlx::query("DELETE FROM sync_state WHERE table_name = ? AND row_id = ?")
            .bind(table)
            .bind(row_id)
            .execute(&mut *tx)
            .await?;
    }
    for (table, row_id, state) in known {
        sqlx::query("INSERT OR REPLACE INTO sync_state (table_name, row_id, state) VALUES (?, ?, ?)")
            .bind(table)
            .bind(row_id)
            .bind(serde_json::to_string(&state)?)
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query("DELETE FROM local_meta WHERE key = ?")
        .bind(FLAG)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}
