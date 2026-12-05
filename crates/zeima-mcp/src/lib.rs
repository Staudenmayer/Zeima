//! Zeima MCP: tool surface, permission engine and rmcp server handler.
//!
//! No Tauri, no SQL. The app implements [`Backend`] (data) and [`Gate`]
//! (policy, approval, audit); [`ZeimaServer`] wires them to rmcp.
//!
//! rmcp findings (P0 verification, 2026-12):
//! - rmcp 3.12.1 (pinned exactly), features `server` only (pulls
//!   `transport-async-rw`, so any `AsyncRead + AsyncWrite` pair serves via
//!   `ServiceExt::serve`; the async-rw transport bounds line length, see
//!   `rmcp::transport::async_rw::DEFAULT_MAX_LINE_LENGTH`). `client` is a
//!   dev-dependency for the round-trip tests. `macros` is not used (D5).
//! - rmcp's schemars is 1.x, same as the workspace.
//! - `ServerHandler::call_tool` returns `CallToolResponse` (MRTR-aware);
//!   `CallToolResult::structured(value)` fills `structuredContent` and a text
//!   block with the same JSON. Most model types are `#[non_exhaustive]`: use
//!   their constructors.
//! - Default protocol is 2026-07-28; 2025-11-25 stays supported by rmcp.

pub mod backend;
pub mod category;
pub mod cursor;
pub mod error;
pub mod gate;
pub mod server;
pub mod time;
pub mod tools;
pub mod types;

pub use backend::Backend;
pub use category::{
    decide, decide_all, readable, Category, Decision, Perm, Policy, PolicyMatrix, PolicyPreset, Resource,
    ResourcePolicy, ResourceSet,
};
pub use error::{ToolError, ToolErrorKind};
pub use gate::{AuditOutcome, DenyReason, Gate, GateOutcome, OpDetail, PendingOp};
pub use server::{ConnCtx, Redact, ZeimaServer, ORG_REFUSED};
pub use tools::{registry, spec, ToolSpec};
