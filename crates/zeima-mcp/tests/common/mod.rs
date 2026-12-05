#![allow(dead_code)]

use std::sync::Mutex;

use async_trait::async_trait;
use chrono_tz::Tz;
use zeima_mcp::types::*;
use zeima_mcp::*;

/// 2026-12-03T08:00:00Z, the fake clock.
pub const NOW_MS: i64 = 1_796_284_800_000;

fn check_expect(timer: &TimerView, expect: Option<&str>) -> Result<(), ToolError> {
    let current = timer.entry.as_ref().map(|e| e.id.as_str());
    if current != expect {
        return Err(ToolError::conflict("The timer changed."));
    }
    Ok(())
}

pub fn ws() -> WorkspaceRef {
    WorkspaceRef {
        id: "ws1".into(),
        name: "Personal".into(),
        shared: false,
    }
}

pub fn entry(id: &str, start_ms: i64, minutes: i64, note: &str) -> EntryView {
    EntryView {
        id: id.into(),
        start_ms,
        end_ms: Some(start_ms + minutes * 60_000),
        tz: "Europe/Berlin".into(),
        activity_id: Some("a1".into()),
        activity_name: Some("Dev".into()),
        project_id: Some("p1".into()),
        project_name: Some("Zeima".into()),
        tag_ids: vec![],
        tag_names: vec![],
        task_id: None,
        task_title: None,
        note: note.into(),
        billable: true,
        locked: false,
        source: "manual".into(),
        updated_at: 1000,
        workspace: ws(),
    }
}

pub fn task(id: &str, title: &str, created_ms: i64) -> TaskView {
    TaskView {
        id: id.into(),
        title: title.into(),
        notes: String::new(),
        project_id: None,
        project_name: None,
        status: TaskState::Todo,
        archived: false,
        created_ms,
        completed_ms: None,
        tracked_minutes: 0,
        entry_count: 0,
        updated_at: 500,
        workspace: ws(),
    }
}

/// In-memory backend that records every mutating call.
pub struct FakeBackend {
    pub entries: Mutex<Vec<EntryView>>,
    pub tasks: Mutex<Vec<TaskView>>,
    /// The task ids the last start/create call carried.
    pub task_args: Mutex<Vec<Option<String>>>,
    pub calls: Mutex<Vec<String>>,
    pub timer: Mutex<TimerView>,
    /// What `summarize` returns as groups.
    pub groups: Mutex<Vec<SummaryGroupData>>,
    pub projects: Mutex<Vec<ProjectView>>,
    pub activities: Mutex<Vec<ActivityView>>,
    pub tags: Mutex<Vec<TagView>>,
    pub cost_centers: Mutex<Vec<CostCenterView>>,
    /// Usage returned by `catalogue_usage`, by item id (default: unused).
    pub usage: Mutex<std::collections::HashMap<String, Usage>>,
    /// The role check: `Some(allowed)` answers every need, `None` fails ("could not confirm").
    pub org: Mutex<Option<bool>>,
    /// Every need `org_allows` was asked.
    pub org_asked: Mutex<Vec<OrgNeed>>,
}

pub fn project_view(id: &str, name: &str) -> ProjectView {
    ProjectView {
        id: id.into(),
        name: name.into(),
        alias: None,
        client: None,
        color: "#3b82f6".into(),
        status: ProjectState::Active,
        archived: false,
        billable_default: true,
        parent_id: None,
        cost_center_id: None,
        updated_at: 700,
    }
}

pub fn activity_view(id: &str, name: &str) -> ActivityView {
    ActivityView {
        id: id.into(),
        name: name.into(),
        color: "#22c55e".into(),
        archived: false,
        updated_at: 710,
    }
}

pub fn tag_view(id: &str, name: &str, project_id: Option<&str>) -> TagView {
    TagView {
        id: id.into(),
        name: name.into(),
        color: "#64748b".into(),
        group: None,
        project_id: project_id.map(Into::into),
        updated_at: 720,
    }
}

pub fn cost_center_view(id: &str, code: &str) -> CostCenterView {
    CostCenterView {
        id: id.into(),
        code: code.into(),
        name: format!("CC {code}"),
        parent_id: None,
        active: true,
        valid_from: None,
        valid_to: None,
        updated_at: 730,
    }
}

fn expect_eq(stored: i64, expect: i64) -> Result<(), ToolError> {
    if stored != expect {
        return Err(ToolError::conflict("changed"));
    }
    Ok(())
}

impl FakeBackend {
    pub fn new(entries: Vec<EntryView>) -> Self {
        Self {
            entries: Mutex::new(entries),
            tasks: Mutex::new(vec![task("k1", "Write docs", 100)]),
            task_args: Mutex::new(vec![]),
            calls: Mutex::new(vec![]),
            timer: Mutex::new(TimerView {
                status: TimerStatus::Idle,
                entry: None,
                paused_since_ms: None,
            }),
            groups: Mutex::new(vec![]),
            projects: Mutex::new(vec![project_view("p1", "Zeima")]),
            activities: Mutex::new(vec![activity_view("a1", "Dev")]),
            tags: Mutex::new(vec![tag_view("t1", "urgent", None)]),
            cost_centers: Mutex::new(vec![cost_center_view("c1", "100")]),
            usage: Mutex::new(Default::default()),
            org: Mutex::new(Some(true)),
            org_asked: Mutex::new(vec![]),
        }
    }
    pub fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
    fn log(&self, s: &str) {
        self.calls.lock().unwrap().push(s.to_string());
    }
    pub fn touch_task(&self, id: &str) {
        for t in self.tasks.lock().unwrap().iter_mut() {
            if t.id == id {
                t.updated_at += 1;
            }
        }
    }
    pub fn touch(&self, id: &str) {
        for e in self.entries.lock().unwrap().iter_mut() {
            if e.id == id {
                e.updated_at += 1;
            }
        }
    }
}

#[async_trait]
impl Backend for FakeBackend {
    async fn resolve_workspace(&self, requested: Option<&str>) -> Result<WorkspaceRef, ToolError> {
        match requested {
            None | Some("ws1") => Ok(ws()),
            Some(o) => Err(ToolError::invalid(format!(
                "Unknown workspace \"{o}\". Valid ids: ws1."
            ))),
        }
    }
    async fn context(&self) -> Result<ContextView, ToolError> {
        self.log("context");
        Ok(ContextView {
            time_zone: "Europe/Berlin".into(),
            week_start: "monday".into(),
            locale: Some("de-DE".into()),
            active_workspace: ws(),
            workspaces: vec![WorkspaceInfo {
                id: "ws1".into(),
                name: "Personal".into(),
                kind: WorkspaceKind::Personal,
            }],
            timer: self.timer.lock().unwrap().clone(),
        })
    }
    async fn list_projects(&self, _: &WorkspaceRef, q: ListProjects) -> Result<Vec<ProjectView>, ToolError> {
        self.log("list_projects");
        Ok(self
            .projects
            .lock()
            .unwrap()
            .iter()
            .filter(|p| q.include_archived || !p.archived)
            .cloned()
            .collect())
    }
    async fn list_activities(
        &self,
        _: &WorkspaceRef,
        q: ListActivities,
    ) -> Result<Vec<ActivityView>, ToolError> {
        self.log("list_activities");
        Ok(self
            .activities
            .lock()
            .unwrap()
            .iter()
            .filter(|a| q.include_archived || !a.archived)
            .cloned()
            .collect())
    }
    async fn list_tags(&self, _: &WorkspaceRef) -> Result<Vec<TagView>, ToolError> {
        self.log("list_tags");
        Ok(self.tags.lock().unwrap().clone())
    }
    async fn list_entries(&self, _: &WorkspaceRef, q: EntryQuery) -> Result<Vec<EntryView>, ToolError> {
        self.log("list_entries");
        Ok(self
            .entries
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e.start_ms >= q.from_ms && e.start_ms < q.to_ms)
            .cloned()
            .collect())
    }
    async fn get_entry(&self, _: &WorkspaceRef, id: &str) -> Result<EntryView, ToolError> {
        self.entries
            .lock()
            .unwrap()
            .iter()
            .find(|e| e.id == id)
            .cloned()
            .ok_or_else(|| ToolError::not_found(format!("No entry with id {id}.")))
    }
    async fn summarize(&self, _: &WorkspaceRef, _: SummaryQuery) -> Result<SummaryData, ToolError> {
        self.log("summarize");
        Ok(SummaryData {
            total_minutes: 90,
            billable_minutes: 60,
            groups: self.groups.lock().unwrap().clone(),
        })
    }
    async fn timer(&self) -> Result<TimerView, ToolError> {
        Ok(self.timer.lock().unwrap().clone())
    }
    async fn start_timer(
        &self,
        _: &WorkspaceRef,
        s: StartTimerArgs,
        expect_running: Option<&str>,
    ) -> Result<TimerView, ToolError> {
        let mut timer = self.timer.lock().unwrap();
        check_expect(&timer, expect_running)?;
        self.log("start_timer");
        self.task_args.lock().unwrap().push(s.task_id.clone());
        let mut e = entry("running", 1_000_000, 0, &s.note);
        e.task_id = s.task_id;
        e.end_ms = None;
        *timer = TimerView {
            status: TimerStatus::Running,
            entry: Some(e),
            paused_since_ms: None,
        };
        Ok(timer.clone())
    }
    async fn stop_timer(
        &self,
        _: &WorkspaceRef,
        expect: Option<&str>,
    ) -> Result<Option<EntryView>, ToolError> {
        let mut timer = self.timer.lock().unwrap();
        check_expect(&timer, expect)?;
        self.log("stop_timer");
        let stopped = timer.entry.take();
        timer.status = TimerStatus::Idle;
        Ok(stopped)
    }
    async fn pause_timer(&self, _: &WorkspaceRef, expect: Option<&str>) -> Result<TimerView, ToolError> {
        let mut timer = self.timer.lock().unwrap();
        check_expect(&timer, expect)?;
        self.log("pause_timer");
        timer.status = TimerStatus::Paused;
        Ok(timer.clone())
    }
    async fn resume_timer(&self, _: &WorkspaceRef, expect: Option<&str>) -> Result<TimerView, ToolError> {
        let mut timer = self.timer.lock().unwrap();
        check_expect(&timer, expect)?;
        self.log("resume_timer");
        timer.status = TimerStatus::Running;
        Ok(timer.clone())
    }
    async fn create_entry(&self, _: &WorkspaceRef, e: NewEntry) -> Result<EntryView, ToolError> {
        self.log("create_entry");
        self.task_args.lock().unwrap().push(e.task_id.clone());
        let v = entry("new1", e.start_ms, (e.end_ms - e.start_ms) / 60_000, &e.note);
        self.entries.lock().unwrap().push(v.clone());
        Ok(v)
    }
    async fn update_entry(
        &self,
        _: &WorkspaceRef,
        id: &str,
        change: EntryChange,
        expect_updated_at: i64,
    ) -> Result<EntryView, ToolError> {
        self.log("update_entry");
        let mut entries = self.entries.lock().unwrap();
        let e = entries
            .iter_mut()
            .find(|e| e.id == id)
            .ok_or_else(|| ToolError::not_found("missing"))?;
        if e.locked {
            return Err(ToolError::invalid("locked"));
        }
        if e.updated_at != expect_updated_at {
            return Err(ToolError::conflict("changed"));
        }
        if let Some(n) = change.note {
            e.note = n;
        }
        e.updated_at += 1;
        Ok(e.clone())
    }
    async fn delete_entries(
        &self,
        _: &WorkspaceRef,
        pairs: &[(String, i64)],
    ) -> Result<DeleteOut, ToolError> {
        let mut entries = self.entries.lock().unwrap();
        for (id, upd) in pairs {
            match entries.iter().find(|e| &e.id == id) {
                Some(e) if e.updated_at == *upd => {}
                _ => return Err(ToolError::conflict("changed")),
            }
        }
        self.log("delete_entries");
        let before = entries.len();
        let mut locked = 0;
        entries.retain(|e| {
            let hit = pairs.iter().any(|(id, _)| id == &e.id);
            if hit && e.locked {
                locked += 1;
                return true;
            }
            !hit
        });
        Ok(DeleteOut {
            deleted: (before - entries.len()) as u32,
            skipped_locked: locked,
        })
    }
    async fn list_tasks(&self, _: &WorkspaceRef, q: ListTasks) -> Result<Vec<TaskView>, ToolError> {
        self.log("list_tasks");
        Ok(self
            .tasks
            .lock()
            .unwrap()
            .iter()
            .filter(|t| q.include_archived || !t.archived)
            .filter(|t| q.status.is_none_or(|s| s == t.status))
            .filter(|t| {
                q.project_id
                    .as_ref()
                    .is_none_or(|p| t.project_id.as_ref() == Some(p))
            })
            .cloned()
            .collect())
    }
    async fn get_task(&self, _: &WorkspaceRef, id: &str) -> Result<TaskView, ToolError> {
        self.tasks
            .lock()
            .unwrap()
            .iter()
            .find(|t| t.id == id)
            .cloned()
            .ok_or_else(|| ToolError::not_found(format!("No task with id {id}.")))
    }
    async fn create_task(&self, _: &WorkspaceRef, t: NewTask) -> Result<TaskView, ToolError> {
        self.log("create_task");
        let mut v = task("k-new", &t.title, NOW_MS);
        v.notes = t.notes;
        v.status = match t.status {
            TaskTarget::Todo => TaskState::Todo,
            TaskTarget::Done => TaskState::Done,
        };
        self.tasks.lock().unwrap().push(v.clone());
        Ok(v)
    }
    async fn update_task(
        &self,
        _: &WorkspaceRef,
        id: &str,
        change: TaskChange,
        expect_updated_at: i64,
    ) -> Result<TaskView, ToolError> {
        let mut tasks = self.tasks.lock().unwrap();
        let t = tasks
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or_else(|| ToolError::not_found("missing"))?;
        if t.updated_at != expect_updated_at {
            return Err(ToolError::conflict("changed"));
        }
        self.log("update_task");
        if let Some(title) = change.title {
            t.title = title;
        }
        if let Some(n) = change.notes {
            t.notes = n;
        }
        if let Some(st) = change.status {
            t.status = match st {
                TaskTarget::Todo => TaskState::Todo,
                TaskTarget::Done => TaskState::Done,
            };
        }
        if let Some(a) = change.archived {
            t.archived = a;
        }
        t.updated_at += 1;
        Ok(t.clone())
    }
    async fn delete_task(&self, _: &WorkspaceRef, id: &str, expect_updated_at: i64) -> Result<(), ToolError> {
        let mut tasks = self.tasks.lock().unwrap();
        match tasks.iter().find(|t| t.id == id) {
            Some(t) if t.updated_at == expect_updated_at && t.entry_count == 0 => {}
            _ => return Err(ToolError::conflict("changed")),
        }
        self.log("delete_task");
        tasks.retain(|t| t.id != id);
        Ok(())
    }
    async fn org_allows(&self, _: &WorkspaceRef, need: OrgNeed) -> Result<bool, ToolError> {
        self.org_asked.lock().unwrap().push(need);
        self.org
            .lock()
            .unwrap()
            .ok_or_else(|| ToolError::invalid("Zeima could not confirm your role in the organization."))
    }
    async fn list_cost_centers(
        &self,
        _: &WorkspaceRef,
        inactive: bool,
    ) -> Result<Vec<CostCenterView>, ToolError> {
        self.log("list_cost_centers");
        Ok(self
            .cost_centers
            .lock()
            .unwrap()
            .iter()
            .filter(|c| inactive || c.active)
            .cloned()
            .collect())
    }
    async fn get_project(&self, _: &WorkspaceRef, id: &str) -> Result<ProjectView, ToolError> {
        let all = self.projects.lock().unwrap();
        all.iter()
            .find(|p| p.id == id)
            .cloned()
            .ok_or_else(|| ToolError::not_found("No such project."))
    }
    async fn get_activity(&self, _: &WorkspaceRef, id: &str) -> Result<ActivityView, ToolError> {
        let all = self.activities.lock().unwrap();
        all.iter()
            .find(|p| p.id == id)
            .cloned()
            .ok_or_else(|| ToolError::not_found("No such activity."))
    }
    async fn get_tag(&self, _: &WorkspaceRef, id: &str) -> Result<TagView, ToolError> {
        let all = self.tags.lock().unwrap();
        all.iter()
            .find(|p| p.id == id)
            .cloned()
            .ok_or_else(|| ToolError::not_found("No such tag."))
    }
    async fn get_cost_center(&self, _: &WorkspaceRef, id: &str) -> Result<CostCenterView, ToolError> {
        let all = self.cost_centers.lock().unwrap();
        all.iter()
            .find(|p| p.id == id)
            .cloned()
            .ok_or_else(|| ToolError::not_found("No such cost center."))
    }
    async fn catalogue_usage(
        &self,
        ws: &WorkspaceRef,
        what: CatalogueRes,
        id: &str,
    ) -> Result<Usage, ToolError> {
        match what {
            CatalogueRes::Project => self.get_project(ws, id).await.map(|_| ()),
            CatalogueRes::Activity => self.get_activity(ws, id).await.map(|_| ()),
            CatalogueRes::Tag => self.get_tag(ws, id).await.map(|_| ()),
            CatalogueRes::CostCenter => self.get_cost_center(ws, id).await.map(|_| ()),
        }?;
        let mut u = self.usage.lock().unwrap().get(id).copied().unwrap_or_default();
        if what == CatalogueRes::Project {
            u.project_tags = self
                .tags
                .lock()
                .unwrap()
                .iter()
                .filter(|t| t.project_id.as_deref() == Some(id))
                .count() as u32;
        }
        Ok(u)
    }
    async fn create_project(&self, _: &WorkspaceRef, p: NewProject) -> Result<ProjectView, ToolError> {
        self.log("create_project");
        let mut v = project_view("new-project", &p.name);
        v.alias = p.alias;
        v.client = p.client;
        v.color = p.color.unwrap_or_else(|| "#default".into());
        v.billable_default = p.billable_default;
        v.status = match p.status {
            ProjectStart::Active => ProjectState::Active,
            ProjectStart::Paused => ProjectState::Paused,
        };
        v.parent_id = p.parent_id;
        v.cost_center_id = p.cost_center_id;
        self.projects.lock().unwrap().push(v.clone());
        Ok(v)
    }
    async fn update_project(
        &self,
        _: &WorkspaceRef,
        id: &str,
        c: ProjectChange,
        expect: i64,
    ) -> Result<ProjectView, ToolError> {
        let mut all = self.projects.lock().unwrap();
        let p = all
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or_else(|| ToolError::not_found("missing"))?;
        expect_eq(p.updated_at, expect)?;
        self.log("update_project");
        if let Some(n) = c.name {
            p.name = n;
        }
        if let Some(a) = c.alias {
            p.alias = a;
        }
        if let Some(a) = c.client {
            p.client = a;
        }
        if let Some(a) = c.color {
            p.color = a;
        }
        if let Some(a) = c.billable_default {
            p.billable_default = a;
        }
        if let Some(st) = c.status {
            p.status = st;
            p.archived = st == ProjectState::Archived;
        }
        if let Some(a) = c.parent_id {
            p.parent_id = a;
        }
        if let Some(a) = c.cost_center_id {
            p.cost_center_id = a;
        }
        p.updated_at += 1;
        Ok(p.clone())
    }
    async fn delete_project(
        &self,
        _: &WorkspaceRef,
        id: &str,
        expect: i64,
        expect_tags: u32,
    ) -> Result<(), ToolError> {
        let mut all = self.projects.lock().unwrap();
        let p = all
            .iter()
            .find(|p| p.id == id)
            .ok_or_else(|| ToolError::not_found("missing"))?;
        expect_eq(p.updated_at, expect)?;
        let tags = self
            .tags
            .lock()
            .unwrap()
            .iter()
            .filter(|t| t.project_id.as_deref() == Some(id))
            .count() as i64;
        expect_eq(tags, i64::from(expect_tags))?;
        self.log("delete_project");
        all.retain(|p| p.id != id);
        self.tags
            .lock()
            .unwrap()
            .retain(|t| t.project_id.as_deref() != Some(id));
        Ok(())
    }
    async fn create_activity(&self, _: &WorkspaceRef, a: NewActivity) -> Result<ActivityView, ToolError> {
        self.log("create_activity");
        let mut v = activity_view("new-activity", &a.name);
        v.color = a.color.unwrap_or_else(|| "#default".into());
        self.activities.lock().unwrap().push(v.clone());
        Ok(v)
    }
    async fn update_activity(
        &self,
        _: &WorkspaceRef,
        id: &str,
        c: ActivityChange,
        expect: i64,
    ) -> Result<ActivityView, ToolError> {
        let mut all = self.activities.lock().unwrap();
        let a = all
            .iter_mut()
            .find(|a| a.id == id)
            .ok_or_else(|| ToolError::not_found("missing"))?;
        expect_eq(a.updated_at, expect)?;
        self.log("update_activity");
        if let Some(n) = c.name {
            a.name = n;
        }
        if let Some(n) = c.color {
            a.color = n;
        }
        if let Some(n) = c.archived {
            a.archived = n;
        }
        a.updated_at += 1;
        Ok(a.clone())
    }
    async fn delete_activity(&self, _: &WorkspaceRef, id: &str, expect: i64) -> Result<(), ToolError> {
        let mut all = self.activities.lock().unwrap();
        let a = all
            .iter()
            .find(|a| a.id == id)
            .ok_or_else(|| ToolError::not_found("missing"))?;
        expect_eq(a.updated_at, expect)?;
        self.log("delete_activity");
        all.retain(|a| a.id != id);
        Ok(())
    }
    async fn create_tag(&self, _: &WorkspaceRef, t: NewTag) -> Result<TagView, ToolError> {
        self.log("create_tag");
        let mut v = tag_view("new-tag", &t.name, t.project_id.as_deref());
        v.color = t.color.unwrap_or_else(|| "#default".into());
        v.group = t.group;
        self.tags.lock().unwrap().push(v.clone());
        Ok(v)
    }
    async fn update_tag(
        &self,
        _: &WorkspaceRef,
        id: &str,
        c: TagChange,
        expect: i64,
    ) -> Result<TagView, ToolError> {
        let mut all = self.tags.lock().unwrap();
        let t = all
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or_else(|| ToolError::not_found("missing"))?;
        expect_eq(t.updated_at, expect)?;
        self.log("update_tag");
        if let Some(n) = c.name {
            t.name = n;
        }
        if let Some(n) = c.color {
            t.color = n;
        }
        if let Some(n) = c.group {
            t.group = n;
        }
        t.updated_at += 1;
        Ok(t.clone())
    }
    async fn delete_tag(&self, _: &WorkspaceRef, id: &str, expect: i64) -> Result<(), ToolError> {
        let mut all = self.tags.lock().unwrap();
        let t = all
            .iter()
            .find(|t| t.id == id)
            .ok_or_else(|| ToolError::not_found("missing"))?;
        expect_eq(t.updated_at, expect)?;
        self.log("delete_tag");
        all.retain(|t| t.id != id);
        Ok(())
    }
    async fn create_cost_center(
        &self,
        _: &WorkspaceRef,
        c: NewCostCenter,
    ) -> Result<CostCenterView, ToolError> {
        self.log("create_cost_center");
        let mut v = cost_center_view("new-cc", &c.code);
        v.name = c.name;
        v.parent_id = c.parent_id;
        v.active = c.active;
        v.valid_from = c.valid_from.map(|d| d.to_string());
        v.valid_to = c.valid_to.map(|d| d.to_string());
        self.cost_centers.lock().unwrap().push(v.clone());
        Ok(v)
    }
    async fn update_cost_center(
        &self,
        _: &WorkspaceRef,
        id: &str,
        c: CostCenterChange,
        expect: i64,
    ) -> Result<CostCenterView, ToolError> {
        let mut all = self.cost_centers.lock().unwrap();
        let v = all
            .iter_mut()
            .find(|v| v.id == id)
            .ok_or_else(|| ToolError::not_found("missing"))?;
        expect_eq(v.updated_at, expect)?;
        self.log("update_cost_center");
        if let Some(n) = c.code {
            v.code = n;
        }
        if let Some(n) = c.name {
            v.name = n;
        }
        if let Some(n) = c.parent_id {
            v.parent_id = n;
        }
        if let Some(n) = c.active {
            v.active = n;
        }
        if let Some(n) = c.valid_from {
            v.valid_from = n.map(|d| d.to_string());
        }
        if let Some(n) = c.valid_to {
            v.valid_to = n.map(|d| d.to_string());
        }
        v.updated_at += 1;
        Ok(v.clone())
    }
    async fn delete_cost_center(&self, _: &WorkspaceRef, id: &str, expect: i64) -> Result<(), ToolError> {
        let mut all = self.cost_centers.lock().unwrap();
        let v = all
            .iter()
            .find(|v| v.id == id)
            .ok_or_else(|| ToolError::not_found("missing"))?;
        expect_eq(v.updated_at, expect)?;
        self.log("delete_cost_center");
        all.retain(|v| v.id != id);
        Ok(())
    }
    fn now_ms(&self) -> i64 {
        NOW_MS
    }
    fn zone(&self) -> Tz {
        chrono_tz::Europe::Berlin
    }
}

type Hook = Box<dyn Fn() + Send + Sync>;

/// Gate with a scripted answer; records checks and audit rows.
pub struct FakeGate {
    pub answer: Mutex<GateOutcome>,
    pub checked: Mutex<Vec<PendingOp>>,
    pub audit: Mutex<Vec<(&'static str, AuditOutcome, Vec<String>)>>,
    /// Runs after the answer is decided and before the call executes.
    pub after_check: Mutex<Option<Hook>>,
}

impl FakeGate {
    pub fn new(answer: GateOutcome) -> Self {
        Self {
            answer: Mutex::new(answer),
            checked: Mutex::new(vec![]),
            audit: Mutex::new(vec![]),
            after_check: Mutex::new(None),
        }
    }
    pub fn allow() -> Self {
        Self::new(GateOutcome::Proceed {
            asked: false,
            visible: ResourceSet::ALL,
        })
    }
    pub fn audit(&self) -> Vec<(&'static str, AuditOutcome, Vec<String>)> {
        self.audit.lock().unwrap().clone()
    }
}

#[async_trait]
impl Gate for FakeGate {
    async fn check(&self, op: &PendingOp) -> GateOutcome {
        self.checked.lock().unwrap().push(op.clone());
        if let Some(h) = self.after_check.lock().unwrap().as_ref() {
            h();
        }
        *self.answer.lock().unwrap()
    }
    async fn record(&self, op: &PendingOp, outcome: AuditOutcome, ids: &[String]) {
        self.audit.lock().unwrap().push((op.tool, outcome, ids.to_vec()));
    }
}

/// A gate that decides like the app: from a [`PolicyMatrix`], with `decide_all` over everything the call needs and
/// `visible` = readable resources plus those of the call. An `ask` is approved at once (`asked: true`) and
/// remembered in `asked`.
pub struct MatrixGate {
    pub matrix: Mutex<PolicyMatrix>,
    pub checked: Mutex<Vec<PendingOp>>,
    /// Tools whose call was `ask` (the person would have been prompted).
    pub asked: Mutex<Vec<&'static str>>,
    /// `(tool, outcome, resource, action)` per audit row.
    pub audit: Mutex<Vec<(&'static str, AuditOutcome, &'static str, &'static str)>>,
}

impl MatrixGate {
    pub fn new(matrix: PolicyMatrix) -> Self {
        Self {
            matrix: Mutex::new(matrix),
            checked: Mutex::new(vec![]),
            asked: Mutex::new(vec![]),
            audit: Mutex::new(vec![]),
        }
    }
    pub fn set(&self, matrix: PolicyMatrix) {
        *self.matrix.lock().unwrap() = matrix;
    }
    pub fn last(&self) -> PendingOp {
        self.checked.lock().unwrap().last().cloned().expect("a check")
    }
}

#[async_trait]
impl Gate for MatrixGate {
    async fn check(&self, op: &PendingOp) -> GateOutcome {
        self.checked.lock().unwrap().push(op.clone());
        let m = self.matrix.lock().unwrap().clone();
        let needs: Vec<Perm> = op.needs().collect();
        let visible = readable(&m, None).union(op.read_resources());
        match decide_all(&m, None, &needs) {
            Decision::Deny => GateOutcome::Denied {
                reason: DenyReason::Policy,
            },
            Decision::Allow => GateOutcome::Proceed {
                asked: false,
                visible,
            },
            Decision::Ask => {
                self.asked.lock().unwrap().push(op.tool);
                GateOutcome::Proceed { asked: true, visible }
            }
        }
    }
    async fn record(&self, op: &PendingOp, outcome: AuditOutcome, _: &[String]) {
        self.audit.lock().unwrap().push((
            op.tool,
            outcome,
            op.primary.resource.as_str(),
            op.primary.action.as_str(),
        ));
    }
}
