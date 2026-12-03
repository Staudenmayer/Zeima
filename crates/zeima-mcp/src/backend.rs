//! Data access for the tools. No permission logic here: the server calls the
//! [`Gate`](crate::gate::Gate) first and only then the backend.

use async_trait::async_trait;
use chrono_tz::Tz;

use crate::error::ToolError;
use crate::types::*;

#[async_trait]
pub trait Backend: Send + Sync + 'static {
    /// Resolve the requested workspace id (or the active one) once per call.
    /// Unknown id: an `invalid` error that lists the valid ids.
    async fn resolve_workspace(&self, requested: Option<&str>) -> Result<WorkspaceRef, ToolError>;
    async fn context(&self) -> Result<ContextView, ToolError>;
    async fn list_projects(&self, ws: &WorkspaceRef, q: ListProjects) -> Result<Vec<ProjectView>, ToolError>;
    async fn list_activities(
        &self,
        ws: &WorkspaceRef,
        q: ListActivities,
    ) -> Result<Vec<ActivityView>, ToolError>;
    async fn list_tags(&self, ws: &WorkspaceRef) -> Result<Vec<TagView>, ToolError>;
    /// The whole range, unpaged; sorting and paging happen in the shared layer.
    /// Only the person's own entries.
    async fn list_entries(&self, ws: &WorkspaceRef, q: EntryQuery) -> Result<Vec<EntryView>, ToolError>;
    /// Unknown id: `ToolError::not_found`.
    async fn get_entry(&self, ws: &WorkspaceRef, id: &str) -> Result<EntryView, ToolError>;
    async fn summarize(&self, ws: &WorkspaceRef, q: SummaryQuery) -> Result<SummaryData, ToolError>;
    async fn timer(&self) -> Result<TimerView, ToolError>;
    /// Timer contract (start/stop/pause/resume): the user approved the timer
    /// state seen at preparation. `expect_*` is the id of the entry that was
    /// running then, or `None` if the timer was idle. The backend MUST compare
    /// it with the current timer state atomically with the action (same lock or
    /// transaction) and return `ToolError::conflict` on mismatch, changing
    /// nothing. `None` therefore means "must be idle".
    /// `start_timer` stops any running timer (`expect_running` names it).
    async fn start_timer(
        &self,
        ws: &WorkspaceRef,
        s: StartTimerArgs,
        expect_running: Option<&str>,
    ) -> Result<TimerView, ToolError>;
    /// Returns the stopped entry, `None` if nothing was running (idempotent;
    /// only when `expect_entry_id` is `None` and the timer is idle).
    async fn stop_timer(
        &self,
        ws: &WorkspaceRef,
        expect_entry_id: Option<&str>,
    ) -> Result<Option<EntryView>, ToolError>;
    async fn pause_timer(
        &self,
        ws: &WorkspaceRef,
        expect_entry_id: Option<&str>,
    ) -> Result<TimerView, ToolError>;
    async fn resume_timer(
        &self,
        ws: &WorkspaceRef,
        expect_entry_id: Option<&str>,
    ) -> Result<TimerView, ToolError>;
    async fn create_entry(&self, ws: &WorkspaceRef, e: NewEntry) -> Result<EntryView, ToolError>;
    /// Must fail with `conflict` if the stored `updated_at` differs from
    /// `expect_updated_at`, and with `invalid` if the entry is locked. Both
    /// checks must be atomic with the write; do not rely on `updated_at`
    /// bumps to detect locking.
    async fn update_entry(
        &self,
        ws: &WorkspaceRef,
        id: &str,
        change: EntryChange,
        expect_updated_at: i64,
    ) -> Result<EntryView, ToolError>;
    /// `entries` are `(id, expect_updated_at)` pairs the user approved. All
    /// pairs are checked atomically with the delete: if any entry's
    /// `updated_at` differs or it no longer exists, return
    /// `ToolError::conflict` and delete nothing. Locked entries are never
    /// deleted (enforced atomically, not via `updated_at`); count them in
    /// `skipped_locked`.
    async fn delete_entries(
        &self,
        ws: &WorkspaceRef,
        entries: &[(String, i64)],
    ) -> Result<DeleteOut, ToolError>;
    /// Current time, epoch ms. Injected so tests control the clock.
    fn now_ms(&self) -> i64 {
        chrono::Utc::now().timestamp_millis()
    }
    /// The user's effective zone, used to parse naive local times.
    fn zone(&self) -> Tz;
}
