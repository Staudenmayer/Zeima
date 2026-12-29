//! Mobile stand-in for `tray.rs`: there is no tray, but the running timer has a notification.

use tauri::AppHandle;

#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Presence {
    Local,
    Offline,
    Online,
    Idle,
    Meeting,
}

pub fn set_presence(_app: &AppHandle, _presence: Presence) {}

pub async fn refresh(app: &AppHandle) {
    crate::timer_notice::refresh(app).await;
}
