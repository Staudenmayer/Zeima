//! Mobile stand-in for `windows.rs`: there is only the main window.

use tauri::{AppHandle, Manager};
use tauri_specta::Event;

use crate::events::Navigate;

pub const MAIN: &str = "main";

pub async fn show_main(app: &AppHandle, route: Option<&str>) {
    if let (Some(path), Some(_)) = (route, app.get_webview_window(MAIN)) {
        let _ = Navigate { path: path.into() }.emit_to(app, MAIN);
    }
}

/// No prompt window: the main window hears `PromptsChanged` with every change.
pub fn show_prompt(_app: &AppHandle) {}

pub fn hide_prompt(_app: &AppHandle) {}

#[allow(dead_code)]
pub fn show_approval(_app: &AppHandle) {}

#[allow(dead_code)]
pub fn hide_approval(_app: &AppHandle) {}
