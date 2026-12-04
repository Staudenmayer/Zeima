//! `CoreBackend`: `zeima_mcp::Backend` over the app's workspaces (the
//! personal one and the organizations'). Writes reuse the core's
//! transactional operations and finish with the same `changed()` path as the
//! Tauri commands, so the UI, tray and add-ons see MCP changes like any other.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use chrono_tz::Tz;
use zeima_core::locale::WeekStart;
use zeima_core::model::{EntryInput, StartTimer, TimeEntry, TimerState};
use zeima_core::report::{ReportFilter, ReportGroup, ReportQuery};
use zeima_core::summary::Range;
use zeima_core::{Core, Error};
use zeima_mcp::types::*;
use zeima_mcp::{Backend, ToolError};

use crate::events::DataKind;
use crate::state::AppState;

/// What the backend needs from the app: its state and the "something changed" path.
#[async_trait]
pub trait Host: Send + Sync + 'static {
    fn state(&self) -> &AppState;
    async fn changed(&self, kinds: &[DataKind]);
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

    async fn finish(&self) {
        self.host.changed(&[DataKind::Entry]).await;
    }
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
            .map(|p| ProjectView {
                archived: p.status == zeima_core::model::ProjectStatus::Archived,
                id: p.id,
                name: p.name,
                client: p.client,
                billable_default: p.billable_default,
                color: Some(p.color),
            })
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
            .map(|a| ActivityView {
                id: a.id,
                name: a.name,
                archived: a.archived,
            })
            .collect())
    }

    async fn list_tags(&self, ws: &WorkspaceRef) -> Result<Vec<TagView>, ToolError> {
        let core = self.core_for(ws).await?;
        Ok(core
            .list_tags()
            .await
            .map_err(map_err)?
            .into_iter()
            .map(|t| TagView {
                id: t.id,
                name: t.name,
                group: t.group_name,
            })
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
            })
            .unwrap_or(WorkspaceRef {
                id: id.clone(),
                name: id,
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
        let _serial = self.timer_lock.lock().await;
        let start = StartTimer {
            activity_id: Some(s.activity_id),
            project_id: s.project_id,
            tag_ids: s.tag_ids,
            note: s.note,
            billable: s.billable,
            // Task fields are not exposed to MCP tools yet.
            task_id: None,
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
                task_id: None,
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
            // Keeps the entry's task.
            task_id: current.task_id.clone(),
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
    }

    #[async_trait]
    impl Host for TestHost {
        fn state(&self) -> &AppState {
            &self.state
        }
        async fn changed(&self, kinds: &[DataKind]) {
            self.changes.lock().unwrap().push(kinds.to_vec());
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
        }
    }

    fn start_args(f: &Fixture) -> StartTimerArgs {
        StartTimerArgs {
            activity_id: f.activity.clone(),
            project_id: None,
            tag_ids: vec![],
            note: String::new(),
            billable: None,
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
            .all(|k| k == &[DataKind::Entry]));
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
}
