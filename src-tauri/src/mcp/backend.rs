//! `CoreBackend`: `zeima_mcp::Backend` over the app's workspaces (the
//! personal one and the organizations'). Writes reuse the core's
//! transactional operations and finish with the same `changed()` path as the
//! Tauri commands, so the UI, tray and add-ons see MCP changes like any other.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use chrono_tz::Tz;
use zeima_core::locale::WeekStart;
use zeima_core::model::{
    Activity, ActivityInput, CostCenter, CostCenterInput, EntryInput, Project, ProjectInput, ProjectStatus,
    StartTimer, Tag, TagInput, Task, TaskFilter, TaskInput, TaskItem, TaskStatus, TimeEntry, TimerState,
};
use zeima_core::report::{ReportFilter, ReportGroup, ReportQuery};
use zeima_core::summary::Range;
use zeima_core::{CatalogueKind, CatalogueUsage};
use zeima_core::{Core, Error};
use zeima_mcp::types::*;
use zeima_mcp::{Backend, ToolError};

use super::orgrights;
use crate::events::DataKind;
use crate::state::AppState;

/// What the backend needs from the app: its state and the "something changed" path.
#[async_trait]
pub trait Host: Send + Sync + 'static {
    fn state(&self) -> &AppState;
    async fn changed(&self, kinds: &[DataKind]);
    /// The scope the account `user_id` has for `action` in organization `org_id` (`None`: the role does not
    /// have it), from the server's rules; `Err` when that cannot be confirmed (see `orgrights`).
    async fn org_scope(&self, user_id: &str, org_id: &str, action: &str)
        -> Result<Option<String>, ToolError>;
}

/// The running app.
pub struct AppHost(pub tauri::AppHandle);

#[async_trait]
impl Host for AppHost {
    fn state(&self) -> &AppState {
        use tauri::Manager;
        self.0.state::<AppState>().inner()
    }

    async fn changed(&self, kinds: &[DataKind]) {
        crate::commands::changed(&self.0, kinds).await;
    }

    async fn org_scope(
        &self,
        user_id: &str,
        org_id: &str,
        action: &str,
    ) -> Result<Option<String>, ToolError> {
        use tauri::Manager;
        let Some(rights) = self.0.try_state::<super::orgrights::OrgRights>() else {
            return Err(super::orgrights::unconfirmed());
        };
        rights
            .scope(
                &super::orgrights::ServerRights(self.0.clone()),
                user_id,
                org_id,
                action,
                std::time::Instant::now(),
            )
            .await
    }
}

pub struct CoreBackend<H: Host> {
    host: H,
    /// MCP timer changes (which can span workspaces) run one at a time.
    timer_lock: tokio::sync::Mutex<()>,
}

fn map_err(err: Error) -> ToolError {
    match err {
        Error::NotFound { entity, .. } => ToolError::not_found(format!("No such {entity}.")),
        Error::Validation { message, .. } => ToolError::invalid(message),
        Error::Conflict(message) => ToolError::conflict(message),
        other => {
            eprintln!("mcp: {other}");
            ToolError::internal("Zeima could not complete this request.")
        }
    }
}

struct Names {
    projects: HashMap<String, String>,
    activities: HashMap<String, String>,
    tags: HashMap<String, String>,
    tasks: HashMap<String, String>,
}

fn task_state(s: TaskStatus) -> TaskState {
    match s {
        TaskStatus::Todo => TaskState::Todo,
        TaskStatus::Progress => TaskState::Progress,
        TaskStatus::Paused => TaskState::Paused,
        TaskStatus::Done => TaskState::Done,
    }
}

fn task_status(s: TaskState) -> TaskStatus {
    match s {
        TaskState::Todo => TaskStatus::Todo,
        TaskState::Progress => TaskStatus::Progress,
        TaskState::Paused => TaskStatus::Paused,
        TaskState::Done => TaskStatus::Done,
    }
}

fn target_status(t: TaskTarget) -> TaskStatus {
    match t {
        TaskTarget::Todo => TaskStatus::Todo,
        TaskTarget::Done => TaskStatus::Done,
    }
}

impl<H: Host> CoreBackend<H> {
    pub fn new(host: H) -> Self {
        Self {
            host,
            timer_lock: tokio::sync::Mutex::new(()),
        }
    }

    fn state(&self) -> &AppState {
        self.host.state()
    }

    /// Every workspace on this device, with its core and display name.
    async fn workspaces(&self) -> Result<Vec<(WorkspaceInfo, Arc<Core>)>, ToolError> {
        let state = self.state();
        let names: HashMap<String, String> = state
            .core
            .workspaces()
            .await
            .map_err(map_err)?
            .into_iter()
            .map(|w| (w.id, w.name))
            .collect();
        let personal_id = state.core.ctx().workspace_id.clone();
        Ok(crate::workspaces::cores_of(&state.core)
            .await
            .into_iter()
            .map(|core| {
                let id = core.ctx().workspace_id.clone();
                let kind = if id == personal_id {
                    WorkspaceKind::Personal
                } else {
                    WorkspaceKind::Organization
                };
                let name = names.get(&id).cloned().unwrap_or_else(|| id.clone());
                (WorkspaceInfo { id, name, kind }, core)
            })
            .collect())
    }

    /// The role check of a catalogue write, repeated right before it (rights may change while the user decides).
    async fn check_org(&self, ws: &WorkspaceRef, need: OrgNeed) -> Result<(), ToolError> {
        if self.org_allows(ws, need).await? {
            Ok(())
        } else {
            Err(org_refused())
        }
    }

    async fn core_for(&self, ws: &WorkspaceRef) -> Result<Arc<Core>, ToolError> {
        self.workspaces()
            .await?
            .into_iter()
            .find(|(info, _)| info.id == ws.id)
            .map(|(_, core)| core)
            .ok_or_else(|| ToolError::not_found("This workspace is no longer available."))
    }

    async fn names(core: &Core) -> Result<Names, ToolError> {
        Ok(Names {
            projects: core
                .list_projects(true)
                .await
                .map_err(map_err)?
                .into_iter()
                .map(|p| (p.id, p.name))
                .collect(),
            activities: core
                .list_activities(true)
                .await
                .map_err(map_err)?
                .into_iter()
                .map(|a| (a.id, a.name))
                .collect(),
            tags: core
                .list_tags()
                .await
                .map_err(map_err)?
                .into_iter()
                .map(|t| (t.id, t.name))
                .collect(),
            tasks: core
                .list_tasks(TaskFilter {
                    include_archived: true,
                    ..TaskFilter::default()
                })
                .await
                .map_err(map_err)?
                .into_iter()
                .map(|t| (t.task.id, t.task.title))
                .collect(),
        })
    }

    fn entry_view(&self, e: &TimeEntry, ws: &WorkspaceRef, names: &Names) -> EntryView {
        EntryView {
            id: e.id.clone(),
            start_ms: e.start_at,
            end_ms: e.end_at,
            tz: e.tz.clone(),
            activity_id: e.activity_id.clone(),
            activity_name: e
                .activity_id
                .as_ref()
                .and_then(|id| names.activities.get(id).cloned()),
            project_id: e.project_id.clone(),
            project_name: e
                .project_id
                .as_ref()
                .and_then(|id| names.projects.get(id).cloned()),
            tag_ids: e.tag_ids.clone(),
            tag_names: e
                .tag_ids
                .iter()
                .filter_map(|id| names.tags.get(id).cloned())
                .collect(),
            task_id: e.task_id.clone(),
            task_title: e.task_id.as_ref().and_then(|id| names.tasks.get(id).cloned()),
            note: e.note.clone(),
            billable: e.billable,
            locked: e.locked,
            source: e.source.as_str().to_string(),
            updated_at: e.updated_at,
            workspace: ws.clone(),
        }
    }

    async fn view_of(&self, core: &Core, ws: &WorkspaceRef, e: &TimeEntry) -> Result<EntryView, ToolError> {
        Ok(self.entry_view(e, ws, &Self::names(core).await?))
    }

    async fn timer_view(&self, core: &Core, ws: &WorkspaceRef) -> Result<TimerView, ToolError> {
        let state = core.timer_state().await.map_err(map_err)?;
        let names = Self::names(core).await?;
        Ok(match state {
            TimerState::Idle => TimerView {
                status: TimerStatus::Idle,
                entry: None,
                paused_since_ms: None,
            },
            TimerState::Running { entry } => TimerView {
                status: TimerStatus::Running,
                entry: Some(self.entry_view(&entry, ws, &names)),
                paused_since_ms: None,
            },
            TimerState::Paused { pause, resume_entry } => TimerView {
                status: TimerStatus::Paused,
                entry: resume_entry.map(|e| self.entry_view(&e, ws, &names)),
                paused_since_ms: Some(pause.start_at),
            },
        })
    }

    /// Timers, entries and tasks move together (a timer changes its task's status and the other way round).
    async fn finish(&self) {
        self.host.changed(&[DataKind::Entry, DataKind::Task]).await;
    }

    async fn finish_task(&self) {
        self.host.changed(&[DataKind::Task, DataKind::Entry]).await;
    }

    /// A task an entry or timer is linked to must be a live, not archived task of this workspace.
    async fn ensure_task_usable(core: &Core, task_id: Option<&str>) -> Result<(), ToolError> {
        let Some(id) = task_id else { return Ok(()) };
        let item = core.get_task_item(id).await.map_err(|e| match e {
            Error::NotFound { .. } => ToolError::invalid(format!("Unknown taskId \"{id}\".")),
            other => map_err(other),
        })?;
        if item.archived {
            return Err(ToolError::invalid("This task is archived."));
        }
        Ok(())
    }

    async fn task_view(
        &self,
        core: &Core,
        ws: &WorkspaceRef,
        item: &TaskItem,
    ) -> Result<TaskView, ToolError> {
        let projects: HashMap<String, String> = core
            .list_projects(true)
            .await
            .map_err(map_err)?
            .into_iter()
            .map(|p| (p.id, p.name))
            .collect();
        let counts = core.task_entry_counts().await.map_err(map_err)?;
        Ok(Self::task_view_of(item, ws, &projects, &counts))
    }

    fn task_view_of(
        item: &TaskItem,
        ws: &WorkspaceRef,
        projects: &HashMap<String, String>,
        counts: &HashMap<String, i64>,
    ) -> TaskView {
        let t: &Task = &item.task;
        TaskView {
            id: t.id.clone(),
            title: t.title.clone(),
            notes: t.note.clone(),
            project_id: t.project_id.clone(),
            project_name: t.project_id.as_ref().and_then(|id| projects.get(id).cloned()),
            status: task_state(t.status),
            archived: item.archived,
            created_ms: t.created_at,
            completed_ms: t.completed_at,
            tracked_minutes: minutes(item.tracked_secs * 1000),
            entry_count: counts
                .get(&t.id)
                .copied()
                .and_then(|n| u32::try_from(n).ok())
                .unwrap_or(0),
            updated_at: t.updated_at,
            workspace: ws.clone(),
        }
    }
}

fn project_view(p: &Project) -> ProjectView {
    ProjectView {
        id: p.id.clone(),
        name: p.name.clone(),
        alias: p.alias.clone(),
        client: p.client.clone(),
        color: p.color.clone(),
        status: match p.status {
            ProjectStatus::Active => ProjectState::Active,
            ProjectStatus::Paused => ProjectState::Paused,
            ProjectStatus::Archived => ProjectState::Archived,
        },
        archived: p.status == ProjectStatus::Archived,
        billable_default: p.billable_default,
        parent_id: p.parent_id.clone(),
        cost_center_id: p.cost_center_id.clone(),
        updated_at: p.updated_at,
    }
}

fn project_status(s: ProjectState) -> ProjectStatus {
    match s {
        ProjectState::Active => ProjectStatus::Active,
        ProjectState::Paused => ProjectStatus::Paused,
        ProjectState::Archived => ProjectStatus::Archived,
    }
}

fn activity_view(a: &Activity) -> ActivityView {
    ActivityView {
        id: a.id.clone(),
        name: a.name.clone(),
        color: a.color.clone(),
        archived: a.archived,
        updated_at: a.updated_at,
    }
}

fn tag_view(t: &Tag) -> TagView {
    TagView {
        id: t.id.clone(),
        name: t.name.clone(),
        color: t.color.clone(),
        group: t.group_name.clone(),
        project_id: t.project_id.clone(),
        updated_at: t.updated_at,
    }
}

fn cost_center_view(c: &CostCenter) -> CostCenterView {
    CostCenterView {
        id: c.id.clone(),
        code: c.code.clone(),
        name: c.name.clone(),
        parent_id: c.parent_id.clone(),
        active: c.active,
        valid_from: c.valid_from.map(|d| d.format("%Y-%m-%d").to_string()),
        valid_to: c.valid_to.map(|d| d.format("%Y-%m-%d").to_string()),
        updated_at: c.updated_at,
    }
}

/// The colour the app's own dialogs give a new project, activity or tag: the first colour of the palette that no
/// existing item of that kind uses, else the palette colour at the item count (`nextColor` in `src/lib/colors.ts`).
pub(crate) fn next_color(used: &[String]) -> String {
    const PALETTE: [&str; 10] = [
        "#3b82f6", "#22c55e", "#f59e0b", "#ef4444", "#a855f7", "#06b6d4", "#ec4899", "#84cc16", "#f97316",
        "#64748b",
    ];
    PALETTE
        .iter()
        .find(|c| !used.iter().any(|u| u == *c))
        .unwrap_or(&PALETTE[used.len() % PALETTE.len()])
        .to_string()
}

fn org_refused() -> ToolError {
    ToolError::invalid(zeima_mcp::ORG_REFUSED)
}

/// The entry the timer is on (the running one, or the one a pause will resume).
fn subject(state: &TimerState) -> Option<String> {
    match state {
        TimerState::Idle => None,
        TimerState::Running { entry } => Some(entry.id.clone()),
        TimerState::Paused { pause, .. } => pause.resume_entry_id.clone(),
    }
}

fn minutes(ms: i64) -> i64 {
    (ms + 30_000).div_euclid(60_000)
}

#[async_trait]
impl<H: Host> Backend for CoreBackend<H> {
    async fn resolve_workspace(&self, requested: Option<&str>) -> Result<WorkspaceRef, ToolError> {
        let all = self.workspaces().await?;
        let wanted = match requested {
            Some(id) => id.to_string(),
            None => self.state().data().ctx().workspace_id.clone(),
        };
        match all.iter().find(|(w, _)| w.id == wanted) {
            Some((w, _)) => Ok(WorkspaceRef {
                id: w.id.clone(),
                name: w.name.clone(),
                shared: w.kind == WorkspaceKind::Organization,
            }),
            None => Err(ToolError::invalid(format!(
                "Unknown workspace \"{wanted}\". Valid ids: {}.",
                all.iter()
                    .map(|(w, _)| format!("{} ({})", w.id, w.name))
                    .collect::<Vec<_>>()
                    .join(", ")
            ))),
        }
    }

    async fn context(&self) -> Result<ContextView, ToolError> {
        let state = self.state();
        let all = self.workspaces().await?;
        let active = self.resolve_workspace(None).await?;
        let settings = state.settings();
        let week_start = match settings.formats().week_start {
            WeekStart::Sunday => "sunday",
            WeekStart::Saturday => "saturday",
            WeekStart::Monday | WeekStart::Auto => "monday",
        };
        Ok(ContextView {
            time_zone: state.core.default_tz(),
            week_start: week_start.to_string(),
            locale: settings
                .locale
                .clone()
                .or_else(|| Some(crate::settings::system_locale())),
            active_workspace: active,
            workspaces: all.into_iter().map(|(w, _)| w).collect(),
            timer: self.timer().await?,
        })
    }

    async fn list_projects(&self, ws: &WorkspaceRef, q: ListProjects) -> Result<Vec<ProjectView>, ToolError> {
        let core = self.core_for(ws).await?;
        let needle = q.query.as_ref().map(|s| s.to_lowercase());
        Ok(core
            .list_projects(q.include_archived)
            .await
            .map_err(map_err)?
            .into_iter()
            .filter(|p| {
                needle.as_ref().is_none_or(|n| {
                    p.name.to_lowercase().contains(n)
                        || p.client.as_ref().is_some_and(|c| c.to_lowercase().contains(n))
                        || p.alias.as_ref().is_some_and(|a| a.to_lowercase().contains(n))
                })
            })
            .map(|p| project_view(&p))
            .collect())
    }

    async fn list_activities(
        &self,
        ws: &WorkspaceRef,
        q: ListActivities,
    ) -> Result<Vec<ActivityView>, ToolError> {
        let core = self.core_for(ws).await?;
        Ok(core
            .list_activities(q.include_archived)
            .await
            .map_err(map_err)?
            .into_iter()
            .map(|a| activity_view(&a))
            .collect())
    }

    async fn list_tags(&self, ws: &WorkspaceRef) -> Result<Vec<TagView>, ToolError> {
        let core = self.core_for(ws).await?;
        Ok(core
            .list_tags()
            .await
            .map_err(map_err)?
            .into_iter()
            .map(|t| tag_view(&t))
            .collect())
    }

    async fn list_entries(&self, ws: &WorkspaceRef, q: EntryQuery) -> Result<Vec<EntryView>, ToolError> {
        let core = self.core_for(ws).await?;
        // `Core::list_entries` returns the signed-in person's own entries only (user_id of the handle), also in
        // an organization's workspace.
        let entries = core
            .list_entries(Range {
                from: q.from_ms,
                to: q.to_ms,
            })
            .await
            .map_err(map_err)?;
        let names = Self::names(&core).await?;
        let needle = q.query.as_ref().map(|s| s.to_lowercase());
        Ok(entries
            .iter()
            .filter(|e| {
                q.project_id
                    .as_ref()
                    .is_none_or(|p| e.project_id.as_ref() == Some(p))
            })
            .filter(|e| {
                q.activity_id
                    .as_ref()
                    .is_none_or(|a| e.activity_id.as_ref() == Some(a))
            })
            .filter(|e| q.tag_ids.is_empty() || e.tag_ids.iter().any(|t| q.tag_ids.contains(t)))
            .filter(|e| needle.as_ref().is_none_or(|n| e.note.to_lowercase().contains(n)))
            .map(|e| self.entry_view(e, ws, &names))
            .collect())
    }

    async fn get_entry(&self, ws: &WorkspaceRef, id: &str) -> Result<EntryView, ToolError> {
        let core = self.core_for(ws).await?;
        let entry = core.get_entry(id).await.map_err(map_err)?;
        self.view_of(&core, ws, &entry).await
    }

    async fn summarize(&self, ws: &WorkspaceRef, q: SummaryQuery) -> Result<SummaryData, ToolError> {
        let core = self.core_for(ws).await?;
        let group = match q.group_by {
            GroupBy::Project => ReportGroup::Project,
            GroupBy::Activity => ReportGroup::Activity,
            GroupBy::Tag => ReportGroup::Tag,
            GroupBy::Day => ReportGroup::Day,
        };
        let report = core
            .report(&ReportQuery {
                range: Range {
                    from: q.from_ms,
                    to: q.to_ms,
                },
                filter: ReportFilter {
                    project_ids: q.project_id.iter().map(|p| Some(p.clone())).collect(),
                    ..ReportFilter::default()
                },
                group_by: vec![group],
            })
            .await
            .map_err(map_err)?;
        let names = Self::names(&core).await?;
        let groups = report
            .rows
            .iter()
            .map(|row| {
                let (key, label) = match (&row.key, q.group_by) {
                    (None, _) => ("none".to_string(), "(none)".to_string()),
                    (Some(k), GroupBy::Project) => {
                        (k.clone(), names.projects.get(k).cloned().unwrap_or(k.clone()))
                    }
                    (Some(k), GroupBy::Activity) => {
                        (k.clone(), names.activities.get(k).cloned().unwrap_or(k.clone()))
                    }
                    (Some(k), GroupBy::Tag) => (k.clone(), names.tags.get(k).cloned().unwrap_or(k.clone())),
                    (Some(k), GroupBy::Day) => (k.clone(), k.clone()),
                };
                SummaryGroupData {
                    key,
                    label,
                    minutes: minutes(row.ms),
                    billable_minutes: minutes(row.billable_ms),
                }
            })
            .collect();
        Ok(SummaryData {
            total_minutes: minutes(report.total_ms),
            billable_minutes: minutes(report.billable_ms),
            groups,
        })
    }

    async fn timer(&self) -> Result<TimerView, ToolError> {
        let state = self.state();
        let core = crate::workspaces::running_core(state).await;
        let id = core.ctx().workspace_id.clone();
        let info = self
            .workspaces()
            .await?
            .into_iter()
            .find(|(w, _)| w.id == id)
            .map(|(w, _)| WorkspaceRef {
                id: w.id,
                name: w.name,
                shared: w.kind == WorkspaceKind::Organization,
            })
            .unwrap_or(WorkspaceRef {
                id: id.clone(),
                name: id,
                shared: core.ctx().shared,
            });
        self.timer_view(&core, &info).await
    }

    async fn start_timer(
        &self,
        ws: &WorkspaceRef,
        s: StartTimerArgs,
        expect_running: Option<&str>,
    ) -> Result<TimerView, ToolError> {
        let target = self.core_for(ws).await?;
        Self::ensure_task_usable(&target, s.task_id.as_deref()).await?;
        let _serial = self.timer_lock.lock().await;
        let start = StartTimer {
            activity_id: Some(s.activity_id),
            project_id: s.project_id,
            tag_ids: s.tag_ids,
            note: s.note,
            billable: s.billable,
            task_id: s.task_id,
            addon_fields: None,
        };
        // A start that cannot succeed here must not have stopped a timer elsewhere: check it first (nothing is
        // written). What remains is a race with another writer of the target between this check and the start
        // below; the timer lock only serializes MCP calls, and the stopped entry is then simply stopped.
        target.check_timer_start(start.clone()).await.map_err(map_err)?;
        // Only one timer runs at a time, across workspaces: first make sure that what runs in the other
        // workspaces is what the person was shown, then stop it, then start here. The target workspace's own
        // check runs in the transaction of the start.
        let mut to_stop = Vec::new();
        for (info, core) in self.workspaces().await? {
            if info.id == ws.id {
                continue;
            }
            let state = core.timer_state().await.map_err(map_err)?;
            if matches!(state, TimerState::Idle) {
                continue;
            }
            let running = subject(&state);
            if running.as_deref() != expect_running {
                return Err(ToolError::conflict("The timer changed in the meantime."));
            }
            to_stop.push((core, running));
        }
        for (core, running) in &to_stop {
            // Implicit: switching timers pauses the task, as in the app.
            core.stop_timer_expecting(Some(running.as_deref()), false)
                .await
                .map_err(map_err)?;
        }
        // Whatever ran elsewhere was just stopped, so here it is the entry that ran (if it ran here), else none.
        let expect_here = if to_stop.is_empty() { expect_running } else { None };
        let result = target.start_timer_expecting(start, Some(expect_here)).await;
        self.finish().await;
        result.map_err(map_err)?;
        self.timer_view(&target, ws).await
    }

    async fn stop_timer(
        &self,
        ws: &WorkspaceRef,
        expect_entry_id: Option<&str>,
    ) -> Result<Option<EntryView>, ToolError> {
        let core = self.core_for(ws).await?;
        let _serial = self.timer_lock.lock().await;
        let (_, stopped) = core
            .stop_timer_expecting(Some(expect_entry_id), true) // user-requested: completes the task
            .await
            .map_err(map_err)?;
        let Some(id) = stopped else {
            self.finish().await;
            return Ok(None);
        };
        self.finish().await;
        let entry = core.get_entry(&id).await.map_err(map_err)?;
        Ok(Some(self.view_of(&core, ws, &entry).await?))
    }

    async fn pause_timer(
        &self,
        ws: &WorkspaceRef,
        expect_entry_id: Option<&str>,
    ) -> Result<TimerView, ToolError> {
        let core = self.core_for(ws).await?;
        let _serial = self.timer_lock.lock().await;
        core.pause_timer_expecting(Some(expect_entry_id))
            .await
            .map_err(map_err)?;
        self.finish().await;
        self.timer_view(&core, ws).await
    }

    async fn resume_timer(
        &self,
        ws: &WorkspaceRef,
        expect_entry_id: Option<&str>,
    ) -> Result<TimerView, ToolError> {
        let core = self.core_for(ws).await?;
        let _serial = self.timer_lock.lock().await;
        // A resume starts a timer too: stop what runs in the other workspaces first, as the app's own commands do.
        crate::workspaces::stop_other_timers_of(self.state(), &core)
            .await
            .map_err(map_err)?;
        core.resume_timer_expecting(Some(expect_entry_id))
            .await
            .map_err(map_err)?;
        self.finish().await;
        self.timer_view(&core, ws).await
    }

    async fn create_entry(&self, ws: &WorkspaceRef, e: NewEntry) -> Result<EntryView, ToolError> {
        let core = self.core_for(ws).await?;
        Self::ensure_task_usable(&core, e.task_id.as_deref()).await?;
        let created = core
            .create_entry(EntryInput {
                activity_id: Some(e.activity_id),
                project_id: e.project_id,
                start_at: e.start_ms,
                end_at: Some(e.end_ms),
                tz: Some(core.default_tz()),
                note: e.note,
                billable: e.billable,
                tag_ids: e.tag_ids,
                cost_center_id: None,
                task_id: e.task_id,
                // Nothing is taken from add-ons' fields or references (as for entries from the web view).
                addon_fields: None,
            })
            .await;
        self.finish().await;
        let created = created.map_err(map_err)?;
        self.view_of(&core, ws, &created).await
    }

    async fn update_entry(
        &self,
        ws: &WorkspaceRef,
        id: &str,
        change: EntryChange,
        expect_updated_at: i64,
    ) -> Result<EntryView, ToolError> {
        let core = self.core_for(ws).await?;
        let current = core.get_entry(id).await.map_err(map_err)?;
        if current.locked {
            return Err(ToolError::invalid("This entry is locked."));
        }
        if current.updated_at != expect_updated_at {
            return Err(ToolError::conflict("The entry changed in the meantime."));
        }
        // An entry keeps a task it already has, even an archived one; a new one must be usable.
        let task_id = change.task_id.unwrap_or(current.task_id.clone());
        if task_id != current.task_id {
            Self::ensure_task_usable(&core, task_id.as_deref()).await?;
        }
        let input = EntryInput {
            activity_id: change.activity_id.or(current.activity_id.clone()),
            project_id: change.project_id.unwrap_or(current.project_id.clone()),
            start_at: change.start_ms.unwrap_or(current.start_at),
            end_at: change.end_ms.or(current.end_at),
            tz: Some(current.tz.clone()),
            note: change.note.unwrap_or(current.note.clone()),
            billable: Some(change.billable.unwrap_or(current.billable)),
            tag_ids: change.tag_ids.unwrap_or(current.tag_ids.clone()),
            cost_center_id: current.cost_center_id.clone(),
            task_id,
            // `None` keeps the entry's add-on fields.
            addon_fields: None,
        };
        // The check against `expect_updated_at` runs again in the transaction of the write.
        let updated = core.update_entry_checked(id, input, expect_updated_at).await;
        self.finish().await;
        let updated = updated.map_err(map_err)?;
        self.view_of(&core, ws, &updated).await
    }

    async fn delete_entries(
        &self,
        ws: &WorkspaceRef,
        entries: &[(String, i64)],
    ) -> Result<DeleteOut, ToolError> {
        let core = self.core_for(ws).await?;
        let result = core.delete_entries_checked(entries).await;
        if matches!(&result, Ok(r) if r.changed > 0) {
            self.finish().await;
        }
        let r = result.map_err(map_err)?;
        Ok(DeleteOut {
            deleted: r.changed,
            skipped_locked: r.skipped_locked,
        })
    }

    async fn list_tasks(&self, ws: &WorkspaceRef, q: ListTasks) -> Result<Vec<TaskView>, ToolError> {
        let core = self.core_for(ws).await?;
        let items = core
            .list_tasks(TaskFilter {
                project_ids: q.project_id.map(|p| vec![p]),
                statuses: q.status.map(|s| vec![task_status(s)]),
                assigned_to_me: false,
                include_archived: q.include_archived,
            })
            .await
            .map_err(map_err)?;
        let projects: HashMap<String, String> = core
            .list_projects(true)
            .await
            .map_err(map_err)?
            .into_iter()
            .map(|p| (p.id, p.name))
            .collect();
        let counts = core.task_entry_counts().await.map_err(map_err)?;
        Ok(items
            .iter()
            .map(|i| Self::task_view_of(i, ws, &projects, &counts))
            .collect())
    }

    async fn get_task(&self, ws: &WorkspaceRef, id: &str) -> Result<TaskView, ToolError> {
        let core = self.core_for(ws).await?;
        let item = core.get_task_item(id).await.map_err(map_err)?;
        self.task_view(&core, ws, &item).await
    }

    async fn create_task(&self, ws: &WorkspaceRef, t: NewTask) -> Result<TaskView, ToolError> {
        let core = self.core_for(ws).await?;
        let created = core
            .create_task(TaskInput {
                title: t.title,
                project_id: t.project_id,
                activity_id: None,
                status: target_status(t.status),
                due_date: None,
                estimate_minutes: None,
                assignee_ids: Vec::new(),
                tag_ids: Vec::new(),
                note: t.notes,
                archived_override: None,
            })
            .await;
        self.finish_task().await;
        let created = created.map_err(map_err)?;
        let item = core.get_task_item(&created.id).await.map_err(map_err)?;
        self.task_view(&core, ws, &item).await
    }

    async fn update_task(
        &self,
        ws: &WorkspaceRef,
        id: &str,
        change: TaskChange,
        expect_updated_at: i64,
    ) -> Result<TaskView, ToolError> {
        let core = self.core_for(ws).await?;
        // A timer change (completing or reopening stops the timer on the task) must not interleave with
        // another MCP timer action.
        let _serial = self.timer_lock.lock().await;
        let current = core.get_task(id).await.map_err(map_err)?;
        let input = TaskInput {
            title: change.title.unwrap_or(current.title.clone()),
            project_id: change.project_id.unwrap_or(current.project_id.clone()),
            activity_id: current.activity_id.clone(),
            status: change.status.map_or(current.status, target_status),
            due_date: current.due_date,
            estimate_minutes: current.estimate_minutes,
            assignee_ids: current.assignee_ids.clone(),
            tag_ids: current.tag_ids.clone(),
            note: change.notes.unwrap_or(current.note.clone()),
            archived_override: change.archived,
        };
        // The check against `expect_updated_at` runs in the transaction of the write.
        let updated = core
            .update_task_expecting(id, input, None, Some(expect_updated_at))
            .await;
        self.finish_task().await;
        let updated = updated.map_err(map_err)?;
        let item = core.get_task_item(&updated.id).await.map_err(map_err)?;
        self.task_view(&core, ws, &item).await
    }

    async fn delete_task(
        &self,
        ws: &WorkspaceRef,
        id: &str,
        expect_updated_at: i64,
    ) -> Result<(), ToolError> {
        let core = self.core_for(ws).await?;
        let result = core.delete_task_expecting(id, Some(expect_updated_at)).await;
        if result.is_ok() {
            self.host.changed(&[DataKind::Task]).await;
        }
        result.map_err(map_err)
    }

    async fn org_allows(&self, ws: &WorkspaceRef, need: OrgNeed) -> Result<bool, ToolError> {
        let core = self.core_for(ws).await?;
        if !core.ctx().shared {
            // A personal workspace: the person is its owner.
            return Ok(true);
        }
        let req = orgrights::requirement(&need);
        let Some(action) = req.action.as_deref() else {
            return Ok(true);
        };
        // The organization of the workspace; an org workspace without one is not usable for a change.
        let org_id = self
            .state()
            .core
            .workspaces()
            .await
            .map_err(map_err)?
            .into_iter()
            .find(|w| w.id == ws.id)
            .and_then(|w| w.org_id)
            .ok_or_else(orgrights::unconfirmed)?;
        let user = core.ctx().user_id.clone();
        let scope = self.host.org_scope(&user, &org_id, action).await?;
        let is_manager = match &need {
            OrgNeed::Write {
                what: CatalogueRes::Project,
                id: Some(id),
            } if req.manager_may => match core.get_project(id).await {
                Ok(p) => p.manager_id.as_deref() == Some(user.as_str()),
                Err(_) => false,
            },
            _ => false,
        };
        Ok(orgrights::allowed(&req, scope.as_deref(), is_manager))
    }

    async fn list_cost_centers(
        &self,
        ws: &WorkspaceRef,
        include_inactive: bool,
    ) -> Result<Vec<CostCenterView>, ToolError> {
        let core = self.core_for(ws).await?;
        Ok(core
            .list_cost_centers()
            .await
            .map_err(map_err)?
            .iter()
            .filter(|c| include_inactive || c.active)
            .map(cost_center_view)
            .collect())
    }

    async fn get_project(&self, ws: &WorkspaceRef, id: &str) -> Result<ProjectView, ToolError> {
        let core = self.core_for(ws).await?;
        Ok(project_view(&core.get_project(id).await.map_err(map_err)?))
    }

    async fn get_activity(&self, ws: &WorkspaceRef, id: &str) -> Result<ActivityView, ToolError> {
        let core = self.core_for(ws).await?;
        Ok(activity_view(&core.get_activity(id).await.map_err(map_err)?))
    }

    async fn get_tag(&self, ws: &WorkspaceRef, id: &str) -> Result<TagView, ToolError> {
        let core = self.core_for(ws).await?;
        Ok(tag_view(&core.get_tag(id).await.map_err(map_err)?))
    }

    async fn get_cost_center(&self, ws: &WorkspaceRef, id: &str) -> Result<CostCenterView, ToolError> {
        let core = self.core_for(ws).await?;
        Ok(cost_center_view(
            &core.get_cost_center(id).await.map_err(map_err)?,
        ))
    }

    async fn catalogue_usage(
        &self,
        ws: &WorkspaceRef,
        what: CatalogueRes,
        id: &str,
    ) -> Result<Usage, ToolError> {
        let core = self.core_for(ws).await?;
        let kind = match what {
            CatalogueRes::Project => CatalogueKind::Project,
            CatalogueRes::Activity => CatalogueKind::Activity,
            CatalogueRes::Tag => CatalogueKind::Tag,
            CatalogueRes::CostCenter => CatalogueKind::CostCenter,
        };
        let u: CatalogueUsage = core.catalogue_usage(kind, id).await.map_err(map_err)?;
        Ok(Usage {
            entries: u.entries,
            tasks: u.tasks,
            children: u.children,
            project_tags: u.project_tags,
            projects: u.projects,
            assignments: u.assignments,
        })
    }

    async fn create_project(&self, ws: &WorkspaceRef, p: NewProject) -> Result<ProjectView, ToolError> {
        self.check_org(
            ws,
            OrgNeed::Write {
                what: CatalogueRes::Project,
                id: None,
            },
        )
        .await?;
        let core = self.core_for(ws).await?;
        let color = match p.color {
            Some(c) => c,
            None => next_color(
                &core
                    .list_projects(true)
                    .await
                    .map_err(map_err)?
                    .into_iter()
                    .map(|p| p.color)
                    .collect::<Vec<_>>(),
            ),
        };
        // The defaults of the app's project dialog; what an AI client may not choose stays at them.
        let created = core
            .create_project(ProjectInput {
                name: p.name,
                alias: p.alias,
                color,
                parent_id: p.parent_id,
                client: p.client,
                budget_minutes: None,
                budget_period: zeima_core::model::BudgetPeriod::Total,
                budget_warn_pct: 80,
                billable_default: p.billable_default,
                status: match p.status {
                    ProjectStart::Active => ProjectStatus::Active,
                    ProjectStart::Paused => ProjectStatus::Paused,
                },
                cost_center_id: p.cost_center_id,
                visibility: Default::default(),
                manager_id: None,
                member_ids: Vec::new(),
            })
            .await;
        if created.is_ok() {
            self.host.changed(&[DataKind::Project]).await;
        }
        Ok(project_view(&created.map_err(map_err)?))
    }

    async fn update_project(
        &self,
        ws: &WorkspaceRef,
        id: &str,
        c: ProjectChange,
        expect_updated_at: i64,
    ) -> Result<ProjectView, ToolError> {
        self.check_org(
            ws,
            OrgNeed::Write {
                what: CatalogueRes::Project,
                id: Some(id.into()),
            },
        )
        .await?;
        let core = self.core_for(ws).await?;
        let cur = core.get_project(id).await.map_err(map_err)?;
        // Budget, visibility, manager and members are copied as stored: an AI client cannot change them. The
        // `expect_updated_at` check inside the write makes this read-merge-write safe.
        let input = ProjectInput {
            name: c.name.unwrap_or(cur.name),
            alias: c.alias.unwrap_or(cur.alias),
            color: c.color.unwrap_or(cur.color),
            parent_id: c.parent_id.unwrap_or(cur.parent_id),
            client: c.client.unwrap_or(cur.client),
            budget_minutes: cur.budget_minutes,
            budget_period: cur.budget_period,
            budget_warn_pct: cur.budget_warn_pct,
            billable_default: c.billable_default.unwrap_or(cur.billable_default),
            status: c.status.map_or(cur.status, project_status),
            cost_center_id: c.cost_center_id.unwrap_or(cur.cost_center_id),
            visibility: cur.visibility,
            manager_id: cur.manager_id,
            member_ids: cur.member_ids,
        };
        let updated = core
            .update_project_expecting(id, input, Some(expect_updated_at))
            .await;
        if updated.is_ok() {
            self.host.changed(&[DataKind::Project]).await;
        }
        Ok(project_view(&updated.map_err(map_err)?))
    }

    async fn delete_project(
        &self,
        ws: &WorkspaceRef,
        id: &str,
        expect_updated_at: i64,
        expect_project_tags: u32,
    ) -> Result<(), ToolError> {
        self.check_org(ws, OrgNeed::Delete(CatalogueRes::Project)).await?;
        let core = self.core_for(ws).await?;
        // The project's own tags go with it, and the server checks their delete right separately.
        let usage = core
            .catalogue_usage(CatalogueKind::Project, id)
            .await
            .map_err(map_err)?;
        if usage.project_tags > 0 {
            self.check_org(ws, OrgNeed::Delete(CatalogueRes::Tag)).await?;
        }
        // The tags that go with the project are the ones the person approved: the count is checked in the write.
        let result = core
            .delete_project_checked(id, Some(expect_updated_at), Some(expect_project_tags))
            .await;
        if result.is_ok() {
            self.host.changed(&[DataKind::Project, DataKind::Tag]).await;
        }
        result.map_err(map_err)
    }

    async fn create_activity(&self, ws: &WorkspaceRef, a: NewActivity) -> Result<ActivityView, ToolError> {
        self.check_org(
            ws,
            OrgNeed::Write {
                what: CatalogueRes::Activity,
                id: None,
            },
        )
        .await?;
        let core = self.core_for(ws).await?;
        let color = match a.color {
            Some(c) => c,
            None => next_color(
                &core
                    .list_activities(true)
                    .await
                    .map_err(map_err)?
                    .into_iter()
                    .map(|a| a.color)
                    .collect::<Vec<_>>(),
            ),
        };
        let created = core
            .create_activity(ActivityInput {
                name: a.name,
                color,
                archived: false,
            })
            .await;
        if created.is_ok() {
            self.host.changed(&[DataKind::Activity]).await;
        }
        Ok(activity_view(&created.map_err(map_err)?))
    }

    async fn update_activity(
        &self,
        ws: &WorkspaceRef,
        id: &str,
        c: ActivityChange,
        expect_updated_at: i64,
    ) -> Result<ActivityView, ToolError> {
        self.check_org(
            ws,
            OrgNeed::Write {
                what: CatalogueRes::Activity,
                id: Some(id.into()),
            },
        )
        .await?;
        let core = self.core_for(ws).await?;
        let cur = core.get_activity(id).await.map_err(map_err)?;
        let input = ActivityInput {
            name: c.name.unwrap_or(cur.name),
            color: c.color.unwrap_or(cur.color),
            archived: c.archived.unwrap_or(cur.archived),
        };
        let updated = core
            .update_activity_expecting(id, input, Some(expect_updated_at))
            .await;
        if updated.is_ok() {
            self.host.changed(&[DataKind::Activity]).await;
        }
        Ok(activity_view(&updated.map_err(map_err)?))
    }

    async fn delete_activity(
        &self,
        ws: &WorkspaceRef,
        id: &str,
        expect_updated_at: i64,
    ) -> Result<(), ToolError> {
        self.check_org(ws, OrgNeed::Delete(CatalogueRes::Activity))
            .await?;
        let core = self.core_for(ws).await?;
        let result = core.delete_activity_expecting(id, Some(expect_updated_at)).await;
        if result.is_ok() {
            self.host.changed(&[DataKind::Activity]).await;
        }
        result.map_err(map_err)
    }

    async fn create_tag(&self, ws: &WorkspaceRef, t: NewTag) -> Result<TagView, ToolError> {
        self.check_org(
            ws,
            OrgNeed::Write {
                what: CatalogueRes::Tag,
                id: None,
            },
        )
        .await?;
        let core = self.core_for(ws).await?;
        let color = match t.color {
            Some(c) => c,
            None => next_color(
                &core
                    .list_tags()
                    .await
                    .map_err(map_err)?
                    .into_iter()
                    .map(|t| t.color)
                    .collect::<Vec<_>>(),
            ),
        };
        let created = core
            .create_tag(TagInput {
                name: t.name,
                color,
                project_id: t.project_id,
                group_name: t.group,
            })
            .await;
        if created.is_ok() {
            self.host.changed(&[DataKind::Tag]).await;
        }
        Ok(tag_view(&created.map_err(map_err)?))
    }

    async fn update_tag(
        &self,
        ws: &WorkspaceRef,
        id: &str,
        c: TagChange,
        expect_updated_at: i64,
    ) -> Result<TagView, ToolError> {
        self.check_org(
            ws,
            OrgNeed::Write {
                what: CatalogueRes::Tag,
                id: Some(id.into()),
            },
        )
        .await?;
        let core = self.core_for(ws).await?;
        let cur = core.get_tag(id).await.map_err(map_err)?;
        let input = TagInput {
            name: c.name.unwrap_or(cur.name),
            color: c.color.unwrap_or(cur.color),
            // The scope of a tag cannot change.
            project_id: cur.project_id,
            group_name: c.group.unwrap_or(cur.group_name),
        };
        let updated = core
            .update_tag_expecting(id, input, Some(expect_updated_at))
            .await;
        if updated.is_ok() {
            self.host.changed(&[DataKind::Tag]).await;
        }
        Ok(tag_view(&updated.map_err(map_err)?))
    }

    async fn delete_tag(&self, ws: &WorkspaceRef, id: &str, expect_updated_at: i64) -> Result<(), ToolError> {
        self.check_org(ws, OrgNeed::Delete(CatalogueRes::Tag)).await?;
        let core = self.core_for(ws).await?;
        let result = core.delete_tag_expecting(id, Some(expect_updated_at)).await;
        if result.is_ok() {
            self.host.changed(&[DataKind::Tag, DataKind::Entry]).await;
        }
        result.map_err(map_err)
    }

    async fn create_cost_center(
        &self,
        ws: &WorkspaceRef,
        c: NewCostCenter,
    ) -> Result<CostCenterView, ToolError> {
        self.check_org(
            ws,
            OrgNeed::Write {
                what: CatalogueRes::CostCenter,
                id: None,
            },
        )
        .await?;
        let core = self.core_for(ws).await?;
        let created = core
            .save_cost_center(
                None,
                CostCenterInput {
                    code: c.code,
                    name: c.name,
                    parent_id: c.parent_id,
                    active: c.active,
                    valid_from: c.valid_from,
                    valid_to: c.valid_to,
                },
            )
            .await;
        if created.is_ok() {
            self.host.changed(&[DataKind::CostCenter]).await;
        }
        Ok(cost_center_view(&created.map_err(map_err)?))
    }

    async fn update_cost_center(
        &self,
        ws: &WorkspaceRef,
        id: &str,
        c: CostCenterChange,
        expect_updated_at: i64,
    ) -> Result<CostCenterView, ToolError> {
        self.check_org(
            ws,
            OrgNeed::Write {
                what: CatalogueRes::CostCenter,
                id: Some(id.into()),
            },
        )
        .await?;
        let core = self.core_for(ws).await?;
        let cur = core.get_cost_center(id).await.map_err(map_err)?;
        let input = CostCenterInput {
            code: c.code.unwrap_or(cur.code),
            name: c.name.unwrap_or(cur.name),
            parent_id: c.parent_id.unwrap_or(cur.parent_id),
            active: c.active.unwrap_or(cur.active),
            valid_from: c.valid_from.unwrap_or(cur.valid_from),
            valid_to: c.valid_to.unwrap_or(cur.valid_to),
        };
        let updated = core
            .save_cost_center_expecting(Some(id), input, Some(expect_updated_at))
            .await;
        if updated.is_ok() {
            self.host.changed(&[DataKind::CostCenter]).await;
        }
        Ok(cost_center_view(&updated.map_err(map_err)?))
    }

    async fn delete_cost_center(
        &self,
        ws: &WorkspaceRef,
        id: &str,
        expect_updated_at: i64,
    ) -> Result<(), ToolError> {
        self.check_org(ws, OrgNeed::Delete(CatalogueRes::CostCenter))
            .await?;
        let core = self.core_for(ws).await?;
        let result = core
            .delete_cost_center_expecting(id, Some(expect_updated_at))
            .await;
        if result.is_ok() {
            self.host.changed(&[DataKind::CostCenter]).await;
        }
        result.map_err(map_err)
    }

    fn zone(&self) -> Tz {
        self.state().core.tz().unwrap_or(Tz::UTC)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::{Arc, Mutex, RwLock};

    use zeima_core::clock::SystemClock;
    use zeima_core::model::ActivityInput;
    use zeima_mcp::ToolErrorKind;

    use super::*;
    use crate::settings::AppSettings;

    pub const ORG_WS: &str = "0192f000-0000-7000-8000-00000000a001";
    const ORG: &str = "0192f000-0000-7000-8000-00000000b001";
    const ME: &str = "0192f000-0000-7000-8000-00000000c001";

    pub struct TestHost {
        pub state: AppState,
        pub changes: Mutex<Vec<Vec<DataKind>>>,
        /// What the organization's role allows, `action -> scope`; `None`: the server cannot be reached.
        pub rights: Mutex<Option<HashMap<String, String>>>,
        /// Every `(user, org, action)` asked.
        pub rights_asked: Mutex<Vec<(String, String, String)>>,
    }

    impl TestHost {
        pub fn grant(&self, rights: &[(&str, &str)]) {
            *self.rights.lock().unwrap() = Some(
                rights
                    .iter()
                    .map(|(a, s)| (a.to_string(), s.to_string()))
                    .collect(),
            );
        }
    }

    #[async_trait]
    impl Host for TestHost {
        fn state(&self) -> &AppState {
            &self.state
        }
        async fn changed(&self, kinds: &[DataKind]) {
            self.changes.lock().unwrap().push(kinds.to_vec());
        }
        async fn org_scope(
            &self,
            user_id: &str,
            org_id: &str,
            action: &str,
        ) -> Result<Option<String>, ToolError> {
            self.rights_asked
                .lock()
                .unwrap()
                .push((user_id.into(), org_id.into(), action.into()));
            match &*self.rights.lock().unwrap() {
                Some(m) => Ok(m.get(action).cloned()),
                None => Err(crate::mcp::orgrights::unconfirmed()),
            }
        }
    }

    /// Lets tests keep a handle on the host that the backend owns.
    pub struct SharedHost(pub Arc<TestHost>);

    #[async_trait]
    impl Host for SharedHost {
        fn state(&self) -> &AppState {
            &self.0.state
        }
        async fn changed(&self, kinds: &[DataKind]) {
            self.0.changed(kinds).await;
        }
        async fn org_scope(
            &self,
            user_id: &str,
            org_id: &str,
            action: &str,
        ) -> Result<Option<String>, ToolError> {
            self.0.org_scope(user_id, org_id, action).await
        }
    }

    pub struct Fixture {
        pub host: Arc<TestHost>,
        pub backend: CoreBackend<SharedHost>,
        pub ws: WorkspaceRef,
        pub activity: String,
    }

    pub async fn fixture() -> Fixture {
        let core = Core::open_in_memory(Arc::new(SystemClock)).await.unwrap();
        let activity = core
            .create_activity(ActivityInput {
                name: "Work".into(),
                color: "#3b82f6".into(),
                archived: false,
            })
            .await
            .unwrap()
            .id;
        let work_settings = core.work_settings().await.unwrap();
        let host = Arc::new(TestHost {
            state: AppState {
                core: Arc::new(core),
                active: RwLock::new(None),
                settings: RwLock::new(AppSettings::default()),
                work_settings: RwLock::new(work_settings),
            },
            changes: Mutex::new(Vec::new()),
            rights: Mutex::new(Some(HashMap::new())),
            rights_asked: Mutex::new(Vec::new()),
        });
        let backend = CoreBackend::new(SharedHost(host.clone()));
        let ws = backend.resolve_workspace(None).await.unwrap();
        Fixture {
            host,
            backend,
            ws,
            activity,
        }
    }

    fn new_entry(f: &Fixture, start: i64, end: i64) -> NewEntry {
        NewEntry {
            activity_id: f.activity.clone(),
            project_id: None,
            start_ms: start,
            end_ms: end,
            note: "n".into(),
            tag_ids: vec![],
            billable: None,
            task_id: None,
        }
    }

    fn start_args(f: &Fixture) -> StartTimerArgs {
        StartTimerArgs {
            activity_id: f.activity.clone(),
            project_id: None,
            tag_ids: vec![],
            note: String::new(),
            billable: None,
            task_id: None,
        }
    }

    fn kind(r: Result<impl std::fmt::Debug, ToolError>) -> ToolErrorKind {
        r.unwrap_err().kind
    }

    const H: i64 = 3_600_000;

    #[tokio::test]
    async fn timer_contracts_hold_and_conflicts_change_nothing() {
        let f = fixture().await;
        let b = &f.backend;
        // Idle: a stale "running" expectation conflicts; `None` works.
        assert_eq!(
            kind(b.start_timer(&f.ws, start_args(&f), Some("ghost")).await),
            ToolErrorKind::Conflict
        );
        assert_eq!(
            kind(b.stop_timer(&f.ws, Some("ghost")).await),
            ToolErrorKind::Conflict
        );
        assert_eq!(b.stop_timer(&f.ws, None).await.unwrap(), None);
        let t = b.start_timer(&f.ws, start_args(&f), None).await.unwrap();
        assert_eq!(t.status, TimerStatus::Running);
        let id = t.entry.unwrap().id;
        // Running: `None` ("must be idle") and a wrong id conflict for all four actions, nothing changes.
        for wrong in [None, Some("other")] {
            assert_eq!(
                kind(b.start_timer(&f.ws, start_args(&f), wrong).await),
                ToolErrorKind::Conflict
            );
            assert_eq!(kind(b.stop_timer(&f.ws, wrong).await), ToolErrorKind::Conflict);
            assert_eq!(kind(b.pause_timer(&f.ws, wrong).await), ToolErrorKind::Conflict);
            assert_eq!(kind(b.resume_timer(&f.ws, wrong).await), ToolErrorKind::Conflict);
        }
        assert_eq!(b.timer().await.unwrap().entry.unwrap().id, id);
        let paused = b.pause_timer(&f.ws, Some(&id)).await.unwrap();
        assert_eq!(paused.status, TimerStatus::Paused);
        assert!(paused.paused_since_ms.is_some());
        assert_eq!(paused.entry.as_ref().map(|e| e.id.as_str()), Some(id.as_str()));
        assert_eq!(b.timer().await.unwrap().status, TimerStatus::Paused);
        let resumed = b.resume_timer(&f.ws, Some(&id)).await.unwrap();
        assert_eq!(resumed.status, TimerStatus::Running);
        let running = resumed.entry.unwrap();
        let stopped = b.stop_timer(&f.ws, Some(&running.id)).await.unwrap().unwrap();
        assert_eq!(stopped.id, running.id);
        assert!(stopped.end_ms.is_some());
        assert_eq!(b.timer().await.unwrap().status, TimerStatus::Idle);
        // Every change went through the app's `changed` path.
        assert!(f
            .host
            .changes
            .lock()
            .unwrap()
            .iter()
            .all(|k| k == &[DataKind::Entry, DataKind::Task]));
        assert!(f.host.changes.lock().unwrap().len() >= 5);
    }

    #[tokio::test]
    async fn start_stops_the_running_timer_of_another_workspace() {
        let f = fixture().await;
        let personal = f.host.state.core.clone();
        personal
            .adopt_org_workspace(ORG_WS, ORG, "Acme", ME, "Ada")
            .await
            .unwrap();
        personal
            .set_meta(crate::workspaces::ACCOUNT_USER_KEY, ME)
            .await
            .unwrap();
        let org = personal.scoped(ORG_WS, ME);
        let org_activity = org
            .create_activity(ActivityInput {
                name: "Org work".into(),
                color: "#3b82f6".into(),
                archived: false,
            })
            .await
            .unwrap()
            .id;
        let org_ws = f.backend.resolve_workspace(Some(ORG_WS)).await.unwrap();
        assert_eq!(org_ws.name, "Acme");
        let mut args = start_args(&f);
        args.activity_id = org_activity;
        let t = f.backend.start_timer(&org_ws, args, None).await.unwrap();
        let org_id = t.entry.unwrap().id;
        assert_eq!(
            f.backend.timer().await.unwrap().entry.unwrap().workspace.id,
            ORG_WS
        );
        // Starting in the personal workspace without knowing about the running org timer conflicts.
        assert_eq!(
            kind(f.backend.start_timer(&f.ws, start_args(&f), None).await),
            ToolErrorKind::Conflict
        );
        assert_eq!(f.backend.timer().await.unwrap().entry.unwrap().id, org_id);
        // The windows are shown that timer, not the active (personal) workspace's idle one.
        let shown = crate::commands::displayed_timer(&f.host.state).await.unwrap();
        assert!(matches!(shown, TimerState::Running { ref entry } if entry.id == org_id));
        // A start that cannot work here (unknown activity) does not stop the org timer first.
        let mut bad = start_args(&f);
        bad.activity_id = "missing".into();
        assert!(f.backend.start_timer(&f.ws, bad, Some(&org_id)).await.is_err());
        assert!(
            org.get_entry(&org_id).await.unwrap().end_at.is_none(),
            "still running"
        );
        // Knowing about it, the org timer is stopped and the personal one runs.
        let t = f
            .backend
            .start_timer(&f.ws, start_args(&f), Some(&org_id))
            .await
            .unwrap();
        assert_eq!(t.entry.unwrap().workspace.id, f.ws.id);
        assert!(org.get_entry(&org_id).await.unwrap().end_at.is_some());
    }

    #[tokio::test]
    async fn update_enforces_locked_and_updated_at() {
        let f = fixture().await;
        let now = chrono::Utc::now().timestamp_millis();
        let e = f
            .backend
            .create_entry(&f.ws, new_entry(&f, now - 3 * H, now - 2 * H))
            .await
            .unwrap();
        let change = || EntryChange {
            note: Some("changed".into()),
            ..Default::default()
        };
        assert_eq!(
            kind(
                f.backend
                    .update_entry(&f.ws, &e.id, change(), e.updated_at - 1)
                    .await
            ),
            ToolErrorKind::Conflict
        );
        assert_eq!(f.backend.get_entry(&f.ws, &e.id).await.unwrap().note, "n");
        sqlx::query("UPDATE time_entry SET locked = 1 WHERE id = ?")
            .bind(&e.id)
            .execute(f.host.state.core.pool())
            .await
            .unwrap();
        assert_eq!(
            kind(f.backend.update_entry(&f.ws, &e.id, change(), e.updated_at).await),
            ToolErrorKind::Invalid
        );
        sqlx::query("UPDATE time_entry SET locked = 0 WHERE id = ?")
            .bind(&e.id)
            .execute(f.host.state.core.pool())
            .await
            .unwrap();
        let updated = f
            .backend
            .update_entry(&f.ws, &e.id, change(), e.updated_at)
            .await
            .unwrap();
        assert_eq!((updated.note.as_str(), updated.start_ms), ("changed", e.start_ms));
        assert_eq!(updated.activity_name.as_deref(), Some("Work"));
    }

    #[tokio::test]
    async fn delete_is_all_or_nothing_and_never_deletes_locked() {
        let f = fixture().await;
        let now = chrono::Utc::now().timestamp_millis();
        let a = f
            .backend
            .create_entry(&f.ws, new_entry(&f, now - 6 * H, now - 5 * H))
            .await
            .unwrap();
        let b = f
            .backend
            .create_entry(&f.ws, new_entry(&f, now - 4 * H, now - 3 * H))
            .await
            .unwrap();
        let c = f
            .backend
            .create_entry(&f.ws, new_entry(&f, now - 2 * H, now - H))
            .await
            .unwrap();
        let before = f.host.changes.lock().unwrap().len();
        assert_eq!(
            kind(
                f.backend
                    .delete_entries(
                        &f.ws,
                        &[(a.id.clone(), a.updated_at), (b.id.clone(), b.updated_at + 1)]
                    )
                    .await
            ),
            ToolErrorKind::Conflict
        );
        assert_eq!(
            kind(
                f.backend
                    .delete_entries(&f.ws, &[(a.id.clone(), a.updated_at), ("gone".into(), 1)])
                    .await
            ),
            ToolErrorKind::Conflict
        );
        assert!(f.backend.get_entry(&f.ws, &a.id).await.is_ok());
        assert_eq!(
            f.host.changes.lock().unwrap().len(),
            before,
            "a refused delete changes nothing"
        );
        sqlx::query("UPDATE time_entry SET locked = 1 WHERE id = ?")
            .bind(&c.id)
            .execute(f.host.state.core.pool())
            .await
            .unwrap();
        let out = f
            .backend
            .delete_entries(
                &f.ws,
                &[
                    (a.id.clone(), a.updated_at),
                    (b.id.clone(), b.updated_at),
                    (c.id.clone(), 0),
                ],
            )
            .await
            .unwrap();
        assert_eq!((out.deleted, out.skipped_locked), (2, 1));
        assert_eq!(
            kind(f.backend.get_entry(&f.ws, &a.id).await),
            ToolErrorKind::NotFound
        );
        assert!(f.backend.get_entry(&f.ws, &c.id).await.is_ok());
        assert_eq!(f.host.changes.lock().unwrap().len(), before + 1);
    }

    #[tokio::test]
    async fn lists_summaries_and_names() {
        let f = fixture().await;
        let now = chrono::Utc::now().timestamp_millis();
        f.backend
            .create_entry(&f.ws, new_entry(&f, now - 4 * H, now - 3 * H))
            .await
            .unwrap();
        let q = EntryQuery {
            from_ms: now - 24 * H,
            to_ms: now,
            project_id: None,
            activity_id: None,
            tag_ids: vec![],
            query: Some("N".into()),
        };
        let list = f.backend.list_entries(&f.ws, q).await.unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].activity_name.as_deref(), Some("Work"));
        let sum = f
            .backend
            .summarize(
                &f.ws,
                SummaryQuery {
                    from_ms: now - 24 * H,
                    to_ms: now,
                    group_by: GroupBy::Activity,
                    project_id: None,
                },
            )
            .await
            .unwrap();
        assert_eq!(sum.total_minutes, 60);
        assert_eq!(sum.groups[0].label, "Work");
        let ctx = f.backend.context().await.unwrap();
        assert_eq!(ctx.workspaces.len(), 1);
        assert_eq!(ctx.active_workspace, f.ws);
        let err = f.backend.resolve_workspace(Some("nope")).await.unwrap_err();
        assert_eq!(err.kind, ToolErrorKind::Invalid);
        assert!(err.message.contains(&f.ws.id));
    }

    #[tokio::test]
    async fn in_an_organization_only_the_persons_own_entries_are_listed() {
        let f = fixture().await;
        let personal = f.host.state.core.clone();
        personal
            .adopt_org_workspace(ORG_WS, ORG, "Acme", ME, "Ada")
            .await
            .unwrap();
        personal
            .set_meta(crate::workspaces::ACCOUNT_USER_KEY, ME)
            .await
            .unwrap();
        let mine = personal.scoped(ORG_WS, ME);
        let other = "0192f000-0000-7000-8000-00000000c002";
        personal
            .adopt_org_workspace(ORG_WS, ORG, "Acme", other, "Bob")
            .await
            .unwrap();
        let colleague = personal.scoped(ORG_WS, other);
        let activity = mine
            .create_activity(ActivityInput {
                name: "Org work".into(),
                color: "#3b82f6".into(),
                archived: false,
            })
            .await
            .unwrap()
            .id;
        let now = chrono::Utc::now().timestamp_millis();
        let entry = |note: &str| EntryInput {
            activity_id: Some(activity.clone()),
            project_id: None,
            start_at: now - 3 * H,
            end_at: Some(now - 2 * H),
            tz: Some("UTC".into()),
            note: note.into(),
            billable: None,
            tag_ids: vec![],
            cost_center_id: None,
            task_id: None,
            addon_fields: None,
        };
        let own = mine.create_entry(entry("mine")).await.unwrap();
        let theirs = colleague.create_entry(entry("colleague")).await.unwrap();
        let org_ws = f.backend.resolve_workspace(Some(ORG_WS)).await.unwrap();
        let q = EntryQuery {
            from_ms: now - 24 * H,
            to_ms: now,
            project_id: None,
            activity_id: None,
            tag_ids: vec![],
            query: None,
        };
        let list = f.backend.list_entries(&org_ws, q.clone()).await.unwrap();
        assert_eq!(
            list.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
            [own.id.as_str()]
        );
        // Nor can a colleague's entry be read, changed or deleted by id.
        assert_eq!(
            kind(f.backend.get_entry(&org_ws, &theirs.id).await),
            ToolErrorKind::NotFound
        );
        assert_eq!(
            kind(
                f.backend
                    .delete_entries(&org_ws, &[(theirs.id.clone(), theirs.updated_at)])
                    .await
            ),
            ToolErrorKind::Conflict
        );
        assert!(colleague.get_entry(&theirs.id).await.is_ok());
    }

    // ---- Tasks ----

    fn new_task(title: &str) -> NewTask {
        NewTask {
            title: title.into(),
            notes: String::new(),
            project_id: None,
            status: TaskTarget::Todo,
        }
    }

    fn with_task(mut a: StartTimerArgs, task: &str) -> StartTimerArgs {
        a.task_id = Some(task.into());
        a
    }

    #[tokio::test]
    async fn list_activities_returns_the_catalogue_and_hides_archived_ones_by_default() {
        let f = fixture().await;
        let core = &f.host.state.core;
        let old = core
            .create_activity(ActivityInput {
                name: "Old".into(),
                color: "#3b82f6".into(),
                archived: true,
            })
            .await
            .unwrap();
        // The tasks of the app do not change the catalogue.
        f.backend.create_task(&f.ws, new_task("T")).await.unwrap();
        let q = |include_archived| ListActivities { include_archived };
        let live = f.backend.list_activities(&f.ws, q(false)).await.unwrap();
        assert_eq!(
            live,
            vec![ActivityView {
                id: f.activity.clone(),
                name: "Work".into(),
                color: "#3b82f6".into(),
                archived: false,
                updated_at: live[0].updated_at,
            }]
        );
        let all = f.backend.list_activities(&f.ws, q(true)).await.unwrap();
        assert_eq!(all.len(), 2);
        assert!(all.iter().any(|a| a.id == old.id && a.archived));
    }

    #[tokio::test]
    async fn tasks_are_created_updated_completed_reopened_and_archived() {
        let f = fixture().await;
        let b = &f.backend;
        let t = b
            .create_task(
                &f.ws,
                NewTask {
                    notes: "n1".into(),
                    ..new_task("Write docs")
                },
            )
            .await
            .unwrap();
        assert_eq!(
            (t.title.as_str(), t.notes.as_str(), t.status),
            ("Write docs", "n1", TaskState::Todo)
        );
        assert!(!t.archived && t.entry_count == 0 && t.completed_ms.is_none());
        assert!(f
            .host
            .changes
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains(&DataKind::Task));

        // Edit title and notes: status stays.
        let u = b
            .update_task(
                &f.ws,
                &t.id,
                TaskChange {
                    title: Some("Write the docs".into()),
                    notes: Some("n2".into()),
                    ..Default::default()
                },
                t.updated_at,
            )
            .await
            .unwrap();
        assert_eq!(
            (u.title.as_str(), u.notes.as_str(), u.status),
            ("Write the docs", "n2", TaskState::Todo)
        );
        // Complete, then reopen.
        let done = b
            .update_task(
                &f.ws,
                &t.id,
                TaskChange {
                    status: Some(TaskTarget::Done),
                    ..Default::default()
                },
                u.updated_at,
            )
            .await
            .unwrap();
        assert_eq!(done.status, TaskState::Done);
        assert!(done.completed_ms.is_some());
        let reopened = b
            .update_task(
                &f.ws,
                &t.id,
                TaskChange {
                    status: Some(TaskTarget::Todo),
                    ..Default::default()
                },
                done.updated_at,
            )
            .await
            .unwrap();
        assert_eq!(reopened.status, TaskState::Todo);
        assert!(reopened.completed_ms.is_none());
        // Archive hides it from the default list.
        let archived = b
            .update_task(
                &f.ws,
                &t.id,
                TaskChange {
                    archived: Some(true),
                    ..Default::default()
                },
                reopened.updated_at,
            )
            .await
            .unwrap();
        assert!(archived.archived);
        let q = |include_archived, status| ListTasks {
            status,
            project_id: None,
            include_archived,
        };
        assert!(b.list_tasks(&f.ws, q(false, None)).await.unwrap().is_empty());
        assert_eq!(b.list_tasks(&f.ws, q(true, None)).await.unwrap().len(), 1);
        assert!(b
            .list_tasks(&f.ws, q(true, Some(TaskState::Done)))
            .await
            .unwrap()
            .is_empty());
        assert_eq!(b.get_task(&f.ws, &t.id).await.unwrap().title, "Write the docs");
        assert_eq!(kind(b.get_task(&f.ws, "ghost").await), ToolErrorKind::NotFound);
        // A task created done.
        let d = b
            .create_task(
                &f.ws,
                NewTask {
                    status: TaskTarget::Done,
                    ..new_task("Finished")
                },
            )
            .await
            .unwrap();
        assert_eq!(d.status, TaskState::Done);
        // Bad input comes back as invalid, not internal.
        assert_eq!(
            kind(b.create_task(&f.ws, new_task("  ")).await),
            ToolErrorKind::Invalid
        );
    }

    #[tokio::test]
    async fn update_and_delete_task_check_updated_at_atomically() {
        let f = fixture().await;
        let b = &f.backend;
        let t = b.create_task(&f.ws, new_task("A")).await.unwrap();
        let rename = |n: &str| TaskChange {
            title: Some(n.into()),
            ..Default::default()
        };
        let stale = t.updated_at - 1;
        assert_eq!(
            kind(b.update_task(&f.ws, &t.id, rename("B"), stale).await),
            ToolErrorKind::Conflict
        );
        assert_eq!(
            kind(b.delete_task(&f.ws, &t.id, stale).await),
            ToolErrorKind::Conflict
        );
        assert_eq!(
            b.get_task(&f.ws, &t.id).await.unwrap().title,
            "A",
            "nothing changed"
        );
        let u = b
            .update_task(&f.ws, &t.id, rename("B"), t.updated_at)
            .await
            .unwrap();
        // The old stamp no longer matches.
        assert_eq!(
            kind(b.delete_task(&f.ws, &t.id, t.updated_at).await),
            ToolErrorKind::Conflict
        );
        b.delete_task(&f.ws, &t.id, u.updated_at).await.unwrap();
        assert_eq!(kind(b.get_task(&f.ws, &t.id).await), ToolErrorKind::NotFound);
    }

    #[tokio::test]
    async fn a_task_with_entries_cannot_be_deleted_and_an_entry_can_be_linked_and_unlinked() {
        let f = fixture().await;
        let b = &f.backend;
        let t = b.create_task(&f.ws, new_task("A")).await.unwrap();
        let e = b
            .create_entry(
                &f.ws,
                NewEntry {
                    task_id: Some(t.id.clone()),
                    ..new_entry(&f, 1_700_000_000_000, 1_700_000_000_000 + H)
                },
            )
            .await
            .unwrap();
        assert_eq!(
            (e.task_id.as_deref(), e.task_title.as_deref()),
            (Some(t.id.as_str()), Some("A"))
        );
        let t = b.get_task(&f.ws, &t.id).await.unwrap();
        assert_eq!((t.entry_count, t.tracked_minutes), (1, 60));
        assert_eq!(
            kind(b.delete_task(&f.ws, &t.id, t.updated_at).await),
            ToolErrorKind::Conflict
        );
        assert!(b.get_task(&f.ws, &t.id).await.is_ok());
        // get_entry and list_entries carry the task.
        assert_eq!(
            b.get_entry(&f.ws, &e.id).await.unwrap().task_title.as_deref(),
            Some("A")
        );
        // Unlink: the task can then be deleted.
        let unlinked = b
            .update_entry(
                &f.ws,
                &e.id,
                EntryChange {
                    task_id: Some(None),
                    ..Default::default()
                },
                e.updated_at,
            )
            .await
            .unwrap();
        assert_eq!(unlinked.task_id, None);
        b.delete_task(&f.ws, &t.id, t.updated_at).await.unwrap();
    }

    #[tokio::test]
    async fn entries_and_timers_only_link_live_unarchived_tasks_of_the_workspace() {
        let f = fixture().await;
        let b = &f.backend;
        let t = b.create_task(&f.ws, new_task("A")).await.unwrap();
        let archived = b
            .update_task(
                &f.ws,
                &t.id,
                TaskChange {
                    archived: Some(true),
                    ..Default::default()
                },
                t.updated_at,
            )
            .await
            .unwrap();
        for id in [archived.id.as_str(), "ghost"] {
            assert_eq!(
                kind(b.start_timer(&f.ws, with_task(start_args(&f), id), None).await),
                ToolErrorKind::Invalid,
                "{id}"
            );
            let e = NewEntry {
                task_id: Some(id.into()),
                ..new_entry(&f, 1_700_000_000_000, 1_700_000_000_000 + H)
            };
            assert_eq!(
                kind(b.create_entry(&f.ws, e).await),
                ToolErrorKind::Invalid,
                "{id}"
            );
        }
        assert_eq!(b.timer().await.unwrap().status, TimerStatus::Idle);
        let plain = b
            .create_entry(&f.ws, new_entry(&f, 1_700_000_000_000, 1_700_000_000_000 + H))
            .await
            .unwrap();
        assert_eq!(
            kind(
                b.update_entry(
                    &f.ws,
                    &plain.id,
                    EntryChange {
                        task_id: Some(Some(archived.id.clone())),
                        ..Default::default()
                    },
                    plain.updated_at,
                )
                .await
            ),
            ToolErrorKind::Invalid
        );
        assert_eq!(b.get_entry(&f.ws, &plain.id).await.unwrap().task_id, None);
    }

    #[tokio::test]
    async fn a_timer_on_a_task_puts_it_in_progress_and_an_explicit_mcp_stop_completes_it() {
        let f = fixture().await;
        let b = &f.backend;
        let t = b.create_task(&f.ws, new_task("A")).await.unwrap();
        let started = b
            .start_timer(&f.ws, with_task(start_args(&f), &t.id), None)
            .await
            .unwrap();
        let running = started.entry.unwrap();
        assert_eq!(running.task_id.as_deref(), Some(t.id.as_str()));
        assert_eq!(running.task_title.as_deref(), Some("A"));
        assert_eq!(
            b.get_task(&f.ws, &t.id).await.unwrap().status,
            TaskState::Progress
        );
        // Pausing the timer pauses the task, resuming restores it.
        b.pause_timer(&f.ws, Some(&running.id)).await.unwrap();
        assert_eq!(b.get_task(&f.ws, &t.id).await.unwrap().status, TaskState::Paused);
        let resumed = b
            .resume_timer(&f.ws, Some(&running.id))
            .await
            .unwrap()
            .entry
            .unwrap();
        assert_eq!(
            b.get_task(&f.ws, &t.id).await.unwrap().status,
            TaskState::Progress
        );
        // The MCP stop is the user's explicit one: the task is done.
        let stopped = b.stop_timer(&f.ws, Some(&resumed.id)).await.unwrap().unwrap();
        assert_eq!(stopped.task_id.as_deref(), Some(t.id.as_str()));
        let after = b.get_task(&f.ws, &t.id).await.unwrap();
        assert_eq!(after.status, TaskState::Done);
        assert!(after.completed_ms.is_some());
        assert_eq!(after.entry_count, 2, "pause and resume split the entry");
        // The UI is told about tasks and entries.
        assert!(f
            .host
            .changes
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .contains(&DataKind::Task));
    }

    #[tokio::test]
    async fn completing_a_task_stops_the_timer_running_on_it() {
        let f = fixture().await;
        let b = &f.backend;
        let t = b.create_task(&f.ws, new_task("A")).await.unwrap();
        b.start_timer(&f.ws, with_task(start_args(&f), &t.id), None)
            .await
            .unwrap();
        let t = b.get_task(&f.ws, &t.id).await.unwrap();
        let done = b
            .update_task(
                &f.ws,
                &t.id,
                TaskChange {
                    status: Some(TaskTarget::Done),
                    ..Default::default()
                },
                t.updated_at,
            )
            .await
            .unwrap();
        assert_eq!(done.status, TaskState::Done);
        assert_eq!(b.timer().await.unwrap().status, TimerStatus::Idle);
    }
}
