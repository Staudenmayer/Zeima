//! Tool handler tests against a fake Backend and Gate (no transport).

mod common;

use std::sync::Arc;

use common::*;
use serde_json::{json, Value};
use zeima_mcp::types::{TaskState, MAX_NOTE_CHARS, MAX_TITLE_CHARS};
use zeima_mcp::*;

type Srv = ZeimaServer<FakeBackend, FakeGate>;

fn setup(
    entries: Vec<zeima_mcp::types::EntryView>,
    gate: FakeGate,
) -> (Srv, Arc<FakeBackend>, Arc<FakeGate>) {
    let b = Arc::new(FakeBackend::new(entries));
    let g = Arc::new(gate);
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

async fn call(s: &Srv, name: &str, args: Value) -> rmcp::model::CallToolResult {
    s.handle_call(name, args.as_object().cloned()).await.unwrap()
}

fn text(r: &rmcp::model::CallToolResult) -> String {
    serde_json::to_string(&r.content).unwrap()
}

fn is_error(r: &rmcp::model::CallToolResult) -> bool {
    r.is_error == Some(true)
}

const T0: i64 = 1_796_284_800_000; // 2026-12-03T08:00:00Z

#[tokio::test]
async fn unknown_tool_is_a_protocol_error() {
    let (s, b, g) = setup(vec![], FakeGate::allow());
    assert!(s.handle_call("drop_database", None).await.is_err());
    assert!(b.calls().is_empty());
    assert!(g.checked.lock().unwrap().is_empty());
}

#[tokio::test]
async fn unknown_field_rejected_before_gate_and_backend() {
    let (s, b, g) = setup(vec![], FakeGate::allow());
    let r = call(&s, "list_projects", json!({"bogus": 1})).await;
    assert!(is_error(&r));
    assert!(text(&r).contains("Invalid arguments"));
    assert!(b.calls().is_empty());
    assert!(g.checked.lock().unwrap().is_empty());
}

#[tokio::test]
async fn allowed_read_calls_backend_once_and_audits() {
    let (s, b, g) = setup(vec![], FakeGate::allow());
    let r = call(&s, "list_projects", json!({})).await;
    assert!(!is_error(&r));
    assert_eq!(b.calls(), vec!["list_projects"]);
    let sc = r.structured_content.clone().unwrap();
    assert_eq!(sc["projects"][0]["name"], "Zeima");
    assert_eq!(sc["workspace"]["id"], "ws1");
    assert_eq!(g.audit().len(), 1);
    assert_eq!(g.audit()[0].1, AuditOutcome::Allowed);
    // Text mirrors the structured content.
    assert!(text(&r).contains("Zeima"));
}

#[tokio::test]
async fn unknown_workspace_is_a_tool_error() {
    let (s, _, _) = setup(vec![], FakeGate::allow());
    let r = call(&s, "list_tags", json!({"workspace": "nope"})).await;
    assert!(is_error(&r));
    assert!(text(&r).contains("Valid ids"));
}

#[tokio::test]
async fn denied_write_does_not_touch_backend() {
    for (reason, outcome, msg) in [
        (DenyReason::Policy, AuditOutcome::DeniedPolicy, "do not allow"),
        (DenyReason::User, AuditOutcome::DeniedUser, "declined"),
        (DenyReason::Timeout, AuditOutcome::Timeout, "did not answer"),
        (DenyReason::TooManyPending, AuditOutcome::TooMany, "Too many"),
        (
            DenyReason::IntegrationRevoked,
            AuditOutcome::DeniedRevoked,
            "removed",
        ),
    ] {
        let (s, b, g) = setup(vec![], FakeGate::new(GateOutcome::Denied { reason }));
        let r = call(
            &s,
            "create_entry",
            json!({"activityId":"a1","start":"2026-12-03T09:00","end":"2026-12-03T10:00","note":"secret"}),
        )
        .await;
        assert!(is_error(&r));
        assert!(text(&r).contains(msg), "{reason:?}: {}", text(&r));
        assert!(!text(&r).contains("secret"), "args must not be echoed");
        assert!(b.calls().iter().all(|c| c != "create_entry"));
        assert_eq!(g.audit(), vec![("create_entry", outcome, vec![])]);
    }
}

#[tokio::test]
async fn create_entry_builds_resolved_pending_op_and_executes() {
    let (s, b, g) = setup(
        vec![],
        FakeGate::new(GateOutcome::Proceed {
            asked: true,
            visible: ResourceSet::ALL,
        }),
    );
    let r = call(
        &s,
        "create_entry",
        json!({"activityId":"a1","projectId":"p1","tagIds":["t1"],
               "start":"2026-12-03T09:00","end":"2026-12-03T10:30","note":"line1\nline2"}),
    )
    .await;
    assert!(!is_error(&r), "{}", text(&r));
    assert_eq!(b.calls().iter().filter(|c| *c == "create_entry").count(), 1);
    let op = g.checked.lock().unwrap()[0].clone();
    assert_eq!(op.category(), Category::Write);
    assert_eq!(op.integration_id, "int1");
    assert!(
        op.summary.contains("2026-12-03 09:00-10:30 (90 min)"),
        "{}",
        op.summary
    );
    let flat: String = op
        .details
        .iter()
        .map(|d| format!("{}={};", d.label, d.value))
        .collect();
    assert!(flat.contains("Activity=Dev"), "{flat}");
    assert!(flat.contains("Project=Zeima"), "{flat}");
    assert!(flat.contains("Tags=urgent"), "{flat}");
    assert!(flat.contains("Note=line1 line2;"), "newline flattened: {flat}");
    assert_eq!(g.audit()[0].1, AuditOutcome::Approved);
    assert_eq!(g.audit()[0].2, vec!["new1"]);
}

#[tokio::test]
async fn create_entry_validation_errors() {
    let (s, b, g) = setup(vec![], FakeGate::allow());
    let bad = [
        json!({"activityId":"a1","start":"2026-12-03T10:00","end":"2026-12-03T09:00"}),
        json!({"activityId":"a1","start":"2026-12-03T00:00","end":"2026-12-04T00:01"}),
        json!({"activityId":"a1","start":"2026-03-29T02:30","end":"2026-03-29T04:00"}), // DST gap
        json!({"activityId":"a1","start":"2026-10-25T02:30","end":"2026-10-25T04:00"}), // overlap
        json!({"activityId":"nope","start":"2026-12-03T09:00","end":"2026-12-03T10:00"}),
        json!({"activityId":"a1","tagIds":["zz"],"start":"2026-12-03T09:00","end":"2026-12-03T10:00"}),
    ];
    for args in bad {
        let r = call(&s, "create_entry", args.clone()).await;
        assert!(is_error(&r), "{args}");
    }
    // Bad times never reach the gate; unknown ids reach it only as a neutral read.
    assert!(
        g.checked
            .lock()
            .unwrap()
            .iter()
            .all(|o| o.category() == Category::Read),
        "invalid calls are never gated as writes"
    );
    assert_eq!(g.checked.lock().unwrap().len(), 2);
    assert!(b.calls().iter().all(|c| c != "create_entry"));
}

#[tokio::test]
async fn update_entry_with_changed_updated_at_writes_nothing() {
    let (s, b, g) = setup(
        vec![entry("e1", T0, 60, "old")],
        FakeGate::new(GateOutcome::Proceed {
            asked: true,
            visible: ResourceSet::ALL,
        }),
    );
    let b2 = b.clone();
    *g.after_check.lock().unwrap() = Some(Box::new(move || b2.touch("e1")));
    let r = call(&s, "update_entry", json!({"id":"e1","note":"new"})).await;
    assert!(is_error(&r));
    assert!(text(&r).contains("changed since it was shown"));
    assert!(b.calls().iter().all(|c| c != "update_entry"));
    assert_eq!(b.entries.lock().unwrap()[0].note, "old");
    assert_eq!(g.audit()[0].1, AuditOutcome::Error);
}

#[tokio::test]
async fn update_entry_happy_path_and_locked() {
    let (s, b, g) = setup(vec![entry("e1", T0, 60, "old")], FakeGate::allow());
    let r = call(&s, "update_entry", json!({"id":"e1","note":"new"})).await;
    assert!(!is_error(&r), "{}", text(&r));
    assert_eq!(b.entries.lock().unwrap()[0].note, "new");
    let op = g.checked.lock().unwrap()[0].clone();
    assert!(op
        .details
        .iter()
        .any(|d| d.label == "Note" && d.value == "old -> new"));

    let mut locked = entry("e2", T0, 60, "x");
    locked.locked = true;
    b.entries.lock().unwrap().push(locked);
    let r = call(&s, "update_entry", json!({"id":"e2","note":"y"})).await;
    assert!(is_error(&r));
    let checked = g.checked.lock().unwrap();
    assert_eq!(checked.len(), 2);
    assert_eq!(
        checked[1].category(),
        Category::Read,
        "a locked entry is gated as a neutral read only"
    );
    assert_eq!(b.entries.lock().unwrap()[1].note, "x");
}

#[tokio::test]
async fn delete_entries_limits_and_not_found() {
    let (s, b, g) = setup(
        vec![entry("e1", T0, 60, "a"), entry("e2", T0, 30, "b")],
        FakeGate::allow(),
    );
    let ids: Vec<String> = (0..51).map(|i| format!("x{i}")).collect();
    let r = call(&s, "delete_entries", json!({ "ids": ids })).await;
    assert!(is_error(&r));
    let r = call(&s, "delete_entries", json!({ "ids": [] })).await;
    assert!(is_error(&r));
    assert!(b.calls().is_empty() && g.checked.lock().unwrap().is_empty());

    // Only unknown ids: result, but still through the gate as a read.
    let r = call(&s, "delete_entries", json!({ "ids": ["zzz"] })).await;
    assert!(!is_error(&r));
    assert_eq!(r.structured_content.unwrap()["notFound"], json!(["zzz"]));
    assert_eq!(g.checked.lock().unwrap().len(), 1);
    assert_eq!(g.checked.lock().unwrap()[0].category(), Category::Read);
    g.checked.lock().unwrap().clear();
    g.audit.lock().unwrap().clear();

    let r = call(&s, "delete_entries", json!({ "ids": ["e1", "zzz", "e1"] })).await;
    assert!(!is_error(&r), "{}", text(&r));
    let sc = r.structured_content.unwrap();
    assert_eq!(sc["deleted"], 1);
    assert_eq!(sc["notFound"], json!(["zzz"]));
    let op = g.checked.lock().unwrap()[0].clone();
    assert_eq!(op.category(), Category::Delete);
    assert_eq!(op.summary, "Delete 1 entry in workspace \"Personal\"");
    assert_eq!(g.audit()[0].2, vec!["e1"]);
    assert_eq!(b.entries.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn delete_aborts_if_entry_changed_after_approval() {
    let (s, b, g) = setup(
        vec![entry("e1", T0, 60, "a")],
        FakeGate::new(GateOutcome::Proceed {
            asked: true,
            visible: ResourceSet::ALL,
        }),
    );
    let b2 = b.clone();
    *g.after_check.lock().unwrap() = Some(Box::new(move || b2.touch("e1")));
    let r = call(&s, "delete_entries", json!({ "ids": ["e1"] })).await;
    assert!(is_error(&r));
    assert!(b.calls().iter().all(|c| c != "delete_entries"));
    assert_eq!(b.entries.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn list_entries_paging_and_cursor_binding() {
    let entries: Vec<_> = (0..5)
        .map(|i| entry(&format!("e{i}"), T0 + i * 3_600_000, 10, "n"))
        .collect();
    let (s, _, _) = setup(entries, FakeGate::allow());
    let q = json!({"from":"2026-12-03","to":"2026-12-03","limit":2});
    let r = call(&s, "list_entries", q.clone()).await;
    let sc = r.structured_content.unwrap();
    let ids: Vec<_> = sc["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(ids, ["e4", "e3"], "newest first");
    let cur = sc["nextCursor"].as_str().unwrap().to_string();

    let mut q2 = q.clone();
    q2["cursor"] = json!(cur);
    let sc = call(&s, "list_entries", q2.clone())
        .await
        .structured_content
        .unwrap();
    assert_eq!(sc["entries"][0]["id"], "e2");
    assert_eq!(sc["entries"][0]["start"], "2026-12-03T11:00:00+01:00");
    assert_eq!(sc["entries"][0]["durationMinutes"], 10);

    // Last page has no cursor.
    q2["limit"] = json!(10);
    let sc = call(&s, "list_entries", q2.clone())
        .await
        .structured_content
        .unwrap();
    assert_eq!(sc["entries"].as_array().unwrap().len(), 3);
    assert!(sc["nextCursor"].is_null());

    // The cursor cannot be used for another query.
    q2["to"] = json!("2026-12-04");
    assert!(is_error(&call(&s, "list_entries", q2).await));
    // Range limits.
    assert!(is_error(
        &call(&s, "list_entries", json!({"from":"2024-01-01","to":"2026-01-01"})).await
    ));
}

#[tokio::test]
async fn timer_tools_go_through_the_gate() {
    let (s, b, g) = setup(
        vec![],
        FakeGate::new(GateOutcome::Denied {
            reason: DenyReason::User,
        }),
    );
    for t in ["start_timer", "stop_timer", "pause_timer", "resume_timer"] {
        let args = if t == "start_timer" {
            json!({"activityId":"a1"})
        } else {
            json!({})
        };
        assert!(is_error(&call(&s, t, args).await), "{t}");
    }
    assert!(
        b.calls().iter().all(|c| !c.ends_with("_timer")),
        "{:?}",
        b.calls()
    );
    assert_eq!(g.checked.lock().unwrap().len(), 4);

    *g.answer.lock().unwrap() = GateOutcome::Proceed {
        asked: false,
        visible: ResourceSet::ALL,
    };
    let r = call(&s, "start_timer", json!({"activityId":"a1","note":"hi"})).await;
    assert!(!is_error(&r));
    assert_eq!(r.structured_content.unwrap()["status"], "running");
    let r = call(&s, "get_context", json!({})).await;
    let sc = r.structured_content.unwrap();
    assert_eq!(sc["timeZone"], "Europe/Berlin");
    assert_eq!(sc["timer"]["status"], "running");
}

#[tokio::test]
async fn every_registered_tool_has_a_matching_category_in_the_gate() {
    // Each tool, called with minimal valid args, reaches the gate with its registry category.
    let (s, _, g) = setup(vec![entry("e1", T0, 60, "a")], FakeGate::allow());
    let cases = [
        ("get_context", json!({})),
        ("list_projects", json!({})),
        ("list_activities", json!({})),
        ("list_tags", json!({})),
        ("list_entries", json!({"from":"2026-12-03","to":"2026-12-03"})),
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
        ("list_cost_centers", json!({})),
        ("create_project", json!({"name":"P"})),
        ("update_project", json!({"id":"p1","name":"Z2"})),
        ("delete_project", json!({"id":"p1"})),
        ("create_activity", json!({"name":"A"})),
        ("update_activity", json!({"id":"a1","archived":true})),
        ("delete_activity", json!({"id":"a1"})),
        ("create_tag", json!({"name":"T"})),
        ("update_tag", json!({"id":"t1","name":"u"})),
        ("delete_tag", json!({"id":"t1"})),
        ("create_cost_center", json!({"code":"1","name":"N"})),
        ("update_cost_center", json!({"id":"c1","active":false})),
        ("delete_cost_center", json!({"id":"c1"})),
    ];
    assert_eq!(cases.len(), registry().len());
    for (name, args) in cases {
        let r = call(&s, name, args).await;
        assert!(!is_error(&r), "{name}: {}", text(&r));
    }
    let checked = g.checked.lock().unwrap();
    for op in checked.iter() {
        assert_eq!(op.category(), spec(op.tool).unwrap().category);
    }
    assert_eq!(checked.len(), registry().len());
}

// ---------------------------------------------------------------------------
// Security review fixes
// ---------------------------------------------------------------------------

fn running_entry(id: &str) -> zeima_mcp::types::EntryView {
    let mut e = entry(id, T0, 0, "");
    e.end_ms = None;
    e
}

fn set_running(b: &FakeBackend, id: Option<&str>) {
    let mut t = b.timer.lock().unwrap();
    t.entry = id.map(running_entry);
    t.status = if id.is_some() {
        zeima_mcp::types::TimerStatus::Running
    } else {
        zeima_mcp::types::TimerStatus::Idle
    };
}

fn running_id(b: &FakeBackend) -> Option<String> {
    b.timer.lock().unwrap().entry.as_ref().map(|e| e.id.clone())
}

#[tokio::test]
async fn stop_pause_resume_conflict_if_timer_swapped_after_approval() {
    for tool in ["stop_timer", "pause_timer", "resume_timer"] {
        // Approved while "A" runs; "B" runs by the time it executes.
        let (s, b, g) = setup(
            vec![],
            FakeGate::new(GateOutcome::Proceed {
                asked: true,
                visible: ResourceSet::ALL,
            }),
        );
        set_running(&b, Some("A"));
        let b2 = b.clone();
        *g.after_check.lock().unwrap() = Some(Box::new(move || set_running(&b2, Some("B"))));
        let r = call(&s, tool, json!({})).await;
        assert!(is_error(&r), "{tool}");
        assert!(b.calls().is_empty(), "{tool}: nothing executed: {:?}", b.calls());
        assert_eq!(running_id(&b).as_deref(), Some("B"));
        assert_eq!(g.audit()[0].1, AuditOutcome::Error);

        // Idle at approval time, running at execution time: also a conflict.
        let (s, b, g) = setup(
            vec![],
            FakeGate::new(GateOutcome::Proceed {
                asked: true,
                visible: ResourceSet::ALL,
            }),
        );
        let b2 = b.clone();
        *g.after_check.lock().unwrap() = Some(Box::new(move || set_running(&b2, Some("B"))));
        assert!(is_error(&call(&s, tool, json!({})).await), "{tool} idle->running");
        assert!(b.calls().is_empty());
    }
}

#[tokio::test]
async fn stop_timer_happy_path_passes_expected_id() {
    let (s, b, g) = setup(vec![], FakeGate::allow());
    set_running(&b, Some("A"));
    let r = call(&s, "stop_timer", json!({})).await;
    assert!(!is_error(&r), "{}", text(&r));
    let sc = r.structured_content.unwrap();
    assert_eq!(sc["status"], "idle");
    assert_eq!(sc["stoppedEntry"]["id"], "A");
    assert!(g.checked.lock().unwrap()[0].summary.starts_with("Stop the timer"));
}

#[tokio::test]
async fn start_timer_shows_and_pins_the_running_timer() {
    let (s, b, g) = setup(vec![], FakeGate::allow());
    set_running(&b, Some("A"));
    let r = call(&s, "start_timer", json!({"activityId":"a1"})).await;
    assert!(!is_error(&r), "{}", text(&r));
    let op = g.checked.lock().unwrap()[0].clone();
    assert!(
        op.details
            .iter()
            .any(|d| d.label == "Stops running" && d.value.contains("Zeima")),
        "{:?}",
        op.details
    );
    assert_eq!(running_id(&b).as_deref(), Some("running"));

    // Swapped between approval and execution: conflict, timer untouched.
    let (s, b, g) = setup(
        vec![],
        FakeGate::new(GateOutcome::Proceed {
            asked: true,
            visible: ResourceSet::ALL,
        }),
    );
    set_running(&b, Some("A"));
    let b2 = b.clone();
    *g.after_check.lock().unwrap() = Some(Box::new(move || set_running(&b2, Some("B"))));
    assert!(is_error(
        &call(&s, "start_timer", json!({"activityId":"a1"})).await
    ));
    assert_eq!(running_id(&b).as_deref(), Some("B"));
    assert!(b.calls().iter().all(|c| c != "start_timer"));
}

#[test]
fn clean_strips_invisible_and_dangerous_characters() {
    use zeima_mcp::server::clean;
    assert_eq!(clean("a\u{E0041}\u{E0042}b", 100), "ab", "TAG block");
    assert_eq!(
        clean("a\u{200B}b\u{200C}c\u{200D}d\u{2060}e\u{FEFF}f", 100),
        "abcdef",
        "zero width / BOM"
    );
    assert_eq!(
        clean("a\u{202E}b\u{2066}c\u{2069}d\u{061C}e", 100),
        "abcde",
        "bidi"
    );
    assert_eq!(clean("a\u{200E}b\u{200F}c", 100), "abc", "LRM/RLM");
    assert_eq!(
        clean("a\u{2028}b\u{2029}c", 100),
        "abc",
        "line/paragraph separators"
    );
    assert_eq!(
        clean("a\u{E000}b\u{0378}c", 100),
        "abc",
        "private use / unassigned"
    );
    assert_eq!(
        clean("a\u{0007}b\r\nc\td", 100),
        "ab c d",
        "controls dropped, newline/tab become spaces"
    );
    assert_eq!(clean("héllo wörld", 100), "héllo wörld");
    // Only kept characters count toward the limit.
    let padded: String = "x\u{200B}".repeat(10);
    assert_eq!(clean(&padded, 10), "xxxxxxxxxx");
    assert_eq!(clean(&padded, 4), "xxxx…");
}

#[tokio::test]
async fn input_bounds_are_enforced() {
    let (s, b, g) = setup(vec![], FakeGate::allow());
    let base = json!({"activityId":"a1","start":"2026-12-03T09:00","end":"2026-12-03T10:00"});
    let with = |k: &str, v: Value| {
        let mut m = base.clone();
        m[k] = v;
        m
    };
    let long = "x".repeat(1001);
    for bad in [
        with("note", json!(long)),
        with("note", json!("a\u{200B}b")),
        with("note", json!("a\u{E0041}")),
        with("note", json!("a\u{0007}")),
        with("note", json!("a\u{202E}b")),
        with("projectId", json!("p".repeat(257))),
        with("workspace", json!("w".repeat(257))),
        with("tagIds", json!(vec!["t1"; 51])),
        with("tagIds", json!(["t".repeat(257)])),
    ] {
        let r = call(&s, "create_entry", bad.clone()).await;
        assert!(is_error(&r), "{bad}");
    }
    for (tool, args) in [
        ("get_entry", json!({"id": "i".repeat(257)})),
        ("list_projects", json!({"query": "q".repeat(257)})),
        (
            "list_entries",
            json!({"from":"2026-12-03","to":"2026-12-03","cursor":"c".repeat(257)}),
        ),
        ("delete_entries", json!({"ids": ["i".repeat(257)]})),
        ("start_timer", json!({"activityId":"a1","note":"n".repeat(1001)})),
        ("update_entry", json!({"id":"e1","note":"n".repeat(1001)})),
    ] {
        assert!(is_error(&call(&s, tool, args.clone()).await), "{tool}");
    }
    assert!(g.checked.lock().unwrap().is_empty());
    assert!(b.calls().is_empty());

    // 1000 chars with newline/tab is fine and shown whole in the approval.
    let note = format!("{}\n\t{}", "a".repeat(499), "b".repeat(499));
    let r = call(&s, "create_entry", with("note", json!(note))).await;
    assert!(!is_error(&r), "{}", text(&r));
    let op = g.checked.lock().unwrap()[0].clone();
    let shown = &op.details.iter().find(|d| d.label == "Note").unwrap().value;
    assert_eq!(shown.chars().count(), 1000, "whole note, no truncation");
    assert_eq!(b.entries.lock().unwrap()[0].note, note, "written verbatim");
}

#[tokio::test]
async fn times_are_bounded_to_five_years() {
    let (s, b, g) = setup(vec![entry("e1", T0, 60, "a")], FakeGate::allow());
    for (start, end) in [
        ("1970-01-01T00:00", "1970-01-01T01:00"),
        ("2040-01-01T00:00", "2040-01-01T01:00"),
        ("2026-12-03T09:00", "9999-01-01T00:00"),
    ] {
        let r = call(
            &s,
            "create_entry",
            json!({"activityId":"a1","start":start,"end":end}),
        )
        .await;
        assert!(is_error(&r), "{start}");
    }
    assert!(is_error(
        &call(
            &s,
            "update_entry",
            json!({"id":"e1","start":"1970-01-01T00:00","end":"1970-01-01T01:00"})
        )
        .await
    ));
    assert!(is_error(
        &call(&s, "update_entry", json!({"id":"e1","end":"2040-01-01T00:00"})).await
    ));
    assert!(g.checked.lock().unwrap().is_empty());
    assert!(b.calls().is_empty());
    let r = call(
        &s,
        "create_entry",
        json!({"activityId":"a1","start":"2024-01-01T09:00","end":"2024-01-01T10:00"}),
    )
    .await;
    assert!(!is_error(&r), "{}", text(&r));
}

#[tokio::test]
async fn delete_ignores_locked_entries_in_count_and_gate() {
    let mut locked = entry("l1", T0, 10, "locked");
    locked.locked = true;
    let (s, b, g) = setup(vec![entry("e1", T0, 60, "a"), locked.clone()], FakeGate::allow());
    let r = call(&s, "delete_entries", json!({"ids":["e1","l1"]})).await;
    assert!(!is_error(&r), "{}", text(&r));
    let sc = r.structured_content.unwrap();
    assert_eq!(
        (sc["deleted"].as_u64(), sc["skippedLocked"].as_u64()),
        (Some(1), Some(1))
    );
    let op = g.checked.lock().unwrap()[0].clone();
    assert!(op.summary.starts_with("Delete 1 entry "), "{}", op.summary);
    assert!(op.details.iter().any(|d| d.label == "Locked (skipped)"));
    assert_eq!(g.audit()[0].2, vec!["e1"]);

    // Only locked entries: nothing deletable -> read-category gate check, no backend delete.
    g.checked.lock().unwrap().clear();
    let r = call(&s, "delete_entries", json!({"ids":["l1"]})).await;
    assert!(!is_error(&r));
    assert_eq!(r.structured_content.unwrap()["skippedLocked"], 1);
    assert_eq!(g.checked.lock().unwrap()[0].category(), Category::Read);
    assert_eq!(b.calls().iter().filter(|c| *c == "delete_entries").count(), 1);
}

#[tokio::test]
async fn nothing_deletable_still_needs_read_permission() {
    let (s, b, g) = setup(
        vec![entry("e1", T0, 60, "a")],
        FakeGate::new(GateOutcome::Denied {
            reason: DenyReason::Policy,
        }),
    );
    let r = call(&s, "delete_entries", json!({"ids":["e1-typo"]})).await;
    assert!(is_error(&r), "no existence oracle without permission");
    assert!(!text(&r).contains("notFound") && !text(&r).contains("e1-typo"));
    assert_eq!(g.audit()[0].1, AuditOutcome::DeniedPolicy);
    assert!(b.calls().iter().all(|c| c != "delete_entries"));
}

#[tokio::test]
async fn delete_conflict_is_decided_atomically_by_the_backend() {
    let (s, b, g) = setup(
        vec![entry("e1", T0, 60, "a"), entry("e2", T0, 60, "b")],
        FakeGate::new(GateOutcome::Proceed {
            asked: true,
            visible: ResourceSet::ALL,
        }),
    );
    let b2 = b.clone();
    *g.after_check.lock().unwrap() = Some(Box::new(move || b2.touch("e2")));
    let r = call(&s, "delete_entries", json!({"ids":["e1","e2"]})).await;
    assert!(is_error(&r));
    assert_eq!(b.entries.lock().unwrap().len(), 2, "all-or-nothing");
}

#[tokio::test]
async fn write_and_delete_summaries_name_the_workspace() {
    let (s, _, g) = setup(vec![entry("e1", T0, 60, "a")], FakeGate::allow());
    call(&s, "start_timer", json!({"activityId":"a1"})).await;
    call(&s, "update_entry", json!({"id":"e1","note":"z"})).await;
    call(&s, "delete_entries", json!({"ids":["e1"]})).await;
    for op in g.checked.lock().unwrap().iter() {
        assert!(
            op.summary.ends_with("in workspace \"Personal\""),
            "{}",
            op.summary
        );
    }
}

// ---------------------------------------------------------------------------
// Tasks
// ---------------------------------------------------------------------------

fn flat(op: &PendingOp) -> String {
    op.details
        .iter()
        .map(|d| format!("{}={};", d.label, d.value))
        .collect()
}

#[tokio::test]
async fn list_tasks_filters_and_pages_with_a_bound_cursor() {
    let (s, b, _) = setup(vec![], FakeGate::allow());
    {
        let mut tasks = b.tasks.lock().unwrap();
        tasks.clear();
        for n in 0..5 {
            tasks.push(task(&format!("k{n}"), &format!("Task {n}"), 100 + n));
        }
        tasks[1].status = TaskState::Done;
        tasks[2].archived = true;
    }
    let r = call(&s, "list_tasks", json!({"limit": 2})).await;
    let v = r.structured_content.unwrap();
    let ids: Vec<&str> = v["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["k4", "k3"], "newest first, archived hidden");
    let cursor = v["nextCursor"].as_str().unwrap().to_string();
    let r = call(&s, "list_tasks", json!({"limit": 2, "cursor": cursor})).await;
    let v = r.structured_content.unwrap();
    let ids: Vec<&str> = v["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["k1", "k0"]);
    assert!(v["nextCursor"].is_null());
    // The cursor belongs to its query.
    let r = call(
        &s,
        "list_tasks",
        json!({"limit": 2, "cursor": cursor, "includeArchived": true}),
    )
    .await;
    assert!(is_error(&r));
    let r = call(
        &s,
        "list_tasks",
        json!({"status": "done", "includeArchived": true}),
    )
    .await;
    let v = r.structured_content.unwrap();
    assert_eq!(v["tasks"].as_array().unwrap().len(), 1);
    assert_eq!(v["tasks"][0]["status"], "done");
    let r = call(&s, "get_task", json!({"id": "nope"})).await;
    assert!(is_error(&r));
}

#[tokio::test]
async fn create_task_goes_through_the_gate_with_a_cleaned_summary() {
    let (s, b, g) = setup(
        vec![],
        FakeGate::new(GateOutcome::Proceed {
            asked: true,
            visible: ResourceSet::ALL,
        }),
    );
    let r = call(
        &s,
        "create_task",
        json!({"title":"  Ship\u{202e}it ", "notes":"a\nb", "projectId":"p1"}),
    )
    .await;
    // Cf characters are rejected outright.
    assert!(is_error(&r), "{}", text(&r));
    assert!(g.checked.lock().unwrap().is_empty());
    let r = call(
        &s,
        "create_task",
        json!({"title":"  Ship it ", "notes":"a\nb", "projectId":"p1"}),
    )
    .await;
    assert!(!is_error(&r), "{}", text(&r));
    let op = g.checked.lock().unwrap()[0].clone();
    assert_eq!(op.category(), Category::Write);
    assert!(
        op.summary.starts_with("Create the task \"Ship it\""),
        "{}",
        op.summary
    );
    let f = flat(&op);
    assert!(
        f.contains("Title=Ship it;") && f.contains("Project=Zeima") && f.contains("Notes=a b;"),
        "{f}"
    );
    assert_eq!(b.calls().iter().filter(|c| *c == "create_task").count(), 1);
    assert_eq!(
        g.audit()[0],
        ("create_task", AuditOutcome::Approved, vec!["k-new".to_string()])
    );
}

#[tokio::test]
async fn task_input_bounds_are_enforced() {
    let (s, b, g) = setup(vec![], FakeGate::allow());
    let long_title = "t".repeat(MAX_TITLE_CHARS + 1);
    let long_notes = "n".repeat(MAX_NOTE_CHARS + 1);
    for (name, args) in [
        ("create_task", json!({"title": long_title})),
        ("create_task", json!({"title": "   "})),
        ("create_task", json!({"title": "ok", "notes": long_notes})),
        ("create_task", json!({"title": "ok", "notes": "bad\u{0007}"})),
        ("create_task", json!({"title": "ok\u{200b}"})),
        ("update_task", json!({"id": "k1", "title": long_title})),
        ("update_task", json!({"id": "k1", "notes": "x\u{202e}"})),
        ("update_task", json!({"id": "k1", "status": "progress"})),
        ("create_task", json!({"title": "ok", "status": "paused"})),
    ] {
        let r = call(&s, name, args.clone()).await;
        assert!(is_error(&r), "{name} {args}");
    }
    assert!(g.checked.lock().unwrap().is_empty(), "rejected before the gate");
    assert!(b.calls().is_empty());
    // Newline and tab stay allowed in notes.
    let r = call(&s, "create_task", json!({"title": "ok", "notes": "a\n\tb"})).await;
    assert!(!is_error(&r), "{}", text(&r));
}

#[tokio::test]
async fn update_task_shows_changes_and_conflicts_if_the_task_changed() {
    let (s, b, g) = setup(vec![], FakeGate::allow());
    let r = call(
        &s,
        "update_task",
        json!({"id":"k1","title":"Better","status":"done","archived":true}),
    )
    .await;
    assert!(!is_error(&r), "{}", text(&r));
    let op = g.checked.lock().unwrap()[0].clone();
    assert_eq!(op.category(), Category::Write);
    let f = flat(&op);
    assert!(
        f.contains("Title=Write docs -> Better") && f.contains("Status=todo -> done"),
        "{f}"
    );
    assert!(f.contains("Archived=no -> yes"), "{f}");
    assert_eq!(b.tasks.lock().unwrap()[0].status, TaskState::Done);

    // Changed between approval and execution: nothing is written.
    let (s, b, g) = setup(
        vec![],
        FakeGate::new(GateOutcome::Proceed {
            asked: true,
            visible: ResourceSet::ALL,
        }),
    );
    let b2 = b.clone();
    *g.after_check.lock().unwrap() = Some(Box::new(move || b2.touch_task("k1")));
    let r = call(&s, "update_task", json!({"id":"k1","title":"Nope"})).await;
    assert!(is_error(&r));
    assert!(text(&r).contains("changed"), "{}", text(&r));
    assert_eq!(b.tasks.lock().unwrap()[0].title, "Write docs");
    assert!(b.calls().iter().all(|c| c != "update_task"));
    assert_eq!(g.audit()[0].1, AuditOutcome::Error);
}

#[tokio::test]
async fn update_task_for_an_unknown_task_or_project_is_a_tool_error() {
    let (s, _, g) = setup(vec![], FakeGate::allow());
    assert!(is_error(
        &call(&s, "update_task", json!({"id":"zz","title":"x"})).await
    ));
    assert!(is_error(
        &call(&s, "update_task", json!({"id":"k1","projectId":"zz"})).await
    ));
    // Gated as neutral reads (and audited), not answered before the gate.
    let checked = g.checked.lock().unwrap();
    assert_eq!(checked.len(), 2);
    assert!(checked.iter().all(|o| o.category() == Category::Read));
    assert_eq!(g.audit().len(), 2);
}

#[tokio::test]
async fn delete_task_asks_as_delete_and_aborts_if_the_task_changed() {
    let (s, b, g) = setup(
        vec![],
        FakeGate::new(GateOutcome::Proceed {
            asked: true,
            visible: ResourceSet::ALL,
        }),
    );
    let r = call(&s, "delete_task", json!({"id":"k1"})).await;
    assert!(!is_error(&r), "{}", text(&r));
    let op = g.checked.lock().unwrap()[0].clone();
    assert_eq!(op.category(), Category::Delete);
    assert!(
        op.summary.starts_with("Delete the task \"Write docs\""),
        "{}",
        op.summary
    );
    assert!(b.tasks.lock().unwrap().is_empty());
    assert_eq!(
        g.audit()[0],
        ("delete_task", AuditOutcome::Approved, vec!["k1".to_string()])
    );

    let (s, b, g) = setup(
        vec![],
        FakeGate::new(GateOutcome::Proceed {
            asked: true,
            visible: ResourceSet::ALL,
        }),
    );
    let b2 = b.clone();
    *g.after_check.lock().unwrap() = Some(Box::new(move || b2.touch_task("k1")));
    let r = call(&s, "delete_task", json!({"id":"k1"})).await;
    assert!(is_error(&r));
    assert_eq!(b.tasks.lock().unwrap().len(), 1, "nothing deleted");
}

#[tokio::test]
async fn delete_task_with_entries_or_unknown_needs_only_read_permission() {
    let denied = || {
        FakeGate::new(GateOutcome::Denied {
            reason: DenyReason::Policy,
        })
    };
    let (s, b, g) = setup(vec![], denied());
    b.tasks.lock().unwrap()[0].entry_count = 2;
    for id in ["k1", "ghost"] {
        let r = call(&s, "delete_task", json!({"id": id})).await;
        assert!(is_error(&r));
        assert!(
            !text(&r).contains("time entries") && !text(&r).contains("No task"),
            "no oracle"
        );
    }
    assert!(g
        .checked
        .lock()
        .unwrap()
        .iter()
        .all(|o| o.category() == Category::Read));
    // With permission the reason is given and nothing is deleted.
    let (s, b, g) = setup(vec![], FakeGate::allow());
    b.tasks.lock().unwrap()[0].entry_count = 2;
    let r = call(&s, "delete_task", json!({"id": "k1"})).await;
    assert!(is_error(&r));
    assert!(text(&r).contains("time entries"), "{}", text(&r));
    assert!(b.calls().iter().all(|c| c != "delete_task"));
    assert_eq!(g.audit()[0].1, AuditOutcome::Error);
}

#[tokio::test]
async fn task_ids_on_timers_and_entries_are_validated_and_shown() {
    let (s, b, g) = setup(vec![entry("e1", T0, 60, "a")], FakeGate::allow());
    b.tasks.lock().unwrap().push({
        let mut t = task("k2", "Old", 1);
        t.archived = true;
        t
    });
    // Unknown and archived tasks are refused before the gate.
    for args in [
        json!({"activityId":"a1","taskId":"ghost"}),
        json!({"activityId":"a1","taskId":"k2"}),
    ] {
        assert!(is_error(&call(&s, "start_timer", args).await));
    }
    assert!(is_error(
        &call(
            &s,
            "create_entry",
            json!({"activityId":"a1","taskId":"k2","start":"2026-12-03T09:00","end":"2026-12-03T10:00"})
        )
        .await
    ));
    assert!(is_error(
        &call(&s, "update_entry", json!({"id":"e1","taskId":"k2"})).await
    ));
    // Refused after a neutral read gate; nothing ran.
    assert!(g
        .checked
        .lock()
        .unwrap()
        .iter()
        .all(|o| o.category() == Category::Read));
    assert!(b
        .calls()
        .iter()
        .all(|c| !matches!(c.as_str(), "start_timer" | "create_entry" | "update_entry")));

    let r = call(&s, "start_timer", json!({"activityId":"a1","taskId":"k1"})).await;
    assert!(!is_error(&r), "{}", text(&r));
    assert_eq!(r.structured_content.unwrap()["entry"]["taskId"], "k1");
    assert!(flat(g.checked.lock().unwrap().last().unwrap()).contains("Task=Write docs"));
    call(
        &s,
        "create_entry",
        json!({"activityId":"a1","taskId":"k1","start":"2026-12-03T09:00","end":"2026-12-03T10:00"}),
    )
    .await;
    assert_eq!(
        *b.task_args.lock().unwrap(),
        vec![Some("k1".to_string()), Some("k1".to_string())]
    );

    // Unlinking is allowed (null), and shown.
    let r = call(&s, "update_entry", json!({"id":"e1","taskId":null})).await;
    assert!(!is_error(&r), "{}", text(&r));
    assert!(flat(g.checked.lock().unwrap().last().unwrap()).contains("Task=(none) -> (none)"));
}

#[tokio::test]
async fn start_timer_pins_the_task_and_stop_returns_the_entry_with_it() {
    let (s, _, _) = setup(vec![], FakeGate::allow());
    call(&s, "start_timer", json!({"activityId":"a1","taskId":"k1"})).await;
    let r = call(&s, "stop_timer", json!({})).await;
    assert_eq!(r.structured_content.unwrap()["stoppedEntry"]["taskId"], "k1");
}

fn read_denied_write_allowed() -> FakeGate {
    // Read denied implies write and delete denied (the real gate); the fake answers the same for everything.
    FakeGate::new(GateOutcome::Denied {
        reason: DenyReason::Policy,
    })
}

#[tokio::test]
async fn an_archived_task_error_carries_no_title_and_a_denied_client_gets_the_deny_message() {
    let (s, b, g) = setup(vec![], read_denied_write_allowed());
    b.tasks.lock().unwrap()[0].archived = true;
    b.tasks.lock().unwrap()[0].title = "Secret title".into();
    for (name, args) in [
        ("start_timer", json!({"activityId":"a1","taskId":"k1"})),
        (
            "create_entry",
            json!({"activityId":"a1","taskId":"k1","start":"2026-12-03T09:00","end":"2026-12-03T10:00"}),
        ),
    ] {
        let r = call(&s, name, args).await;
        assert!(is_error(&r));
        assert!(!text(&r).contains("Secret"), "{}", text(&r));
    }
    assert_eq!(g.audit().len(), 2, "audited");
    // Even for a client that may read, the text is fixed.
    let (s, b, _) = setup(vec![], FakeGate::allow());
    b.tasks.lock().unwrap()[0].archived = true;
    b.tasks.lock().unwrap()[0].title = "Secret title".into();
    let r = call(&s, "start_timer", json!({"activityId":"a1","taskId":"k1"})).await;
    assert!(is_error(&r) && !text(&r).contains("Secret"), "{}", text(&r));
    assert!(text(&r).contains("archived"));
}

#[tokio::test]
async fn a_denied_client_cannot_tell_unknown_ids_from_existing_ones() {
    let probe = |name: &'static str, known: Value, unknown: Value| async move {
        let mut out = Vec::new();
        for args in [known, unknown] {
            let (s, _, g) = setup(vec![entry("e1", T0, 60, "a")], read_denied_write_allowed());
            let r = call(&s, name, args).await;
            out.push((
                is_error(&r),
                text(&r),
                g.audit().iter().map(|a| a.1).collect::<Vec<_>>(),
            ));
        }
        assert_eq!(out[0], out[1], "{name}");
    };
    probe(
        "update_entry",
        json!({"id":"e1","note":"x"}),
        json!({"id":"nope","note":"x"}),
    )
    .await;
    probe(
        "update_task",
        json!({"id":"k1","title":"x"}),
        json!({"id":"nope","title":"x"}),
    )
    .await;
    probe(
        "start_timer",
        json!({"activityId":"a1","taskId":"k1"}),
        json!({"activityId":"a1","taskId":"nope"}),
    )
    .await;
    probe(
        "start_timer",
        json!({"activityId":"a1","projectId":"p1"}),
        json!({"activityId":"a1","projectId":"nope"}),
    )
    .await;
    probe(
        "start_timer",
        json!({"activityId":"a1"}),
        json!({"activityId":"nope"}),
    )
    .await;
    probe(
        "create_entry",
        json!({"activityId":"a1","tagIds":["t1"],"start":"2026-12-03T09:00","end":"2026-12-03T10:00"}),
        json!({"activityId":"a1","tagIds":["nope"],"start":"2026-12-03T09:00","end":"2026-12-03T10:00"}),
    )
    .await;
}

#[tokio::test]
async fn unknown_ids_are_audited_and_answered_after_the_gate_for_a_client_that_may_read() {
    let (s, _, g) = setup(vec![], FakeGate::allow());
    let r = call(&s, "update_entry", json!({"id":"nope","note":"x"})).await;
    assert!(is_error(&r));
    assert_eq!(g.checked.lock().unwrap()[0].category(), Category::Read);
    assert_eq!(g.audit()[0].1, AuditOutcome::Error);
}

#[tokio::test]
async fn stop_timer_summary_shows_that_it_completes_the_task() {
    let (s, _, g) = setup(vec![], FakeGate::allow());
    call(&s, "start_timer", json!({"activityId":"a1","taskId":"k1"})).await;
    // Pretend the app resolved the title of the running entry's task.
    call(&s, "stop_timer", json!({})).await;
    let op = g.checked.lock().unwrap().last().unwrap().clone();
    assert!(
        flat(&op).contains("Task=\"(task)\" -> done;") || flat(&op).contains("-> done;"),
        "{}",
        flat(&op)
    );
}

#[tokio::test]
async fn titles_and_notes_reject_separators_and_private_use_characters() {
    let (s, _, g) = setup(vec![], FakeGate::allow());
    for bad in ["a\u{2028}b", "a\u{2029}b", "a\u{e000}b"] {
        assert!(
            is_error(&call(&s, "create_task", json!({"title": bad})).await),
            "{bad:?}"
        );
        assert!(is_error(
            &call(&s, "create_task", json!({"title": "ok", "notes": bad})).await
        ));
        assert!(is_error(
            &call(&s, "update_task", json!({"id":"k1","notes": bad})).await
        ));
    }
    assert!(g.checked.lock().unwrap().is_empty());
}
