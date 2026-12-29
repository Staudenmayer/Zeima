//! Mobile stand-in for `registry.rs`: the same command names, so there is one command list and one
//! `bindings.ts`. Lists are empty, everything else is not available on this device.

use crate::commands::{CmdError, CmdResult};

#[tauri::command]
#[specta::specta]
pub async fn addon_registry() -> CmdResult<()> {
    Err(CmdError::unavailable())
}

#[tauri::command]
#[specta::specta]
pub async fn addon_registry_install() -> CmdResult<()> {
    Err(CmdError::unavailable())
}

#[tauri::command]
#[specta::specta]
pub async fn addon_rules() -> CmdResult<Vec<()>> {
    Ok(Vec::new())
}

pub fn forget_server_trust(_app: &tauri::AppHandle) {}
