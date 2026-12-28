//! Mobile stand-in for `updates.rs`: the app store updates the app.

use crate::commands::{CmdError, CmdResult};

#[tauri::command]
#[specta::specta]
pub async fn update_check() -> CmdResult<Option<()>> {
    Ok(None)
}

#[tauri::command]
#[specta::specta]
pub async fn update_install() -> CmdResult<()> {
    Err(CmdError::unavailable())
}
