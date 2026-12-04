#![cfg(feature = "db")]

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;

use chrono::NaiveDate;
use zeima_core::clock::ManualClock;
use zeima_core::model::{
    BudgetPeriod, ConflictChoice, EntryInput, ProjectInput, ProjectStatus, StartTimer, TaskFilter, TaskInput,
    TaskStatus, TimerState,
};
use zeima_core::sync::{merge, Actor, Outcome, RowState};
use zeima_core::{Core, Error, RemoteRow, SYNC_BATCH};

const MIN: i64 = 60_000;
const T0: i64 = 1_700_000_000_000;

async fn setup() -> (Core, Arc<ManualClock>) {
    let clock = Arc::new(ManualClock::new(T0));
    (
        common::with_activity(Core::open_in_memory(clock.clone()).await.unwrap()).await,
        clock,
    )
}

fn task(title: &str) -> TaskInput {
    TaskInput {
        title: title.into(),
        project_id: None,
        activity_id: None,
        status: TaskStatus::Todo,
        due_date: None,
        estimate_minutes: None,
        assignee_ids: vec![],
        tag_ids: vec![],
        note: String::new(),
        archived_override: None,
    }
}

fn project(name: &str) -> ProjectInput {
    ProjectInput {
        name: name.into(),
        alias: None,
        color: "#3b82f6".into(),
        parent_id: None,
        client: None,
        budget_minutes: None,
        budget_period: BudgetPeriod::Total,
        budget_warn_pct: 80,
        billable_default: false,
        status: ProjectStatus::Active,
        cost_center_id: None,
        visibility: Default::default(),
        manager_id: None,
        member_ids: Vec::new(),
    }
}

fn entry(task_id: Option<&str>, start: i64, end: i64) -> EntryInput {
    EntryInput {
        task_id: task_id.map(Into::into),
        activity_id: common::activity(),
        project_id: None,
        start_at: start,
        end_at: Some(end),
        tz: Some("Europe/Vienna".into()),
        note: String::new(),
        billable: None,
        tag_ids: vec![],
        cost_center_id: None,
        addon_fields: None,
    }
}

fn start(task_id: Option<&str>) -> StartTimer {
    StartTimer {
        task_id: task_id.map(Into::into),
        activity_id: common::activity(),
        project_id: None,
        tag_ids: vec![],
        note: String::new(),
        billable: None,
        addon_fields: None,
    }
}

#[tokio::test]
async fn titles_and_references_are_validated() {
    let (core, _) = setup().await;
    for bad in [
        task("  "),
        TaskInput {
            estimate_minutes: Some(0),
            ..task("A")
        },
        TaskInput {
            project_id: Some("nope".into()),
            ..task("A")
        },
        TaskInput {
            activity_id: Some("nope".into()),
            ..task("A")
        },
        TaskInput {
            tag_ids: vec!["nope".into()],
            ..task("A")
        },
    ] {
        assert!(matches!(
            core.create_task(bad).await,
            Err(Error::Validation { .. })
        ));
    }
    // Assignees mean nothing in the personal workspace.
    let t = core
        .create_task(TaskInput {
            assignee_ids: vec!["someone".into()],
            ..task("  Write  ")
        })
        .await
        .unwrap();
    assert_eq!(t.title, "Write");
    assert!(t.assignee_ids.is_empty());
}

#[tokio::test]
async fn status_changes_set_and_clear_completed_at() {
    let (core, clock) = setup().await;
    let t = core.create_task(task("A")).await.unwrap();
    assert_eq!(t.completed_at, None);
    clock.advance(MIN);
    let done = core.set_task_status(&t.id, TaskStatus::Done, None).await.unwrap();
    assert_eq!(done.completed_at, Some(T0 + MIN));
    let back = core.set_task_status(&t.id, TaskStatus::Todo, None).await.unwrap();
    assert_eq!(back.completed_at, None);
    // Editing through update behaves the same.
    let done = core
        .update_task(
            &t.id,
            TaskInput {
                status: TaskStatus::Done,
                ..task("A")
            },
        )
        .await
        .unwrap();
    assert!(done.completed_at.is_some());
}

#[tokio::test]
async fn list_filters_by_project_and_status() {
    let (core, _) = setup().await;
    let p = core.create_project(project("P")).await.unwrap();
    let a = core
        .create_task(TaskInput {
            project_id: Some(p.id.clone()),
            due_date: NaiveDate::from_ymd_opt(2026, 1, 2),
            ..task("A")
        })
        .await
        .unwrap();
    let b = core.create_task(task("B")).await.unwrap();
    core.set_task_status(&b.id, TaskStatus::Paused, None)
        .await
        .unwrap();

    let all = core.list_tasks(TaskFilter::default()).await.unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].task.due_date, NaiveDate::from_ymd_opt(2026, 1, 2));
    let by_project = core
        .list_tasks(TaskFilter {
            project_ids: Some(vec![p.id.clone()]),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(by_project.len(), 1);
    assert_eq!(by_project[0].task.id, a.id);
    let by_status = core
        .list_tasks(TaskFilter {
            statuses: Some(vec![TaskStatus::Paused]),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(by_status.len(), 1);
    assert_eq!(by_status[0].task.id, b.id);
    let mine = core
        .list_tasks(TaskFilter {
            assigned_to_me: true,
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(mine.is_empty());
}

#[tokio::test]
async fn tracked_time_counts_live_linked_entries_and_the_running_one() {
    let (core, clock) = setup().await;
    let t = core.create_task(task("A")).await.unwrap();
    let other = core.create_task(task("B")).await.unwrap();
    core.create_entry(entry(Some(&t.id), T0 - 120 * MIN, T0 - 90 * MIN))
        .await
        .unwrap();
    let gone = core
        .create_entry(entry(Some(&t.id), T0 - 80 * MIN, T0 - 20 * MIN))
        .await
        .unwrap();
    core.delete_entry(&gone.id).await.unwrap();
    core.create_entry(entry(Some(&other.id), T0 - 60 * MIN, T0 - 50 * MIN))
        .await
        .unwrap();
    core.create_entry(entry(None, T0 - 40 * MIN, T0 - 30 * MIN))
        .await
        .unwrap();
    let secs = |items: &[zeima_core::model::TaskItem], id: &str| {
        items.iter().find(|i| i.task.id == id).unwrap().tracked_secs
    };
    let items = core.list_tasks(TaskFilter::default()).await.unwrap();
    assert_eq!(secs(&items, &t.id), 30 * 60);
    assert_eq!(secs(&items, &other.id), 10 * 60);

    core.start_timer(start(Some(&t.id))).await.unwrap();
    clock.advance(5 * MIN);
    let items = core.list_tasks(TaskFilter::default()).await.unwrap();
    assert_eq!(secs(&items, &t.id), 35 * 60);
}

#[tokio::test]
async fn starting_the_timer_stores_the_task_and_moves_todo_to_progress() {
    let (core, _) = setup().await;
    let t = core.create_task(task("A")).await.unwrap();
    let done = core.create_task(task("D")).await.unwrap();
    core.set_task_status(&done.id, TaskStatus::Done, None)
        .await
        .unwrap();

    let TimerState::Running { entry } = core.start_timer(start(Some(&t.id))).await.unwrap() else {
        panic!("running")
    };
    assert_eq!(entry.task_id.as_deref(), Some(t.id.as_str()));
    assert_eq!(core.get_task(&t.id).await.unwrap().status, TaskStatus::Progress);

    core.start_timer(start(Some(&done.id))).await.unwrap();
    assert_eq!(core.get_task(&done.id).await.unwrap().status, TaskStatus::Done);
    assert!(core.start_timer(start(Some("missing"))).await.is_err());

    // Pause and resume keep the task.
    core.pause_timer().await.unwrap();
    let TimerState::Running { entry } = core.resume_timer().await.unwrap() else {
        panic!("running")
    };
    assert_eq!(entry.task_id.as_deref(), Some(done.id.as_str()));
}

#[tokio::test]
async fn entries_need_a_live_task() {
    let (core, _) = setup().await;
    let t = core.create_task(task("A")).await.unwrap();
    core.delete_task(&t.id).await.unwrap();
    let err = core
        .create_entry(entry(Some(&t.id), T0, T0 + MIN))
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Validation { ref field, .. } if field == "taskId"));
    assert!(core
        .create_entry(entry(Some("unknown"), T0, T0 + MIN))
        .await
        .is_err());
}

#[tokio::test]
async fn split_merge_and_duplicate_keep_the_task() {
    let (core, _) = setup().await;
    let t = core.create_task(task("A")).await.unwrap();
    let e = core
        .create_entry(entry(Some(&t.id), T0, T0 + 60 * MIN))
        .await
        .unwrap();
    assert_eq!(
        core.get_entry(&e.id).await.unwrap().task_id.as_deref(),
        Some(t.id.as_str())
    );
    let (a, b) = core.split_entry(&e.id, T0 + 30 * MIN).await.unwrap();
    assert_eq!(a.task_id, b.task_id);
    let copy = core.duplicate_entry(&b.id).await.unwrap();
    assert_eq!(copy.task_id.as_deref(), Some(t.id.as_str()));
    let merged = core
        .merge_entries(
            &[a.id.clone(), b.id.clone()],
            entry(Some(&t.id), T0, T0 + 60 * MIN),
        )
        .await
        .unwrap();
    assert_eq!(merged.task_id.as_deref(), Some(t.id.as_str()));
}

#[tokio::test]
async fn a_task_with_entries_cannot_be_deleted() {
    let (core, _) = setup().await;
    let t = core.create_task(task("A")).await.unwrap();
    let e = core.create_entry(entry(Some(&t.id), T0, T0 + MIN)).await.unwrap();
    let err = core.delete_task(&t.id).await.unwrap_err();
    assert!(matches!(err, Error::Conflict(ref m) if m.contains("done")));
    core.delete_entry(&e.id).await.unwrap();
    core.delete_task(&t.id).await.unwrap();
    assert!(core.get_task(&t.id).await.is_err());
}

#[tokio::test]
async fn tasks_are_not_synced_in_phase_one() {
    let (core, _) = setup().await;
    let t = core.create_task(task("A")).await.unwrap();
    core.set_task_status(&t.id, TaskStatus::Done, None).await.unwrap();
    let outbox = core.sync_outbox(SYNC_BATCH).await.unwrap();
    assert!(outbox.changes.iter().all(|c| c.table != "task"));
}

#[tokio::test]
async fn a_pulled_entry_may_name_an_unknown_task() {
    let (a, _) = setup().await;
    let t = a.create_task(task("A")).await.unwrap();
    let e = a.create_entry(entry(Some(&t.id), T0, T0 + MIN)).await.unwrap();
    let outbox = a.sync_outbox(SYNC_BATCH).await.unwrap();
    let change = outbox.changes.iter().find(|c| c.row_id == e.id).unwrap();
    assert_eq!(change.fields["taskId"], serde_json::json!(t.id));

    let mut rows: BTreeMap<(String, String), RowState> = BTreeMap::new();
    for change in &outbox.changes {
        let key = (change.table.clone(), change.row_id.clone());
        let (state, outcome) = merge(rows.get(&key), change, Actor { manager: true });
        if outcome == Outcome::Applied {
            rows.insert(key, state);
        }
    }
    let remote: Vec<RemoteRow> = rows
        .iter()
        .map(|((table, id), state)| RemoteRow {
            workspace_id: "server-workspace".into(),
            table: table.clone(),
            row_id: id.clone(),
            fields: state.fields.clone(),
            deleted: state.deleted.clone(),
        })
        .collect();

    let b = Core::open_in_memory(Arc::new(ManualClock::new(T0)))
        .await
        .unwrap();
    let report = b.sync_apply(&remote).await.unwrap();
    assert_eq!(report.conflicts, 0);
    let pulled = b.get_entry(&e.id).await.unwrap();
    assert_eq!(pulled.task_id.as_deref(), Some(t.id.as_str()));
    assert!(b.get_task(&t.id).await.is_err(), "the task is unknown here");
}

#[tokio::test]
async fn entries_without_a_task_have_none() {
    let (core, _) = setup().await;
    let e = core.create_entry(entry(None, T0, T0 + MIN)).await.unwrap();
    assert_eq!(core.get_entry(&e.id).await.unwrap().task_id, None);
}

#[tokio::test]
async fn tags_are_stored_and_listed_with_the_task() {
    let (core, _) = setup().await;
    let tag = core
        .create_tag(zeima_core::model::TagInput {
            name: "Dev".into(),
            color: "#22c55e".into(),
            project_id: None,
            group_name: None,
        })
        .await
        .unwrap();
    let t = core
        .create_task(TaskInput {
            tag_ids: vec![tag.id.clone()],
            ..task("A")
        })
        .await
        .unwrap();
    assert_eq!(t.tag_ids, vec![tag.id.clone()]);
    assert_eq!(core.get_task(&t.id).await.unwrap().tag_ids, vec![tag.id.clone()]);
    let listed = core.list_tasks(TaskFilter::default()).await.unwrap();
    assert_eq!(listed[0].task.tag_ids, vec![tag.id.clone()]);
    let updated = core.update_task(&t.id, task("A")).await.unwrap();
    assert!(updated.tag_ids.is_empty());
}

async fn with_activity_task(core: &Core, title: &str, activity: bool) -> zeima_core::model::Task {
    core.create_task(TaskInput {
        activity_id: if activity { common::activity() } else { None },
        ..task(title)
    })
    .await
    .unwrap()
}

async fn status_of(core: &Core, id: &str) -> TaskStatus {
    core.get_task(id).await.unwrap().status
}

#[tokio::test]
async fn the_timer_moves_tasks_between_progress_and_paused() {
    let (core, clock) = setup().await;
    let a = with_activity_task(&core, "A", true).await;
    let b = with_activity_task(&core, "B", true).await;

    core.start_timer(start(Some(&a.id))).await.unwrap();
    assert_eq!(status_of(&core, &a.id).await, TaskStatus::Progress);

    // Another task: the first one is paused, the new one in progress.
    clock.advance(MIN);
    core.start_timer(start(Some(&b.id))).await.unwrap();
    assert_eq!(status_of(&core, &a.id).await, TaskStatus::Paused);
    assert_eq!(status_of(&core, &b.id).await, TaskStatus::Progress);

    // Pause, resume.
    core.pause_timer().await.unwrap();
    assert_eq!(status_of(&core, &b.id).await, TaskStatus::Paused);
    core.resume_timer().await.unwrap();
    assert_eq!(status_of(&core, &b.id).await, TaskStatus::Progress);

    // Something without a task.
    core.start_timer(start(None)).await.unwrap();
    assert_eq!(status_of(&core, &b.id).await, TaskStatus::Paused);

    // Start again on a paused task, then stop.
    core.start_timer(start(Some(&a.id))).await.unwrap();
    assert_eq!(status_of(&core, &a.id).await, TaskStatus::Progress);
    core.stop_timer().await.unwrap();
    assert_eq!(status_of(&core, &a.id).await, TaskStatus::Paused);

    // A done task stays done when its timer stops.
    core.start_timer(start(Some(&a.id))).await.unwrap();
    core.set_task_status(&a.id, TaskStatus::Done, None).await.unwrap();
    assert_eq!(status_of(&core, &a.id).await, TaskStatus::Done);
}

#[tokio::test]
async fn only_one_task_is_in_progress() {
    let (core, _) = setup().await;
    let a = with_activity_task(&core, "A", true).await;
    let b = with_activity_task(&core, "B", true).await;
    core.set_task_status(&a.id, TaskStatus::Progress, None)
        .await
        .unwrap();
    core.set_task_status(
        &b.id,
        TaskStatus::Progress,
        Some(ConflictChoice::SwitchPausePrevious),
    )
    .await
    .unwrap();
    let progress = core
        .list_tasks(TaskFilter {
            statuses: Some(vec![TaskStatus::Progress]),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(progress.len(), 1);
    assert_eq!(progress[0].task.id, b.id);
    assert_eq!(status_of(&core, &a.id).await, TaskStatus::Paused);
}

#[tokio::test]
async fn changing_a_status_moves_the_timer() {
    let (core, _) = setup().await;
    let a = with_activity_task(&core, "A", true).await;

    // In progress starts a timer on the task.
    core.set_task_status(&a.id, TaskStatus::Progress, None)
        .await
        .unwrap();
    let TimerState::Running { entry } = core.timer_state().await.unwrap() else {
        panic!("running")
    };
    assert_eq!(entry.task_id.as_deref(), Some(a.id.as_str()));

    // Paused pauses it; in progress resumes it.
    core.set_task_status(&a.id, TaskStatus::Paused, None)
        .await
        .unwrap();
    assert!(matches!(
        core.timer_state().await.unwrap(),
        TimerState::Paused { .. }
    ));
    core.set_task_status(&a.id, TaskStatus::Progress, None)
        .await
        .unwrap();
    assert!(matches!(
        core.timer_state().await.unwrap(),
        TimerState::Running { .. }
    ));

    // Done stops it, and reopening starts a new one.
    let done = core.set_task_status(&a.id, TaskStatus::Done, None).await.unwrap();
    assert!(done.completed_at.is_some());
    assert_eq!(core.timer_state().await.unwrap(), TimerState::Idle);
    core.set_task_status(&a.id, TaskStatus::Progress, None)
        .await
        .unwrap();
    assert!(matches!(
        core.timer_state().await.unwrap(),
        TimerState::Running { .. }
    ));
    assert_eq!(status_of(&core, &a.id).await, TaskStatus::Progress);

    // To do while paused stops the timer.
    core.pause_timer().await.unwrap();
    core.set_task_status(&a.id, TaskStatus::Todo, None).await.unwrap();
    assert_eq!(core.timer_state().await.unwrap(), TimerState::Idle);
}

#[tokio::test]
async fn another_tasks_status_leaves_the_timer_alone() {
    let (core, _) = setup().await;
    let a = with_activity_task(&core, "A", true).await;
    let b = with_activity_task(&core, "B", true).await;
    core.set_task_status(&a.id, TaskStatus::Progress, None)
        .await
        .unwrap();
    core.set_task_status(&b.id, TaskStatus::Done, None).await.unwrap();
    core.set_task_status(&b.id, TaskStatus::Paused, None)
        .await
        .unwrap();
    assert!(matches!(
        core.timer_state().await.unwrap(),
        TimerState::Running { .. }
    ));
    assert_eq!(status_of(&core, &a.id).await, TaskStatus::Progress);
}

#[tokio::test]
async fn in_progress_without_an_activity_fails_and_changes_nothing() {
    let (core, _) = setup().await;
    let t = with_activity_task(&core, "A", false).await;
    let err = core
        .set_task_status(&t.id, TaskStatus::Progress, None)
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Validation { ref field, .. } if field == "activityId"));
    assert_eq!(status_of(&core, &t.id).await, TaskStatus::Todo);
    assert_eq!(core.timer_state().await.unwrap(), TimerState::Idle);
}

#[tokio::test]
async fn migration_0036_keeps_existing_tasks() {
    use sqlx::sqlite::SqliteConnectOptions;
    let opts = SqliteConnectOptions::new().in_memory(true).foreign_keys(false);
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(opts)
        .await
        .unwrap();
    let sql_of = |v: i64| {
        zeima_core::db::MIGRATOR
            .iter()
            .find(|m| m.version == v)
            .unwrap()
            .sql
            .as_str()
            .to_string()
    };
    for m in zeima_core::db::MIGRATOR.iter().filter(|m| m.version <= 35) {
        sqlx::raw_sql(sqlx::AssertSqlSafe(m.sql.as_str().to_string()))
            .execute(&pool)
            .await
            .unwrap();
    }
    sqlx::raw_sql(
        "INSERT INTO task (id, workspace_id, user_id, title, status, tag_ids_json, note, created_at, updated_at, hlc, origin_device)
         VALUES ('t1', 'w', 'u', 'Old', 'progress', '[\"x\"]', 'n', 1, 2, 'h', 'd')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::raw_sql(sqlx::AssertSqlSafe(sql_of(36)))
        .execute(&pool)
        .await
        .unwrap();
    let row: (String, String, String, String) =
        sqlx::query_as("SELECT title, status, tag_ids_json, note FROM task WHERE id = 't1'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        row,
        ("Old".into(), "progress".into(), "[\"x\"]".into(), "n".into())
    );
    sqlx::raw_sql("UPDATE task SET status = 'paused' WHERE id = 't1'")
        .execute(&pool)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_timer_on_something_else_is_a_conflict_that_changes_nothing() {
    let (core, _) = setup().await;
    let a = with_activity_task(&core, "A", true).await;
    let b = with_activity_task(&core, "B", true).await;
    core.set_task_status(&a.id, TaskStatus::Progress, None)
        .await
        .unwrap();

    let err = core
        .set_task_status(&b.id, TaskStatus::Progress, None)
        .await
        .unwrap_err();
    let Error::TimerConflict(c) = err else {
        panic!("conflict")
    };
    assert_eq!(c.task_id.as_deref(), Some(a.id.as_str()));
    assert_eq!(c.task_title.as_deref(), Some("A"));
    assert!(!c.paused);
    assert_eq!(status_of(&core, &a.id).await, TaskStatus::Progress);
    assert_eq!(status_of(&core, &b.id).await, TaskStatus::Todo);
    let TimerState::Running { entry } = core.timer_state().await.unwrap() else {
        panic!("running")
    };
    assert_eq!(entry.task_id.as_deref(), Some(a.id.as_str()));

    // A paused timer on something else conflicts too; one on this task does not.
    core.pause_timer().await.unwrap();
    assert!(matches!(
        core.set_task_status(&b.id, TaskStatus::Progress, None).await,
        Err(Error::TimerConflict(c)) if c.paused
    ));
    core.set_task_status(&a.id, TaskStatus::Progress, None)
        .await
        .unwrap();
}

#[tokio::test]
async fn an_explicit_stop_marks_the_task_done_but_implicit_ones_pause_it() {
    let (core, clock) = setup().await;
    let a = with_activity_task(&core, "A", true).await;
    let b = with_activity_task(&core, "B", true).await;

    // Explicit stop: done, with a completion time.
    core.start_timer(start(Some(&a.id))).await.unwrap();
    clock.advance(MIN);
    core.stop_timer_explicit().await.unwrap();
    let done = core.get_task(&a.id).await.unwrap();
    assert_eq!(done.status, TaskStatus::Done);
    assert!(done.completed_at.is_some());

    // Explicit stop of a paused timer: its task is done too.
    core.start_timer(start(Some(&b.id))).await.unwrap();
    core.pause_timer().await.unwrap();
    assert_eq!(status_of(&core, &b.id).await, TaskStatus::Paused);
    core.stop_timer_explicit().await.unwrap();
    assert_eq!(status_of(&core, &b.id).await, TaskStatus::Done);

    // Implicit stop and switching: paused.
    core.set_task_status(&a.id, TaskStatus::Todo, None).await.unwrap();
    core.start_timer(start(Some(&a.id))).await.unwrap();
    core.stop_timer().await.unwrap();
    assert_eq!(status_of(&core, &a.id).await, TaskStatus::Paused);
    core.start_timer(start(Some(&a.id))).await.unwrap();
    core.start_timer(start(Some(&b.id))).await.unwrap();
    assert_eq!(status_of(&core, &a.id).await, TaskStatus::Paused);

    // An entry without a task changes no task.
    core.start_timer(start(None)).await.unwrap();
    core.stop_timer_explicit().await.unwrap();
    assert_eq!(status_of(&core, &a.id).await, TaskStatus::Paused);
    assert_eq!(status_of(&core, &b.id).await, TaskStatus::Done);
}

#[tokio::test]
async fn status_only_moves_the_task_and_leaves_the_timer_alone() {
    let (core, _) = setup().await;
    let a = with_activity_task(&core, "A", true).await;
    let b = with_activity_task(&core, "B", true).await;
    core.set_task_status(&a.id, TaskStatus::Progress, None)
        .await
        .unwrap();
    let before = core.timer_state().await.unwrap();

    let b_now = core
        .set_task_status(&b.id, TaskStatus::Progress, Some(ConflictChoice::StatusOnly))
        .await
        .unwrap();
    assert_eq!(b_now.status, TaskStatus::Progress);
    // Two tasks in progress, the timer still on A and unchanged.
    assert_eq!(status_of(&core, &a.id).await, TaskStatus::Progress);
    assert_eq!(core.timer_state().await.unwrap(), before);
    let TimerState::Running { entry } = core.timer_state().await.unwrap() else {
        panic!("running")
    };
    assert_eq!(entry.task_id.as_deref(), Some(a.id.as_str()));
}

#[tokio::test]
async fn pausing_the_previous_task_switches() {
    let (core, _) = setup().await;
    let a = with_activity_task(&core, "A", true).await;
    let b = with_activity_task(&core, "B", true).await;
    core.set_task_status(&a.id, TaskStatus::Progress, None)
        .await
        .unwrap();
    core.set_task_status(
        &b.id,
        TaskStatus::Progress,
        Some(ConflictChoice::SwitchPausePrevious),
    )
    .await
    .unwrap();
    assert_eq!(status_of(&core, &a.id).await, TaskStatus::Paused);
    assert_eq!(status_of(&core, &b.id).await, TaskStatus::Progress);
    let TimerState::Running { entry } = core.timer_state().await.unwrap() else {
        panic!("running")
    };
    assert_eq!(entry.task_id.as_deref(), Some(b.id.as_str()));
}

#[tokio::test]
async fn completing_the_previous_task_switches() {
    let (core, _) = setup().await;
    let a = with_activity_task(&core, "A", true).await;
    let b = with_activity_task(&core, "B", true).await;
    core.set_task_status(&a.id, TaskStatus::Progress, None)
        .await
        .unwrap();
    core.set_task_status(
        &b.id,
        TaskStatus::Progress,
        Some(ConflictChoice::SwitchCompletePrevious),
    )
    .await
    .unwrap();
    let prev = core.get_task(&a.id).await.unwrap();
    assert_eq!(prev.status, TaskStatus::Done);
    assert!(prev.completed_at.is_some());
    assert_eq!(status_of(&core, &b.id).await, TaskStatus::Progress);
}

#[tokio::test]
async fn completing_needs_a_previous_task() {
    let (core, _) = setup().await;
    let b = with_activity_task(&core, "B", true).await;
    core.start_timer(start(None)).await.unwrap();
    let err = core
        .set_task_status(
            &b.id,
            TaskStatus::Progress,
            Some(ConflictChoice::SwitchCompletePrevious),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, Error::Validation { .. }));
    assert_eq!(status_of(&core, &b.id).await, TaskStatus::Todo);
    // Without a task the entry can still be switched away from.
    core.set_task_status(
        &b.id,
        TaskStatus::Progress,
        Some(ConflictChoice::SwitchPausePrevious),
    )
    .await
    .unwrap();
    assert_eq!(status_of(&core, &b.id).await, TaskStatus::Progress);
}

#[tokio::test]
async fn done_tasks_are_archived_after_a_week_and_reopening_clears_it() {
    const DAY: i64 = 24 * 60 * MIN;
    let (core, clock) = setup().await;
    let t = core.create_task(task("Old")).await.unwrap();
    core.set_task_status(&t.id, TaskStatus::Done, None).await.unwrap();
    let all = TaskFilter {
        include_archived: true,
        ..Default::default()
    };

    clock.advance(6 * DAY);
    let items = core.list_tasks(TaskFilter::default()).await.unwrap();
    assert_eq!(items.len(), 1);
    assert!(!items[0].archived);

    clock.advance(DAY + MIN);
    assert!(core.list_tasks(TaskFilter::default()).await.unwrap().is_empty());
    let items = core.list_tasks(all.clone()).await.unwrap();
    assert_eq!(items.len(), 1);
    assert!(items[0].archived);

    // Reopening clears the completion time, so the task is listed again.
    core.set_task_status(&t.id, TaskStatus::Todo, None).await.unwrap();
    assert!(core.get_task(&t.id).await.unwrap().completed_at.is_none());
    let items = core.list_tasks(TaskFilter::default()).await.unwrap();
    assert_eq!(items.len(), 1);
    assert!(!items[0].archived);
}

#[tokio::test]
async fn manual_archive_overrides_the_automatic_rule() {
    const DAY: i64 = 24 * 60 * MIN;
    let (core, clock) = setup().await;
    let with = |t: &zeima_core::model::Task, want: Option<bool>| TaskInput {
        title: t.title.clone(),
        status: t.status,
        archived_override: want,
        ..task(&t.title)
    };
    // A to do task archived by hand is hidden, and shows as archived when asked for.
    let t = core.create_task(task("Todo")).await.unwrap();
    // Rows (new, or from before the migration) have no override.
    assert_eq!(t.archived_override, None);
    let t = core.update_task(&t.id, with(&t, Some(true))).await.unwrap();
    assert_eq!(t.archived_override, Some(true));
    assert_eq!(visible(&core).await, 0);
    let all = core
        .list_tasks(TaskFilter {
            include_archived: true,
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(all[0].archived);

    // Setting the state the automatic rule gives stores nothing.
    let t = core.update_task(&t.id, with(&t, Some(false))).await.unwrap();
    assert_eq!(t.archived_override, None);
    assert_eq!(visible(&core).await, 1);

    // An old done task kept by hand stays visible.
    let t = core
        .update_task(
            &t.id,
            TaskInput {
                status: TaskStatus::Done,
                ..with(&t, None)
            },
        )
        .await
        .unwrap();
    clock.advance(8 * DAY);
    assert_eq!(visible(&core).await, 0);
    let t = core.update_task(&t.id, with(&t, Some(false))).await.unwrap();
    assert_eq!(t.archived_override, Some(false));
    assert_eq!(visible(&core).await, 1);

    // A status change puts it back under the automatic rule.
    core.set_task_status(&t.id, TaskStatus::Todo, None).await.unwrap();
    assert_eq!(core.get_task(&t.id).await.unwrap().archived_override, None);
    let t = core.update_task(&t.id, with(&t, Some(true))).await.unwrap();
    assert_eq!(t.archived_override, Some(true));
    core.set_task_status(&t.id, TaskStatus::Paused, None)
        .await
        .unwrap();
    assert_eq!(core.get_task(&t.id).await.unwrap().archived_override, None);
}

async fn visible(core: &Core) -> usize {
    core.list_tasks(TaskFilter::default()).await.unwrap().len()
}
