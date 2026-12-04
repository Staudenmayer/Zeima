//! Commands for the AI integrations settings and the approval window.

use serde::Serialize;
use specta::Type;
use tauri::State;
use zeima_core::{AiAuditClient, AiAuditFilter, AiAuditRow};
use zeima_mcp::{PolicyMatrix, PolicyPreset, Resource};

use crate::commands::{CmdError, CmdResult};
use crate::mcp::approvals::{cells_of, legacy_of, policy_of, AnswerError, ApprovalAnswer, ApprovalRequest};
use crate::mcp::{listener, Mcp};
use crate::state::AppState;

const CLIENTS: [(&str, &str); 7] = [
    ("claude_desktop", "Claude Desktop"),
    ("claude_code", "Claude Code"),
    ("codex", "Codex CLI"),
    ("gemini_cli", "Gemini CLI"),
    ("vscode", "VS Code"),
    ("cursor", "Cursor"),
    ("custom", "Other"),
];

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct AiIntegrationView {
    pub id: String,
    pub name: String,
    /// `claude_desktop`, `claude_code`, `codex`, `gemini_cli`, `vscode`, `cursor` or `custom`.
    pub client: String,
    /// One cell per resource (what the client may read, change and delete; "always allowed" per cell).
    pub policy: PolicyMatrix,
    /// The preset the matrix equals (the "always allowed" flags do not count), `None` when it is custom.
    pub preset: Option<PolicyPreset>,
    #[specta(type = specta_typescript::Number)]
    pub created_at: i64,
    #[specta(type = Option<specta_typescript::Number>)]
    pub last_used_at: Option<i64>,
    #[specta(type = Option<specta_typescript::Number>)]
    pub revoked_at: Option<i64>,
    /// An AI client is connected right now.
    pub connected: bool,
}

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct CreatedIntegration {
    pub integration: AiIntegrationView,
    /// The token in plain text. Shown once; Zeima keeps only its hash.
    pub token: String,
}

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct McpStatus {
    /// The socket (or pipe) accepts connections: at least one integration exists.
    pub listening: bool,
    /// What `--endpoint` gets in a client's configuration.
    pub endpoint: String,
    /// What a client starts: this app's executable (the AppImage itself on Linux).
    pub executable: String,
    /// Ids of the integrations with a client connected.
    pub connected: Vec<String>,
}

fn view(i: zeima_core::AiIntegration, connected: &[String]) -> AiIntegrationView {
    let policy = policy_of(&i);
    AiIntegrationView {
        connected: connected.contains(&i.id),
        preset: policy.matches_preset(),
        policy,
        id: i.id,
        name: i.name,
        client: i.client,
        created_at: i.created_at,
        last_used_at: i.last_used_at,
        revoked_at: i.revoked_at,
    }
}

fn parse_client(client: &str) -> CmdResult<&'static str> {
    CLIENTS
        .iter()
        .find(|(k, _)| *k == client)
        .map(|(k, _)| *k)
        .ok_or_else(|| CmdError::other("validation", "unknown AI client"))
}

#[tauri::command]
#[specta::specta]
pub async fn mcp_status(mcp: State<'_, Mcp>) -> CmdResult<McpStatus> {
    Ok(McpStatus {
        listening: mcp.host.listening(),
        endpoint: mcp.host.endpoint().to_string(),
        executable: crate::mcp::bridge::app_executable()
            .map(|p| p.display().to_string())
            .unwrap_or_default(),
        connected: mcp.host.conns().connected(),
    })
}

#[tauri::command]
#[specta::specta]
pub async fn mcp_integration_list(
    state: State<'_, AppState>,
    mcp: State<'_, Mcp>,
) -> CmdResult<Vec<AiIntegrationView>> {
    let connected = mcp.host.conns().connected();
    Ok(state
        .core
        .ai_integrations()
        .await?
        .into_iter()
        .map(|i| view(i, &connected))
        .collect())
}

/// Creates an integration with the default policy ("Full access with approval") and a new token.
#[tauri::command]
#[specta::specta]
pub async fn mcp_integration_create(
    state: State<'_, AppState>,
    mcp: State<'_, Mcp>,
    client: String,
    name: Option<String>,
) -> CmdResult<CreatedIntegration> {
    let client = parse_client(&client)?;
    let name = name
        .filter(|n| !n.trim().is_empty())
        .or_else(|| {
            CLIENTS
                .iter()
                .find(|(k, _)| *k == client)
                .map(|(_, n)| (*n).to_string())
        })
        .unwrap_or_default();
    let token = listener::new_token();
    let policy = PolicyMatrix::default();
    let created = state
        .core
        .ai_integration_create(
            client,
            &name,
            &listener::token_hash(&token),
            &cells_of(&policy),
            legacy_of(&policy),
        )
        .await?;
    mcp.host.refresh().await;
    Ok(CreatedIntegration {
        integration: view(created, &[]),
        token,
    })
}

#[tauri::command]
#[specta::specta]
pub async fn mcp_integration_rename(state: State<'_, AppState>, id: String, name: String) -> CmdResult<()> {
    Ok(state.core.ai_integration_rename(&id, &name).await?)
}

/// Replaces the matrix (normalized: a missing resource is all deny, an action a resource lacks is deny). An
/// "always allowed" flag stays only where it was set and the write decision did not change.
#[tauri::command]
#[specta::specta]
pub async fn mcp_integration_set_policy(
    state: State<'_, AppState>,
    id: String,
    policy: PolicyMatrix,
) -> CmdResult<()> {
    let policy = PolicyMatrix::from_cells(policy.cells);
    Ok(state
        .core
        .ai_policy_set(&id, &cells_of(&policy), legacy_of(&policy))
        .await?)
}

/// Applies one of the presets and clears every "always allowed".
#[tauri::command]
#[specta::specta]
pub async fn mcp_integration_apply_preset(
    state: State<'_, AppState>,
    id: String,
    preset: PolicyPreset,
) -> CmdResult<()> {
    let policy = PolicyMatrix::preset(preset);
    Ok(state
        .core
        .ai_policy_set(&id, &cells_of(&policy), legacy_of(&policy))
        .await?)
}

/// Takes "always allow" back for one resource: its writes are asked again.
#[tauri::command]
#[specta::specta]
pub async fn mcp_integration_reset_always_allow(
    state: State<'_, AppState>,
    id: String,
    resource: Resource,
) -> CmdResult<()> {
    Ok(state
        .core
        .ai_policy_reset_always_allow(&id, resource.as_str())
        .await?)
}

/// Regenerates the token: the old one stops working at once (open connections close, pending prompts are dropped,
/// the generation is bumped) and the new one is returned, once. Also re-activates a legacy revoked integration. The
/// app then shows the command that updates the AI client.
#[tauri::command]
#[specta::specta]
pub async fn mcp_integration_regenerate(
    state: State<'_, AppState>,
    mcp: State<'_, Mcp>,
    id: String,
) -> CmdResult<String> {
    let token = listener::new_token();
    state
        .core
        .ai_integration_set_token(&id, &listener::token_hash(&token))
        .await?;
    mcp.host.conns().close_integration(&id);
    mcp.gate.withdraw_integration(&id);
    mcp.host.refresh().await;
    Ok(token)
}

/// Removes the integration: the client loses access at once (the row goes, so its token matches nothing; open
/// connections close, pending prompts are dropped). Its activity log stays (rows keep the name and kind). The
/// client's own configuration is not touched.
#[tauri::command]
#[specta::specta]
pub async fn mcp_integration_delete(
    state: State<'_, AppState>,
    mcp: State<'_, Mcp>,
    id: String,
) -> CmdResult<()> {
    state.core.ai_integration_delete(&id).await?;
    mcp.host.conns().close_integration(&id);
    mcp.gate.withdraw_integration(&id);
    mcp.host.refresh().await;
    Ok(())
}

fn audit_filter<'a>(integration_id: &'a Option<String>, outcome: &'a Option<String>) -> AiAuditFilter<'a> {
    AiAuditFilter {
        integration_id: integration_id.as_deref().filter(|s| !s.is_empty()),
        outcome: outcome.as_deref().filter(|s| !s.is_empty()),
    }
}

/// The global activity log, newest first, optionally of one client and/or one outcome. Rows of deleted clients
/// are included (`integrationExists` is false).
#[tauri::command]
#[specta::specta]
pub async fn mcp_audit_list(
    state: State<'_, AppState>,
    integration_id: Option<String>,
    outcome: Option<String>,
    before: Option<f64>,
    before_id: Option<String>,
    limit: u32,
) -> CmdResult<Vec<AiAuditRow>> {
    // `before` and `before_id` are the `ts` and `id` of the last row of the previous page: rows written in the
    // same millisecond must not fall between two pages.
    let cursor = before.map(|b| (b as i64, before_id.as_deref().unwrap_or("")));
    Ok(state
        .core
        .ai_audit_filtered(&audit_filter(&integration_id, &outcome), cursor, limit)
        .await?)
}

/// Rows of the activity log matching the filter (merged reads and denials count once).
#[tauri::command]
#[specta::specta]
pub async fn mcp_audit_count(
    state: State<'_, AppState>,
    integration_id: Option<String>,
    outcome: Option<String>,
) -> CmdResult<f64> {
    Ok(state
        .core
        .ai_audit_count(&audit_filter(&integration_id, &outcome))
        .await? as f64)
}

/// The clients that appear in the log, deleted ones included (for the filter).
#[tauri::command]
#[specta::specta]
pub async fn mcp_audit_clients(state: State<'_, AppState>) -> CmdResult<Vec<AiAuditClient>> {
    Ok(state.core.ai_audit_clients().await?)
}

/// The requests waiting for an answer, oldest first (the one on screen is the first).
#[tauri::command]
#[specta::specta]
pub async fn mcp_approval_pending(mcp: State<'_, Mcp>) -> CmdResult<Vec<ApprovalRequest>> {
    Ok(mcp.gate.pending_shown())
}

#[tauri::command]
#[specta::specta]
pub async fn mcp_approval_answer(mcp: State<'_, Mcp>, id: String, answer: ApprovalAnswer) -> CmdResult<()> {
    mcp.gate
        .answer(&id, answer)
        .map_err(|e: AnswerError| CmdError::other(e.code(), e.message()))
}

// ------------------------------------------------------------------ client configuration files

/// What writing Zeima's entry into a client's configuration file would do (`mcp/clientconfig.rs`).
#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ClientConfigPreview {
    /// The file, symlinks resolved. Empty if the client has no file we write.
    pub path: String,
    /// Zeima's entry as it is now (empty if there is none; a stored token hidden). The rest of the file stays here.
    pub before: String,
    /// Zeima's entry as it would be, with the token in it.
    pub after: String,
    /// What the write must be given back: the file is written only if it still has this hash.
    pub before_hash: String,
    pub can_write: bool,
    /// Why it cannot be written: `unsupported_client`, `unreadable`, `unparseable`, `unexpected_shape`, `outside_home`; on a write also `changed`.
    pub reason: Option<String>,
    /// The name of the entry (`zeima`, or `zeima-<id>` if another integration owns `zeima`).
    pub entry_name: String,
}

#[derive(Debug, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ClientConfigWritten {
    pub path: String,
    pub backup: Option<String>,
}

async fn client_plan(
    state: &AppState,
    endpoint: &str,
    client: &str,
    integration_id: &str,
    token: &str,
) -> CmdResult<Result<crate::mcp::clientconfig::Plan, &'static str>> {
    use crate::mcp::clientconfig as cc;
    let client = parse_client(client)?;
    // The token must be this integration's current one: nothing else may be written into a client's file.
    let known = state
        .core
        .ai_integration_by_token_hash(&listener::token_hash(token))
        .await?;
    if !known.is_some_and(|i| i.id == integration_id && i.revoked_at.is_none()) {
        return Err(CmdError::other("not_found", "unknown AI integration"));
    }
    let exe = crate::mcp::bridge::app_executable()
        .map(|p| p.display().to_string())
        .map_err(|_| CmdError::other("unavailable", "cannot find the Zeima executable"))?;
    let Some(home) = cc::home_dir() else {
        return Ok(Err(cc::UNREADABLE));
    };
    let appdata = std::env::var_os("APPDATA").map(std::path::PathBuf::from);
    Ok(cc::plan(
        client,
        &home,
        appdata.as_deref(),
        integration_id,
        token,
        cc::Launch { exe: &exe, endpoint },
    ))
}

#[tauri::command]
#[specta::specta]
pub async fn mcp_client_config_preview(
    state: State<'_, AppState>,
    mcp: State<'_, Mcp>,
    client: String,
    integration_id: String,
    token: String,
) -> CmdResult<ClientConfigPreview> {
    Ok(
        match client_plan(&state, mcp.host.endpoint(), &client, &integration_id, &token).await? {
            Ok(p) => ClientConfigPreview {
                path: p.path.display().to_string(),
                before: p.entry_before,
                after: p.entry_after,
                before_hash: p.before_hash,
                can_write: true,
                reason: None,
                entry_name: p.entry,
            },
            Err(reason) => ClientConfigPreview {
                path: String::new(),
                before: String::new(),
                after: String::new(),
                before_hash: String::new(),
                can_write: false,
                reason: Some(reason.to_string()),
                entry_name: String::new(),
            },
        },
    )
}

#[tauri::command]
#[specta::specta]
pub async fn mcp_client_config_write(
    state: State<'_, AppState>,
    mcp: State<'_, Mcp>,
    client: String,
    integration_id: String,
    token: String,
    before_hash: String,
) -> CmdResult<ClientConfigWritten> {
    use crate::mcp::clientconfig as cc;
    let plan = client_plan(&state, mcp.host.endpoint(), &client, &integration_id, &token)
        .await?
        .map_err(|r| CmdError::other(r, "this file cannot be changed safely"))?;
    // Only what was previewed and confirmed is written.
    if plan.before_hash != before_hash {
        return Err(CmdError::other(cc::CHANGED, "the file changed since the preview"));
    }
    let home = cc::home_dir().ok_or_else(|| CmdError::other("unreadable", "no home directory"))?;
    let backup = cc::write(&plan, &home).map_err(|e| {
        if e.kind() == std::io::ErrorKind::InvalidData && e.to_string() == cc::CHANGED {
            CmdError::other(cc::CHANGED, "the file changed since the preview")
        } else {
            CmdError::other("io", e)
        }
    })?;
    Ok(ClientConfigWritten {
        path: plan.path.display().to_string(),
        backup: backup.map(|b| b.display().to_string()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::backend::tests::fixture;

    #[tokio::test]
    async fn a_client_file_is_planned_only_for_the_integrations_own_current_token() {
        let f = fixture().await;
        let core = &f.host.state.core;
        let (ta, tb) = (listener::new_token(), listener::new_token());
        let p = PolicyMatrix::default();
        let (cells, legacy) = (cells_of(&p), legacy_of(&p));
        let a = core
            .ai_integration_create("gemini_cli", "A", &listener::token_hash(&ta), &cells, legacy)
            .await
            .unwrap();
        let b = core
            .ai_integration_create("gemini_cli", "B", &listener::token_hash(&tb), &cells, legacy)
            .await
            .unwrap();
        let denied = |r: CmdResult<_>| matches!(r, Err(e) if e.code == "not_found");
        async fn plan(
            f: &crate::mcp::backend::tests::Fixture,
            id: &str,
            t: &str,
        ) -> CmdResult<Result<crate::mcp::clientconfig::Plan, &'static str>> {
            client_plan(&f.host.state, "/e", "gemini_cli", id, t).await
        }
        // An invented token, another integration's token, and a token that was regenerated away.
        assert!(denied(plan(&f, &a.id, "zmcp_made_up").await));
        assert!(denied(plan(&f, &a.id, &tb).await));
        core.ai_integration_set_token(&a.id, &listener::token_hash(&listener::new_token()))
            .await
            .unwrap();
        assert!(denied(plan(&f, &a.id, &ta).await));
        let _ = b;
    }
}
