use chrono::NaiveDate;
use sqlx::sqlite::SqliteRow;
use sqlx::{Row, Sqlite};

use super::activities::fetch_activity;
use super::{fetch_project, fetch_tag, not_found, soft_delete};
use crate::db::{Core, Stamp, WriteTx};
use crate::model::{
    ConflictChoice, Task, TaskFilter, TaskInput, TaskItem, TaskStatus, TimerConflict, ARCHIVE_AFTER_DAYS,
};
use crate::{Error, Result};

macro_rules! columns {
    () => {
        "id, workspace_id, user_id, title, project_id, activity_id, status, due_date, estimate_minutes, \
         assignee_ids_json, tag_ids_json, note, completed_at, created_at, updated_at, archived"
    };
}

fn from_row(r: &SqliteRow) -> Result<Task> {
    let due: Option<String> = r.try_get("due_date")?;
    Ok(Task {
        id: r.try_get("id")?,
        workspace_id: r.try_get("workspace_id")?,
        user_id: r.try_get("user_id")?,
        title: r.try_get("title")?,
        project_id: r.try_get("project_id")?,
        activity_id: r.try_get("activity_id")?,
        status: r.try_get::<String, _>("status")?.parse()?,
        due_date: due.and_then(|d| NaiveDate::parse_from_str(&d, "%Y-%m-%d").ok()),
        estimate_minutes: r.try_get("estimate_minutes")?,
        assignee_ids: serde_json::from_str(&r.try_get::<String, _>("assignee_ids_json")?).unwrap_or_default(),
        tag_ids: serde_json::from_str(&r.try_get::<String, _>("tag_ids_json")?).unwrap_or_default(),
        note: r.try_get("note")?,
        completed_at: r.try_get("completed_at")?,
        created_at: r.try_get("created_at")?,
        updated_at: r.try_get("updated_at")?,
        archived_override: r.try_get::<Option<i64>, _>("archived")?.map(|v| v != 0),
    })
}

pub(crate) async fn fetch_task<'e, E>(executor: E, workspace_id: &str, id: &str) -> Result<Task>
where
    E: sqlx::Executor<'e, Database = Sqlite>,
{
    let row = sqlx::query(concat!(
        "SELECT ",
        columns!(),
        " FROM task WHERE id = ? AND workspace_id = ? AND deleted_at IS NULL"
    ))
    .bind(id)
    .bind(workspace_id)
    .fetch_optional(executor)
    .await?
    .ok_or_else(|| not_found("task", id))?;
    from_row(&row)
}

/// The task of a new or changed entry: it must be a live task of this workspace.
pub(crate) async fn check_entry_task(tx: &mut WriteTx<'_>, task_id: Option<&str>) -> Result<()> {
    if let Some(id) = task_id {
        let ws = tx.ctx().workspace_id.clone();
        fetch_task(tx.conn(), &ws, id)
            .await
            .map_err(|_| Error::validation("taskId", "task not found"))?;
    }
    Ok(())
}

/// Changes a task's status in the task row only (no timer involved).
async fn write_status(tx: &mut WriteTx<'_>, task: Task, status: TaskStatus) -> Result<()> {
    let s = tx.stamp();
    let completed_at = match (status, task.status) {
        (TaskStatus::Done, TaskStatus::Done) => task.completed_at,
        (TaskStatus::Done, _) => Some(s.now),
        _ => None,
    };
    // A new status puts the task back under the automatic archive rule.
    let archived_override = if status == task.status {
        task.archived_override
    } else {
        None
    };
    let task = Task {
        status,
        completed_at,
        updated_at: s.now,
        archived_override,
        ..task
    };
    write(tx, &task, &s).await
}

/// A task that was in progress while its timer stops or pauses is paused. Other statuses stay.
pub(crate) async fn pause_if_progress(tx: &mut WriteTx<'_>, task_id: &str) -> Result<()> {
    let ws = tx.ctx().workspace_id.clone();
    if let Ok(task) = fetch_task(tx.conn(), &ws, task_id).await {
        if task.status == TaskStatus::Progress {
            write_status(tx, task, TaskStatus::Paused).await?;
        }
    }
    Ok(())
}

/// The user stopped the timer on `task_id`: it is done (a done or deleted task stays as it is).
pub(crate) async fn complete_task(tx: &mut WriteTx<'_>, task_id: &str) -> Result<()> {
    let ws = tx.ctx().workspace_id.clone();
    if let Ok(task) = fetch_task(tx.conn(), &ws, task_id).await {
        if task.status != TaskStatus::Done {
            write_status(tx, task, TaskStatus::Done).await?;
        }
    }
    Ok(())
}

/// The timer started (or resumed) on `task_id`, or on nothing: that task, if to do or paused, is in progress, and
/// every other task in progress is paused. At most one task is in progress.
pub(crate) async fn mark_started(tx: &mut WriteTx<'_>, task_id: Option<&str>) -> Result<()> {
    let ws = tx.ctx().workspace_id.clone();
    let user = tx.ctx().user_id.clone();
    if let Some(id) = task_id {
        if let Ok(task) = fetch_task(tx.conn(), &ws, id).await {
            if matches!(task.status, TaskStatus::Todo | TaskStatus::Paused) {
                write_status(tx, task, TaskStatus::Progress).await?;
            }
        }
    }
    let others: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM task WHERE workspace_id = ? AND user_id = ? AND status = 'progress' AND deleted_at IS NULL
           AND id != COALESCE(?, '')",
    )
    .bind(&ws)
    .bind(&user)
    .bind(task_id)
    .fetch_all(tx.conn())
    .await?;
    for id in others {
        pause_if_progress(tx, &id).await?;
    }
    Ok(())
}

/// The id when it still names a live task of this workspace.
pub(crate) async fn live_task_id(tx: &mut WriteTx<'_>, task_id: Option<String>) -> Option<String> {
    let id = task_id?;
    let ws = tx.ctx().workspace_id.clone();
    fetch_task(tx.conn(), &ws, &id).await.ok().map(|_| id)
}

/// The automatic archive rule: done for more than [`ARCHIVE_AFTER_DAYS`] days.
fn auto_archived(task: &Task, now: i64) -> bool {
    task.status == TaskStatus::Done
        && task
            .completed_at
            .is_some_and(|c| now - c > ARCHIVE_AFTER_DAYS * 24 * 60 * 60 * 1000)
}

/// Effective archive state: the manual override, else the automatic rule.
fn is_archived(task: &Task, now: i64) -> bool {
    task.archived_override.unwrap_or_else(|| auto_archived(task, now))
}

impl Core {
    /// Tasks with the time tracked on them. Unset filter fields match everything.
    pub async fn list_tasks(&self, filter: TaskFilter) -> Result<Vec<TaskItem>> {
        let now = self.now_ms();
        let rows = sqlx::query(concat!(
            "SELECT ",
            columns!(),
            ", (SELECT COALESCE(SUM((COALESCE(e.end_at, ?) - e.start_at) / 1000), 0) FROM time_entry e
                 WHERE e.task_id = task.id AND e.workspace_id = task.workspace_id AND e.deleted_at IS NULL
                   AND COALESCE(e.end_at, ?) > e.start_at) AS tracked_secs
             FROM task WHERE workspace_id = ? AND deleted_at IS NULL
             ORDER BY created_at, id"
        ))
        .bind(now)
        .bind(now)
        .bind(&self.ctx().workspace_id)
        .fetch_all(self.pool())
        .await?;
        let me = &self.ctx().user_id;
        let mut out = Vec::new();
        for r in &rows {
            let task = from_row(r)?;
            if let Some(ids) = &filter.project_ids {
                if !task.project_id.as_ref().is_some_and(|p| ids.contains(p)) {
                    continue;
                }
            }
            if let Some(statuses) = &filter.statuses {
                if !statuses.contains(&task.status) {
                    continue;
                }
            }
            if filter.assigned_to_me && !task.assignee_ids.contains(me) {
                continue;
            }
            let archived = is_archived(&task, now);
            if archived && !filter.include_archived {
                continue;
            }
            out.push(TaskItem {
                archived,
                tracked_secs: r.try_get("tracked_secs")?,
                task,
            });
        }
        Ok(out)
    }

    pub async fn get_task(&self, id: &str) -> Result<Task> {
        fetch_task(self.pool(), &self.ctx().workspace_id, id).await
    }

    /// One task like [`Core::list_tasks`] shows it: with the derived archive state and the tracked time.
    pub async fn get_task_item(&self, id: &str) -> Result<TaskItem> {
        let now = self.now_ms();
        let task = self.get_task(id).await?;
        let tracked_secs: i64 = sqlx::query_scalar(
            "SELECT COALESCE(SUM((COALESCE(e.end_at, ?) - e.start_at) / 1000), 0) FROM time_entry e
             WHERE e.task_id = ? AND e.workspace_id = ? AND e.deleted_at IS NULL AND COALESCE(e.end_at, ?) > e.start_at",
        )
        .bind(now)
        .bind(id)
        .bind(&self.ctx().workspace_id)
        .bind(now)
        .fetch_one(self.pool())
        .await?;
        Ok(TaskItem {
            archived: is_archived(&task, now),
            tracked_secs,
            task,
        })
    }

    /// How many live time entries each task has (tasks without entries are absent). A task with entries cannot
    /// be deleted.
    pub async fn task_entry_counts(&self) -> Result<std::collections::HashMap<String, i64>> {
        let rows: Vec<(String, i64)> = sqlx::query_as(
            "SELECT task_id, count(*) FROM time_entry
             WHERE workspace_id = ? AND task_id IS NOT NULL AND deleted_at IS NULL GROUP BY task_id",
        )
        .bind(&self.ctx().workspace_id)
        .fetch_all(self.pool())
        .await?;
        Ok(rows.into_iter().collect())
    }

    pub async fn create_task(&self, input: TaskInput) -> Result<Task> {
        self.create_task_with(input, None).await
    }

    /// Like [`Core::create_task`], saying what to do when it is created in progress and a timer is in the way.
    pub async fn create_task_with(
        &self,
        input: TaskInput,
        on_conflict: Option<ConflictChoice>,
    ) -> Result<Task> {
        let input = input.normalized()?;
        // In progress means tracking: the timer starts once the task exists.
        let target = input.status;
        let input = TaskInput {
            status: if target == TaskStatus::Progress {
                TaskStatus::Todo
            } else {
                target
            },
            ..input
        };
        let mut tx = self.begin().await?;
        check_refs(&mut tx, &input).await?;
        let s = tx.stamp();
        let task = build(None, input, &tx, &s);
        let task = Task {
            id: crate::ids::new_id(),
            workspace_id: tx.ctx().workspace_id.clone(),
            user_id: tx.ctx().user_id.clone(),
            created_at: s.now,
            ..task
        };
        insert(&mut tx, &task, &s).await?;
        tx.commit().await?;
        if target == TaskStatus::Progress {
            return self.set_task_status(&task.id, target, on_conflict).await;
        }
        Ok(task)
    }

    pub async fn update_task(&self, id: &str, input: TaskInput) -> Result<Task> {
        self.update_task_with(id, input, None).await
    }

    pub async fn update_task_with(
        &self,
        id: &str,
        input: TaskInput,
        on_conflict: Option<ConflictChoice>,
    ) -> Result<Task> {
        self.update_task_expecting(id, input, on_conflict, None).await
    }

    /// Like [`Core::update_task_with`], but fails with `Error::Conflict` (writing nothing) when the stored task's
    /// `updated_at` is not `expect_updated_at`. The check runs in the transaction of the write.
    pub async fn update_task_expecting(
        &self,
        id: &str,
        input: TaskInput,
        on_conflict: Option<ConflictChoice>,
        expect_updated_at: Option<i64>,
    ) -> Result<Task> {
        let input = input.normalized()?;
        let archive = input.archived_override;
        // Completing or reopening stops a timer running on this task, and that stop may be refused (an
        // organization policy asks for a project or tags). Find out before anything is written, so a refusal
        // leaves the whole task as it was instead of saving the fields only.
        if matches!(input.status, TaskStatus::Todo | TaskStatus::Done) {
            if let crate::model::TimerState::Running { entry } = self.timer_state().await? {
                if entry.task_id.as_deref() == Some(id) {
                    self.check_entry_policy(entry.project_id.as_deref(), entry.tag_ids.len())
                        .await?;
                }
            }
        }
        let mut tx = self.begin().await?;
        let ws = tx.ctx().workspace_id.clone();
        let existing = fetch_task(tx.conn(), &ws, id).await?;
        if expect_updated_at.is_some_and(|e| e != existing.updated_at) {
            return Err(Error::Conflict("The task changed in the meantime.".into()));
        }
        check_refs(&mut tx, &input).await?;
        let s = tx.stamp();
        // The status goes through `set_task_status`, which moves the timer with it.
        let target = input.status;
        let changes_status = target != existing.status;
        let input = TaskInput {
            status: existing.status,
            ..input
        };
        let task = build(Some(existing), input, &tx, &s);
        write(&mut tx, &task, &s).await?;
        tx.commit().await?;
        let task = if changes_status {
            self.set_task_status(id, target, on_conflict).await?
        } else {
            task
        };
        // The wish for the archive state applies after a status change (which resets the override).
        match archive {
            Some(want) => self.apply_archived(id, want).await,
            None => Ok(task),
        }
    }

    /// Makes the task show as `want`: an override is stored only when that differs from the automatic rule.
    async fn apply_archived(&self, id: &str, want: bool) -> Result<Task> {
        let mut tx = self.begin().await?;
        let ws = tx.ctx().workspace_id.clone();
        let task = fetch_task(tx.conn(), &ws, id).await?;
        let archived_override = (want != auto_archived(&task, tx.now())).then_some(want);
        if archived_override != task.archived_override {
            let s = tx.stamp();
            let task = Task {
                archived_override,
                updated_at: s.now,
                ..task
            };
            write(&mut tx, &task, &s).await?;
        }
        let task = fetch_task(tx.conn(), &ws, id).await?;
        tx.commit().await?;
        Ok(task)
    }

    /// Moves a task to another status, and the timer with it: in progress means tracking it (a paused timer on it
    /// is resumed, otherwise one is started: that needs an activity, else nothing changes), paused pauses its
    /// running timer, to do or done stop the timer if it is on this task. `done` records when; any other status
    /// clears it.
    pub async fn set_task_status(
        &self,
        id: &str,
        status: TaskStatus,
        on_conflict: Option<ConflictChoice>,
    ) -> Result<Task> {
        use crate::model::{StartTimer, TimerState};
        let existing = self.get_task(id).await?;
        let timer = self.timer_state().await?;
        let on_this = |t: &Option<String>| t.as_deref() == Some(id);
        let previous_task = match &timer {
            TimerState::Running { entry } => entry.task_id.clone(),
            TimerState::Paused {
                resume_entry: Some(e),
                ..
            } => e.task_id.clone(),
            _ => None,
        }
        .filter(|t| t != id);
        match status {
            TaskStatus::Progress => {
                self.resolve_conflict(id, &timer, on_conflict).await?;
                let elsewhere = match &timer {
                    TimerState::Running { entry } => !on_this(&entry.task_id),
                    TimerState::Paused {
                        resume_entry: Some(e),
                        ..
                    } => !on_this(&e.task_id),
                    _ => false,
                };
                if on_conflict == Some(ConflictChoice::StatusOnly) && elsewhere {
                    // Only the status: no timer change, so the timer->task sync does not run and nothing is undone.
                    let mut tx = self.begin().await?;
                    let ws = tx.ctx().workspace_id.clone();
                    let task = fetch_task(tx.conn(), &ws, id).await?;
                    if task.status != TaskStatus::Progress {
                        write_status(&mut tx, task, TaskStatus::Progress).await?;
                    }
                    let task = fetch_task(tx.conn(), &ws, id).await?;
                    tx.commit().await?;
                    return Ok(task);
                }
                match &timer {
                    TimerState::Running { entry } if on_this(&entry.task_id) => {}
                    TimerState::Paused {
                        resume_entry: Some(e),
                        ..
                    } if on_this(&e.task_id) => {
                        self.resume_timer().await?;
                    }
                    _ => {
                        self.start_timer(StartTimer {
                            activity_id: existing.activity_id.clone(),
                            project_id: existing.project_id.clone(),
                            tag_ids: existing.tag_ids.clone(),
                            note: String::new(),
                            billable: None,
                            task_id: Some(id.to_string()),
                            addon_fields: None,
                        })
                        .await?;
                    }
                }
                if on_conflict == Some(ConflictChoice::SwitchCompletePrevious) {
                    if let Some(prev) = previous_task {
                        let mut tx = self.begin().await?;
                        let ws = tx.ctx().workspace_id.clone();
                        if let Ok(task) = fetch_task(tx.conn(), &ws, &prev).await {
                            write_status(&mut tx, task, TaskStatus::Done).await?;
                        }
                        tx.commit().await?;
                    }
                }
                // A done task started this way is reopened.
                let mut tx = self.begin().await?;
                let ws = tx.ctx().workspace_id.clone();
                let task = fetch_task(tx.conn(), &ws, id).await?;
                if task.status != TaskStatus::Progress {
                    write_status(&mut tx, task, TaskStatus::Progress).await?;
                }
                tx.commit().await?;
            }
            TaskStatus::Paused => {
                if matches!(&timer, TimerState::Running { entry } if on_this(&entry.task_id)) {
                    self.pause_timer().await?;
                }
            }
            TaskStatus::Todo | TaskStatus::Done => {
                let current = match &timer {
                    TimerState::Running { entry } => Some(&entry.task_id),
                    TimerState::Paused {
                        resume_entry: Some(e),
                        ..
                    } => Some(&e.task_id),
                    _ => None,
                };
                if current.is_some_and(on_this) {
                    self.stop_timer().await?;
                }
            }
        }
        let mut tx = self.begin().await?;
        let ws = tx.ctx().workspace_id.clone();
        let task = fetch_task(tx.conn(), &ws, id).await?;
        if task.status != status {
            write_status(&mut tx, task, status).await?;
        }
        let task = fetch_task(tx.conn(), &ws, id).await?;
        tx.commit().await?;
        Ok(task)
    }

    /// The timer is on something else than task `id`: without a choice that is an error and nothing changes; with
    /// one, the previous task is paused or done once the new timer has started (see `set_task_status`).
    async fn resolve_conflict(
        &self,
        id: &str,
        timer: &crate::model::TimerState,
        choice: Option<ConflictChoice>,
    ) -> Result<()> {
        use crate::model::TimerState;
        let (entry, paused) = match timer {
            TimerState::Running { entry } => (entry, false),
            TimerState::Paused {
                resume_entry: Some(entry),
                ..
            } => (entry, true),
            _ => return Ok(()),
        };
        if entry.task_id.as_deref() == Some(id) {
            return Ok(());
        }
        let Some(choice) = choice else {
            let name = |sql: &'static str, value: Option<String>| async move {
                match value {
                    Some(v) => sqlx::query_scalar::<_, String>(sql)
                        .bind(v)
                        .fetch_optional(self.pool())
                        .await
                        .map_err(Error::from),
                    None => Ok(None),
                }
            };
            let task_title = name("SELECT title FROM task WHERE id = ?", entry.task_id.clone()).await?;
            return Err(Error::TimerConflict(Box::new(TimerConflict {
                entry_id: entry.id.clone(),
                activity_name: name(
                    "SELECT name FROM activity WHERE id = ?",
                    entry.activity_id.clone(),
                )
                .await?,
                project_name: name("SELECT name FROM project WHERE id = ?", entry.project_id.clone()).await?,
                task_id: task_title.as_ref().and(entry.task_id.clone()),
                task_title,
                paused,
            })));
        };
        if choice == ConflictChoice::SwitchCompletePrevious && entry.task_id.is_none() {
            return Err(Error::validation(
                "onConflict",
                "the current entry has no task to complete",
            ));
        }
        Ok(())
    }

    /// Soft-deletes a task. A task with time entries cannot be deleted; mark it done instead.
    pub async fn delete_task(&self, id: &str) -> Result<()> {
        self.delete_task_expecting(id, None).await
    }

    /// Like [`Core::delete_task`], but fails with `Error::Conflict` (deleting nothing) when the stored task's
    /// `updated_at` is not `expect_updated_at`. The check runs in the transaction of the delete.
    pub async fn delete_task_expecting(&self, id: &str, expect_updated_at: Option<i64>) -> Result<()> {
        let mut tx = self.begin().await?;
        let ws = tx.ctx().workspace_id.clone();
        let existing = fetch_task(tx.conn(), &ws, id).await?;
        if expect_updated_at.is_some_and(|e| e != existing.updated_at) {
            return Err(Error::Conflict("The task changed in the meantime.".into()));
        }
        let has_entries: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM time_entry WHERE task_id = ? AND deleted_at IS NULL)",
        )
        .bind(id)
        .fetch_one(tx.conn())
        .await?;
        if has_entries {
            return Err(Error::Conflict(
                "This task has time entries. Mark it as done instead of deleting it.".into(),
            ));
        }
        soft_delete(&mut tx, "task", id).await?;
        tx.commit().await
    }
}

/// The project, activity and tags a task names must exist in this workspace.
async fn check_refs(tx: &mut WriteTx<'_>, input: &TaskInput) -> Result<()> {
    let ws = tx.ctx().workspace_id.clone();
    if let Some(id) = &input.project_id {
        fetch_project(tx.conn(), &ws, id)
            .await
            .map_err(|_| Error::validation("projectId", "project not found"))?;
    }
    if let Some(id) = &input.activity_id {
        fetch_activity(tx.conn(), &ws, id)
            .await
            .map_err(|_| Error::validation("activityId", "activity not found"))?;
    }
    for id in &input.tag_ids {
        fetch_tag(tx.conn(), &ws, id)
            .await
            .map_err(|_| Error::validation("tagIds", format!("unknown tag {id}")))?;
    }
    Ok(())
}

/// A task from validated input; `existing` supplies identity and creation data.
fn build(existing: Option<Task>, input: TaskInput, tx: &WriteTx<'_>, s: &Stamp) -> Task {
    let (completed_at, base) = match existing {
        Some(e) => {
            let completed = match (input.status, e.status) {
                (TaskStatus::Done, TaskStatus::Done) => e.completed_at,
                (TaskStatus::Done, _) => Some(s.now),
                _ => None,
            };
            (completed, Some(e))
        }
        None => ((input.status == TaskStatus::Done).then_some(s.now), None),
    };
    // Nobody to assign in the personal workspace.
    let assignee_ids = if tx.ctx().shared {
        input.assignee_ids
    } else {
        Vec::new()
    };
    Task {
        id: base.as_ref().map(|b| b.id.clone()).unwrap_or_default(),
        workspace_id: base.as_ref().map(|b| b.workspace_id.clone()).unwrap_or_default(),
        user_id: base.as_ref().map(|b| b.user_id.clone()).unwrap_or_default(),
        title: input.title,
        project_id: input.project_id,
        activity_id: input.activity_id,
        status: input.status,
        due_date: input.due_date,
        estimate_minutes: input.estimate_minutes,
        assignee_ids,
        tag_ids: input.tag_ids,
        note: input.note,
        completed_at,
        archived_override: base.as_ref().and_then(|b| b.archived_override),
        created_at: base.as_ref().map(|b| b.created_at).unwrap_or(s.now),
        updated_at: s.now,
    }
}

async fn insert(tx: &mut WriteTx<'_>, t: &Task, s: &Stamp) -> Result<()> {
    sqlx::query(
        "INSERT INTO task (id, workspace_id, user_id, title, project_id, activity_id, status, due_date,
            estimate_minutes, assignee_ids_json, tag_ids_json, note, completed_at, created_at, updated_at,
            hlc, origin_device)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&t.id)
    .bind(&t.workspace_id)
    .bind(&t.user_id)
    .bind(&t.title)
    .bind(&t.project_id)
    .bind(&t.activity_id)
    .bind(t.status.as_str())
    .bind(t.due_date.map(|d| d.format("%Y-%m-%d").to_string()))
    .bind(t.estimate_minutes)
    .bind(serde_json::to_string(&t.assignee_ids)?)
    .bind(serde_json::to_string(&t.tag_ids)?)
    .bind(&t.note)
    .bind(t.completed_at)
    .bind(t.created_at)
    .bind(t.updated_at)
    .bind(&s.hlc)
    .bind(&s.device)
    .execute(tx.conn())
    .await?;
    tx.log_upsert("task", &t.id, s, t).await
}

async fn write(tx: &mut WriteTx<'_>, t: &Task, s: &Stamp) -> Result<()> {
    sqlx::query(
        "UPDATE task SET title = ?, project_id = ?, activity_id = ?, status = ?, due_date = ?,
            estimate_minutes = ?, assignee_ids_json = ?, tag_ids_json = ?, note = ?, completed_at = ?,
            archived = ?, updated_at = ?, hlc = ?, origin_device = ?
         WHERE id = ? AND workspace_id = ?",
    )
    .bind(&t.title)
    .bind(&t.project_id)
    .bind(&t.activity_id)
    .bind(t.status.as_str())
    .bind(t.due_date.map(|d| d.format("%Y-%m-%d").to_string()))
    .bind(t.estimate_minutes)
    .bind(serde_json::to_string(&t.assignee_ids)?)
    .bind(serde_json::to_string(&t.tag_ids)?)
    .bind(&t.note)
    .bind(t.completed_at)
    .bind(t.archived_override)
    .bind(t.updated_at)
    .bind(&s.hlc)
    .bind(&s.device)
    .bind(&t.id)
    .bind(&t.workspace_id)
    .execute(tx.conn())
    .await?;
    tx.log_upsert("task", &t.id, s, t).await
}
