//! The local MCP server: AI clients (Claude Code, ...) talk to the running
//! app over a local socket. See docs/mcp-design.md.
//!
//! - `endpoint`: where it listens
//! - `bridge`: `zeima --mcp-stdio`, the stdio side an AI client starts
//! - `listener`: accepts, authenticates by token, serves `zeima_mcp::ZeimaServer`
//! - `backend`: `CoreBackend`, the data access
//! - `approvals`: `DesktopGate`, policy, approval prompts, audit

pub mod approvals;
pub mod backend;
pub mod bridge;
#[cfg(test)]
mod catalogue_tests;
pub mod clientconfig;
pub mod endpoint;
pub mod listener;
pub mod orgrights;
#[cfg(all(test, unix))]
mod tests;

use std::sync::Arc;

use tauri::{AppHandle, Manager};
use tauri_plugin_notification::NotificationExt;
use tauri_specta::Event;

use crate::events::{McpActivity, McpApprovalRequested, McpApprovalResolved};
use crate::state::AppState;
use approvals::{ApprovalRequest, ApprovalUi, DesktopGate};
use backend::{AppHost, CoreBackend};
use listener::{ConnEvents, Conns, McpHost, Services};

pub type Gate = DesktopGate<TauriUi>;
pub type Backend = CoreBackend<AppHost>;

/// Managed app state of the MCP server.
pub struct Mcp {
    pub host: Arc<McpHost<Backend, Gate>>,
    pub gate: Arc<Gate>,
}

/// The desktop side of an approval: window, notification and events.
pub struct TauriUi {
    app: AppHandle,
}

impl ApprovalUi for TauriUi {
    fn requested(&self, request: &ApprovalRequest, _waiting: usize) {
        let _ = McpApprovalRequested(request.clone()).emit(&self.app);
        crate::windows::show_approval(&self.app);
        let _ = self
            .app
            .notification()
            .builder()
            .title("Zeima")
            .body(format!("{}: {}", request.integration_name, request.summary))
            .show();
    }

    fn resolved(&self, id: &str, waiting: usize) {
        let _ = McpApprovalResolved {
            id: id.to_string(),
            waiting: u32::try_from(waiting).unwrap_or(u32::MAX),
        }
        .emit(&self.app);
        if waiting == 0 {
            crate::windows::hide_approval(&self.app);
        }
    }

    fn activity(&self, integration_id: &str) {
        let _ = McpActivity {
            integration_id: integration_id.to_string(),
        }
        .emit(&self.app);
    }
}

impl ConnEvents for TauriUi {
    fn changed(&self, integration_id: &str) {
        self.activity(integration_id);
    }
}

/// Registers the MCP state and starts the listener if an integration exists.
pub fn start(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let state = app.state::<AppState>();
    let core = state.core.clone();
    let data_dir = crate::instance::data_dir(app)?;
    let endpoint = endpoint::endpoint(&data_dir, crate::instance::tag().as_deref())?;
    let ui = Arc::new(TauriUi { app: app.clone() });
    let gate = Arc::new(DesktopGate::new(core.clone(), ui.clone()));
    let svc = Services {
        core: core.clone(),
        backend: Arc::new(CoreBackend::new(AppHost(app.clone()))),
        gate: gate.clone(),
        conns: Arc::new(Conns::default()),
        events: ui,
    };
    app.manage(orgrights::OrgRights::new());
    let host = McpHost::new(svc, endpoint);
    app.manage(Mcp {
        host: host.clone(),
        gate,
    });
    tauri::async_runtime::spawn(async move {
        host.refresh().await;
    });
    Ok(())
}
