//! The catalogue tools at the tool level: results, approval text, needs, neutral failures, bounds and the
//! organization role (docs/mcp-design.md §13.5).

mod common;

use std::sync::Arc;

use common::*;
use serde_json::{json, Value};
use zeima_mcp::types::{CatalogueRes, OrgNeed, Usage};
use zeima_mcp::*;

type Srv = ZeimaServer<FakeBackend, MatrixGate>;

use Decision::{Allow, Ask, Deny};
use Resource::*;

fn setup(matrix: PolicyMatrix) -> (Srv, Arc<FakeBackend>, Arc<MatrixGate>) {
    let b = Arc::new(FakeBackend::new(vec![entry("e1", 1_796_284_800_000, 60, "n")]));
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

fn allow_all() -> PolicyMatrix {
    PolicyMatrix::from_cells(Resource::ALL.into_iter().map(|r| ResourcePolicy {
        resource: r,
        read: Allow,
        write: Allow,
        delete: Allow,
        always_allow_write: false,
    }))
}

fn matrix(cells: &[(Resource, Decision, Decision, Decision)]) -> PolicyMatrix {
    let base = allow_all();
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

fn sorted(mut v: Vec<Perm>) -> Vec<Perm> {
    v.sort_by_key(|p| (p.resource, p.action as u8));
    v
}

fn also_of(g: &MatrixGate) -> Vec<Perm> {
    sorted(g.last().also)
}

fn details(g: &MatrixGate) -> Vec<(String, String)> {
    g.last().details.into_iter().map(|d| (d.label, d.value)).collect()
}

const DENY: &str = "Zeima's settings do not allow this integration to do this.";

// ------------------------------------------------------------------ list and create

#[tokio::test]
async fn list_cost_centers_filters_inactive_ones() {
    let (s, b, _) = setup(allow_all());
    let mut off = cost_center_view("c2", "200");
    off.active = false;
    b.cost_centers.lock().unwrap().push(off);
    let out = sc(&call(&s, "list_cost_centers", json!({})).await);
    assert_eq!(out["costCenters"].as_array().unwrap().len(), 1);
    assert_eq!(out["costCenters"][0]["code"], "100");
    assert!(out["costCenters"][0].get("updatedAt").is_none());
    let out = sc(&call(&s, "list_cost_centers", json!({"includeInactive":true})).await);
    assert_eq!(out["costCenters"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn every_create_tool_creates_and_names_what_it_will_do() {
    let (s, b, g) = setup(allow_all());
    let r = call(&s, "create_project", json!({"name":"  New  ","alias":"N-1","client":"ACME","status":"paused","costCenterId":"c1","parentId":"p1"})).await;
    assert!(!is_error(&r), "{}", text(&r));
    let out = sc(&r);
    assert_eq!(
        (out["name"].as_str(), out["status"].as_str()),
        (Some("New"), Some("paused"))
    );
    assert_eq!(
        g.last().summary,
        "Create the project \"New\" in workspace \"Personal\""
    );
    assert!(details(&g).contains(&("Cost center".into(), "100 CC 100".into())));
    assert!(details(&g).contains(&("Parent project".into(), "Zeima".into())));
    assert_eq!(
        also_of(&g),
        sorted(vec![Perm::read(Projects), Perm::read(CostCenters)])
    );

    let r = call(&s, "create_activity", json!({"name":"Review","color":"#112233"})).await;
    assert_eq!(sc(&r)["color"], "#112233");
    assert_eq!(
        g.last().summary,
        "Create the activity \"Review\" in workspace \"Personal\""
    );

    let r = call(&s, "create_tag", json!({"name":"x","group":"g","projectId":"p1"})).await;
    assert!(!is_error(&r), "{}", text(&r));
    assert_eq!(sc(&r)["projectId"], "p1");
    assert_eq!(also_of(&g), sorted(vec![Perm::read(Tags), Perm::read(Projects)]));

    let r = call(
        &s,
        "create_cost_center",
        json!({"code":"300","name":"Ops","validFrom":"2026-01-01","validTo":"2026-12-31","parentId":"c1"}),
    )
    .await;
    assert!(!is_error(&r), "{}", text(&r));
    assert_eq!(sc(&r)["validTo"], "2026-12-31");
    assert_eq!(also_of(&g), sorted(vec![Perm::read(CostCenters)]));
    assert_eq!(b.projects.lock().unwrap().len(), 2);
    // Create is a Write on the tool's resource.
    assert_eq!(g.last().primary, Perm::write(CostCenters));
}

#[tokio::test]
async fn unknown_references_are_neutral_and_gated_as_reads() {
    // costCenters read denied: a create naming a cost center is denied whether or not it exists.
    let (s, b, g) = setup(matrix(&[(CostCenters, Deny, Deny, Deny)]));
    let a = call(&s, "create_project", json!({"name":"A","costCenterId":"c1"})).await;
    let u = call(&s, "create_project", json!({"name":"A","costCenterId":"nope"})).await;
    assert!(is_error(&a) && is_error(&u));
    assert_eq!(text(&a), text(&u));
    assert_eq!(text(&a), format!("[{{\"type\":\"text\",\"text\":\"{DENY}\"}}]"));
    assert!(!b.calls().contains(&"create_project".to_string()));
    // Both are audited as denied by policy (the person alone sees the log).
    assert!(g
        .audit
        .lock()
        .unwrap()
        .iter()
        .all(|a| a.1 == AuditOutcome::DeniedPolicy));
    // Readable: the unknown one is a plain fixed error and nothing is written.
    let (s, b, g) = setup(allow_all());
    let u = call(&s, "create_project", json!({"name":"A","costCenterId":"nope"})).await;
    assert!(is_error(&u));
    assert!(text(&u).contains("Unknown cost center id"));
    assert_eq!(g.last().primary, Perm::read(Projects));
    assert!(!b.calls().contains(&"create_project".to_string()));
}

// ------------------------------------------------------------------ update

#[tokio::test]
async fn updates_keep_what_is_not_named_and_summaries_say_archive() {
    let (s, b, g) = setup(allow_all());
    let r = call(&s, "update_project", json!({"id":"p1","status":"archived"})).await;
    assert!(!is_error(&r), "{}", text(&r));
    assert_eq!(
        g.last().summary,
        "Archive the project \"Zeima\" in workspace \"Personal\""
    );
    assert_eq!(sc(&r)["archived"], true);
    let r = call(&s, "update_project", json!({"id":"p1","status":"active"})).await;
    assert!(!is_error(&r));
    assert_eq!(
        g.last().summary,
        "Unarchive the project \"Zeima\" in workspace \"Personal\""
    );
    let r = call(
        &s,
        "update_project",
        json!({"id":"p1","name":"Z","alias":"zz","client":null}),
    )
    .await;
    assert!(!is_error(&r));
    assert_eq!(
        g.last().summary,
        "Edit the project \"Zeima\" in workspace \"Personal\""
    );
    assert!(details(&g).contains(&("Name".into(), "Zeima -> Z".into())));
    assert!(details(&g).contains(&("Alias".into(), "(none) -> zz".into())));
    assert_eq!(b.projects.lock().unwrap()[0].name, "Z");

    let r = call(&s, "update_activity", json!({"id":"a1","archived":true})).await;
    assert!(!is_error(&r));
    assert_eq!(
        g.last().summary,
        "Archive the activity \"Dev\" in workspace \"Personal\""
    );
    let r = call(&s, "update_cost_center", json!({"id":"c1","active":false})).await;
    assert!(!is_error(&r));
    assert_eq!(
        g.last().summary,
        "Deactivate the cost center \"100 CC 100\" in workspace \"Personal\""
    );
    let r = call(&s, "update_tag", json!({"id":"t1","group":"g","color":"#abcdef"})).await;
    assert!(!is_error(&r), "{}", text(&r));
    assert_eq!(sc(&r)["group"], "g");
    let r = call(
        &s,
        "update_cost_center",
        json!({"id":"c1","code":"101","validTo":null}),
    )
    .await;
    assert!(!is_error(&r), "{}", text(&r));
    assert_eq!(sc(&r)["code"], "101");
}

#[tokio::test]
async fn an_update_whose_item_changed_while_waiting_conflicts() {
    for (tool, args, expect_call) in [
        ("update_project", json!({"id":"p1","name":"X"}), "update_project"),
        ("delete_project", json!({"id":"p1"}), "delete_project"),
        (
            "update_activity",
            json!({"id":"a1","name":"X"}),
            "update_activity",
        ),
        ("delete_activity", json!({"id":"a1"}), "delete_activity"),
        ("update_tag", json!({"id":"t1","name":"X"}), "update_tag"),
        ("delete_tag", json!({"id":"t1"}), "delete_tag"),
        (
            "update_cost_center",
            json!({"id":"c1","name":"X"}),
            "update_cost_center",
        ),
        ("delete_cost_center", json!({"id":"c1"}), "delete_cost_center"),
    ] {
        let b = Arc::new(FakeBackend::new(vec![]));
        let g = Arc::new(FakeGate::allow());
        let b2 = b.clone();
        *g.after_check.lock().unwrap() = Some(Box::new(move || {
            // Someone else edits the item while the person decides.
            for p in b2.projects.lock().unwrap().iter_mut() {
                p.updated_at += 1;
            }
            for p in b2.activities.lock().unwrap().iter_mut() {
                p.updated_at += 1;
            }
            for p in b2.tags.lock().unwrap().iter_mut() {
                p.updated_at += 1;
            }
            for p in b2.cost_centers.lock().unwrap().iter_mut() {
                p.updated_at += 1;
            }
        }));
        let s = ZeimaServer::new(
            b.clone(),
            g.clone(),
            ConnCtx {
                integration_id: "i".into(),
                integration_name: "Test".into(),
                client_kind: "custom".into(),
            },
        );
        let r = s.handle_call(tool, args.as_object().cloned()).await.unwrap();
        assert!(is_error(&r), "{tool}");
        assert!(!b.calls().contains(&expect_call.to_string()), "{tool} wrote");
        assert_eq!(g.audit()[0].1, AuditOutcome::Error);
    }
}

// ------------------------------------------------------------------ delete

#[tokio::test]
async fn delete_removes_and_reports_what_goes_with_it() {
    let (s, b, g) = setup(allow_all());
    b.tags.lock().unwrap().push(tag_view("t2", "only", Some("p1")));
    b.tags.lock().unwrap().push(tag_view("t3", "only2", Some("p1")));
    b.usage.lock().unwrap().insert(
        "p1".into(),
        Usage {
            tasks: 2,
            ..Default::default()
        },
    );
    let r = call(&s, "delete_project", json!({"id":"p1"})).await;
    assert!(!is_error(&r), "{}", text(&r));
    assert_eq!(sc(&r)["deleted"], true);
    let op = g.last();
    assert_eq!(op.primary, Perm::delete(Projects));
    // Project-only tags are deleted with it: the tags' delete is a need, and so is their read.
    assert_eq!(
        sorted(op.also.clone()),
        sorted(vec![Perm::read(Projects), Perm::read(Tags), Perm::delete(Tags)])
    );
    assert!(details(&g).contains(&("Also deletes".into(), "2 project tags".into())));
    assert!(details(&g).contains(&("Tasks on it".into(), "2 (they keep the link)".into())));
    assert_eq!(b.tags.lock().unwrap().len(), 1);

    b.usage.lock().unwrap().insert(
        "t1".into(),
        Usage {
            entries: 12,
            ..Default::default()
        },
    );
    let r = call(&s, "delete_tag", json!({"id":"t1"})).await;
    assert!(!is_error(&r));
    assert!(details(&g).iter().any(|d| d.1.starts_with("12 time entries")));
    assert_eq!(
        g.last().summary,
        "Delete the tag \"urgent\" in workspace \"Personal\""
    );
    b.usage.lock().unwrap().insert(
        "a1".into(),
        Usage {
            tasks: 3,
            ..Default::default()
        },
    );
    let r = call(&s, "delete_activity", json!({"id":"a1"})).await;
    assert!(!is_error(&r));
    assert!(details(&g).contains(&("Tasks on it".into(), "3 (they keep the link)".into())));
    assert!(details(&g).contains(&("Used on".into(), "0 time entries".into())));
    let r = call(&s, "delete_cost_center", json!({"id":"c1"})).await;
    assert!(!is_error(&r));
}

#[tokio::test]
async fn a_project_without_tags_needs_only_the_reads_for_its_delete() {
    let (s, _, g) = setup(allow_all());
    let r = call(&s, "delete_project", json!({"id":"p1"})).await;
    assert!(!is_error(&r), "{}", text(&r));
    assert_eq!(also_of(&g), sorted(vec![Perm::read(Projects), Perm::read(Tags)]));
}

#[tokio::test]
async fn project_delete_with_tags_is_denied_when_tags_delete_is_denied() {
    let (s, b, _) = setup(matrix(&[(Tags, Allow, Allow, Deny)]));
    b.tags.lock().unwrap().push(tag_view("t2", "only", Some("p1")));
    let r = call(&s, "delete_project", json!({"id":"p1"})).await;
    assert!(is_error(&r));
    assert_eq!(text(&r), format!("[{{\"type\":\"text\",\"text\":\"{DENY}\"}}]"));
    assert!(!b.calls().contains(&"delete_project".to_string()));
    // Without project tags the same client may delete the project.
    b.tags.lock().unwrap().retain(|t| t.project_id.is_none());
    let r = call(&s, "delete_project", json!({"id":"p1"})).await;
    assert!(!is_error(&r), "{}", text(&r));
}

#[tokio::test]
async fn a_client_that_may_not_read_tags_cannot_probe_for_project_tags() {
    // tags read denied: delete_project is denied the same way with and without project tags, and for an unknown id.
    let (s, b, _) = setup(matrix(&[(Tags, Deny, Deny, Deny)]));
    let without = call(&s, "delete_project", json!({"id":"p1"})).await;
    b.tags.lock().unwrap().push(tag_view("t2", "only", Some("p1")));
    let with = call(&s, "delete_project", json!({"id":"p1"})).await;
    let unknown = call(&s, "delete_project", json!({"id":"nope"})).await;
    assert!(is_error(&without) && is_error(&with) && is_error(&unknown));
    assert_eq!(text(&without), text(&with));
    assert_eq!(text(&with), text(&unknown));
    assert!(!b.calls().contains(&"delete_project".to_string()));
}

#[tokio::test]
async fn a_blocked_delete_is_a_read_probe_with_a_fixed_text() {
    let (s, b, g) = setup(allow_all());
    b.usage.lock().unwrap().insert(
        "p1".into(),
        Usage {
            entries: 3,
            ..Default::default()
        },
    );
    b.usage.lock().unwrap().insert(
        "a1".into(),
        Usage {
            entries: 3,
            ..Default::default()
        },
    );
    b.usage.lock().unwrap().insert(
        "c1".into(),
        Usage {
            projects: 1,
            ..Default::default()
        },
    );
    for (tool, id, needle) in [
        ("delete_project", "p1", "Archive it instead"),
        ("delete_activity", "a1", "Archive it instead"),
        ("delete_cost_center", "c1", "Deactivate it instead"),
    ] {
        let r = call(&s, tool, json!({"id":id})).await;
        assert!(is_error(&r), "{tool}");
        assert!(text(&r).contains(needle), "{}", text(&r));
        // No counts to the model.
        assert!(!text(&r).chars().any(|c| c.is_ascii_digit()), "{}", text(&r));
        assert_eq!(g.last().primary.action, Category::Read, "{tool}");
    }
    assert!(b.calls().iter().all(|c| !c.starts_with("delete_")));
    // A tag is never blocked by its use.
    b.usage.lock().unwrap().insert(
        "t1".into(),
        Usage {
            entries: 99,
            ..Default::default()
        },
    );
    assert!(!is_error(&call(&s, "delete_tag", json!({"id":"t1"})).await));
}

#[tokio::test]
async fn a_read_denied_client_cannot_tell_a_blocked_delete_from_an_unknown_id() {
    let (s, b, _) = setup(matrix(&[(Projects, Deny, Deny, Deny)]));
    b.usage.lock().unwrap().insert(
        "p1".into(),
        Usage {
            entries: 3,
            ..Default::default()
        },
    );
    let blocked = call(&s, "delete_project", json!({"id":"p1"})).await;
    let unknown = call(&s, "delete_project", json!({"id":"nope"})).await;
    assert_eq!(text(&blocked), text(&unknown));
    assert_eq!(
        text(&blocked),
        format!("[{{\"type\":\"text\",\"text\":\"{DENY}\"}}]")
    );
}

// ------------------------------------------------------------------ bounds

#[tokio::test]
async fn inputs_are_bounded() {
    let (s, b, g) = setup(allow_all());
    let long = "x".repeat(121);
    let cases = [
        ("create_project", json!({"name":""})),
        ("create_project", json!({"name":"   "})),
        ("create_project", json!({"name":long})),
        ("create_project", json!({"name":"a\nb"})),
        ("create_project", json!({"name":"a\u{202e}b"})),
        ("create_project", json!({"name":"a","color":"red"})),
        ("create_project", json!({"name":"a","color":"#12345"})),
        ("create_project", json!({"name":"a","alias":"has space"})),
        ("create_project", json!({"name":"a","alias":"x".repeat(33)})),
        ("create_project", json!({"name":"a","client":"x".repeat(121)})),
        ("create_project", json!({"name":"a","status":"archived"})),
        ("create_project", json!({"name":"a","budgetMinutes":5})),
        ("create_project", json!({"name":"a","visibility":"org"})),
        ("update_project", json!({"id":"p1","managerId":"x"})),
        ("update_project", json!({"id":"p1","memberIds":[]})),
        ("update_project", json!({"id":"p1","status":"deleted"})),
        ("create_activity", json!({"name":""})),
        ("create_activity", json!({"name":"a\tb"})),
        ("update_activity", json!({"id":"a1","color":"#gggggg"})),
        ("create_tag", json!({"name":"x","group":"g\n"})),
        ("update_tag", json!({"id":"t1","projectId":"p1"})),
        ("create_cost_center", json!({"code":"","name":"n"})),
        ("create_cost_center", json!({"code":"x".repeat(33),"name":"n"})),
        (
            "create_cost_center",
            json!({"code":"1","name":"n","validFrom":"2026-13-01"}),
        ),
        (
            "create_cost_center",
            json!({"code":"1","name":"n","validFrom":"2026-1-1"}),
        ),
        (
            "create_cost_center",
            json!({"code":"1","name":"n","validFrom":"2026-05-02","validTo":"2026-05-01"}),
        ),
        (
            "update_cost_center",
            json!({"id":"c1","validFrom":"2026-05-02","validTo":"2026-05-01"}),
        ),
        ("delete_tag", json!({})),
    ];
    for (tool, args) in cases {
        let r = call(&s, tool, args.clone()).await;
        assert!(is_error(&r), "{tool} {args}");
    }
    // Rejected before the gate: nothing was asked, nothing written.
    assert!(g.checked.lock().unwrap().is_empty());
    assert!(b
        .calls()
        .iter()
        .all(|c| !c.starts_with("create_") && !c.starts_with("update_")));
    // Edges that pass.
    let ok = "x".repeat(120);
    assert!(!is_error(
        &call(
            &s,
            "create_project",
            json!({"name":ok,"color":"#AbCdEf","alias":"A.b_c-1"})
        )
        .await
    ));
    assert!(!is_error(
        &call(
            &s,
            "create_cost_center",
            json!({"code":"x".repeat(32),"name":"n","validFrom":"2026-05-01","validTo":"2026-05-01"})
        )
        .await
    ));
}

#[tokio::test]
async fn the_approval_text_is_cleaned() {
    let (s, b, g) = setup(allow_all());
    b.projects.lock().unwrap()[0].name = "Evil\u{202e}\u{200b} \"name".into();
    let r = call(&s, "update_project", json!({"id":"p1","name":"New"})).await;
    assert!(!is_error(&r));
    let summary = g.last().summary;
    assert!(!summary.contains('\u{202e}') && !summary.contains('\u{200b}'));
    let all: String = details(&g).into_iter().map(|d| d.1).collect();
    assert!(!all.contains('\u{202e}'));
}

// ------------------------------------------------------------------ per resource decisions

#[tokio::test]
async fn catalogue_cells_decide_per_resource() {
    // Projects may be changed freely, tags only asked, cost centers read-only.
    let (s, _, g) = setup(matrix(&[
        (Projects, Allow, Allow, Allow),
        (Tags, Allow, Ask, Ask),
        (CostCenters, Allow, Deny, Deny),
    ]));
    assert!(!is_error(&call(&s, "create_project", json!({"name":"a"})).await));
    assert!(g.asked.lock().unwrap().is_empty());
    assert!(!is_error(&call(&s, "create_tag", json!({"name":"a"})).await));
    assert_eq!(g.asked.lock().unwrap().as_slice(), ["create_tag"]);
    let r = call(&s, "create_cost_center", json!({"code":"1","name":"a"})).await;
    assert_eq!(text(&r), format!("[{{\"type\":\"text\",\"text\":\"{DENY}\"}}]"));
    let r = call(&s, "delete_cost_center", json!({"id":"c1"})).await;
    assert!(is_error(&r));
    // The audit row carries the tool's resource and action.
    let audit = g.audit.lock().unwrap().clone();
    assert!(audit.contains(&("create_tag", AuditOutcome::Approved, "tags", "write")));
    assert!(audit.contains(&(
        "create_cost_center",
        AuditOutcome::DeniedPolicy,
        "cost_centers",
        "write"
    )));
}

#[tokio::test]
async fn the_deny_text_is_the_same_for_every_catalogue_tool() {
    let none = || PolicyMatrix::from_cells([]);
    let tools = [
        ("list_cost_centers", json!({})),
        ("create_project", json!({"name":"a"})),
        ("update_project", json!({"id":"p1","name":"b"})),
        ("delete_project", json!({"id":"p1"})),
        ("create_activity", json!({"name":"a"})),
        ("update_activity", json!({"id":"a1","name":"b"})),
        ("delete_activity", json!({"id":"a1"})),
        ("create_tag", json!({"name":"a"})),
        ("update_tag", json!({"id":"t1","name":"b"})),
        ("delete_tag", json!({"id":"t1"})),
        ("create_cost_center", json!({"code":"1","name":"a"})),
        ("update_cost_center", json!({"id":"c1","name":"b"})),
        ("delete_cost_center", json!({"id":"c1"})),
    ];
    let mut texts = std::collections::BTreeSet::new();
    for (tool, args) in tools {
        let (s, b, _) = setup(none());
        let r = call(&s, tool, args).await;
        assert!(is_error(&r), "{tool}");
        texts.insert(text(&r));
        assert!(b
            .calls()
            .iter()
            .all(|c| !c.starts_with("create_") && !c.starts_with("update_") && !c.starts_with("delete_")));
    }
    assert_eq!(texts.len(), 1);
}

// ------------------------------------------------------------------ names

#[tokio::test]
async fn catalogue_results_carry_ids_but_no_names_of_other_resources() {
    // Nothing of another resource is embedded: a project result has only the cost center's id, a tag only the
    // project's id. A client that may read none of them still sees only ids.
    let (s, _, _) = setup(matrix(&[
        (CostCenters, Allow, Deny, Deny),
        (Tags, Allow, Allow, Allow),
    ]));
    let r = call(&s, "create_project", json!({"name":"P","costCenterId":"c1"})).await;
    let out = sc(&r);
    assert_eq!(out["costCenterId"], "c1");
    assert!(!out.to_string().contains("CC 100"));
    let r = call(&s, "create_tag", json!({"name":"T","projectId":"p1"})).await;
    let out = sc(&r);
    assert_eq!(out["projectId"], "p1");
    assert!(!out.to_string().contains("Zeima"));
    // A client that may not read cost centers cannot use one in a project, existing or not.
    let (s, b, _) = setup(matrix(&[(CostCenters, Deny, Deny, Deny)]));
    let r = call(&s, "update_project", json!({"id":"p1","costCenterId":"c1"})).await;
    assert!(is_error(&r));
    assert!(!b.calls().contains(&"update_project".to_string()));
}

// ------------------------------------------------------------------ the organization role

#[tokio::test]
async fn an_org_refusal_is_neutral_and_changes_nothing() {
    let (s, b, g) = setup(allow_all());
    *b.org.lock().unwrap() = Some(false);
    for (tool, args) in [
        ("create_project", json!({"name":"a"})),
        ("update_project", json!({"id":"p1","name":"b"})),
        ("delete_project", json!({"id":"p1"})),
        ("create_activity", json!({"name":"a"})),
        ("update_tag", json!({"id":"t1","name":"b"})),
        ("delete_cost_center", json!({"id":"c1"})),
    ] {
        let r = call(&s, tool, args).await;
        assert!(is_error(&r), "{tool}");
        assert_eq!(
            text(&r),
            "[{\"type\":\"text\",\"text\":\"Your role in this organization does not allow this change.\"}]"
        );
        // Gated as a read.
        assert_eq!(g.last().primary.action, Category::Read, "{tool}");
    }
    assert!(b
        .calls()
        .iter()
        .all(|c| !c.starts_with("create_") && !c.starts_with("update_") && !c.starts_with("delete_")));
    // A role that cannot be confirmed refuses the same way (the error text is the backend's).
    *b.org.lock().unwrap() = None;
    let r = call(&s, "create_tag", json!({"name":"a"})).await;
    assert!(is_error(&r));
    assert!(text(&r).contains("could not confirm"));
    assert_eq!(g.last().primary.action, Category::Read);
}

#[tokio::test]
async fn the_role_is_asked_with_the_right_need() {
    let (s, b, _) = setup(allow_all());
    call(&s, "create_project", json!({"name":"a"})).await;
    call(&s, "update_project", json!({"id":"p1","name":"b"})).await;
    call(&s, "delete_activity", json!({"id":"a1"})).await;
    let mut b2 = b.org_asked.lock().unwrap().clone();
    b2.dedup();
    assert_eq!(
        b2,
        vec![
            OrgNeed::Write {
                what: CatalogueRes::Project,
                id: None
            },
            OrgNeed::Write {
                what: CatalogueRes::Project,
                id: Some("p1".into())
            },
            OrgNeed::Delete(CatalogueRes::Activity),
        ]
    );
    // A project delete with project tags also asks for the tags' delete.
    b.tags.lock().unwrap().push(tag_view("t2", "only", Some("p1")));
    b.org_asked.lock().unwrap().clear();
    call(&s, "delete_project", json!({"id":"p1"})).await;
    let asked = b.org_asked.lock().unwrap().clone();
    assert!(asked.contains(&OrgNeed::Delete(CatalogueRes::Project)));
    assert!(asked.contains(&OrgNeed::Delete(CatalogueRes::Tag)));
}

#[tokio::test]
async fn reading_the_catalogue_of_an_org_needs_the_read_right_after_the_gate() {
    let (s, b, _) = setup(allow_all());
    *b.org.lock().unwrap() = Some(false);
    for tool in ["list_projects", "list_cost_centers"] {
        let r = call(&s, tool, json!({})).await;
        assert!(is_error(&r), "{tool}");
        assert!(text(&r).contains("Your role in this organization"));
    }
    // Other catalogue reads, and lookups by name inside entries, are unaffected.
    assert!(!is_error(&call(&s, "list_tags", json!({})).await));
    assert!(!is_error(&call(&s, "list_activities", json!({})).await));
    *b.org.lock().unwrap() = Some(true);
    assert!(!is_error(&call(&s, "list_projects", json!({})).await));
}

// ------------------------------------------------------------------ no oracle before the gate

fn e1_before_start() -> Value {
    // The stored entry starts 2026-12-03 09:00 Berlin; this end lies before it.
    json!({"end":"2026-12-03T08:00"})
}

#[tokio::test]
async fn update_entry_with_a_bad_end_is_the_same_for_an_existing_and_an_unknown_id() {
    // timeEntries read denied: an existing id and an unknown one get the same deny text, so the stored start
    // cannot be binary-searched through the "end must be after the start" error.
    let (s, _, g) = setup(matrix(&[(TimeEntries, Deny, Deny, Deny)]));
    let mut a = e1_before_start();
    a["id"] = json!("e1");
    let mut u = e1_before_start();
    u["id"] = json!("nope");
    let existing = call(&s, "update_entry", a).await;
    let unknown = call(&s, "update_entry", u).await;
    assert!(is_error(&existing) && is_error(&unknown));
    assert_eq!(text(&existing), text(&unknown));
    assert_eq!(
        text(&existing),
        format!("[{{\"type\":\"text\",\"text\":\"{DENY}\"}}]")
    );
    assert_eq!(g.last().primary.action, Category::Read);
    // A client that may read gets the specific error for the stored data.
    let (s, _, _) = setup(allow_all());
    let r = call(&s, "update_entry", json!({"id":"e1","end":"2026-12-03T08:00"})).await;
    assert!(is_error(&r));
    assert!(text(&r).contains("after"), "{}", text(&r));
    // An error the input alone decides does not depend on the id.
    let (s, _, _) = setup(matrix(&[(TimeEntries, Deny, Deny, Deny)]));
    let both = |id: &str| json!({"id":id,"start":"2026-12-03T10:00","end":"2026-12-03T09:00"});
    let a = call(&s, "update_entry", both("e1")).await;
    let b = call(&s, "update_entry", both("nope")).await;
    assert_eq!(text(&a), text(&b));
}

#[tokio::test]
async fn update_task_status_does_not_reveal_where_the_timer_runs() {
    // tasks write allowed, timer read denied: whether the timer runs on the task decides a Timer write need,
    // so the timer's read is named up front and the client is denied either way.
    let (s, b, _) = setup(matrix(&[(Timer, Deny, Deny, Deny)]));
    let mut on_task = entry("run", 1_000_000, 0, "");
    on_task.end_ms = None;
    on_task.task_id = Some("k1".into());
    *b.timer.lock().unwrap() = zeima_mcp::types::TimerView {
        status: zeima_mcp::types::TimerStatus::Running,
        entry: Some(on_task.clone()),
        paused_since_ms: None,
    };
    let on = call(&s, "update_task", json!({"id":"k1","status":"done"})).await;
    on_task.task_id = None;
    b.timer.lock().unwrap().entry = Some(on_task);
    let elsewhere = call(&s, "update_task", json!({"id":"k1","status":"done"})).await;
    assert!(is_error(&on) && is_error(&elsewhere));
    assert_eq!(text(&on), text(&elsewhere));
    assert_eq!(text(&on), format!("[{{\"type\":\"text\",\"text\":\"{DENY}\"}}]"));
}

#[tokio::test]
async fn a_tag_added_to_the_project_after_approval_conflicts_and_nothing_is_deleted() {
    let b = Arc::new(FakeBackend::new(vec![]));
    b.tags.lock().unwrap().push(tag_view("t2", "only", Some("p1")));
    let g = Arc::new(FakeGate::allow());
    let b2 = b.clone();
    *g.after_check.lock().unwrap() = Some(Box::new(move || {
        // Another tag appears on the project while the person decides.
        b2.tags.lock().unwrap().push(tag_view("t3", "late", Some("p1")));
    }));
    let s = ZeimaServer::new(
        b.clone(),
        g.clone(),
        ConnCtx {
            integration_id: "i".into(),
            integration_name: "Test".into(),
            client_kind: "custom".into(),
        },
    );
    let r = s
        .handle_call("delete_project", json!({"id":"p1"}).as_object().cloned())
        .await
        .unwrap();
    assert!(is_error(&r));
    assert!(!b.calls().contains(&"delete_project".to_string()));
    assert_eq!(b.projects.lock().unwrap().len(), 1);
    assert_eq!(b.tags.lock().unwrap().len(), 3);
    // The approval named the one tag that was there.
    let op = g.checked.lock().unwrap().last().cloned().unwrap();
    assert!(op.details.iter().any(|d| d.value == "1 project tags"));
}
