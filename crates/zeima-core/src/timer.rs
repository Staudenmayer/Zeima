//! Timer engine: start / switch / stop / pause / resume.
//!
//! Each operation runs in one transaction with a single `now`, so switching
//! projects leaves no gap between the stopped and the started entry.

use sqlx::sqlite::SqliteRow;
use sqlx::{Row, Sqlite};

use crate::db::{Core, WriteTx};
use crate::model::{EntryInput, EntrySource, Pause, PauseKind, Project, StartTimer, TimeEntry, TimerState};
use crate::repo::{
    check_entry_activity, complete_task, fetch_entry, fetch_running, insert_entry, live_task_id,
    mark_started, new_entry, pause_if_progress, update_entry_row,
};
use crate::{Error, Result};

macro_rules! pause_columns {
    () => {
        "id, workspace_id, user_id, start_at, end_at, kind, resume_entry_id, followup_entry_id, \
         applied, accepted, created_at, updated_at"
    };
}

fn pause_from_row(r: &SqliteRow) -> Result<Pause> {
    Ok(Pause {
        id: r.try_get("id")?,
        workspace_id: r.try_get("workspace_id")?,
        user_id: r.try_get("user_id")?,
        start_at: r.try_get("start_at")?,
        end_at: r.try_get("end_at")?,
        kind: r.try_get::<String, _>("kind")?.parse()?,
        resume_entry_id: r.try_get("resume_entry_id")?,
        followup_entry_id: r.try_get("followup_entry_id")?,
        applied: r.try_get("applied")?,
        accepted: r.try_get("accepted")?,
        created_at: r.try_get("created_at")?,
        updated_at: r.try_get("updated_at")?,
    })
}

async fn fetch_open_pause<'e, E>(executor: E, workspace_id: &str, user_id: &str) -> Result<Option<Pause>>
where
    E: sqlx::Executor<'e, Database = Sqlite>,
{
    let row = sqlx::query(concat!(
        "SELECT ",
        pause_columns!(),
        " FROM pause WHERE workspace_id = ? AND user_id = ? AND end_at IS NULL AND deleted_at IS NULL"
    ))
    .bind(workspace_id)
    .bind(user_id)
    .fetch_optional(executor)
    .await?;
    row.as_ref().map(pause_from_row).transpose()
}

pub(crate) async fn fetch_pause(
    conn: &mut sqlx::SqliteConnection,
    workspace_id: &str,
    user_id: &str,
    id: &str,
) -> Result<Pause> {
    let row = sqlx::query(concat!(
        "SELECT ",
        pause_columns!(),
        " FROM pause WHERE id = ? AND workspace_id = ? AND user_id = ? AND deleted_at IS NULL"
    ))
    .bind(id)
    .bind(workspace_id)
    .bind(user_id)
    .fetch_optional(conn)
    .await?
    .ok_or_else(|| Error::NotFound {
        entity: "pause",
        id: id.to_string(),
    })?;
    pause_from_row(&row)
}

/// Auto-pauses waiting for a decision.
pub(crate) async fn list_pending_pauses<'e, E>(
    executor: E,
    workspace_id: &str,
    user_id: &str,
) -> Result<Vec<Pause>>
where
    E: sqlx::Executor<'e, Database = Sqlite>,
{
    let rows = sqlx::query(concat!(
        "SELECT ",
        pause_columns!(),
        " FROM pause WHERE workspace_id = ? AND user_id = ? AND accepted IS NULL AND kind != 'manual' AND deleted_at IS NULL
          ORDER BY start_at"
    ))
    .bind(workspace_id)
    .bind(user_id)
    .fetch_all(executor)
    .await?;
    rows.iter().map(pause_from_row).collect()
}

pub(crate) async fn insert_pause(tx: &mut WriteTx<'_>, p: &Pause) -> Result<()> {
    let s = tx.stamp();
    let inserted = sqlx::query(
        "INSERT INTO pause (id, workspace_id, user_id, start_at, end_at, kind, resume_entry_id,
            followup_entry_id, applied, accepted, created_at, updated_at, hlc, origin_device)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&p.id)
    .bind(&p.workspace_id)
    .bind(&p.user_id)
    .bind(p.start_at)
    .bind(p.end_at)
    .bind(p.kind.as_str())
    .bind(&p.resume_entry_id)
    .bind(&p.followup_entry_id)
    .bind(p.applied)
    .bind(p.accepted)
    .bind(p.created_at)
    .bind(p.updated_at)
    .bind(&s.hlc)
    .bind(&s.device)
    .execute(tx.conn())
    .await;
    if let Err(err) = inserted {
        return Err(open_pause_conflict(tx, err).await);
    }
    tx.log_upsert("pause", &p.id, &s, p).await
}

/// A unique-index violation on the open pause. The index is per user, so the open pause may belong to
/// another workspace of the same account; say so when this workspace has none.
async fn open_pause_conflict(tx: &mut WriteTx<'_>, err: sqlx::Error) -> Error {
    match &err {
        sqlx::Error::Database(db) if db.is_unique_violation() => {
            let ws = tx.ctx().workspace_id.clone();
            let user = tx.ctx().user_id.clone();
            let here: std::result::Result<Option<i64>, sqlx::Error> = sqlx::query_scalar(
                "SELECT 1 FROM pause
                 WHERE workspace_id = ? AND user_id = ? AND end_at IS NULL AND deleted_at IS NULL",
            )
            .bind(ws)
            .bind(user)
            .fetch_optional(tx.conn())
            .await;
            match here {
                Ok(None) => Error::Conflict(
                    "A pause is already open in another workspace. End it there, then try again.".into(),
                ),
                _ => Error::Conflict("A pause is already open.".into()),
            }
        }
        _ => Error::Db(err),
    }
}

pub(crate) async fn update_pause(tx: &mut WriteTx<'_>, p: &Pause) -> Result<()> {
    let s = tx.stamp();
    let p = Pause {
        updated_at: s.now,
        ..p.clone()
    };
    let ws = tx.ctx().workspace_id.clone();
    let done = sqlx::query(
        "UPDATE pause SET start_at = ?, end_at = ?, followup_entry_id = ?, applied = ?, accepted = ?,
            updated_at = ?, hlc = ?, origin_device = ?
         WHERE id = ? AND user_id = ? AND workspace_id = ?",
    )
    .bind(p.start_at)
    .bind(p.end_at)
    .bind(&p.followup_entry_id)
    .bind(p.applied)
    .bind(p.accepted)
    .bind(p.updated_at)
    .bind(&s.hlc)
    .bind(&s.device)
    .bind(&p.id)
    .bind(&p.user_id)
    .bind(&ws)
    .execute(tx.conn())
    .await?;
    if done.rows_affected() == 0 {
        return Err(Error::NotFound {
            entity: "pause",
            id: p.id.clone(),
        });
    }
    tx.log_upsert("pause", &p.id, &s, &p).await
}

impl Core {
    pub async fn timer_state(&self) -> Result<TimerState> {
        let user = &self.ctx().user_id;
        if let Some(entry) = fetch_running(self.pool(), &self.ctx().workspace_id, user).await? {
            return Ok(TimerState::Running { entry });
        }
        if let Some(pause) = fetch_open_pause(self.pool(), &self.ctx().workspace_id, user).await? {
            let resume_entry = match &pause.resume_entry_id {
                Some(id) => fetch_entry(self.pool(), &self.ctx().workspace_id, user, id)
                    .await
                    .ok(),
                None => None,
            };
            return Ok(TimerState::Paused { pause, resume_entry });
        }
        Ok(TimerState::Idle)
    }

    /// Starts tracking. A running entry is stopped and an open pause is
    /// closed at the same instant. An activity is required.
    pub async fn start_timer(&self, start: StartTimer) -> Result<TimerState> {
        self.start_timer_expecting(start, None).await
    }

    /// [`Core::start_timer`] that first checks, in the same transaction, that
    /// the timer is still as it was shown: `expect` is the id of the running
    /// entry (`Some(None)`: none is running). A mismatch is a conflict and
    /// nothing changes.
    pub async fn start_timer_expecting(
        &self,
        start: StartTimer,
        expect: Option<Option<&str>>,
    ) -> Result<TimerState> {
        let mut tx = self.begin().await?;
        check_expected(&mut tx, expect).await?;
        check_entry_activity(&mut tx, start.activity_id.as_deref(), None).await?;
        stop_running(&mut tx, false).await?;
        close_pause(&mut tx).await?;
        start_entry(&mut tx, start).await?;
        tx.commit().await?;
        self.timer_state().await
    }

    /// Runs what [`Core::start_timer`] would do, validation included (activity, project, tags, policy), and rolls it
    /// back: nothing is written. For a caller that must not stop another timer before it knows the start works.
    pub async fn check_timer_start(&self, start: StartTimer) -> Result<()> {
        let mut tx = self.begin().await?;
        check_entry_activity(&mut tx, start.activity_id.as_deref(), None).await?;
        stop_running(&mut tx, false).await?;
        close_pause(&mut tx).await?;
        start_entry(&mut tx, start).await?;
        // Dropped without commit: rolled back, and the queued events are never published.
        Ok(())
    }

    /// Whether `running` is what resuming the paused entry `earlier` created: a pause that remembers `earlier`
    /// ended at the instant `running` started, and `running` is the same work. (Starting something else also ends a
    /// pause at that instant.)
    pub async fn resumed_from(&self, running: &TimeEntry, earlier: &str) -> Result<bool> {
        let user = &self.ctx().user_id;
        let workspace = &self.ctx().workspace_id;
        let closed: Option<i64> = sqlx::query_scalar(
            "SELECT 1 FROM pause WHERE workspace_id = ? AND user_id = ? AND resume_entry_id = ? AND end_at = ?
             AND deleted_at IS NULL LIMIT 1",
        )
        .bind(workspace)
        .bind(user)
        .bind(earlier)
        .bind(running.start_at)
        .fetch_optional(self.pool())
        .await?;
        if closed.is_none() {
            return Ok(false);
        }
        let before = fetch_entry(self.pool(), workspace, user, earlier).await?;
        Ok(before.activity_id == running.activity_id
            && before.project_id == running.project_id
            && before.note == running.note
            && before.task_id == running.task_id)
    }

    /// Stops tracking as an implicit side effect (idle stop, switching to another timer): the entry's task is
    /// paused, not finished.
    pub async fn stop_timer(&self) -> Result<TimerState> {
        Ok(self.stop_timer_inner(None, false).await?.0)
    }

    /// Stops tracking because the user asked to: the entry's task (running, or the one of a paused timer) is
    /// done, unless it already is or no longer exists.
    pub async fn stop_timer_explicit(&self) -> Result<TimerState> {
        Ok(self.stop_timer_inner(None, true).await?.0)
    }

    /// [`Core::stop_timer`] (`complete = false`, implicit) or [`Core::stop_timer_explicit`] (`complete = true`)
    /// with the check of [`Core::start_timer_expecting`]. Also returns the id of the entry that was stopped, if any.
    pub async fn stop_timer_expecting(
        &self,
        expect: Option<Option<&str>>,
        complete: bool,
    ) -> Result<(TimerState, Option<String>)> {
        self.stop_timer_inner(expect, complete).await
    }

    async fn stop_timer_inner(
        &self,
        expect: Option<Option<&str>>,
        complete: bool,
    ) -> Result<(TimerState, Option<String>)> {
        let paused_task = match self.timer_state().await? {
            TimerState::Paused {
                resume_entry: Some(e),
                ..
            } => e.task_id,
            _ => None,
        };
        // A policy may ask for a project or tags before the entry is finished.
        if let TimerState::Running { entry } = self.timer_state().await? {
            self.check_entry_policy(entry.project_id.as_deref(), entry.tag_ids.len())
                .await?;
        }
        let mut tx = self.begin().await?;
        check_expected(&mut tx, expect).await?;
        let stopped = stop_running(&mut tx, complete).await?;
        close_pause(&mut tx).await?;
        if let (true, Some(task_id)) = (complete, &paused_task) {
            complete_task(&mut tx, task_id).await?;
        }
        tx.commit().await?;
        Ok((self.timer_state().await?, stopped))
    }

    /// Stops the running entry and opens a pause that remembers it.
    pub async fn pause_timer(&self) -> Result<TimerState> {
        self.pause_timer_expecting(None).await
    }

    /// [`Core::pause_timer`] with the check of [`Core::start_timer_expecting`].
    pub async fn pause_timer_expecting(&self, expect: Option<Option<&str>>) -> Result<TimerState> {
        let mut tx = self.begin().await?;
        check_expected(&mut tx, expect).await?;
        let Some(stopped) = stop_running(&mut tx, false).await? else {
            return Err(Error::Conflict("Nothing is being tracked.".into()));
        };
        let s = tx.stamp();
        let pause = Pause {
            id: crate::ids::new_id(),
            workspace_id: tx.ctx().workspace_id.clone(),
            user_id: tx.ctx().user_id.clone(),
            start_at: s.now,
            end_at: None,
            kind: PauseKind::Manual,
            resume_entry_id: Some(stopped),
            followup_entry_id: None,
            applied: true,
            accepted: Some(true),
            created_at: s.now,
            updated_at: s.now,
        };
        insert_pause(&mut tx, &pause).await?;
        tx.commit().await?;
        self.timer_state().await
    }

    /// Closes the open pause and continues the entry it interrupted with a
    /// new entry (same project, tags and note).
    pub async fn resume_timer(&self) -> Result<TimerState> {
        self.resume_timer_expecting(None).await
    }

    /// [`Core::resume_timer`] with the check of [`Core::start_timer_expecting`].
    pub async fn resume_timer_expecting(&self, expect: Option<Option<&str>>) -> Result<TimerState> {
        let mut tx = self.begin().await?;
        check_expected(&mut tx, expect).await?;
        let Some(pause) = close_pause(&mut tx).await? else {
            return Err(Error::Conflict("The timer is not paused.".into()));
        };
        let user = tx.ctx().user_id.clone();
        let ws = tx.ctx().workspace_id.clone();
        let previous = match &pause.resume_entry_id {
            Some(id) => fetch_entry(tx.conn(), &ws, &user, id).await.ok(),
            None => None,
        };
        let start = match previous {
            Some(e) => StartTimer {
                activity_id: e.activity_id,
                project_id: e.project_id,
                tag_ids: e.tag_ids,
                note: e.note,
                billable: Some(e.billable),
                task_id: live_task_id(&mut tx, e.task_id).await,
                addon_fields: Some(e.addon_fields),
            },
            None => StartTimer {
                activity_id: None,
                project_id: None,
                tag_ids: vec![],
                note: String::new(),
                billable: None,
                task_id: None,
                addon_fields: None,
            },
        };
        start_entry(&mut tx, start).await?;
        tx.commit().await?;
        self.timer_state().await
    }

    /// Records that the app is alive while tracking, so a crash or power
    /// loss can be detected on next start.
    pub async fn heartbeat(&self) -> Result<()> {
        self.set_meta("timer_heartbeat_at", &self.now_ms().to_string())
            .await
    }

    /// [`Core::heartbeat`] that also records when the user was last active,
    /// never before the running entry started. Both stay on this device.
    pub async fn heartbeat_at(&self, active_at: i64) -> Result<()> {
        let running = fetch_running(self.pool(), &self.ctx().workspace_id, &self.ctx().user_id).await?;
        let at = running.map_or(active_at, |e| active_at.max(e.start_at));
        self.set_meta("timer_active_at", &at.to_string()).await?;
        self.heartbeat().await
    }

    pub async fn last_active(&self) -> Result<Option<i64>> {
        Ok(self
            .get_meta("timer_active_at")
            .await?
            .and_then(|v| v.parse().ok()))
    }

    pub async fn last_heartbeat(&self) -> Result<Option<i64>> {
        Ok(self
            .get_meta("timer_heartbeat_at")
            .await?
            .and_then(|v| v.parse().ok()))
    }

    /// Most recently tracked, still trackable projects (for the tray).
    pub async fn recent_projects(&self, limit: u32) -> Result<Vec<Project>> {
        let ids: Vec<String> = sqlx::query_scalar(
            "SELECT e.project_id FROM time_entry e
               JOIN project p ON p.id = e.project_id
              WHERE e.workspace_id = ? AND e.user_id = ? AND e.deleted_at IS NULL
                AND p.deleted_at IS NULL AND p.status != 'archived'
              GROUP BY e.project_id
              ORDER BY max(e.start_at) DESC
              LIMIT ?",
        )
        .bind(&self.ctx().workspace_id)
        .bind(&self.ctx().user_id)
        .bind(limit)
        .fetch_all(self.pool())
        .await?;
        let mut projects = Vec::with_capacity(ids.len());
        for id in ids {
            projects.push(self.get_project(&id).await?);
        }
        Ok(projects)
    }
}

/// The entry the timer is on: the running one, or the one a pause will resume.
async fn timer_subject(tx: &mut WriteTx<'_>) -> Result<Option<String>> {
    let user = tx.ctx().user_id.clone();
    let ws = tx.ctx().workspace_id.clone();
    if let Some(entry) = fetch_running(tx.conn(), &ws, &user).await? {
        return Ok(Some(entry.id));
    }
    Ok(fetch_open_pause(tx.conn(), &ws, &user)
        .await?
        .and_then(|p| p.resume_entry_id))
}

/// `expect` `None`: no check. `Some(id)`: the timer must be on that entry
/// (`Some(None)`: on none, i.e. idle or paused without one).
async fn check_expected(tx: &mut WriteTx<'_>, expect: Option<Option<&str>>) -> Result<()> {
    let Some(expected) = expect else {
        return Ok(());
    };
    if timer_subject(tx).await?.as_deref() != expected {
        return Err(Error::Conflict("The timer changed in the meantime.".into()));
    }
    Ok(())
}

/// Ends the running entry at `now`. Returns its id.
async fn stop_running(tx: &mut WriteTx<'_>, complete: bool) -> Result<Option<String>> {
    let user = tx.ctx().user_id.clone();
    let ws = tx.ctx().workspace_id.clone();
    let Some(entry) = fetch_running(tx.conn(), &ws, &user).await? else {
        return Ok(None);
    };
    let end = tx.now().max(entry.start_at);
    let id = entry.id.clone();
    let stopped = update_entry_row(
        tx,
        crate::model::TimeEntry {
            end_at: Some(end),
            ..entry
        },
    )
    .await?;
    if let Some(task_id) = &stopped.task_id {
        if complete {
            complete_task(tx, task_id).await?;
        } else {
            pause_if_progress(tx, task_id).await?;
        }
    }
    tx.emit(crate::events::DomainEvent::EntryStopped { entry: stopped });
    Ok(Some(id))
}

/// Ends the open pause at `now`. Returns it.
async fn close_pause(tx: &mut WriteTx<'_>) -> Result<Option<Pause>> {
    let user = tx.ctx().user_id.clone();
    let ws = tx.ctx().workspace_id.clone();
    let Some(mut pause) = fetch_open_pause(tx.conn(), &ws, &user).await? else {
        return Ok(None);
    };
    let s = tx.stamp();
    pause.end_at = Some(s.now.max(pause.start_at));
    pause.updated_at = s.now;
    sqlx::query("UPDATE pause SET end_at = ?, updated_at = ?, hlc = ?, origin_device = ? WHERE id = ?")
        .bind(pause.end_at)
        .bind(pause.updated_at)
        .bind(&s.hlc)
        .bind(&s.device)
        .bind(&pause.id)
        .execute(tx.conn())
        .await?;
    tx.log_upsert("pause", &pause.id, &s, &pause).await?;
    Ok(Some(pause))
}

async fn start_entry(tx: &mut WriteTx<'_>, start: StartTimer) -> Result<()> {
    let input = EntryInput {
        activity_id: start.activity_id,
        project_id: start.project_id,
        start_at: tx.now(),
        end_at: None,
        tz: None,
        note: start.note,
        billable: start.billable,
        tag_ids: start.tag_ids,
        cost_center_id: None,
        task_id: start.task_id,
        // A started entry is a new one: it takes no references along (see `entry_fields::copied`).
        addon_fields: start.addon_fields.map(|f| crate::entry_fields::copied(&f)),
    }
    .normalized()?;
    let entry = new_entry(tx, input, EntrySource::Timer).await?;
    insert_entry(tx, &entry).await?;
    mark_started(tx, entry.task_id.as_deref()).await?;
    tx.emit(crate::events::DomainEvent::EntryStarted { entry });
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::clock::ManualClock;
    use crate::model::{ActivityInput, BudgetPeriod, ProjectInput, ProjectStatus, RecentActivity, TagInput};
    use crate::summary::Range;

    const MIN: i64 = 60_000;

    thread_local! {
        // Each `#[tokio::test]` runs on its own thread.
        static ACTIVITY: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
    }

    async fn setup() -> (Core, Arc<ManualClock>) {
        let clock = Arc::new(ManualClock::new(1_700_000_000_000));
        let core = Core::open_in_memory(clock.clone()).await.unwrap();
        let work = core.create_activity(activity("Work")).await.unwrap();
        ACTIVITY.with(|a| *a.borrow_mut() = Some(work.id));
        (core, clock)
    }

    fn activity(name: &str) -> ActivityInput {
        ActivityInput {
            name: name.into(),
            color: "#3b82f6".into(),
            archived: false,
        }
    }

    fn project(name: &str, alias: &str) -> ProjectInput {
        ProjectInput {
            name: name.into(),
            alias: Some(alias.into()),
            color: "#3b82f6".into(),
            parent_id: None,
            client: None,
            budget_minutes: None,
            budget_period: BudgetPeriod::Total,
            budget_warn_pct: 80,
            billable_default: true,
            status: ProjectStatus::Active,
            cost_center_id: None,
            visibility: Default::default(),
            manager_id: None,
            member_ids: Vec::new(),
        }
    }

    fn start(project_id: Option<&str>) -> StartTimer {
        StartTimer {
            task_id: None,
            activity_id: ACTIVITY.with(|a| a.borrow().clone()),
            project_id: project_id.map(Into::into),
            tag_ids: vec![],
            note: String::new(),
            billable: None,
            addon_fields: None,
        }
    }

    #[tokio::test]
    async fn switching_projects_leaves_no_gap() {
        let (core, clock) = setup().await;
        let a = core.create_project(project("A", "A")).await.unwrap();
        let b = core.create_project(project("B", "B")).await.unwrap();

        core.start_timer(start(Some(&a.id))).await.unwrap();
        clock.advance(30 * MIN);
        let state = core.start_timer(start(Some(&b.id))).await.unwrap();
        let TimerState::Running { entry } = state else {
            panic!("expected running")
        };
        assert_eq!(entry.project_id.as_deref(), Some(b.id.as_str()));
        assert!(entry.billable, "billable defaults from the project");

        clock.advance(10 * MIN);
        core.stop_timer().await.unwrap();

        let entries = core
            .list_entries(Range {
                from: 0,
                to: i64::MAX,
            })
            .await
            .unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].end_at, Some(entries[1].start_at));
        assert_eq!(entries[0].end_at.unwrap() - entries[0].start_at, 30 * MIN);
        assert_eq!(entries[1].end_at.unwrap() - entries[1].start_at, 10 * MIN);
        assert_eq!(core.timer_state().await.unwrap(), TimerState::Idle);
    }

    #[tokio::test]
    async fn pause_and_resume_continue_the_same_activity() {
        let (core, clock) = setup().await;
        let a = core.create_project(project("A", "A")).await.unwrap();
        let tag = core
            .create_tag(TagInput {
                name: "Dev".into(),
                color: "#22c55e".into(),
                project_id: None,
                group_name: None,
            })
            .await
            .unwrap();
        core.start_timer(StartTimer {
            tag_ids: vec![tag.id.clone()],
            note: "feature".into(),
            ..start(Some(&a.id))
        })
        .await
        .unwrap();
        clock.advance(20 * MIN);

        let paused = core.pause_timer().await.unwrap();
        assert!(matches!(
            paused,
            TimerState::Paused {
                resume_entry: Some(_),
                ..
            }
        ));
        clock.advance(5 * MIN);

        let TimerState::Running { entry } = core.resume_timer().await.unwrap() else {
            panic!("expected running")
        };
        assert_eq!(entry.project_id.as_deref(), Some(a.id.as_str()));
        assert_eq!(entry.tag_ids, vec![tag.id]);
        assert_eq!(entry.note, "feature");

        let summary = core
            .summaries(vec![Range {
                from: 0,
                to: i64::MAX,
            }])
            .await
            .unwrap();
        assert_eq!(summary[0].total_ms, 20 * MIN, "pause time is not tracked");
    }

    #[tokio::test]
    async fn a_dry_run_start_validates_and_writes_nothing() {
        let (core, clock) = setup().await;
        let a = core.create_project(project("A", "A")).await.unwrap();
        core.start_timer(start(Some(&a.id))).await.unwrap();
        let before = core.timer_state().await.unwrap();
        clock.advance(MIN);
        core.check_timer_start(start(None)).await.unwrap();
        assert_eq!(
            core.timer_state().await.unwrap(),
            before,
            "the running entry was not stopped"
        );
        let bad = StartTimer {
            activity_id: Some("missing".into()),
            ..start(None)
        };
        assert!(matches!(
            core.check_timer_start(bad).await,
            Err(Error::Validation { .. })
        ));
        assert_eq!(core.timer_state().await.unwrap(), before);
    }

    #[tokio::test]
    async fn starting_needs_a_live_activity() {
        let (core, _) = setup().await;
        let missing = core
            .start_timer(StartTimer {
                activity_id: None,
                ..start(None)
            })
            .await;
        assert!(matches!(missing, Err(Error::Validation { ref field, .. }) if field == "activityId"));

        let old = core
            .create_activity(ActivityInput {
                archived: true,
                ..activity("Old")
            })
            .await
            .unwrap();
        let archived = core
            .start_timer(StartTimer {
                activity_id: Some(old.id),
                ..start(None)
            })
            .await;
        assert!(matches!(archived, Err(Error::Validation { .. })));
        assert_eq!(core.timer_state().await.unwrap(), TimerState::Idle);
    }

    #[tokio::test]
    async fn activities_in_use_cannot_be_deleted() {
        let (core, _) = setup().await;
        let review = core.create_activity(activity("Review")).await.unwrap();
        assert!(matches!(
            core.create_activity(activity(" review ")).await,
            Err(Error::Validation { .. })
        ));
        core.start_timer(StartTimer {
            activity_id: Some(review.id.clone()),
            ..start(None)
        })
        .await
        .unwrap();
        assert!(matches!(
            core.delete_activity(&review.id).await,
            Err(Error::Conflict(_))
        ));

        let unused = core.create_activity(activity("Unused")).await.unwrap();
        core.delete_activity(&unused.id).await.unwrap();
        let names: Vec<_> = core
            .list_activities(true)
            .await
            .unwrap()
            .into_iter()
            .map(|a| a.name)
            .collect();
        assert_eq!(names, ["Review", "Work"]);
    }

    #[tokio::test]
    async fn recent_activities_are_distinct_combinations() {
        let (core, clock) = setup().await;
        let work = ACTIVITY.with(|a| a.borrow().clone()).unwrap();
        let meeting = core.create_activity(activity("Meeting")).await.unwrap();
        let a = core.create_project(project("A", "A")).await.unwrap();
        for (activity_id, project) in [
            (&work, Some(&a.id)),
            (&meeting.id, None),
            (&work, Some(&a.id)),
            (&work, None),
        ] {
            core.start_timer(StartTimer {
                activity_id: Some(activity_id.clone()),
                ..start(project.map(String::as_str))
            })
            .await
            .unwrap();
            clock.advance(MIN);
        }
        let recent = core.recent_activities(10).await.unwrap();
        let combo = |activity_id: &str, project_id: Option<&String>| RecentActivity {
            activity_id: activity_id.into(),
            project_id: project_id.cloned(),
            tag_ids: vec![],
        };
        assert_eq!(
            recent,
            [
                combo(&work, None),
                combo(&work, Some(&a.id)),
                combo(&meeting.id, None)
            ]
        );
        assert_eq!(core.recent_activities(1).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn pause_without_running_timer_is_a_conflict() {
        let (core, _) = setup().await;
        assert!(matches!(core.pause_timer().await, Err(Error::Conflict(_))));
        assert!(matches!(core.resume_timer().await, Err(Error::Conflict(_))));
    }

    #[tokio::test]
    async fn archived_projects_cannot_be_tracked() {
        let (core, _) = setup().await;
        let p = core
            .create_project(ProjectInput {
                status: ProjectStatus::Archived,
                ..project("Old", "OLD")
            })
            .await
            .unwrap();
        assert!(matches!(
            core.start_timer(start(Some(&p.id))).await,
            Err(Error::Validation { .. })
        ));
    }

    #[tokio::test]
    async fn every_write_is_change_logged() {
        let (core, clock) = setup().await;
        let before = core.pending_changes().await.unwrap();
        let a = core.create_project(project("A", "A")).await.unwrap(); // +1
        core.start_timer(start(Some(&a.id))).await.unwrap(); // +1 insert
        clock.advance(MIN);
        core.stop_timer().await.unwrap(); // +1 update
        assert_eq!(core.pending_changes().await.unwrap() - before, 3);
    }

    #[tokio::test]
    async fn recent_projects_are_ordered_by_last_use() {
        let (core, clock) = setup().await;
        let a = core.create_project(project("A", "A")).await.unwrap();
        let b = core.create_project(project("B", "B")).await.unwrap();
        core.start_timer(start(Some(&a.id))).await.unwrap();
        clock.advance(MIN);
        core.start_timer(start(Some(&b.id))).await.unwrap();
        clock.advance(MIN);
        core.start_timer(start(Some(&a.id))).await.unwrap();
        let recent: Vec<_> = core
            .recent_projects(5)
            .await
            .unwrap()
            .into_iter()
            .map(|p| p.name)
            .collect();
        assert_eq!(recent, vec!["A", "B"]);
    }
}
