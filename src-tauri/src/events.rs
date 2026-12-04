//! Typed events from Rust to the webviews (exported to `src/bindings.ts`).

use serde::{Deserialize, Serialize};
use specta::Type;
use tauri_specta::Event;
use zeima_core::model::TimerState;

/// The timer started, stopped, paused or resumed.
#[derive(Debug, Clone, Serialize, Deserialize, Type, Event)]
pub struct TimerChanged(pub TimerState);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase")]
pub enum DataKind {
    Activity,
    Project,
    Tag,
    Entry,
    Task,
    Settings,
    CostCenter,
    /// Schedules, absences, holidays, balance corrections, work settings.
    Work,
    /// Auto-pause items or the morning check-in.
    Away,
    /// Addon timeline items (e.g. a calendar addon synced).
    Timeline,
}

/// Stored data changed; listeners reload what they show.
#[derive(Debug, Clone, Serialize, Deserialize, Type, Event)]
pub struct DataChanged {
    pub kinds: Vec<DataKind>,
}

/// The quick-switch window was opened and should reset its input.
#[derive(Debug, Clone, Serialize, Deserialize, Type, Event)]
pub struct QuickSwitchOpened;

/// Ask the main window to open a route (e.g. from the tray).
#[derive(Debug, Clone, Serialize, Deserialize, Type, Event)]
pub struct Navigate {
    pub path: String,
}

/// Pending prompts changed; the prompt window reloads.
#[derive(Debug, Clone, Serialize, Deserialize, Type, Event)]
pub struct PromptsChanged;

/// Somebody's presence in an organization changed.
#[derive(Debug, Clone, Serialize, Deserialize, Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct PresenceChanged {
    pub org_id: String,
}

/// A sync started or finished; the sync status in the UI refreshes.
#[derive(Debug, Clone, Serialize, Deserialize, Type, Event)]
pub struct SyncChanged;

/// An AI app asks for approval of an action (see `mcp/approvals.rs`).
#[derive(Debug, Clone, Serialize, Deserialize, Type, Event)]
pub struct McpApprovalRequested(pub crate::mcp::approvals::ApprovalRequest);

/// An approval request ended (answered, timed out, or its call went away).
#[derive(Debug, Clone, Serialize, Deserialize, Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct McpApprovalResolved {
    pub id: String,
    /// Requests still waiting.
    pub waiting: u32,
}

/// An AI integration connected, disconnected or did something; the activity list and "connected" state refresh.
#[derive(Debug, Clone, Serialize, Deserialize, Type, Event)]
#[serde(rename_all = "camelCase")]
pub struct McpActivity {
    pub integration_id: String,
}
