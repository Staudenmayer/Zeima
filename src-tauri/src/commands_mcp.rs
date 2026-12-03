//! Commands for the AI integrations settings and the approval window.

use serde::Serialize;
use specta::Type;
use tauri::State;
use zeima_core::AiAuditRow;
use zeima_mcp::{Decision, Policy};

use crate::commands::{CmdError, CmdResult};
use crate::mcp::approvals::{decision_str, policy_of, AnswerError, ApprovalAnswer, ApprovalRequest};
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
    pub policy: Policy,
    pub always_allow_write: bool,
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
    AiIntegrationView {
        connected: connected.contains(&i.id),
        policy: policy_stored(&i),
        id: i.id,
        name: i.name,
        client: i.client,
        always_allow_write: i.always_allow_write,
        created_at: i.created_at,
        last_used_at: i.last_used_at,
        revoked_at: i.revoked_at,
    }
}

/// The three stored decisions (without the "always allow" effect, which the flag shows).
fn policy_stored(i: &zeima_core::AiIntegration) -> Policy {
    let mut plain = i.clone();
    plain.always_allow_write = false;
    policy_of(&plain)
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

/// Creates an integration with the default policy (read allow, write ask, delete ask) and a new token.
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
    let created = state
        .core
        .ai_integration_create(client, &name, &listener::token_hash(&token))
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

#[tauri::command]
#[specta::specta]
pub async fn mcp_integration_set_policy(
    state: State<'_, AppState>,
    id: String,
    policy: Policy,
) -> CmdResult<()> {
    let d = |x: Decision| decision_str(x);
    Ok(state
        .core
        .ai_integration_set_policy(&id, d(policy.read), d(policy.write), d(policy.delete))
        .await?)
}

/// Replaces the token (the old one stops working, open connections close) and returns the new one, once.
#[tauri::command]
#[specta::specta]
pub async fn mcp_integration_rotate_token(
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

/// The integration's token stops working at once; open connections close and pending prompts are dropped.
#[tauri::command]
#[specta::specta]
pub async fn mcp_integration_revoke(
    state: State<'_, AppState>,
    mcp: State<'_, Mcp>,
    id: String,
) -> CmdResult<()> {
    state.core.ai_integration_revoke(&id).await?;
    mcp.host.conns().close_integration(&id);
    mcp.gate.withdraw_integration(&id);
    mcp.host.refresh().await;
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub async fn mcp_audit_list(
    state: State<'_, AppState>,
    integration_id: Option<String>,
    before: Option<f64>,
    limit: u32,
) -> CmdResult<Vec<AiAuditRow>> {
    Ok(state
        .core
        .ai_audit_list(integration_id.as_deref(), before.map(|b| b as i64), limit)
        .await?)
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
        let a = core
            .ai_integration_create("gemini_cli", "A", &listener::token_hash(&ta))
            .await
            .unwrap();
        let b = core
            .ai_integration_create("gemini_cli", "B", &listener::token_hash(&tb))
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
        // An invented token, another integration's token, and a token that was rotated away.
        assert!(denied(plan(&f, &a.id, "zmcp_made_up").await));
        assert!(denied(plan(&f, &a.id, &tb).await));
        core.ai_integration_set_token(&a.id, &listener::token_hash(&listener::new_token()))
            .await
            .unwrap();
        assert!(denied(plan(&f, &a.id, &ta).await));
        let _ = b;
    }
}
