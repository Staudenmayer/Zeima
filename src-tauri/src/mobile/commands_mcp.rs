//! Mobile stand-in for `commands_mcp.rs`: the same command names, so there is one command list and one
//! `bindings.ts`. Lists are empty, everything else is not available on this device.

use crate::commands::{CmdError, CmdResult};

#[tauri::command]
#[specta::specta]
pub async fn mcp_integration_list() -> CmdResult<Vec<()>> {
    Ok(Vec::new())
}

#[tauri::command]
#[specta::specta]
pub async fn mcp_audit_list() -> CmdResult<Vec<()>> {
    Ok(Vec::new())
}

#[tauri::command]
#[specta::specta]
pub async fn mcp_audit_clients() -> CmdResult<Vec<()>> {
    Ok(Vec::new())
}

#[tauri::command]
#[specta::specta]
pub async fn mcp_approval_pending() -> CmdResult<Vec<()>> {
    Ok(Vec::new())
}

#[tauri::command]
#[specta::specta]
pub async fn mcp_audit_count() -> CmdResult<u32> {
    Ok(0)
}

#[tauri::command]
#[specta::specta]
pub async fn mcp_status() -> CmdResult<()> {
    Err(CmdError::unavailable())
}

#[tauri::command]
#[specta::specta]
pub async fn mcp_integration_create() -> CmdResult<()> {
    Err(CmdError::unavailable())
}

#[tauri::command]
#[specta::specta]
pub async fn mcp_integration_rename() -> CmdResult<()> {
    Err(CmdError::unavailable())
}

#[tauri::command]
#[specta::specta]
pub async fn mcp_integration_set_policy() -> CmdResult<()> {
    Err(CmdError::unavailable())
}

#[tauri::command]
#[specta::specta]
pub async fn mcp_integration_apply_preset() -> CmdResult<()> {
    Err(CmdError::unavailable())
}

#[tauri::command]
#[specta::specta]
pub async fn mcp_integration_reset_always_allow() -> CmdResult<()> {
    Err(CmdError::unavailable())
}

#[tauri::command]
#[specta::specta]
pub async fn mcp_integration_regenerate() -> CmdResult<()> {
    Err(CmdError::unavailable())
}

#[tauri::command]
#[specta::specta]
pub async fn mcp_integration_delete() -> CmdResult<()> {
    Err(CmdError::unavailable())
}

#[tauri::command]
#[specta::specta]
pub async fn mcp_approval_answer() -> CmdResult<()> {
    Err(CmdError::unavailable())
}

#[tauri::command]
#[specta::specta]
pub async fn mcp_client_config_preview() -> CmdResult<()> {
    Err(CmdError::unavailable())
}

#[tauri::command]
#[specta::specta]
pub async fn mcp_client_config_write() -> CmdResult<()> {
    Err(CmdError::unavailable())
}
