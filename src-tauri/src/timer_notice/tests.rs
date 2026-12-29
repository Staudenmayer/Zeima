use serde_json::json;
use zeima_core::clock::{Clock, ManualClock};
use zeima_core::model::{ActivityInput, StartTimer, TaskInput, TaskStatus, TimeEntry};

use zeima_core::policy::PolicySettings;

use super::*;

const MIN: i64 = 60_000;

/// `PROBLEM` is shared: tests that write or clear it take turns.
static PROBLEM_TESTS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn now() -> i64 {
    SystemClock.now_ms()
}

struct Db {
    dir: tempfile::TempDir,
    core: Arc<Core>,
    clock: Arc<ManualClock>,
    activity: String,
    /// Where the fixture's clock starts: an hour ago.
    t0: i64,
}

impl Db {
    async fn new() -> Db {
        let dir = tempfile::tempdir().unwrap();
        let t0 = now() - 60 * MIN;
        let clock = Arc::new(ManualClock::new(t0));
        let core = Core::open(&dir.path().join("zeima.db"), clock.clone())
            .await
            .unwrap();
        let activity = activity(&core, "Coding").await;
        Db {
            dir,
            core: Arc::new(core),
            clock,
            activity,
            t0,
        }
    }

    fn cores(&self) -> Vec<Arc<Core>> {
        vec![self.core.clone()]
    }

    async fn start(&self, note: &str) -> String {
        start(&self.core, &self.activity, None, note).await
    }

    async fn entries(&self) -> Vec<(i64, Option<i64>)> {
        sqlx::query_as("SELECT start_at, end_at FROM time_entry WHERE deleted_at IS NULL ORDER BY start_at")
            .fetch_all(self.core.pool())
            .await
            .unwrap()
    }

    async fn pauses(&self) -> i64 {
        sqlx::query_scalar("SELECT COUNT(*) FROM pause")
            .fetch_one(self.core.pool())
            .await
            .unwrap()
    }
}

async fn activity(core: &Core, name: &str) -> String {
    core.create_activity(ActivityInput {
        name: name.into(),
        color: "#3b82f6".into(),
        archived: false,
    })
    .await
    .unwrap()
    .id
}

async fn start(core: &Core, activity: &str, task: Option<&str>, note: &str) -> String {
    let state = core
        .start_timer(StartTimer {
            activity_id: Some(activity.into()),
            project_id: None,
            tag_ids: vec![],
            note: note.into(),
            billable: None,
            task_id: task.map(Into::into),
            addon_fields: None,
        })
        .await
        .unwrap();
    running(state).id
}

fn running(state: TimerState) -> TimeEntry {
    match state {
        TimerState::Running { entry } => entry,
        other => panic!("not running: {other:?}"),
    }
}

fn tap(op: Op, entry_id: &str, at: i64) -> Option<Tap> {
    Some(Tap {
        op,
        entry_id: entry_id.into(),
        at,
        last_try: false,
    })
}

async fn shown(cores: &[Arc<Core>], de: bool) -> TimerNotice {
    notice(cores, de).await.unwrap().unwrap()
}

#[test]
fn ops() {
    assert_eq!(Op::parse("pause"), Some(Op::Pause));
    assert_eq!(Op::parse("resume"), Some(Op::Resume));
    assert_eq!(Op::parse("stop"), Some(Op::Stop));
    assert_eq!(Op::parse("refresh"), None);
}

#[tokio::test]
async fn every_action_happens_once() {
    let db = Db::new().await;
    let first = db.start("").await;
    let cores = db.cores();
    db.clock.advance(30 * MIN);
    let t = db.t0;

    assert_eq!(
        apply(&cores, Op::Pause, &first, t + 10 * MIN).await,
        Outcome::Done
    );
    assert_eq!(
        apply(&cores, Op::Pause, &first, t + 11 * MIN).await,
        Outcome::Unchanged
    );
    assert_eq!(
        apply(&cores, Op::Resume, &first, t + 15 * MIN).await,
        Outcome::Done
    );
    assert_eq!(
        apply(&cores, Op::Resume, &first, t + 16 * MIN).await,
        Outcome::Unchanged
    );
    let second = running(db.core.timer_state().await.unwrap()).id;
    assert_eq!(
        apply(&cores, Op::Stop, &second, t + 20 * MIN).await,
        Outcome::Done
    );
    assert_eq!(
        apply(&cores, Op::Stop, &second, t + 21 * MIN).await,
        Outcome::Unchanged
    );

    assert_eq!(db.pauses().await, 1);
    assert_eq!(
        db.entries().await,
        [(t, Some(t + 10 * MIN)), (t + 15 * MIN, Some(t + 20 * MIN))]
    );
}

#[tokio::test]
async fn a_tap_for_an_entry_that_ended_or_changed_does_nothing() {
    let db = Db::new().await;
    let old = db.start("").await;
    db.clock.advance(MIN);
    let new = db.start("").await;
    let cores = db.cores();
    for op in [Op::Pause, Op::Resume, Op::Stop] {
        assert_eq!(apply(&cores, op, &old, now()).await, Outcome::Unchanged);
        assert_eq!(apply(&cores, op, "", now()).await, Outcome::Unchanged);
    }
    assert_eq!(running(db.core.timer_state().await.unwrap()).id, new);
    db.core.stop_timer().await.unwrap();
    assert_eq!(apply(&cores, Op::Stop, &new, now()).await, Outcome::Unchanged);
}

#[tokio::test]
async fn stop_after_pause_uses_the_same_entry() {
    let db = Db::new().await;
    let id = db.start("").await;
    let cores = db.cores();
    assert_eq!(apply(&cores, Op::Pause, &id, now()).await, Outcome::Done);
    assert_eq!(shown(&cores, false).await.entry_id, id);
    assert_eq!(apply(&cores, Op::Stop, &id, now()).await, Outcome::Done);
    assert_eq!(notice(&cores, false).await.unwrap(), None);
}

async fn organization(db: &Db) -> Arc<Core> {
    db.core
        .adopt_org_workspace("ws-org", "org-1", "Acme", "alice", "Alice")
        .await
        .unwrap();
    db.core
        .set_meta(crate::workspaces::ACCOUNT_USER_KEY, "alice")
        .await
        .unwrap();
    Arc::new(db.core.scoped("ws-org", "alice"))
}

#[tokio::test]
async fn an_organization_timer_is_found_while_the_personal_workspace_is_active() {
    let db = Db::new().await;
    let org = organization(&db).await;
    let activity = activity(&org, "Client work").await;
    let id = start(&org, &activity, None, "").await;
    let personal = db.core.ctx().workspace_id.clone();
    let cores = cores_active_first(&db.core, &personal).await.unwrap();
    assert_eq!(cores[0].ctx().workspace_id, personal);
    assert_eq!(
        cores_active_first(&db.core, "ws-org").await.unwrap()[0]
            .ctx()
            .workspace_id,
        "ws-org"
    );

    assert_eq!(shown(&cores, false).await.title, "Client work");
    assert_eq!(apply(&cores, Op::Stop, &id, now()).await, Outcome::Done);
    assert_eq!(org.timer_state().await.unwrap(), TimerState::Idle);
}

#[tokio::test]
async fn stop_completes_the_task() {
    let db = Db::new().await;
    let task = db
        .core
        .create_task(TaskInput {
            title: "Write   the\nreport".into(),
            project_id: None,
            activity_id: None,
            status: TaskStatus::Todo,
            archived_override: None,
            due_date: None,
            estimate_minutes: None,
            assignee_ids: vec![],
            tag_ids: vec![],
            note: String::new(),
        })
        .await
        .unwrap();
    let id = start(&db.core, &db.activity, Some(&task.id), "a note").await;
    let cores = db.cores();
    assert_eq!(shown(&cores, false).await.text, "Write the report");
    assert_eq!(apply(&cores, Op::Stop, &id, now()).await, Outcome::Done);
    assert_eq!(db.core.get_task(&task.id).await.unwrap().status, TaskStatus::Done);
}

#[tokio::test]
async fn a_policy_refuses_the_stop_and_the_timer_keeps_running() {
    let _turn = PROBLEM_TESTS.lock().await;
    let db = Db::new().await;
    let org = organization(&db).await;
    let activity = activity(&org, "Client work").await;
    let id = start(&org, &activity, None, "").await;
    org.save_policy(
        None,
        PolicySettings {
            require_project: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let cores = vec![org.clone()];
    let outcome = apply(&cores, Op::Stop, &id, now()).await;
    assert_eq!(outcome, Outcome::Refused);
    assert_eq!(running(org.timer_state().await.unwrap()).id, id);
    assert!(shown(&cores, false).await.text.starts_with("Open Zeima: "));
    assert!(shown(&cores, true).await.text.starts_with("Öffne Zeima: "));
    clear_problem();
    assert_eq!(shown(&cores, false).await.text, "");
}

#[tokio::test]
async fn what_is_shown() {
    let db = Db::new().await;
    let cores = db.cores();
    assert_eq!(notice(&cores, false).await.unwrap(), None);

    let long = format!("  first\nsecond\t{}", "ü".repeat(200));
    let id = db.start(&long).await;
    let running = shown(&cores, false).await;
    assert_eq!(running.entry_id, id);
    assert!(!running.paused);
    assert_eq!(running.started_at, db.t0);
    assert_eq!(running.title, "Coding");
    assert!(running.text.starts_with("first second ü"));
    assert_eq!(running.text.chars().count(), 100);
    assert_eq!(
        (running.public_title.as_str(), running.public_text.as_str()),
        ("Timer running", "")
    );
    assert_eq!(
        (running.toggle_label.as_str(), running.stop_label.as_str()),
        ("Pause", "Stop")
    );
    assert_eq!(running.channel_name, "Running timer");

    // A project that is gone is left out.
    let mut conn = db.core.pool().acquire().await.unwrap();
    for sql in [
        "PRAGMA foreign_keys = OFF",
        "UPDATE time_entry SET project_id = 'gone'",
        "PRAGMA foreign_keys = ON",
    ] {
        sqlx::query(sql).execute(&mut *conn).await.unwrap();
    }
    drop(conn);
    assert_eq!(shown(&cores, false).await.title, "Coding");
    sqlx::query("UPDATE time_entry SET project_id = NULL")
        .execute(db.core.pool())
        .await
        .unwrap();

    db.clock.advance(42 * MIN + 10_000);
    db.core.pause_timer().await.unwrap();
    db.clock.advance(MIN);
    let paused = shown(&cores, true).await;
    assert!(paused.paused);
    assert!(paused.text.starts_with("Pausiert · 0:42:10 · first second"));
    assert_eq!(paused.public_title, "Timer pausiert");
    assert_eq!(paused.public_text, "Pausiert · 0:42:10");
    assert_eq!(
        (paused.toggle_label.as_str(), paused.stop_label.as_str()),
        ("Fortsetzen", "Stoppen")
    );
    assert_eq!(paused.channel_name, "Laufender Timer");
    for public in [&paused.public_title, &paused.public_text] {
        assert!(!public.contains("Coding") && !public.contains("first"));
    }
}

#[tokio::test]
async fn a_missing_database_is_not_created() {
    let _turn = PROBLEM_TESTS.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let outcome = act(dir.path(), tap(Op::Stop, "x", now())).await;
    assert_eq!(outcome, Outcome::Unchanged);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[tokio::test]
async fn the_recorded_time_is_the_tap_not_when_it_is_applied() {
    let _turn = PROBLEM_TESTS.lock().await;
    let db = Db::new().await;
    let id = db.start("").await;
    let tapped = db.t0 + 7 * MIN;
    assert_eq!(
        act(db.dir.path(), tap(Op::Pause, &id, tapped)).await,
        Outcome::Done
    );
    assert_eq!(db.entries().await, [(db.t0, Some(tapped))]);
}

#[tokio::test]
async fn a_double_tap_gives_one_pause() {
    let _turn = PROBLEM_TESTS.lock().await;
    let db = Db::new().await;
    let id = db.start("").await;
    let (a, b) = tokio::join!(
        act(db.dir.path(), tap(Op::Pause, &id, now())),
        act(db.dir.path(), tap(Op::Pause, &id, now())),
    );
    assert!(matches!(
        (a, b),
        (Outcome::Done, Outcome::Unchanged) | (Outcome::Unchanged, Outcome::Done)
    ));
    assert_eq!(db.pauses().await, 1);
}

/// The platform keeps a tap on disk until it is answered, so one may be run again.
#[tokio::test]
async fn a_tap_run_twice_changes_nothing_the_second_time() {
    let _turn = PROBLEM_TESTS.lock().await;
    let db = Db::new().await;
    let id = db.start("").await;
    let (pause, resume) = (db.t0 + 5 * MIN, db.t0 + 9 * MIN);
    assert_eq!(
        act(db.dir.path(), tap(Op::Pause, &id, pause)).await,
        Outcome::Done
    );
    assert_eq!(
        act(db.dir.path(), tap(Op::Pause, &id, pause)).await,
        Outcome::Unchanged
    );
    assert_eq!(
        act(db.dir.path(), tap(Op::Resume, &id, resume)).await,
        Outcome::Done
    );
    assert_eq!(
        act(db.dir.path(), tap(Op::Resume, &id, resume)).await,
        Outcome::Unchanged
    );
    assert_eq!(db.entries().await, [(db.t0, Some(pause)), (resume, None)]);
    assert_eq!(db.pauses().await, 1);
}

#[tokio::test]
async fn an_action_waits_for_the_lock_that_app_start_holds() {
    let _turn = PROBLEM_TESTS.lock().await;
    let db = Db::new().await;
    let id = db.start("").await;
    let start_up = ACTION.lock().await;
    let dir = db.dir.path().to_path_buf();
    let entry = id.clone();
    let tap = tokio::spawn(async move { act(&dir, tap(Op::Stop, &entry, now())).await });
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!tap.is_finished());
    let app = Core::open(&db.dir.path().join("zeima.db"), Arc::new(SystemClock))
        .await
        .unwrap();
    assert_eq!(running(app.timer_state().await.unwrap()).id, id);
    drop(start_up);
    assert_eq!(tap.await.unwrap(), Outcome::Done);
    assert_eq!(app.timer_state().await.unwrap(), TimerState::Idle);
}

#[tokio::test]
async fn resume_from_outside_the_app_uses_the_zone_from_the_settings() {
    let _turn = PROBLEM_TESTS.lock().await;
    let db = Db::new().await;
    let settings = crate::settings::with_portable(&Default::default(), &json!({ "timezone": "Asia/Tokyo" }));
    crate::settings::save(&db.core, &settings).await.unwrap();
    let id = db.start("").await;
    db.core.pause_timer().await.unwrap();
    assert_eq!(
        act(db.dir.path(), tap(Op::Resume, &id, now())).await,
        Outcome::Done
    );
    assert_eq!(running(db.core.timer_state().await.unwrap()).tz, "Asia/Tokyo");
}

/// Pause, Resume and, before the notification was redrawn, Stop.
#[tokio::test]
async fn a_stop_right_after_resume_stops_the_resumed_entry() {
    let _turn = PROBLEM_TESTS.lock().await;
    let db = Db::new().await;
    let first = db.start("a note").await;
    let (t, dir) = (db.t0, db.dir.path());
    assert_eq!(act(dir, tap(Op::Pause, &first, t + 5 * MIN)).await, Outcome::Done);
    assert_eq!(
        act(dir, tap(Op::Resume, &first, t + 9 * MIN)).await,
        Outcome::Done
    );
    let second = running(db.core.timer_state().await.unwrap()).id;
    // A Stop from before the resume, and the Pause once more, leave the new entry alone.
    assert_eq!(
        act(dir, tap(Op::Stop, &first, t + 8 * MIN)).await,
        Outcome::Unchanged
    );
    assert_eq!(
        act(dir, tap(Op::Pause, &first, t + 10 * MIN)).await,
        Outcome::Unchanged
    );
    assert_eq!(running(db.core.timer_state().await.unwrap()).id, second);

    assert_eq!(
        act(dir, tap(Op::Stop, &first, t + 9 * MIN + 500)).await,
        Outcome::Done
    );
    assert_eq!(db.core.timer_state().await.unwrap(), TimerState::Idle);
    assert_eq!(
        act(dir, tap(Op::Stop, &first, t + 11 * MIN)).await,
        Outcome::Unchanged
    );
    assert_eq!(
        db.entries().await,
        [(t, Some(t + 5 * MIN)), (t + 9 * MIN, Some(t + 9 * MIN + 500))]
    );
}

#[tokio::test]
async fn a_stop_does_not_reach_other_work_started_from_the_pause() {
    let db = Db::new().await;
    let first = db.start("a note").await;
    db.core.pause_timer().await.unwrap();
    let other = db.start("something else").await;
    assert_eq!(
        apply(&db.cores(), Op::Stop, &first, now()).await,
        Outcome::Unchanged
    );
    assert_eq!(running(db.core.timer_state().await.unwrap()).id, other);
}

#[tokio::test]
async fn a_read_error_is_not_taken_for_no_timer() {
    let _turn = PROBLEM_TESTS.lock().await;
    let db = Db::new().await;
    let org = organization(&db).await;
    let activity = activity(&org, "Client work").await;
    let id = start(&org, &activity, None, "").await;
    let personal = db.core.ctx().workspace_id.clone();
    sqlx::query("ALTER TABLE workspace RENAME TO workspace_gone")
        .execute(db.core.pool())
        .await
        .unwrap();
    assert!(cores_active_first(&db.core, &personal).await.is_err());
    assert_eq!(
        apply_in(&db.core, &personal, Op::Stop, &id, now()).await,
        Outcome::Retry
    );
    clear_problem();
}

#[tokio::test]
async fn a_database_that_cannot_be_opened_keeps_the_tap() {
    let _turn = PROBLEM_TESTS.lock().await;
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("zeima.db"), "not a database, ".repeat(64)).unwrap();
    assert_eq!(act(dir.path(), tap(Op::Stop, "x", now())).await, Outcome::Retry);
}

#[tokio::test(start_paused = true)]
async fn waiting_for_the_lock_is_part_of_the_time_limit() {
    let _turn = PROBLEM_TESTS.lock().await;
    let dir = tempfile::tempdir().unwrap();
    let _held = ACTION.lock().await;
    let outcome = tokio::time::timeout(ACT_LIMIT * 2, act(dir.path(), tap(Op::Stop, "x", 0))).await;
    assert_eq!(outcome, Ok(Outcome::Retry));
}

/// The rows may carry stamps from a clock ahead of this one, and this process has seen none of them.
#[tokio::test]
async fn a_write_from_outside_the_app_sorts_after_what_is_stored() {
    let _turn = PROBLEM_TESTS.lock().await;
    let db = Db::new().await;
    db.clock.set(now() + 60 * MIN);
    let id = db.start("").await;
    let stamp = || async {
        sqlx::query_scalar::<_, String>("SELECT hlc FROM time_entry")
            .fetch_one(db.core.pool())
            .await
            .unwrap()
    };
    let before = stamp().await;
    assert_eq!(act(db.dir.path(), tap(Op::Stop, &id, now())).await, Outcome::Done);
    assert!(stamp().await > before);
}

#[tokio::test]
async fn a_resume_that_is_not_possible_says_so_without_names() {
    let _turn = PROBLEM_TESTS.lock().await;
    let db = Db::new().await;
    let id = db.start("").await;
    db.core.pause_timer().await.unwrap();
    // The activity is gone: deleted on another device.
    sqlx::query("UPDATE activity SET deleted_at = 1")
        .execute(db.core.pool())
        .await
        .unwrap();
    let cores = db.cores();
    assert_eq!(apply(&cores, Op::Resume, &id, now()).await, Outcome::Refused);
    let shown = shown(&cores, false).await;
    assert!(shown.text.starts_with("Could not resume."));
    assert_eq!(shown.public_title, "Open Zeima");
    assert_eq!(shown.public_text, shown.text);
    clear_problem();
}

#[test]
fn what_is_told_about_a_tap() {
    let at = 1_790_000_000_000;
    let said = |op, outcome, last_try, later| {
        let tap = Tap {
            op,
            entry_id: String::new(),
            at,
            last_try,
        };
        let report = Report {
            outcome,
            de: false,
            tz: "UTC".into(),
        };
        message(&tap, &report, at + later)
    };
    assert_eq!(said(Op::Stop, Outcome::Done, false, 1_000), None);
    assert_eq!(said(Op::Stop, Outcome::Unchanged, false, 10 * MIN), None);
    assert_eq!(
        said(Op::Stop, Outcome::Done, false, 10 * MIN).unwrap(),
        "Your stop from 14:13 was only saved now. Check your entries in Zeima."
    );
    assert!(said(Op::Pause, Outcome::Retry, false, 0)
        .unwrap()
        .starts_with("Could not save your pause."));
    assert!(said(Op::Resume, Outcome::Retry, true, 0)
        .unwrap()
        .starts_with("Your resume from 14:13 could not be saved."));
}

/// `shade` is what the platform shows after the alerts of each tap.
#[test]
fn a_later_tap_leaves_an_earlier_taps_message() {
    let now = 1_790_000_000_000;
    let mut shade = std::collections::HashMap::new();
    let mut answer = |at, outcome| {
        let tap = Tap {
            op: Op::Stop,
            entry_id: String::new(),
            at,
            last_try: false,
        };
        let report = Report {
            outcome,
            de: false,
            tz: "UTC".into(),
        };
        for (own, text) in alerts(&tap, &report, now) {
            match text {
                Some(text) => shade.insert(own, text),
                None => shade.remove(&own),
            };
        }
        shade.keys().copied().collect::<std::collections::HashSet<_>>()
    };
    let late = now - 10 * MIN;
    assert_eq!(answer(late, Outcome::Retry), [None].into());
    assert_eq!(answer(late, Outcome::Done), [Some(late)].into());
    assert_eq!(answer(now, Outcome::Done), [Some(late)].into());
    // "Not saved yet" goes with every answer that settles a tap.
    for outcome in [Outcome::Done, Outcome::Unchanged, Outcome::Refused] {
        answer(now, Outcome::Retry);
        assert_eq!(answer(now, outcome), [Some(late)].into());
    }
}
