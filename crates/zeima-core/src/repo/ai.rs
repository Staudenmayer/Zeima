//! AI integrations (clients of the local MCP server) and their audit log.
//! Device-local tables of the personal database: never written to the change
//! log, never synced. Policies are plain strings (`allow`/`ask`/`deny`) here;
//! the app converts them to `zeima_mcp::Policy`.

use serde::{Deserialize, Serialize};
use sqlx::sqlite::SqliteRow;
use sqlx::Row;

use crate::db::Core;
use crate::ids::new_id;
use crate::{Error, Result};

const DECISIONS: [&str; 3] = ["allow", "ask", "deny"];
const AUDIT_KEEP_MS: i64 = 180 * 24 * 3_600_000;
const AUDIT_KEEP_ROWS: i64 = 10_000;
/// How far over the cap the log may grow before it is cut back (so that not every insert prunes).
const AUDIT_PRUNE_SLACK: i64 = 256;
const MINUTE_MS: i64 = 60_000;

/// An AI client's access. The token itself is never stored, only its hash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct AiIntegration {
    pub id: String,
    pub name: String,
    /// `claude_desktop`, `claude_code`, `codex`, `gemini_cli`, `vscode`, `cursor` or `custom`.
    pub client: String,
    pub policy_read: String,
    pub policy_write: String,
    pub policy_delete: String,
    /// "Always allow" was chosen in a prompt: an `ask` for writes counts as `allow`.
    pub always_allow_write: bool,
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub created_at: i64,
    #[cfg_attr(feature = "specta", specta(type = Option<specta_typescript::Number>))]
    pub last_used_at: Option<i64>,
    #[cfg_attr(feature = "specta", specta(type = Option<specta_typescript::Number>))]
    pub revoked_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "camelCase")]
pub struct AiAuditInput {
    pub integration_id: String,
    pub tool: String,
    pub category: String,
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
    pub tool: String,
    pub category: String,
    pub outcome: String,
    pub summary: String,
    pub ws_id: Option<String>,
    pub ws_name: Option<String>,
    pub affected_ids: Vec<String>,
    pub count: u32,
}

macro_rules! columns {
    () => {
        "id, name, client, policy_read, policy_write, policy_delete, always_allow_write, created_at, \
         last_used_at, revoked_at"
    };
}

fn from_row(r: &SqliteRow) -> Result<AiIntegration> {
    Ok(AiIntegration {
        id: r.try_get("id")?,
        name: r.try_get("name")?,
        client: r.try_get("client")?,
        policy_read: r.try_get("policy_read")?,
        policy_write: r.try_get("policy_write")?,
        policy_delete: r.try_get("policy_delete")?,
        always_allow_write: r.try_get("always_allow_write")?,
        created_at: r.try_get("created_at")?,
        last_used_at: r.try_get("last_used_at")?,
        revoked_at: r.try_get("revoked_at")?,
    })
}

fn audit_from_row(r: &SqliteRow) -> Result<AiAuditRow> {
    let ids: String = r.try_get("affected_ids")?;
    Ok(AiAuditRow {
        id: r.try_get("id")?,
        ts: r.try_get("ts")?,
        integration_id: r.try_get("integration_id")?,
        tool: r.try_get("tool")?,
        category: r.try_get("category")?,
        outcome: r.try_get("outcome")?,
        summary: r.try_get("summary")?,
        ws_id: r.try_get("ws_id")?,
        ws_name: r.try_get("ws_name")?,
        affected_ids: serde_json::from_str(&ids).unwrap_or_default(),
        count: r.try_get::<i64, _>("count")?.try_into().unwrap_or(1),
    })
}

fn check_decision(field: &str, value: &str) -> Result<()> {
    if DECISIONS.contains(&value) {
        Ok(())
    } else {
        Err(Error::validation(field, "must be allow, ask or deny"))
    }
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
        rows.iter().map(from_row).collect()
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
        from_row(&row)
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
        row.as_ref().map(from_row).transpose()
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

    /// New integration with the default policy (read allow, write ask, delete ask).
    pub async fn ai_integration_create(
        &self,
        client: &str,
        name: &str,
        token_hash: &[u8; 32],
    ) -> Result<AiIntegration> {
        let name = check_name(name)?;
        if client.is_empty()
            || client.len() > 32
            || !client.chars().all(|c| c.is_ascii_lowercase() || c == '_')
        {
            return Err(Error::validation("client", "unknown client"));
        }
        let id = new_id();
        sqlx::query(
            "INSERT INTO ai_integration (id, name, client, token_hash, created_at) VALUES (?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(&name)
        .bind(client)
        .bind(&token_hash[..])
        .bind(self.now_ms())
        .execute(self.pool())
        .await?;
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

    /// Sets the three decisions; clears "always allow" (the person chose explicitly).
    pub async fn ai_integration_set_policy(
        &self,
        id: &str,
        read: &str,
        write: &str,
        delete: &str,
    ) -> Result<()> {
        check_decision("read", read)?;
        check_decision("write", write)?;
        check_decision("delete", delete)?;
        let done = sqlx::query(
            "UPDATE ai_integration SET policy_read = ?, policy_write = ?, policy_delete = ?, always_allow_write = 0
             WHERE id = ?",
        )
        .bind(read)
        .bind(write)
        .bind(delete)
        .bind(id)
        .execute(self.pool())
        .await?;
        found(done.rows_affected(), id)
    }

    /// "Always allow" for writes, chosen in an approval prompt.
    pub async fn ai_integration_always_allow_write(&self, id: &str) -> Result<()> {
        let done = sqlx::query(
            "UPDATE ai_integration SET always_allow_write = 1 WHERE id = ? AND revoked_at IS NULL",
        )
        .bind(id)
        .execute(self.pool())
        .await?;
        found(done.rows_affected(), id)
    }

    pub async fn ai_integration_touch(&self, id: &str) -> Result<()> {
        sqlx::query("UPDATE ai_integration SET last_used_at = ? WHERE id = ?")
            .bind(self.now_ms())
            .bind(id)
            .execute(self.pool())
            .await?;
        Ok(())
    }

    /// The token stops working at once. The row stays so the audit log keeps its name.
    pub async fn ai_integration_revoke(&self, id: &str) -> Result<()> {
        let done =
            sqlx::query("UPDATE ai_integration SET revoked_at = ? WHERE id = ? AND revoked_at IS NULL")
                .bind(self.now_ms())
                .bind(id)
                .execute(self.pool())
                .await?;
        found(done.rows_affected(), id)
    }

    /// Records one call. Allowed reads and automatic denials (settings, revoked, too many waiting: nobody decided
    /// anything) are folded into the row of the same tool, integration and workspace within the same minute (its
    /// `count` grows), so a looping client cannot flood the log. The log is pruned as it grows, not only at start-up.
    pub async fn ai_audit_add(&self, row: AiAuditInput) -> Result<()> {
        let now = self.now_ms();
        let automatic_denial = matches!(
            row.outcome.as_str(),
            "denied_policy" | "denied_revoked" | "too_many"
        );
        if (row.category == "read" && row.outcome == "allowed") || automatic_denial {
            let minute = now - now.rem_euclid(MINUTE_MS);
            // Denials of different requests (summaries) stay apart; reads of one tool are one row.
            let merged = sqlx::query(
                "UPDATE ai_audit SET count = count + 1, ts = ? WHERE id = (
                     SELECT id FROM ai_audit WHERE integration_id = ? AND tool = ? AND category = ?
                       AND outcome = ? AND ws_id IS ? AND (? = 0 OR summary = ?) AND ts >= ?
                     ORDER BY ts DESC LIMIT 1)",
            )
            .bind(now)
            .bind(&row.integration_id)
            .bind(&row.tool)
            .bind(&row.category)
            .bind(&row.outcome)
            .bind(&row.ws_id)
            .bind(i64::from(automatic_denial))
            .bind(&row.summary)
            .bind(minute)
            .execute(self.pool())
            .await?;
            if merged.rows_affected() > 0 {
                return Ok(());
            }
        }
        sqlx::query(
            "INSERT INTO ai_audit (id, ts, integration_id, tool, category, outcome, summary, ws_id, ws_name, affected_ids)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(new_id())
        .bind(now)
        .bind(&row.integration_id)
        .bind(&row.tool)
        .bind(&row.category)
        .bind(&row.outcome)
        .bind(&row.summary)
        .bind(&row.ws_id)
        .bind(&row.ws_name)
        .bind(serde_json::to_string(&row.affected_ids)?)
        .execute(self.pool())
        .await?;
        self.ai_audit_prune_if_grown().await
    }

    /// Old rows go at once (an indexed range delete); the row cap is applied once the log is a little over it.
    async fn ai_audit_prune_if_grown(&self) -> Result<()> {
        sqlx::query("DELETE FROM ai_audit WHERE ts < ?")
            .bind(self.now_ms() - AUDIT_KEEP_MS)
            .execute(self.pool())
            .await?;
        let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM ai_audit")
            .fetch_one(self.pool())
            .await?;
        if rows > AUDIT_KEEP_ROWS + AUDIT_PRUNE_SLACK {
            self.ai_audit_prune().await?;
        }
        Ok(())
    }

    /// Newest first; `before` is the `ts` of the last row of the previous page.
    pub async fn ai_audit_list(
        &self,
        integration_id: Option<&str>,
        before: Option<i64>,
        limit: u32,
    ) -> Result<Vec<AiAuditRow>> {
        let rows = sqlx::query(
            "SELECT id, ts, integration_id, tool, category, outcome, summary, ws_id, ws_name, affected_ids, count
             FROM ai_audit WHERE (?1 IS NULL OR integration_id = ?1) AND (?2 IS NULL OR ts < ?2)
             ORDER BY ts DESC, id DESC LIMIT ?3",
        )
        .bind(integration_id)
        .bind(before)
        .bind(i64::from(limit.clamp(1, 500)))
        .fetch_all(self.pool())
        .await?;
        rows.iter().map(audit_from_row).collect()
    }

    /// Drops audit rows older than 180 days and all beyond the newest 10 000.
    pub async fn ai_audit_prune(&self) -> Result<()> {
        sqlx::query("DELETE FROM ai_audit WHERE ts < ?")
            .bind(self.now_ms() - AUDIT_KEEP_MS)
            .execute(self.pool())
            .await?;
        sqlx::query("DELETE FROM ai_audit WHERE id NOT IN (SELECT id FROM ai_audit ORDER BY ts DESC, id DESC LIMIT ?)")
            .bind(AUDIT_KEEP_ROWS)
            .execute(self.pool())
            .await?;
        Ok(())
    }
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
