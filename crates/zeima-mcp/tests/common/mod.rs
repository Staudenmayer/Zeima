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
        note: note.into(),
        billable: true,
        locked: false,
        source: "manual".into(),
        updated_at: 1000,
        workspace: ws(),
    }
}

/// In-memory backend that records every mutating call.
pub struct FakeBackend {
    pub entries: Mutex<Vec<EntryView>>,
    pub calls: Mutex<Vec<String>>,
    pub timer: Mutex<TimerView>,
}

impl FakeBackend {
    pub fn new(entries: Vec<EntryView>) -> Self {
        Self {
            entries: Mutex::new(entries),
            calls: Mutex::new(vec![]),
            timer: Mutex::new(TimerView {
                status: TimerStatus::Idle,
                entry: None,
                paused_since_ms: None,
            }),
        }
    }
    pub fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
    fn log(&self, s: &str) {
        self.calls.lock().unwrap().push(s.to_string());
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
    async fn list_projects(&self, _: &WorkspaceRef, _: ListProjects) -> Result<Vec<ProjectView>, ToolError> {
        self.log("list_projects");
        Ok(vec![ProjectView {
            id: "p1".into(),
            name: "Zeima".into(),
            client: None,
            archived: false,
            billable_default: true,
            color: None,
        }])
    }
    async fn list_activities(
        &self,
        _: &WorkspaceRef,
        _: ListActivities,
    ) -> Result<Vec<ActivityView>, ToolError> {
        self.log("list_activities");
        Ok(vec![ActivityView {
            id: "a1".into(),
            name: "Dev".into(),
            archived: false,
        }])
    }
    async fn list_tags(&self, _: &WorkspaceRef) -> Result<Vec<TagView>, ToolError> {
        self.log("list_tags");
        Ok(vec![TagView {
            id: "t1".into(),
            name: "urgent".into(),
            group: None,
        }])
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
            groups: vec![],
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
        let mut e = entry("running", 1_000_000, 0, &s.note);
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
        Self::new(GateOutcome::Proceed { asked: false })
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
