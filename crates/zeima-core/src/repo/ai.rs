//! AI integrations (clients of the local MCP server) and their audit log. The log is permanent and global: it is
//! never pruned and survives deleting an integration (rows carry the client's name and kind).
//! Device-local tables of the personal database: never written to the change
//! log, never synced. Policies are plain strings (`allow`/`ask`/`deny`) per resource here;
//! the app converts them to `zeima_mcp::PolicyMatrix` (zeima-core does not depend on zeima-mcp).

use serde::{Deserialize, Serialize};
use sqlx::sqlite::SqliteRow;
use sqlx::Row;

use crate::db::Core;
use crate::ids::new_id;
use crate::{Error, Result};

const DECISIONS: [&str; 3] = ["allow", "ask", "deny"];
const MINUTE_MS: i64 = 60_000;
/// Rows of one integration per minute before further automatic rows fold into one "more calls" row.
const AUDIT_MINUTE_CAP: i64 = 60;
const FOLDED_TOOL: &str = "_more";
const FOLDED_OUTCOME: &str = "folded";

/// An AI client's access. The token itself is never stored, only its hash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct AiIntegration {
    pub id: String,
    pub name: String,
    /// `claude_desktop`, `claude_code`, `codex`, `gemini_cli`, `vscode`, `cursor` or `custom`.
    pub client: String,
    /// One cell per resource (`Resource::as_str`); a missing resource counts as deny.
    pub policy: Vec<AiPolicyCell>,
    /// Which resource set `policy` was written for (2 = the nine resources of docs/mcp-design.md section 13).
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub policy_version: i64,
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub created_at: i64,
    #[cfg_attr(feature = "specta", specta(type = Option<specta_typescript::Number>))]
    pub last_used_at: Option<i64>,
    #[cfg_attr(feature = "specta", specta(type = Option<specta_typescript::Number>))]
    pub revoked_at: Option<i64>,
}

/// The decisions for one resource. `always_allow_write`: "always allow" was chosen in a prompt, so a write `ask`
/// counts as `allow` (only for resources that offer it; the app decides which).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct AiPolicyCell {
    pub resource: String,
    pub read: String,
    pub write: String,
    pub delete: String,
    pub always_allow_write: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct AiAuditInput {
    pub integration_id: String,
    /// The client's name and kind as they were when the call started (kept in the row; a rename does not rewrite it).
    pub integration_name: String,
    pub client_kind: String,
    pub tool: String,
    pub category: String,
    /// The resource and action the call needed (`action` equals `category`); rows from before 0039 are backfilled.
    pub resource: Option<String>,
    pub action: Option<String>,
    pub outcome: String,
    pub summary: String,
    pub ws_id: Option<String>,
    pub ws_name: Option<String>,
    pub affected_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct AiAuditRow {
    pub id: String,
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub ts: i64,
    pub integration_id: String,
    /// The client's name when the call was recorded (empty only for rows whose integration was already gone at the
    /// time of migration 0040).
    pub integration_name: String,
    pub client_kind: String,
    /// The integration still exists (filled by the query, not stored).
    pub integration_exists: bool,
    pub tool: String,
    pub category: String,
    pub resource: Option<String>,
    pub action: Option<String>,
    pub outcome: String,
    pub summary: String,
    pub ws_id: Option<String>,
    pub ws_name: Option<String>,
    pub affected_ids: Vec<String>,
    pub count: u32,
}

macro_rules! columns {
    () => {
        "id, name, client, policy_version, created_at, last_used_at, revoked_at"
    };
}

fn from_row(r: &SqliteRow) -> Result<AiIntegration> {
    Ok(AiIntegration {
        id: r.try_get("id")?,
        name: r.try_get("name")?,
        client: r.try_get("client")?,
        policy: Vec::new(),
        policy_version: r.try_get("policy_version")?,
        created_at: r.try_get("created_at")?,
        last_used_at: r.try_get("last_used_at")?,
        revoked_at: r.try_get("revoked_at")?,
    })
}

fn cell_from_row(r: &SqliteRow) -> Result<AiPolicyCell> {
    Ok(AiPolicyCell {
        resource: r.try_get("resource")?,
        read: r.try_get("can_read")?,
        write: r.try_get("can_write")?,
        delete: r.try_get("can_delete")?,
        always_allow_write: r.try_get::<i64, _>("always_allow_write")? != 0,
    })
}

fn audit_from_row(r: &SqliteRow) -> Result<AiAuditRow> {
    let ids: String = r.try_get("affected_ids")?;
    Ok(AiAuditRow {
        id: r.try_get("id")?,
        ts: r.try_get("ts")?,
        integration_id: r.try_get("integration_id")?,
        integration_name: plain_text(&r.try_get::<String, _>("integration_name")?),
        client_kind: r.try_get("client_kind")?,
        integration_exists: r.try_get::<i64, _>("integration_exists")? != 0,
        tool: r.try_get("tool")?,
        category: r.try_get("category")?,
        resource: r.try_get("resource")?,
        action: r.try_get("action")?,
        outcome: r.try_get("outcome")?,
        summary: r.try_get("summary")?,
        ws_id: r.try_get("ws_id")?,
        ws_name: r.try_get("ws_name")?,
        affected_ids: serde_json::from_str(&ids).unwrap_or_default(),
        count: r.try_get::<i64, _>("count")?.try_into().unwrap_or(1),
    })
}

/// A name as shown in the log: no bidi overrides or isolates, control characters and whitespace collapsed to single
/// spaces (the rule of the app's `clean()`). Names copied by migration 0040 were not cleaned when stored.
fn plain_text(text: &str) -> String {
    let mut out = String::new();
    let mut space = false;
    for c in text.chars() {
        if matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}' | '\u{061C}')
        {
            continue;
        }
        if c.is_whitespace() || c.is_control() {
            if !space && !out.is_empty() {
                out.push(' ');
            }
            space = true;
        } else {
            space = false;
            out.push(c);
        }
    }
    out.trim_end().to_string()
}

fn check_decision(field: &str, value: &str) -> Result<()> {
    if DECISIONS.contains(&value) {
        Ok(())
    } else {
        Err(Error::validation(field, "must be allow, ask or deny"))
    }
}

fn check_cells(cells: &[AiPolicyCell], legacy: [&str; 3]) -> Result<()> {
    for c in cells {
        if c.resource.is_empty()
            || c.resource.len() > 32
            || !c.resource.chars().all(|ch| ch.is_ascii_lowercase() || ch == '_')
        {
            return Err(Error::validation("resource", "unknown resource"));
        }
        check_decision("read", &c.read)?;
        check_decision("write", &c.write)?;
        check_decision("delete", &c.delete)?;
    }
    for (field, v) in ["read", "write", "delete"].into_iter().zip(legacy) {
        check_decision(field, v)?;
    }
    let mut seen = std::collections::HashSet::new();
    if cells.iter().any(|c| !seen.insert(c.resource.as_str())) {
        return Err(Error::validation("resource", "duplicate resource"));
    }
    Ok(())
}

async fn insert_cells(conn: &mut sqlx::SqliteConnection, id: &str, cells: &[AiPolicyCell]) -> Result<()> {
    for c in cells {
        sqlx::query(
            "INSERT INTO ai_policy (integration_id, resource, can_read, can_write, can_delete, always_allow_write)
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(id)
        .bind(&c.resource)
        .bind(&c.read)
        .bind(&c.write)
        .bind(&c.delete)
        .bind(i64::from(c.always_allow_write))
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

fn check_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control) {
        return Err(Error::validation("name", "must be 1 to 80 characters"));
    }
    Ok(name.to_string())
}

impl Core {
    /// All integrations, revoked ones included (newest first).
    pub async fn ai_integrations(&self) -> Result<Vec<AiIntegration>> {
        let rows = sqlx::query(concat!(
            "SELECT ",
            columns!(),
            " FROM ai_integration ORDER BY created_at DESC, id DESC"
        ))
        .fetch_all(self.pool())
        .await?;
        let mut all: Vec<AiIntegration> = rows.iter().map(from_row).collect::<Result<_>>()?;
        let cells = sqlx::query(
            "SELECT integration_id, resource, can_read, can_write, can_delete, always_allow_write FROM ai_policy
             ORDER BY integration_id, resource",
        )
        .fetch_all(self.pool())
        .await?;
        for r in &cells {
            let owner: String = r.try_get("integration_id")?;
            if let Some(i) = all.iter_mut().find(|i| i.id == owner) {
                i.policy.push(cell_from_row(r)?);
            }
        }
        Ok(all)
    }

    pub async fn ai_integration(&self, id: &str) -> Result<AiIntegration> {
        let row = sqlx::query(concat!(
            "SELECT ",
            columns!(),
            " FROM ai_integration WHERE id = ?"
        ))
        .bind(id)
        .fetch_optional(self.pool())
        .await?
        .ok_or_else(|| Error::NotFound {
            entity: "ai integration",
            id: id.to_string(),
        })?;
        let mut i = from_row(&row)?;
        i.policy = self.ai_policy_cells(&i.id).await?;
        Ok(i)
    }

    async fn ai_policy_cells(&self, id: &str) -> Result<Vec<AiPolicyCell>> {
        let rows = sqlx::query(
            "SELECT resource, can_read, can_write, can_delete, always_allow_write FROM ai_policy
             WHERE integration_id = ? ORDER BY resource",
        )
        .bind(id)
        .fetch_all(self.pool())
        .await?;
        rows.iter().map(cell_from_row).collect()
    }

    /// The integration a token hash belongs to, revoked or not (the caller decides).
    pub async fn ai_integration_by_token_hash(&self, hash: &[u8; 32]) -> Result<Option<AiIntegration>> {
        let row = sqlx::query(concat!(
            "SELECT ",
            columns!(),
            " FROM ai_integration WHERE token_hash = ?"
        ))
        .bind(&hash[..])
        .fetch_optional(self.pool())
        .await?;
        let Some(row) = row else { return Ok(None) };
        let mut i = from_row(&row)?;
        i.policy = self.ai_policy_cells(&i.id).await?;
        Ok(Some(i))
    }

    /// `(id, token hash, revoked)` of every integration. The listener compares a presented token's hash with all of
    /// them in constant time rather than asking the database, whose lookup is not.
    pub async fn ai_token_hashes(&self) -> Result<Vec<(String, [u8; 32], bool)>> {
        let rows =
            sqlx::query("SELECT id, token_hash, revoked_at IS NOT NULL AS revoked FROM ai_integration")
                .fetch_all(self.pool())
                .await?;
        let mut out = Vec::with_capacity(rows.len());
        for r in &rows {
            let hash: Vec<u8> = r.try_get("token_hash")?;
            if let Ok(hash) = <[u8; 32]>::try_from(hash.as_slice()) {
                out.push((r.try_get("id")?, hash, r.try_get("revoked")?));
            }
        }
        Ok(out)
    }

    /// A new token for the integration (the old one stops working). Un-revokes it: setting it up again.
    pub async fn ai_integration_set_token(&self, id: &str, token_hash: &[u8; 32]) -> Result<()> {
        let done = sqlx::query("UPDATE ai_integration SET token_hash = ?, revoked_at = NULL WHERE id = ?")
            .bind(&token_hash[..])
            .bind(id)
            .execute(self.pool())
            .await?;
        found(done.rows_affected(), id)
    }

    /// Whether any integration can still connect (the listener runs only then).
    pub async fn ai_active_integrations(&self) -> Result<i64> {
        Ok(
            sqlx::query_scalar("SELECT COUNT(*) FROM ai_integration WHERE revoked_at IS NULL")
                .fetch_one(self.pool())
                .await?,
        )
    }

    /// New integration with its starting policy: `cells` (one per resource, chosen by the app; its default is
    /// "Full access with approval") and the legacy columns `legacy` = read, write, delete (the strictest value per
    /// action, see `PolicyMatrix::legacy_summary`), in one transaction.
    pub async fn ai_integration_create(
        &self,
        client: &str,
        name: &str,
        token_hash: &[u8; 32],
        cells: &[AiPolicyCell],
        legacy: [&str; 3],
    ) -> Result<AiIntegration> {
        let name = check_name(name)?;
        if client.is_empty()
            || client.len() > 32
            || !client.chars().all(|c| c.is_ascii_lowercase() || c == '_')
        {
            return Err(Error::validation("client", "unknown client"));
        }
        check_cells(cells, legacy)?;
        let id = new_id();
        let mut tx = self.begin().await?;
        sqlx::query(
            "INSERT INTO ai_integration (id, name, client, token_hash, policy_read, policy_write, policy_delete,
                                         created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(&name)
        .bind(client)
        .bind(&token_hash[..])
        .bind(legacy[0])
        .bind(legacy[1])
        .bind(legacy[2])
        .bind(self.now_ms())
        .execute(tx.conn())
        .await?;
        insert_cells(tx.conn(), &id, cells).await?;
        tx.commit().await?;
        self.ai_integration(&id).await
    }

    pub async fn ai_integration_rename(&self, id: &str, name: &str) -> Result<()> {
        let name = check_name(name)?;
        let done = sqlx::query("UPDATE ai_integration SET name = ? WHERE id = ?")
            .bind(name)
            .bind(id)
            .execute(self.pool())
            .await?;
        found(done.rows_affected(), id)
    }

    /// Replaces all cells in one transaction and writes the legacy columns (`legacy` = read, write, delete: the
    /// strictest value per action, so an older app never grants more than the matrix). "Always allow" is kept only
    /// for resources whose `write` did not change and whose incoming flag is still set (the person chose explicitly
    /// otherwise, and a preset clears them); the flag in `cells` never switches it on, only a prompt does.
    pub async fn ai_policy_set(&self, id: &str, cells: &[AiPolicyCell], legacy: [&str; 3]) -> Result<()> {
        check_cells(cells, legacy)?;
        let mut tx = self.begin().await?;
        let done = sqlx::query(
            "UPDATE ai_integration SET policy_read = ?, policy_write = ?, policy_delete = ?, always_allow_write = 0
             WHERE id = ?",
        )
        .bind(legacy[0])
        .bind(legacy[1])
        .bind(legacy[2])
        .bind(id)
        .execute(tx.conn())
        .await?;
        found(done.rows_affected(), id)?;
        let old = sqlx::query(
            "SELECT resource, can_read, can_write, can_delete, always_allow_write FROM ai_policy
             WHERE integration_id = ?",
        )
        .bind(id)
        .fetch_all(tx.conn())
        .await?;
        let old: Vec<AiPolicyCell> = old.iter().map(cell_from_row).collect::<Result<_>>()?;
        sqlx::query("DELETE FROM ai_policy WHERE integration_id = ?")
            .bind(id)
            .execute(tx.conn())
            .await?;
        let next: Vec<AiPolicyCell> = cells
            .iter()
            .map(|c| AiPolicyCell {
                always_allow_write: c.always_allow_write
                    && old
                        .iter()
                        .any(|o| o.resource == c.resource && o.always_allow_write && o.write == c.write),
                ..c.clone()
            })
            .collect();
        insert_cells(tx.conn(), id, &next).await?;
        tx.commit().await
    }

    /// "Always allow" for the writes of these resources, chosen in an approval prompt. Only cells whose `write` is
    /// still `ask` change; nothing changes for a revoked integration.
    pub async fn ai_policy_always_allow_write(&self, id: &str, resources: &[&str]) -> Result<()> {
        let mut tx = self.begin().await?;
        for resource in resources {
            sqlx::query(
                "UPDATE ai_policy SET always_allow_write = 1
                 WHERE integration_id = ?1 AND resource = ?2 AND can_write = 'ask'
                   AND EXISTS (SELECT 1 FROM ai_integration WHERE id = ?1 AND revoked_at IS NULL)",
            )
            .bind(id)
            .bind(resource)
            .execute(tx.conn())
            .await?;
        }
        tx.commit().await
    }

    /// Takes "always allow" back for one resource (the person asks again from now on).
    pub async fn ai_policy_reset_always_allow(&self, id: &str, resource: &str) -> Result<()> {
        let mut tx = self.begin().await?;
        sqlx::query("UPDATE ai_policy SET always_allow_write = 0 WHERE integration_id = ? AND resource = ?")
            .bind(id)
            .bind(resource)
            .execute(tx.conn())
            .await?;
        // The legacy column (one flag for everything) is only read by an older app; zero it for defense in depth.
        sqlx::query("UPDATE ai_integration SET always_allow_write = 0 WHERE id = ?")
            .bind(id)
            .execute(tx.conn())
            .await?;
        tx.commit().await
    }

    pub async fn ai_integration_touch(&self, id: &str) -> Result<()> {
        sqlx::query("UPDATE ai_integration SET last_used_at = ? WHERE id = ?")
            .bind(self.now_ms())
            .bind(id)
            .execute(self.pool())
            .await?;
        Ok(())
    }

    /// Legacy: the app no longer offers revoking; this only reproduces the state of databases that were revoked
    /// before (tests). Regenerating the token ([`Core::ai_integration_set_token`]) re-activates such an integration.
    pub async fn ai_integration_revoke(&self, id: &str) -> Result<()> {
        let done =
            sqlx::query("UPDATE ai_integration SET revoked_at = ? WHERE id = ? AND revoked_at IS NULL")
                .bind(self.now_ms())
                .bind(id)
                .execute(self.pool())
                .await?;
        found(done.rows_affected(), id)
    }

    /// Removes the integration and its policy in one transaction. Its audit rows stay (they carry the name and kind).
    /// The token no longer matches anything afterwards.
    pub async fn ai_integration_delete(&self, id: &str) -> Result<()> {
        let mut tx = self.begin().await?;
        let done = sqlx::query("DELETE FROM ai_integration WHERE id = ?")
            .bind(id)
            .execute(tx.conn())
            .await?;
        found(done.rows_affected(), id)?;
        // The foreign key cascades, but the cells go explicitly too.
        sqlx::query("DELETE FROM ai_policy WHERE integration_id = ?")
            .bind(id)
            .execute(tx.conn())
            .await?;
        tx.commit().await
    }

    /// Records one call. Everything that needed no human decision (an allowed read, a denial by settings, revoked or
    /// too many waiting, an error, a cancellation) is folded into the row of the same integration, tool, resource,
    /// outcome and workspace within the same minute (its `count` grows; the first summary stays), so a looping client
    /// cannot flood the log however it varies its titles. More than [`AUDIT_MINUTE_CAP`] rows of one integration in
    /// a minute fold into one "more calls" row. Human-approved actions, denials by the person and allowed writes
    /// always stay individual rows. Nothing is ever pruned. The row is written even if the integration was deleted
    /// meanwhile: the call did happen.
    pub async fn ai_audit_add(&self, row: AiAuditInput) -> Result<()> {
        let now = self.now_ms();
        let mergeable = matches!(
            row.outcome.as_str(),
            "denied_policy" | "denied_revoked" | "too_many" | "error" | "cancelled"
        ) || (row.category == "read" && row.outcome == "allowed");
        if mergeable {
            let minute = now - now.rem_euclid(MINUTE_MS);
            let merged = sqlx::query(
                "UPDATE ai_audit SET count = count + 1, ts = ? WHERE id = (
                     SELECT id FROM ai_audit WHERE integration_id = ? AND tool = ? AND category = ?
                       AND outcome = ? AND resource IS ? AND ws_id IS ? AND ts >= ?
                     ORDER BY ts DESC LIMIT 1)",
            )
            .bind(now)
            .bind(&row.integration_id)
            .bind(&row.tool)
            .bind(&row.category)
            .bind(&row.outcome)
            .bind(&row.resource)
            .bind(&row.ws_id)
            .bind(minute)
            .execute(self.pool())
            .await?;
            if merged.rows_affected() > 0 {
                return Ok(());
            }
            let rows: i64 =
                sqlx::query_scalar("SELECT count(*) FROM ai_audit WHERE integration_id = ? AND ts >= ?")
                    .bind(&row.integration_id)
                    .bind(minute)
                    .fetch_one(self.pool())
                    .await?;
            if rows >= AUDIT_MINUTE_CAP {
                let folded = sqlx::query(
                    "UPDATE ai_audit SET count = count + 1, ts = ? WHERE id = (
                         SELECT id FROM ai_audit WHERE integration_id = ? AND tool = ? AND ts >= ?
                         ORDER BY ts DESC LIMIT 1)",
                )
                .bind(now)
                .bind(&row.integration_id)
                .bind(FOLDED_TOOL)
                .bind(minute)
                .execute(self.pool())
                .await?;
                if folded.rows_affected() > 0 {
                    return Ok(());
                }
                return self
                    .ai_audit_insert(
                        now,
                        &AiAuditInput {
                            tool: FOLDED_TOOL.into(),
                            category: "read".into(),
                            resource: None,
                            action: None,
                            outcome: FOLDED_OUTCOME.into(),
                            summary: "More calls in this minute, not listed one by one".into(),
                            ws_id: None,
                            ws_name: None,
                            affected_ids: vec![],
                            ..row
                        },
                    )
                    .await;
            }
        }
        self.ai_audit_insert(now, &row).await
    }

    async fn ai_audit_insert(&self, now: i64, row: &AiAuditInput) -> Result<()> {
        sqlx::query(
            "INSERT INTO ai_audit (id, ts, integration_id, integration_name, client_kind, tool, category, resource,
                                   action, outcome, summary, ws_id, ws_name, affected_ids)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(new_id())
        .bind(now)
        .bind(&row.integration_id)
        .bind(&row.integration_name)
        .bind(&row.client_kind)
        .bind(&row.tool)
        .bind(&row.category)
        .bind(&row.resource)
        .bind(&row.action)
        .bind(&row.outcome)
        .bind(&row.summary)
        .bind(&row.ws_id)
        .bind(&row.ws_name)
        .bind(serde_json::to_string(&row.affected_ids)?)
        .execute(self.pool())
        .await?;
        Ok(())
    }

    /// Number of rows matching the filter (the same filter as [`Core::ai_audit_page`]).
    pub async fn ai_audit_count(&self, filter: &AiAuditFilter<'_>) -> Result<i64> {
        Ok(sqlx::query_scalar(
            "SELECT count(*) FROM ai_audit WHERE (?1 IS NULL OR integration_id = ?1) AND (?2 IS NULL OR outcome = ?2)",
        )
        .bind(filter.integration_id)
        .bind(filter.outcome)
        .fetch_one(self.pool())
        .await?)
    }

    /// The distinct clients in the log, newest name per integration id (for the filter; includes deleted ones).
    pub async fn ai_audit_clients(&self) -> Result<Vec<AiAuditClient>> {
        // One pass: the newest row per client (bare columns come from the row holding max(a.id) among ties).
        let rows = sqlx::query(
            "SELECT a.integration_id, a.integration_name, a.client_kind, max(a.id) AS last_id,
                    EXISTS (SELECT 1 FROM ai_integration i WHERE i.id = a.integration_id) AS integration_exists
             FROM ai_audit a
             JOIN (SELECT integration_id, max(ts) AS last_ts FROM ai_audit GROUP BY integration_id) m
               ON a.integration_id = m.integration_id AND a.ts = m.last_ts
             GROUP BY a.integration_id
             ORDER BY a.ts DESC",
        )
        .fetch_all(self.pool())
        .await?;
        rows.iter()
            .map(|r| {
                Ok(AiAuditClient {
                    integration_id: r.try_get("integration_id")?,
                    integration_name: plain_text(&r.try_get::<String, _>("integration_name")?),
                    client_kind: r.try_get("client_kind")?,
                    integration_exists: r.try_get::<i64, _>("integration_exists")? != 0,
                })
            })
            .collect()
    }

    /// Newest first; `before` is the `ts` of the last row of the previous page. Rows that share that `ts` are
    /// skipped; use [`Core::ai_audit_page`] with the row's id to page through those too.
    pub async fn ai_audit_list(
        &self,
        integration_id: Option<&str>,
        before: Option<i64>,
        limit: u32,
    ) -> Result<Vec<AiAuditRow>> {
        self.ai_audit_page(integration_id, before.map(|ts| (ts, "")), limit)
            .await
    }

    /// Newest first, ordered by `(ts, id)`; `before` is the `(ts, id)` of the last row of the previous page, so rows
    /// written in the same millisecond are neither skipped nor repeated at a page boundary.
    pub async fn ai_audit_page(
        &self,
        integration_id: Option<&str>,
        before: Option<(i64, &str)>,
        limit: u32,
    ) -> Result<Vec<AiAuditRow>> {
        self.ai_audit_filtered(
            &AiAuditFilter {
                integration_id,
                outcome: None,
            },
            before,
            limit,
        )
        .await
    }

    /// Like [`Core::ai_audit_page`], also filtered by outcome.
    pub async fn ai_audit_filtered(
        &self,
        filter: &AiAuditFilter<'_>,
        before: Option<(i64, &str)>,
        limit: u32,
    ) -> Result<Vec<AiAuditRow>> {
        let rows = sqlx::query(
            "SELECT a.id, a.ts, a.integration_id, a.integration_name, a.client_kind, a.tool, a.category, a.resource,
                    a.action, a.outcome, a.summary, a.ws_id, a.ws_name, a.affected_ids, a.count,
                    EXISTS (SELECT 1 FROM ai_integration i WHERE i.id = a.integration_id) AS integration_exists
             FROM ai_audit a WHERE (?1 IS NULL OR a.integration_id = ?1) AND (?5 IS NULL OR a.outcome = ?5)
               AND (?2 IS NULL OR a.ts < ?2 OR (a.ts = ?2 AND a.id < ?3))
             ORDER BY a.ts DESC, a.id DESC LIMIT ?4",
        )
        .bind(filter.integration_id)
        .bind(before.map(|(ts, _)| ts))
        .bind(before.map_or("", |(_, id)| id))
        .bind(i64::from(limit.clamp(1, 500)))
        .bind(filter.outcome)
        .fetch_all(self.pool())
        .await?;
        rows.iter().map(audit_from_row).collect()
    }
}

/// Filter of the activity log: one client and/or one outcome.
#[derive(Debug, Clone, Copy, Default)]
pub struct AiAuditFilter<'a> {
    pub integration_id: Option<&'a str>,
    pub outcome: Option<&'a str>,
}

/// A client that appears in the activity log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct AiAuditClient {
    pub integration_id: String,
    pub integration_name: String,
    pub client_kind: String,
    pub integration_exists: bool,
}

fn found(rows: u64, id: &str) -> Result<()> {
    if rows == 0 {
        return Err(Error::NotFound {
            entity: "ai integration",
            id: id.to_string(),
        });
    }
    Ok(())
}
