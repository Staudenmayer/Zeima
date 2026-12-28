//! Mobile stand-in for `mcp/`: there is no MCP server. Only what shared code names.

pub mod approvals {
    /// The payload of an event nothing emits here.
    #[derive(Debug, Clone, serde::Serialize, serde::Deserialize, specta::Type)]
    pub struct ApprovalRequest {}
}

pub mod orgrights {
    pub fn forget(_app: &tauri::AppHandle) {}
}
