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
    /// A `task_id` on start/create/update must name a live, non-archived task of `ws`: `invalid` otherwise
    /// (the shared layer checked it at preparation; the backend checks again).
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
    /// The tasks of a workspace, unpaged; sorting and paging happen in the shared layer. `archived` is the
    /// derived state (done for more than 7 days, or archived by hand).
    async fn list_tasks(&self, ws: &WorkspaceRef, q: ListTasks) -> Result<Vec<TaskView>, ToolError>;
    /// Unknown id: `ToolError::not_found`.
    async fn get_task(&self, ws: &WorkspaceRef, id: &str) -> Result<TaskView, ToolError>;
    /// `status: done` creates it completed. A task is never created in progress.
    async fn create_task(&self, ws: &WorkspaceRef, t: NewTask) -> Result<TaskView, ToolError>;
    /// Must fail with `conflict` if the stored `updated_at` differs from `expect_updated_at`, atomically
    /// with the write (nothing changes then). Completing or reopening moves the timer with the task as in
    /// the app: a timer running on it is stopped.
    async fn update_task(
        &self,
        ws: &WorkspaceRef,
        id: &str,
        change: TaskChange,
        expect_updated_at: i64,
    ) -> Result<TaskView, ToolError>;
    /// Must fail with `conflict` if the stored `updated_at` differs from `expect_updated_at`, or if the
    /// task has time entries (the app refuses that too); both checks atomic with the delete.
    async fn delete_task(&self, ws: &WorkspaceRef, id: &str, expect_updated_at: i64)
        -> Result<(), ToolError>;
    // ----- Catalogues (projects, activities, tags, cost centers). See docs/mcp-design.md §13.5. -----

    /// Whether the person's role in an organization's workspace allows `need` (always true in a personal
    /// workspace). `Err`: the role could not be confirmed (offline without a recent copy); callers treat it like
    /// a refusal. Write methods below check it again themselves: rights may change while the user decides.
    async fn org_allows(&self, ws: &WorkspaceRef, need: OrgNeed) -> Result<bool, ToolError>;
    async fn list_cost_centers(
        &self,
        ws: &WorkspaceRef,
        include_inactive: bool,
    ) -> Result<Vec<CostCenterView>, ToolError>;
    /// Unknown id: `ToolError::not_found`.
    async fn get_project(&self, ws: &WorkspaceRef, id: &str) -> Result<ProjectView, ToolError>;
    async fn get_activity(&self, ws: &WorkspaceRef, id: &str) -> Result<ActivityView, ToolError>;
    async fn get_tag(&self, ws: &WorkspaceRef, id: &str) -> Result<TagView, ToolError>;
    async fn get_cost_center(&self, ws: &WorkspaceRef, id: &str) -> Result<CostCenterView, ToolError>;
    /// What references the item (live rows). Unknown id: `not_found`.
    async fn catalogue_usage(
        &self,
        ws: &WorkspaceRef,
        what: CatalogueRes,
        id: &str,
    ) -> Result<Usage, ToolError>;
    async fn create_project(&self, ws: &WorkspaceRef, p: NewProject) -> Result<ProjectView, ToolError>;
    /// Must fail with `conflict` if the stored `updated_at` differs from `expect_updated_at`, atomically with
    /// the write. Fields a change cannot name (budget, visibility, manager, members) stay as stored.
    async fn update_project(
        &self,
        ws: &WorkspaceRef,
        id: &str,
        c: ProjectChange,
        expect_updated_at: i64,
    ) -> Result<ProjectView, ToolError>;
    /// Also deletes the project's own tags. `conflict` on a changed `updated_at`, when the number of its own tags
    /// is not `expect_project_tags` (the count the user approved), or when it has entries or sub-projects (all
    /// atomic with the delete).
    async fn delete_project(
        &self,
        ws: &WorkspaceRef,
        id: &str,
        expect_updated_at: i64,
        expect_project_tags: u32,
    ) -> Result<(), ToolError>;
    async fn create_activity(&self, ws: &WorkspaceRef, a: NewActivity) -> Result<ActivityView, ToolError>;
    async fn update_activity(
        &self,
        ws: &WorkspaceRef,
        id: &str,
        c: ActivityChange,
        expect_updated_at: i64,
    ) -> Result<ActivityView, ToolError>;
    async fn delete_activity(
        &self,
        ws: &WorkspaceRef,
        id: &str,
        expect_updated_at: i64,
    ) -> Result<(), ToolError>;
    async fn create_tag(&self, ws: &WorkspaceRef, t: NewTag) -> Result<TagView, ToolError>;
    async fn update_tag(
        &self,
        ws: &WorkspaceRef,
        id: &str,
        c: TagChange,
        expect_updated_at: i64,
    ) -> Result<TagView, ToolError>;
    async fn delete_tag(&self, ws: &WorkspaceRef, id: &str, expect_updated_at: i64) -> Result<(), ToolError>;
    async fn create_cost_center(
        &self,
        ws: &WorkspaceRef,
        c: NewCostCenter,
    ) -> Result<CostCenterView, ToolError>;
    async fn update_cost_center(
        &self,
        ws: &WorkspaceRef,
        id: &str,
        c: CostCenterChange,
        expect_updated_at: i64,
    ) -> Result<CostCenterView, ToolError>;
    async fn delete_cost_center(
        &self,
        ws: &WorkspaceRef,
        id: &str,
        expect_updated_at: i64,
    ) -> Result<(), ToolError>;
    /// Current time, epoch ms. Injected so tests control the clock.
    fn now_ms(&self) -> i64 {
        chrono::Utc::now().timestamp_millis()
    }
    /// The user's effective zone, used to parse naive local times.
    fn zone(&self) -> Tz;
}
