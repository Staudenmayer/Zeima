//! Per-resource permissions at the tool level: what each call needs, the strictest decision, neutral probes,
//! name hiding and the identical deny text (docs/mcp-design.md section 13).

mod common;

use std::sync::Arc;

use common::*;
use serde_json::{json, Value};
use zeima_mcp::types::{EntryView, SummaryGroupData, TimerStatus, TimerView};
use zeima_mcp::*;

type Srv = ZeimaServer<FakeBackend, MatrixGate>;

const T0: i64 = 1_796_284_800_000; // 2026-12-03T08:00:00Z

fn setup(matrix: PolicyMatrix) -> (Srv, Arc<FakeBackend>, Arc<MatrixGate>) {
    let b = Arc::new(FakeBackend::new(vec![rich_entry("e1")]));
    let g = Arc::new(MatrixGate::new(matrix));
    let s = ZeimaServer::new(
        b.clone(),
        g.clone(),
        ConnCtx {
            integration_id: "int1".into(),
            integration_name: "Test".into(),
            client_kind: "custom".into(),
        },
    );
    (s, b, g)
}

/// An entry that carries a name of every resource.
fn rich_entry(id: &str) -> EntryView {
    let mut e = entry(id, T0, 60, "note");
    e.tag_ids = vec!["t1".into()];
    e.tag_names = vec!["urgent".into()];
    e.task_id = Some("k1".into());
    e.task_title = Some("Write docs".into());
    e
}

fn running(task: bool) -> TimerView {
    let mut e = rich_entry("run");
    e.end_ms = None;
    if !task {
        e.task_id = None;
        e.task_title = None;
    }
    TimerView {
        status: TimerStatus::Running,
        entry: Some(e),
        paused_since_ms: None,
    }
}

/// The default matrix with some cells replaced: `(resource, read, write, delete)`.
fn matrix(cells: &[(Resource, Decision, Decision, Decision)]) -> PolicyMatrix {
    let base = PolicyMatrix::default();
    PolicyMatrix::from_cells(
        base.cells
            .iter()
            .map(|c| match cells.iter().find(|x| x.0 == c.resource) {
                Some(&(resource, read, write, delete)) => ResourcePolicy {
                    resource,
                    read,
                    write,
                    delete,
                    always_allow_write: false,
                },
                None => *c,
            }),
    )
}

use Decision::{Allow, Ask, Deny};
use Resource::*;

/// The 20 tools of the first permission model; the catalogue tools have their own tests (`catalogue.rs`).
fn old_tools() -> Vec<&'static ToolSpec> {
    const OLD: [&str; 20] = [
        "get_context",
        "list_projects",
        "list_activities",
        "list_tags",
        "list_entries",
        "get_entry",
        "summarize_time",
        "get_timer",
        "list_tasks",
        "get_task",
        "start_timer",
        "stop_timer",
        "pause_timer",
        "resume_timer",
        "create_entry",
        "update_entry",
        "create_task",
        "update_task",
        "delete_entries",
        "delete_task",
    ];
    registry().iter().filter(|s| OLD.contains(&s.name)).collect()
}

fn no_read(r: Resource) -> PolicyMatrix {
    matrix(&[(r, Deny, Deny, Deny)])
}

async fn call(s: &Srv, name: &str, args: Value) -> rmcp::model::CallToolResult {
    s.handle_call(name, args.as_object().cloned()).await.unwrap()
}

fn text(r: &rmcp::model::CallToolResult) -> String {
    serde_json::to_string(&r.content).unwrap()
}

fn is_error(r: &rmcp::model::CallToolResult) -> bool {
    r.is_error == Some(true)
}

fn sc(r: &rmcp::model::CallToolResult) -> Value {
    r.structured_content.clone().expect("structured content")
}

fn also_of(g: &MatrixGate) -> Vec<Perm> {
    let mut v = g.last().also;
    v.sort_by_key(|p| (p.resource, p.action as u8));
    v
}

fn sorted(mut v: Vec<Perm>) -> Vec<Perm> {
    v.sort_by_key(|p| (p.resource, p.action as u8));
    v
}

fn day() -> Value {
    json!({"from":"2026-12-03","to":"2026-12-03"})
}

// ------------------------------------------------------------------ needs of each call

#[tokio::test]
async fn every_old_tool_has_its_primary_permission_and_no_extra_need_for_plain_input() {
    let (s, _, g) = setup(PolicyMatrix::default());
    let cases = [
        ("get_context", json!({}), Perm::read(Context), vec![]),
        ("list_projects", json!({}), Perm::read(Projects), vec![]),
        ("list_activities", json!({}), Perm::read(Activities), vec![]),
        ("list_tags", json!({}), Perm::read(Tags), vec![]),
        ("list_entries", day(), Perm::read(TimeEntries), vec![]),
        ("get_entry", json!({"id":"e1"}), Perm::read(TimeEntries), vec![]),
        (
            "summarize_time",
            json!({"from":"2026-12-03","to":"2026-12-03","groupBy":"day"}),
            Perm::read(Reports),
            vec![],
        ),
        ("get_timer", json!({}), Perm::read(Timer), vec![]),
        ("list_tasks", json!({}), Perm::read(Tasks), vec![]),
        ("get_task", json!({"id":"k1"}), Perm::read(Tasks), vec![]),
        (
            "start_timer",
            json!({"activityId":"a1"}),
            Perm::write(Timer),
            vec![Perm::read(Timer), Perm::read(Activities)],
        ),
        (
            "stop_timer",
            json!({}),
            Perm::write(Timer),
            vec![Perm::read(Timer)],
        ),
        (
            "pause_timer",
            json!({}),
            Perm::write(Timer),
            vec![Perm::read(Timer)],
        ),
        (
            "resume_timer",
            json!({}),
            Perm::write(Timer),
            vec![Perm::read(Timer)],
        ),
        (
            "create_entry",
            json!({"activityId":"a1","start":"2026-12-03T09:00","end":"2026-12-03T10:00"}),
            Perm::write(TimeEntries),
            vec![Perm::read(TimeEntries), Perm::read(Activities)],
        ),
        (
            "update_entry",
            json!({"id":"e1","billable":false}),
            Perm::write(TimeEntries),
            vec![Perm::read(TimeEntries)],
        ),
        (
            "create_task",
            json!({"title":"New"}),
            Perm::write(Tasks),
            vec![Perm::read(Tasks)],
        ),
        (
            "update_task",
            json!({"id":"k1","title":"Renamed"}),
            Perm::write(Tasks),
            vec![Perm::read(Tasks)],
        ),
        (
            "delete_entries",
            json!({"ids":["e1"]}),
            Perm::delete(TimeEntries),
            vec![Perm::read(TimeEntries)],
        ),
        (
            "delete_task",
            json!({"id":"k1"}),
            Perm::delete(Tasks),
            vec![Perm::read(Tasks)],
        ),
    ];
    assert_eq!(cases.len(), old_tools().len());
    for (name, args, primary, also) in cases {
        let r = call(&s, name, args).await;
        assert!(!is_error(&r), "{name}: {}", text(&r));
        let op = g.last();
        assert_eq!(op.tool, name);
        assert_eq!(op.primary, primary, "{name}");
        assert_eq!(sorted(op.also), sorted(also), "{name}");
        let spec = spec(name).unwrap();
        assert_eq!(
            (op.primary.resource, op.primary.action),
            (spec.resource, spec.category)
        );
    }
}

#[tokio::test]
async fn named_ids_add_a_read_of_their_resource() {
    let (s, _, g) = setup(PolicyMatrix::default());
    let r = call(
        &s,
        "create_entry",
        json!({"activityId":"a1","projectId":"p1","tagIds":["t1"],"taskId":"k1",
               "start":"2026-12-03T09:00","end":"2026-12-03T10:00"}),
    )
    .await;
    assert!(!is_error(&r), "{}", text(&r));
    assert_eq!(
        also_of(&g),
        sorted(vec![
            Perm::read(TimeEntries),
            Perm::read(Activities),
            Perm::read(Projects),
            Perm::read(Tags),
            Perm::read(Tasks)
        ])
    );
    // update_entry: only what the input names; clearing (null, empty list) looks nothing up.
    let r = call(
        &s,
        "update_entry",
        json!({"id":"e1","projectId":null,"tagIds":[],"taskId":null,"note":"x"}),
    )
    .await;
    assert!(!is_error(&r), "{}", text(&r));
    assert_eq!(also_of(&g), vec![Perm::read(TimeEntries)]);
    let r = call(
        &s,
        "update_entry",
        json!({"id":"e1","activityId":"a1","projectId":"p1"}),
    )
    .await;
    assert!(!is_error(&r), "{}", text(&r));
    assert_eq!(
        also_of(&g),
        sorted(vec![
            Perm::read(TimeEntries),
            Perm::read(Activities),
            Perm::read(Projects)
        ])
    );
    // Tasks: a project is looked up.
    let r = call(&s, "create_task", json!({"title":"T","projectId":"p1"})).await;
    assert!(!is_error(&r), "{}", text(&r));
    assert_eq!(also_of(&g), sorted(vec![Perm::read(Tasks), Perm::read(Projects)]));
    let r = call(&s, "update_task", json!({"id":"k1","projectId":"p1"})).await;
    assert!(!is_error(&r), "{}", text(&r));
    assert_eq!(also_of(&g), sorted(vec![Perm::read(Tasks), Perm::read(Projects)]));
    // Filters are not looked up.
    for (tool, args) in [
        (
            "list_entries",
            json!({"from":"2026-12-03","to":"2026-12-03","projectId":"nope","tagIds":["zz"]}),
        ),
        ("list_tasks", json!({"projectId":"nope"})),
        (
            "summarize_time",
            json!({"from":"2026-12-03","to":"2026-12-03","groupBy":"day","projectId":"nope"}),
        ),
    ] {
        let r = call(&s, tool, args).await;
        assert!(!is_error(&r), "{tool}: {}", text(&r));
        assert!(g.last().also.is_empty(), "{tool}");
    }
}

#[tokio::test]
async fn side_effects_add_the_writes_they_cause() {
    let (s, b, g) = setup(PolicyMatrix::default());
    // start_timer with a task: the task is put in progress.
    let r = call(&s, "start_timer", json!({"activityId":"a1","taskId":"k1"})).await;
    assert!(!is_error(&r), "{}", text(&r));
    assert_eq!(
        also_of(&g),
        sorted(vec![
            Perm::read(Timer),
            Perm::read(Activities),
            Perm::read(Tasks),
            Perm::write(Tasks)
        ])
    );
    // stop_timer on an entry with a task completes the task.
    call(&s, "stop_timer", json!({})).await;
    assert_eq!(also_of(&g), sorted(vec![Perm::read(Timer), Perm::write(Tasks)]));
    // ... but not one without.
    *b.timer.lock().unwrap() = running(false);
    call(&s, "stop_timer", json!({})).await;
    assert_eq!(also_of(&g), vec![Perm::read(Timer)]);
    // start_timer without a task that stops a running timer with a task.
    *b.timer.lock().unwrap() = running(true);
    let r = call(&s, "start_timer", json!({"activityId":"a1"})).await;
    assert!(!is_error(&r), "{}", text(&r));
    assert_eq!(
        also_of(&g),
        sorted(vec![
            Perm::read(Timer),
            Perm::read(Activities),
            Perm::write(Tasks)
        ])
    );
    // pause/resume: no task effect.
    *b.timer.lock().unwrap() = running(true);
    call(&s, "pause_timer", json!({})).await;
    assert_eq!(also_of(&g), vec![Perm::read(Timer)]);
    // update_task with a status while the timer runs on that task stops the timer.
    *b.timer.lock().unwrap() = running(true);
    let r = call(&s, "update_task", json!({"id":"k1","status":"done"})).await;
    assert!(!is_error(&r), "{}", text(&r));
    assert_eq!(
        also_of(&g),
        sorted(vec![Perm::read(Tasks), Perm::read(Timer), Perm::write(Timer)])
    );
    // ... not when the timer is elsewhere or the status does not change.
    *b.timer.lock().unwrap() = running(false);
    let r = call(&s, "update_task", json!({"id":"k1","status":"todo"})).await;
    assert!(!is_error(&r), "{}", text(&r));
    // The timer's read is named from the input (a status was given), whatever the timer does.
    assert_eq!(also_of(&g), sorted(vec![Perm::read(Tasks), Perm::read(Timer)]));
}

// ------------------------------------------------------------------ the strictest decision wins

#[tokio::test]
async fn the_strictest_of_all_needs_decides() {
    // Tasks write denied: a timer start on a task is denied, the same start without one is only asked.
    let (s, b, g) = setup(matrix(&[(Tasks, Allow, Deny, Deny)]));
    let r = call(&s, "start_timer", json!({"activityId":"a1","taskId":"k1"})).await;
    assert!(is_error(&r));
    assert!(text(&r).contains("do not allow"));
    assert!(!b.calls().contains(&"start_timer".to_string()));
    let r = call(&s, "start_timer", json!({"activityId":"a1"})).await;
    assert!(!is_error(&r), "{}", text(&r));
    assert_eq!(g.asked.lock().unwrap().as_slice(), ["start_timer"]);

    // Reading projects is only `ask`: a create_entry that names a project is asked once (one prompt covers all).
    let (s, _, g) = setup(matrix(&[
        (Projects, Ask, Deny, Deny),
        (TimeEntries, Allow, Allow, Allow),
    ]));
    let args =
        json!({"activityId":"a1","projectId":"p1","start":"2026-12-03T09:00","end":"2026-12-03T10:00"});
    let r = call(&s, "create_entry", args.clone()).await;
    assert!(!is_error(&r), "{}", text(&r));
    assert_eq!(g.asked.lock().unwrap().as_slice(), ["create_entry"]);
    // Without the project the write is allowed outright.
    let r = call(
        &s,
        "create_entry",
        json!({"activityId":"a1","start":"2026-12-03T09:00","end":"2026-12-03T10:00"}),
    )
    .await;
    assert!(!is_error(&r));
    assert_eq!(g.asked.lock().unwrap().len(), 1);

    // Timer write allowed, but the task it completes needs a (denied) write: stop is denied.
    let (s, b, g) = setup(matrix(&[(Timer, Allow, Allow, Deny), (Tasks, Allow, Deny, Deny)]));
    *b.timer.lock().unwrap() = running(true);
    let r = call(&s, "stop_timer", json!({})).await;
    assert!(is_error(&r));
    assert!(!b.calls().contains(&"stop_timer".to_string()));
    assert_eq!(g.audit.lock().unwrap()[0].1, AuditOutcome::DeniedPolicy);
    // A timer without a task stops fine.
    *b.timer.lock().unwrap() = running(false);
    assert!(!is_error(&call(&s, "stop_timer", json!({})).await));

    // Entries read deny denies the write on entries too (cascade inside the resource).
    let (s, b, _) = setup(matrix(&[(TimeEntries, Deny, Allow, Allow)]));
    let r = call(&s, "update_entry", json!({"id":"e1","note":"x"})).await;
    assert!(is_error(&r));
    assert!(!b.calls().contains(&"update_entry".to_string()));

    // Delete needs the delete cell, not only the write.
    let (s, _, _) = setup(matrix(&[(TimeEntries, Allow, Allow, Deny)]));
    assert!(is_error(&call(&s, "delete_entries", json!({"ids":["e1"]})).await));
    assert!(!is_error(
        &call(&s, "update_entry", json!({"id":"e1","note":"x"})).await
    ));
}

#[tokio::test]
async fn a_client_that_may_not_read_projects_cannot_use_one_in_a_write() {
    // Existing and unknown project ids are denied alike, with the same text.
    let (s, b, g) = setup(no_read(Projects));
    let mut texts = vec![];
    for id in ["p1", "does-not-exist"] {
        let r = call(
            &s,
            "create_entry",
            json!({"activityId":"a1","projectId":id,"start":"2026-12-03T09:00","end":"2026-12-03T10:00"}),
        )
        .await;
        assert!(is_error(&r));
        texts.push(text(&r));
    }
    assert_eq!(texts[0], texts[1]);
    assert!(texts[0].contains("do not allow"));
    assert!(!b.calls().contains(&"create_entry".to_string()));
    assert!(g
        .audit
        .lock()
        .unwrap()
        .iter()
        .all(|a| a.1 == AuditOutcome::DeniedPolicy));
}

// ------------------------------------------------------------------ neutral probes

#[tokio::test]
async fn neutral_probes_check_only_reads_and_reveal_no_resource() {
    let (s, b, g) = setup(PolicyMatrix::default());
    let when = json!({"start":"2026-12-03T09:00","end":"2026-12-03T10:00"});
    let with = |extra: Value| {
        let mut v = when.clone();
        v.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        v
    };
    let cases: Vec<(&str, Value, Vec<Perm>)> = vec![
        (
            "create_entry",
            with(json!({"activityId":"a1","projectId":"nope","tagIds":["t1"],"taskId":"k1"})),
            vec![
                Perm::read(Activities),
                Perm::read(Projects),
                Perm::read(Tags),
                Perm::read(Tasks),
            ],
        ),
        (
            "create_entry",
            with(json!({"activityId":"nope"})),
            vec![Perm::read(Activities)],
        ),
        (
            "update_entry",
            json!({"id":"nope","projectId":"p1","taskId":"k1"}),
            vec![Perm::read(Projects), Perm::read(Tasks)],
        ),
        (
            "start_timer",
            json!({"activityId":"nope","projectId":"p1"}),
            vec![Perm::read(Activities), Perm::read(Projects)],
        ),
        (
            "update_task",
            json!({"id":"nope","projectId":"p1"}),
            vec![Perm::read(Projects)],
        ),
        (
            "create_task",
            json!({"title":"T","projectId":"nope"}),
            vec![Perm::read(Projects)],
        ),
        ("delete_task", json!({"id":"nope"}), vec![]),
        ("delete_entries", json!({"ids":["nope"]}), vec![]),
    ];
    for (tool, args, reads) in cases {
        let r = call(&s, tool, args).await;
        let op = g.last();
        assert_eq!(op.tool, tool);
        // A read of the tool's own resource and the reads the input names, and no write or delete at all.
        assert_eq!(op.primary, Perm::read(spec(tool).unwrap().resource), "{tool}");
        assert!(
            op.needs().all(|p| p.action == Category::Read),
            "{tool}: {:?}",
            op.needs().collect::<Vec<_>>()
        );
        assert_eq!(sorted(op.also.clone()), sorted(reads), "{tool}");
        // A client allowed to read all of that is told what was wrong; nothing was written.
        let _ = r;
    }
    assert!(b
        .calls()
        .iter()
        .all(|c| !c.starts_with("create_") && !c.starts_with("delete_")));
    assert!(
        g.asked.lock().unwrap().is_empty(),
        "a probe never prompts under the default policy"
    );

    // A client that may not read the named resource is denied alike for an existing and an unknown id.
    let (s, _, g) = setup(no_read(Tasks));
    let a = call(&s, "update_task", json!({"id":"k1","title":"x"})).await;
    let b_ = call(&s, "update_task", json!({"id":"nope","title":"x"})).await;
    assert_eq!(text(&a), text(&b_));
    assert!(is_error(&a));
    // Another resource denied by the input alone: same for known and unknown task ids.
    let (s, _, _) = setup(no_read(Projects));
    let a = call(&s, "update_task", json!({"id":"k1","projectId":"p1"})).await;
    let b_ = call(&s, "update_task", json!({"id":"nope","projectId":"p1"})).await;
    assert_eq!(text(&a), text(&b_));
    assert!(text(&a).contains("do not allow"));
    let _ = g;
}

#[tokio::test]
async fn a_blocked_delete_is_a_read_probe_that_needs_nothing_else() {
    let (s, b, g) = setup(matrix(&[
        (TimeEntries, Allow, Deny, Deny),
        (Tasks, Allow, Deny, Deny),
    ]));
    // Nothing deletable: gated as a read, allowed, answered with the result (no write needed).
    let r = call(&s, "delete_entries", json!({"ids":["nope"]})).await;
    assert!(!is_error(&r), "{}", text(&r));
    assert_eq!(g.last().primary, Perm::read(TimeEntries));
    assert!(g.last().also.is_empty());
    b.tasks.lock().unwrap()[0].entry_count = 2;
    let r = call(&s, "delete_task", json!({"id":"k1"})).await;
    assert!(is_error(&r));
    assert_eq!(g.last().primary, Perm::read(Tasks));
    // A deletable entry is denied by the delete cell.
    assert!(is_error(&call(&s, "delete_entries", json!({"ids":["e1"]})).await));
}

// ------------------------------------------------------------------ the deny text

#[tokio::test]
async fn the_deny_message_is_the_same_for_every_resource_and_action() {
    let mut texts = std::collections::BTreeSet::new();
    let args = |tool: &str| match tool {
        "get_context" | "get_timer" | "list_projects" | "list_activities" | "list_tags" | "list_tasks"
        | "stop_timer" | "pause_timer" | "resume_timer" => json!({}),
        "list_entries" => day(),
        "get_entry" => json!({"id":"e1"}),
        "get_task" | "delete_task" => json!({"id":"k1"}),
        "summarize_time" => json!({"from":"2026-12-03","to":"2026-12-03","groupBy":"day"}),
        "start_timer" => json!({"activityId":"a1"}),
        "create_entry" => json!({"activityId":"a1","start":"2026-12-03T09:00","end":"2026-12-03T10:00"}),
        "update_entry" => json!({"id":"e1","note":"x"}),
        "create_task" => json!({"title":"T"}),
        "update_task" => json!({"id":"k1","title":"x"}),
        "delete_entries" => json!({"ids":["e1"]}),
        other => panic!("{other}"),
    };
    for spec in old_tools() {
        // Everything denied.
        let (s, b, _) = setup(PolicyMatrix::from_cells([]));
        let r = call(&s, spec.name, args(spec.name)).await;
        assert!(is_error(&r), "{}", spec.name);
        texts.insert(text(&r));
        // Preparing may look things up (that is how the call is validated); nothing is changed.
        let mutating = [
            "create_", "update_", "delete_", "start_", "stop_", "pause_", "resume_",
        ];
        assert!(
            b.calls()
                .iter()
                .all(|c| !mutating.iter().any(|m| c.starts_with(m))),
            "{}",
            spec.name
        );
        // Only its own action on its own resource denied.
        let mut cell = (spec.resource, Allow, Allow, Allow);
        match spec.category {
            Category::Read => cell.1 = Deny,
            Category::Write => cell.2 = Deny,
            Category::Delete => cell.3 = Deny,
        }
        let (s, _, _) = setup(matrix(&[cell]));
        let r = call(&s, spec.name, args(spec.name)).await;
        assert!(is_error(&r), "{}", spec.name);
        texts.insert(text(&r));
    }
    assert_eq!(texts.len(), 1, "{texts:?}");
    let only = texts.into_iter().next().unwrap();
    for word in [
        "project", "task", "timer", "entr", "read", "write", "delete", "resource",
    ] {
        assert!(!only.to_lowercase().contains(word), "{only}");
    }
    assert_eq!(
        zeima_mcp::server::deny_message(DenyReason::Policy),
        "Zeima's settings do not allow this integration to do this."
    );
}

// ------------------------------------------------------------------ names of resources that may not be read

fn names_of(v: &Value) -> Vec<String> {
    [
        &v["activityName"],
        &v["projectName"],
        &v["taskTitle"],
        &v["tagNames"][0],
    ]
    .iter()
    .filter_map(|x| x.as_str().map(String::from))
    .collect()
}

#[tokio::test]
async fn entries_show_a_name_only_of_resources_the_client_may_read() {
    // Everything readable: all names.
    let (s, _, _) = setup(PolicyMatrix::default());
    let e = sc(&call(&s, "get_entry", json!({"id":"e1"})).await);
    assert_eq!(names_of(&e), ["Dev", "Zeima", "Write docs", "urgent"]);

    for (hidden, expected) in [
        (Activities, vec!["Zeima", "Write docs", "urgent"]),
        (Projects, vec!["Dev", "Write docs", "urgent"]),
        (Tasks, vec!["Dev", "Zeima", "urgent"]),
        (Tags, vec!["Dev", "Zeima", "Write docs"]),
    ] {
        for decision in [Deny, Ask] {
            let (s, _, _) = setup(matrix(&[(hidden, decision, Allow, Allow)]));
            let list = sc(&call(&s, "list_entries", day()).await);
            let one = sc(&call(&s, "get_entry", json!({"id":"e1"})).await);
            for v in [&list["entries"][0], &one] {
                assert_eq!(names_of(v), expected, "{hidden:?} read={decision:?}");
                // Ids stay.
                assert_eq!(v["projectId"], "p1");
                assert_eq!(v["activityId"], "a1");
                assert_eq!(v["taskId"], "k1");
                assert_eq!(v["tagIds"], json!(["t1"]));
                assert_eq!(v["note"], "note");
            }
        }
    }
}

#[tokio::test]
async fn tasks_and_summaries_hide_names_too() {
    let (s, b, _) = setup(no_read(Projects));
    b.tasks.lock().unwrap()[0].project_id = Some("p1".into());
    b.tasks.lock().unwrap()[0].project_name = Some("Zeima".into());
    let t = sc(&call(&s, "get_task", json!({"id":"k1"})).await);
    assert_eq!(t["projectId"], "p1");
    assert!(t["projectName"].is_null());
    let t = sc(&call(&s, "list_tasks", json!({})).await);
    assert!(t["tasks"][0]["projectName"].is_null());

    *b.groups.lock().unwrap() = vec![
        SummaryGroupData {
            key: "p1".into(),
            label: "Zeima".into(),
            minutes: 60,
            billable_minutes: 60,
        },
        SummaryGroupData {
            key: "none".into(),
            label: "(none)".into(),
            minutes: 30,
            billable_minutes: 0,
        },
    ];
    let q = |g: &str| json!({"from":"2026-12-03","to":"2026-12-03","groupBy":g});
    let by_project = sc(&call(&s, "summarize_time", q("project")).await);
    assert_eq!(by_project["groups"][0]["key"], "p1");
    assert_eq!(by_project["groups"][0]["label"], "p1");
    assert_eq!(by_project["groups"][1]["label"], "(none)");
    // Another grouping is unaffected by the hidden resource.
    let by_day = sc(&call(&s, "summarize_time", q("day")).await);
    assert_eq!(by_day["groups"][0]["label"], "Zeima");
    // With projects readable the label is the name.
    let (s, b, _) = setup(PolicyMatrix::default());
    *b.groups.lock().unwrap() = vec![SummaryGroupData {
        key: "p1".into(),
        label: "Zeima".into(),
        minutes: 60,
        billable_minutes: 60,
    }];
    let by_project = sc(&call(&s, "summarize_time", q("project")).await);
    assert_eq!(by_project["groups"][0]["label"], "Zeima");
    // Activities and tags are hidden the same way.
    for (group, hidden) in [("activity", Activities), ("tag", Tags)] {
        let (s, b, _) = setup(no_read(hidden));
        *b.groups.lock().unwrap() = vec![SummaryGroupData {
            key: "x1".into(),
            label: "Name".into(),
            minutes: 1,
            billable_minutes: 1,
        }];
        let out = sc(&call(&s, "summarize_time", q(group)).await);
        assert_eq!(out["groups"][0]["label"], "x1", "{group}");
    }
}

#[tokio::test]
async fn the_timer_and_context_hide_the_entry_and_the_timer_as_configured() {
    // Full: entry with all names.
    let (s, b, _) = setup(PolicyMatrix::default());
    *b.timer.lock().unwrap() = running(true);
    let t = sc(&call(&s, "get_timer", json!({})).await);
    assert_eq!(names_of(&t["entry"]), ["Dev", "Zeima", "Write docs", "urgent"]);
    let c = sc(&call(&s, "get_context", json!({})).await);
    assert_eq!(c["timer"]["status"], "running");
    assert_eq!(c["timer"]["entry"]["projectName"], "Zeima");

    // Entries not readable: the timer's entry is omitted, status stays.
    let (s, b, _) = setup(no_read(TimeEntries));
    *b.timer.lock().unwrap() = running(true);
    let t = sc(&call(&s, "get_timer", json!({})).await);
    assert_eq!(t["status"], "running");
    assert!(t["entry"].is_null());
    let c = sc(&call(&s, "get_context", json!({})).await);
    assert_eq!(c["timer"]["status"], "running");
    assert!(c["timer"]["entry"].is_null());

    // Projects not readable: the entry is shown without the project name.
    let (s, b, _) = setup(no_read(Projects));
    *b.timer.lock().unwrap() = running(true);
    let t = sc(&call(&s, "get_timer", json!({})).await);
    assert!(t["entry"]["projectName"].is_null());
    assert_eq!(t["entry"]["projectId"], "p1");
    assert_eq!(t["entry"]["activityName"], "Dev");

    // Timer not readable: get_context carries no timer at all, and get_timer is denied.
    let (s, b, _) = setup(no_read(Timer));
    *b.timer.lock().unwrap() = running(true);
    let c = sc(&call(&s, "get_context", json!({})).await);
    assert!(c["timer"].is_null());
    assert_eq!(c["timeZone"], "Europe/Berlin");
    assert!(is_error(&call(&s, "get_timer", json!({})).await));
}

#[tokio::test]
async fn write_results_hide_names_of_resources_that_may_not_be_read() {
    // stop_timer: the stopped entry is shown (entries readable) but without project, task and tag names.
    let (s, b, _) = setup(matrix(&[
        (Projects, Deny, Deny, Deny),
        (Tags, Ask, Deny, Deny),
        (Tasks, Allow, Allow, Allow),
    ]));
    *b.timer.lock().unwrap() = running(true);
    let out = sc(&call(&s, "stop_timer", json!({})).await);
    let stopped = &out["stoppedEntry"];
    assert_eq!(stopped["projectId"], "p1");
    assert!(stopped["projectName"].is_null());
    assert_eq!(stopped["tagNames"], json!([]));
    // The task name is visible: its write was part of the call.
    assert_eq!(stopped["taskTitle"], "Write docs");

    // Entries not readable: no entry in a timer write result.
    let (s, b, _) = setup(no_read(TimeEntries));
    *b.timer.lock().unwrap() = running(false);
    let out = sc(&call(&s, "pause_timer", json!({})).await);
    assert_eq!(out["status"], "paused");
    assert!(out["entry"].is_null());
    let out = sc(&call(&s, "stop_timer", json!({})).await);
    assert!(out["stoppedEntry"].is_null() && out["entry"].is_null());

    // update_entry result: names of resources it could not read are dropped (ids kept).
    let (s, _, _) = setup(no_read(Activities));
    let out = sc(&call(&s, "update_entry", json!({"id":"e1","note":"changed"})).await);
    assert_eq!(out["note"], "changed");
    assert!(out["activityName"].is_null());
    assert_eq!(out["activityId"], "a1");

    // A resource named in the call is visible in its result even if its read is `ask` (the prompt covered it).
    let (s, _, g) = setup(matrix(&[(Projects, Ask, Deny, Deny)]));
    let out = sc(&call(
        &s,
        "create_entry",
        json!({"activityId":"a1","projectId":"p1","start":"2026-12-03T09:00","end":"2026-12-03T10:00"}),
    )
    .await);
    assert_eq!(out["projectName"], "Zeima");
    assert!(g.asked.lock().unwrap().contains(&"create_entry"));
    // Without naming it, the same read=ask hides the name.
    let out = sc(&call(
        &s,
        "create_entry",
        json!({"activityId":"a1","start":"2026-12-03T09:00","end":"2026-12-03T10:00"}),
    )
    .await);
    assert!(out["projectName"].is_null());

    // update_task / create_task results hide the project name the same way.
    let (s, b, _) = setup(no_read(Projects));
    b.tasks.lock().unwrap()[0].project_name = Some("Zeima".into());
    let out = sc(&call(&s, "update_task", json!({"id":"k1","title":"R"})).await);
    assert!(out["projectName"].is_null());
}

#[tokio::test]
async fn errors_after_the_gate_carry_no_names() {
    // A conflict after approval says nothing about names.
    let (s, b, g) = setup(PolicyMatrix::default());
    g.set(PolicyMatrix::default());
    let _ = b;
    let r = call(&s, "update_entry", json!({"id":"zzz","note":"x"})).await;
    assert!(is_error(&r));
    for name in ["Zeima", "Dev", "urgent", "Write docs"] {
        assert!(!text(&r).contains(name));
    }
}

// ------------------------------------------------------------------ existing behaviour under the old default

#[tokio::test]
async fn under_the_default_policy_every_old_tool_behaves_as_before() {
    // Old default: read allow, write ask, delete ask. Reads run outright, writes and deletes are asked once, and
    // every call succeeds with its audit row carrying the tool's resource and action.
    let (s, _, g) = setup(PolicyMatrix::default());
    let cases = [
        ("get_context", json!({})),
        ("list_projects", json!({})),
        ("list_activities", json!({})),
        ("list_tags", json!({})),
        ("list_entries", day()),
        ("get_entry", json!({"id":"e1"})),
        (
            "summarize_time",
            json!({"from":"2026-12-03","to":"2026-12-03","groupBy":"day"}),
        ),
        ("get_timer", json!({})),
        ("list_tasks", json!({})),
        ("get_task", json!({"id":"k1"})),
        ("start_timer", json!({"activityId":"a1"})),
        ("stop_timer", json!({})),
        ("pause_timer", json!({})),
        ("resume_timer", json!({})),
        (
            "create_entry",
            json!({"activityId":"a1","start":"2026-12-03T09:00","end":"2026-12-03T10:00"}),
        ),
        ("update_entry", json!({"id":"e1","billable":false})),
        ("create_task", json!({"title":"New"})),
        ("update_task", json!({"id":"k1","status":"done"})),
        ("delete_entries", json!({"ids":["e1"]})),
        ("delete_task", json!({"id":"k1"})),
    ];
    assert_eq!(cases.len(), old_tools().len());
    for (name, args) in cases {
        let r = call(&s, name, args).await;
        assert!(!is_error(&r), "{name}: {}", text(&r));
    }
    let writes: Vec<&str> = old_tools()
        .iter()
        .filter(|s| s.category != Category::Read)
        .map(|s| s.name)
        .collect();
    assert_eq!(*g.asked.lock().unwrap(), writes);
    let audit = g.audit.lock().unwrap().clone();
    assert_eq!(audit.len(), old_tools().len());
    for (spec, (tool, outcome, resource, action)) in old_tools().iter().zip(audit) {
        assert_eq!(tool, spec.name);
        assert_eq!(
            (resource, action),
            (spec.resource.as_str(), spec.category.as_str())
        );
        let expected = if spec.category == Category::Read {
            AuditOutcome::Allowed
        } else {
            AuditOutcome::Approved
        };
        assert_eq!(outcome, expected, "{tool}");
    }
}

#[tokio::test]
async fn the_old_default_equals_the_old_three_category_policy_per_old_tool() {
    // For each of the 27 old (read, write, delete) policies, every old tool is decided exactly as `decide` of the
    // old three-column policy did, once the policy is mapped the way migration 0039 maps it.
    let ds = [Allow, Ask, Deny];
    for r in ds {
        for w in ds {
            for d in ds {
                let old = Policy {
                    read: r,
                    write: w,
                    delete: d,
                }
                .effective();
                let cap = |x: Decision| if x == Allow { Ask } else { x };
                let m = PolicyMatrix::from_cells(Resource::ALL.into_iter().map(|res| ResourcePolicy {
                    resource: res,
                    read: r,
                    write: match res {
                        Context | Reports => Deny,
                        TimeEntries | Tasks | Timer => w,
                        _ => cap(w),
                    },
                    delete: match res {
                        Context | Reports | Timer => Deny,
                        TimeEntries | Tasks => d,
                        _ => cap(d),
                    },
                    always_allow_write: false,
                }));
                for spec in old_tools() {
                    let mut needs = vec![Perm::new(spec.resource, spec.category)];
                    if spec.category != Category::Read {
                        needs.push(Perm::read(spec.resource));
                    }
                    // Exactly the old decision, except that a write or delete now also needs its read (rule 1):
                    // with read=ask and write/delete=allow it asks, never the other way round.
                    let expected = if spec.category == Category::Read {
                        old.read
                    } else {
                        old.for_category(spec.category).max(old.read)
                    };
                    assert_eq!(
                        decide_all(&m, None, &needs),
                        expected,
                        "{} under {r:?}/{w:?}/{d:?}",
                        spec.name
                    );
                    if !(r == Ask && spec.category != Category::Read) {
                        assert_eq!(expected, old.for_category(spec.category), "{}", spec.name);
                    }
                }
            }
        }
    }
}

#[tokio::test]
async fn a_task_title_is_not_shown_for_a_write_the_call_only_causes() {
    // Tasks: read asks, write allowed. stop_timer completes the task (a side-effect write), so it passes without
    // a prompt, but the task's title (a name of a resource that may not be read) stays hidden; the id stays.
    let (s, b, g) = setup(matrix(&[
        (Tasks, Ask, Allow, Allow),
        (Timer, Allow, Allow, Allow),
    ]));
    *b.timer.lock().unwrap() = running(true);
    let r = call(&s, "stop_timer", json!({})).await;
    assert!(!is_error(&r), "{}", text(&r));
    assert!(g.asked.lock().unwrap().is_empty());
    let out = sc(&r);
    assert_eq!(out["stoppedEntry"]["taskId"], "k1");
    assert!(out["stoppedEntry"]["taskTitle"].is_null(), "{out}");
}
