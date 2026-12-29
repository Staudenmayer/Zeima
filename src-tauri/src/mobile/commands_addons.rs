//! Mobile stand-in for `commands_addons.rs`: the same command names, so there is one command list and one
//! `bindings.ts`. Lists are empty, everything else is not available on this device.

use crate::commands::{CmdError, CmdResult};

#[tauri::command]
#[specta::specta]
pub async fn addon_list() -> CmdResult<Vec<()>> {
    Ok(Vec::new())
}

#[tauri::command]
#[specta::specta]
pub async fn addon_export_formats() -> CmdResult<Vec<()>> {
    Ok(Vec::new())
}

#[tauri::command]
#[specta::specta]
pub async fn addon_suggest() -> CmdResult<Vec<()>> {
    Ok(Vec::new())
}

#[tauri::command]
#[specta::specta]
pub async fn addon_oauth_config() -> CmdResult<Vec<()>> {
    Ok(Vec::new())
}

#[tauri::command]
#[specta::specta]
pub async fn addon_entry_fields() -> CmdResult<Vec<()>> {
    Ok(Vec::new())
}

#[tauri::command]
#[specta::specta]
pub async fn addon_field_search() -> CmdResult<Vec<()>> {
    Ok(Vec::new())
}

#[tauri::command]
#[specta::specta]
pub async fn addon_org_access() -> CmdResult<Vec<()>> {
    Ok(Vec::new())
}

#[tauri::command]
#[specta::specta]
pub async fn addon_timeline() -> CmdResult<Vec<()>> {
    Ok(Vec::new())
}

#[tauri::command]
#[specta::specta]
pub async fn addon_meeting_responses() -> CmdResult<Vec<()>> {
    Ok(Vec::new())
}

#[tauri::command]
#[specta::specta]
pub async fn addon_pick() -> CmdResult<()> {
    Err(CmdError::unavailable())
}

#[tauri::command]
#[specta::specta]
pub async fn addon_install() -> CmdResult<()> {
    Err(CmdError::unavailable())
}

#[tauri::command]
#[specta::specta]
pub async fn addon_set_enabled() -> CmdResult<()> {
    Err(CmdError::unavailable())
}

#[tauri::command]
#[specta::specta]
pub async fn addon_save_settings() -> CmdResult<()> {
    Err(CmdError::unavailable())
}

#[tauri::command]
#[specta::specta]
pub async fn addon_uninstall() -> CmdResult<()> {
    Err(CmdError::unavailable())
}

#[tauri::command]
#[specta::specta]
pub async fn report_export_addon() -> CmdResult<()> {
    Err(CmdError::unavailable())
}

#[tauri::command]
#[specta::specta]
pub async fn addon_oauth_connect() -> CmdResult<()> {
    Err(CmdError::unavailable())
}

#[tauri::command]
#[specta::specta]
pub async fn addon_oauth_cancel() -> CmdResult<()> {
    Err(CmdError::unavailable())
}

#[tauri::command]
#[specta::specta]
pub async fn addon_oauth_disconnect() -> CmdResult<()> {
    Err(CmdError::unavailable())
}

#[tauri::command]
#[specta::specta]
pub async fn addon_oauth_configure() -> CmdResult<()> {
    Err(CmdError::unavailable())
}

#[tauri::command]
#[specta::specta]
pub async fn addon_oauth_reset() -> CmdResult<()> {
    Err(CmdError::unavailable())
}

#[tauri::command]
#[specta::specta]
pub async fn addon_secret_set() -> CmdResult<()> {
    Err(CmdError::unavailable())
}

#[tauri::command]
#[specta::specta]
pub async fn addon_secret_clear() -> CmdResult<()> {
    Err(CmdError::unavailable())
}

#[tauri::command]
#[specta::specta]
pub async fn addon_org_allow() -> CmdResult<()> {
    Err(CmdError::unavailable())
}

#[tauri::command]
#[specta::specta]
pub async fn addon_org_revoke() -> CmdResult<()> {
    Err(CmdError::unavailable())
}
