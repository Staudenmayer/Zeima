//! The catalogue tools on the real core: results, what an AI client cannot change, changed kinds and the
//! organization role (docs/mcp-design.md §13.5).

use std::sync::Arc;

use zeima_core::model::{BudgetPeriod, ProjectInput, ProjectStatus, ProjectVisibility, TagInput};
use zeima_core::Core;
use zeima_mcp::types::*;
use zeima_mcp::{Backend, ToolErrorKind, ORG_REFUSED};

use super::backend::tests::{fixture, Fixture, ORG_WS};
use crate::events::DataKind;

const ORG: &str = "0192f000-0000-7000-8000-00000000b001";
const ME: &str = "0192f000-0000-7000-8000-00000000c001";

fn project_input(name: &str) -> ProjectInput {
    ProjectInput {
        name: name.into(),
        alias: None,
        color: "#3b82f6".into(),
        parent_id: None,
        client: None,
        budget_minutes: Some(900),
        budget_period: BudgetPeriod::Monthly,
        budget_warn_pct: 70,
        billable_default: false,
        status: ProjectStatus::Active,
        cost_center_id: None,
        visibility: ProjectVisibility::Members,
        manager_id: Some("boss".into()),
        member_ids: vec!["m1".into(), "m2".into()],
    }
}

fn new_project(name: &str) -> NewProject {
    NewProject {
        name: name.into(),
        alias: None,
        client: None,
        color: None,
        billable_default: false,
        status: ProjectStart::Active,
        parent_id: None,
        cost_center_id: None,
    }
}

fn kind<T: std::fmt::Debug>(r: Result<T, zeima_mcp::ToolError>) -> ToolErrorKind {
    r.unwrap_err().kind
}

fn last_changes(f: &Fixture) -> Vec<DataKind> {
    f.host.changes.lock().unwrap().last().cloned().unwrap_or_default()
}

/// An organization workspace the person acts in as `ME`.
async fn org_workspace(f: &Fixture) -> (WorkspaceRef, Arc<Core>) {
    let personal = f.host.state.core.clone();
    personal
        .adopt_org_workspace(ORG_WS, ORG, "Acme", ME, "Ada")
        .await
        .unwrap();
    personal
        .set_meta(crate::workspaces::ACCOUNT_USER_KEY, ME)
        .await
        .unwrap();
    let org = Arc::new(personal.scoped(ORG_WS, ME));
    let ws = f.backend.resolve_workspace(Some(ORG_WS)).await.unwrap();
    (ws, org)
}

// ---------------------------------------------------------------- personal workspace

#[tokio::test]
async fn the_four_catalogues_are_created_updated_and_deleted_with_the_commands_changed_kinds() {
    let f = fixture().await;
    let b = &f.backend;
    // Project.
    let p = b.create_project(&f.ws, new_project("Alpha")).await.unwrap();
    assert_eq!(last_changes(&f), [DataKind::Project]);
    let p = b
        .update_project(
            &f.ws,
            &p.id,
            ProjectChange {
                name: Some("Beta".into()),
                status: Some(ProjectState::Archived),
                ..Default::default()
            },
            p.updated_at,
        )
        .await
        .unwrap();
    assert_eq!((p.name.as_str(), p.archived), ("Beta", true));
    assert_eq!(last_changes(&f), [DataKind::Project]);
    let tag = b
        .create_tag(
            &f.ws,
            NewTag {
                name: "scoped".into(),
                color: None,
                group: Some("g".into()),
                project_id: Some(p.id.clone()),
            },
        )
        .await
        .unwrap();
    assert_eq!(tag.project_id.as_deref(), Some(p.id.as_str()));
    assert_eq!(last_changes(&f), [DataKind::Tag]);
    // Tag: the scope is kept on update, the group can be cleared.
    let tag = b
        .update_tag(
            &f.ws,
            &tag.id,
            TagChange {
                group: Some(None),
                ..Default::default()
            },
            tag.updated_at,
        )
        .await
        .unwrap();
    assert_eq!(
        (tag.group.clone(), tag.project_id.as_deref()),
        (None, Some(p.id.as_str()))
    );
    // Deleting the project deletes its tags and reports both kinds.
    b.delete_project(&f.ws, &p.id, p.updated_at, 1).await.unwrap();
    assert_eq!(last_changes(&f), [DataKind::Project, DataKind::Tag]);
    assert_eq!(kind(b.get_tag(&f.ws, &tag.id).await), ToolErrorKind::NotFound);
    // Activity.
    let a = b
        .create_activity(
            &f.ws,
            NewActivity {
                name: "Review".into(),
                color: Some("#112233".into()),
            },
        )
        .await
        .unwrap();
    assert_eq!(last_changes(&f), [DataKind::Activity]);
    let a = b
        .update_activity(
            &f.ws,
            &a.id,
            ActivityChange {
                archived: Some(true),
                ..Default::default()
            },
            a.updated_at,
        )
        .await
        .unwrap();
    assert!(a.archived);
    b.delete_activity(&f.ws, &a.id, a.updated_at).await.unwrap();
    // Tag delete also tells entries (they keep the id, reports stop showing it).
    let t = b
        .create_tag(
            &f.ws,
            NewTag {
                name: "plain".into(),
                color: None,
                group: None,
                project_id: None,
            },
        )
        .await
        .unwrap();
    b.delete_tag(&f.ws, &t.id, t.updated_at).await.unwrap();
    assert_eq!(last_changes(&f), [DataKind::Tag, DataKind::Entry]);
    // Cost center, with the dates.
    let c = b
        .create_cost_center(
            &f.ws,
            NewCostCenter {
                code: "100".into(),
                name: "Ops".into(),
                parent_id: None,
                active: true,
                valid_from: Some("2026-01-01".parse().unwrap()),
                valid_to: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(c.valid_from.as_deref(), Some("2026-01-01"));
    assert_eq!(last_changes(&f), [DataKind::CostCenter]);
    let c = b
        .update_cost_center(
            &f.ws,
            &c.id,
            CostCenterChange {
                active: Some(false),
                valid_from: Some(None),
                ..Default::default()
            },
            c.updated_at,
        )
        .await
        .unwrap();
    assert!(!c.active && c.valid_from.is_none());
    assert_eq!(b.list_cost_centers(&f.ws, false).await.unwrap().len(), 0);
    assert_eq!(b.list_cost_centers(&f.ws, true).await.unwrap().len(), 1);
    b.delete_cost_center(&f.ws, &c.id, c.updated_at).await.unwrap();
    assert_eq!(last_changes(&f), [DataKind::CostCenter]);
}

#[tokio::test]
async fn an_update_keeps_budget_visibility_manager_and_members() {
    let f = fixture().await;
    let core = f.host.state.core.clone();
    let p = core.create_project(project_input("Planned")).await.unwrap();
    let before = f
        .backend
        .update_project(
            &f.ws,
            &p.id,
            ProjectChange {
                name: Some("Renamed".into()),
                billable_default: Some(true),
                client: Some(Some("ACME".into())),
                ..Default::default()
            },
            p.updated_at,
        )
        .await
        .unwrap();
    assert_eq!(before.name, "Renamed");
    let after = core.get_project(&p.id).await.unwrap();
    assert_eq!(after.budget_minutes, Some(900));
    assert_eq!(after.budget_period, BudgetPeriod::Monthly);
    assert_eq!(after.budget_warn_pct, 70);
    assert_eq!(after.visibility, ProjectVisibility::Members);
    assert_eq!(after.manager_id.as_deref(), Some("boss"));
    assert_eq!(after.member_ids, vec!["m1".to_string(), "m2".to_string()]);
    assert!(after.billable_default);
    assert_eq!(after.client.as_deref(), Some("ACME"));
    // A project created through MCP has the app dialog's defaults for everything the client cannot choose.
    let n = f
        .backend
        .create_project(&f.ws, new_project("Fresh"))
        .await
        .unwrap();
    let n = core.get_project(&n.id).await.unwrap();
    assert_eq!(
        (
            n.budget_minutes,
            n.budget_period,
            n.budget_warn_pct,
            n.visibility,
            n.manager_id
        ),
        (None, BudgetPeriod::Total, 80, ProjectVisibility::Org, None)
    );
    assert!(n.member_ids.is_empty());
}

#[tokio::test]
async fn new_items_get_the_next_free_palette_colour_like_the_apps_dialogs() {
    let f = fixture().await;
    let b = &f.backend;
    // The fixture has the activity "Work" in the first palette colour (#3b82f6): the next one is #22c55e.
    let a = b
        .create_activity(
            &f.ws,
            NewActivity {
                name: "A".into(),
                color: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(a.color, "#22c55e");
    let p1 = b.create_project(&f.ws, new_project("P1")).await.unwrap();
    let p2 = b.create_project(&f.ws, new_project("P2")).await.unwrap();
    assert_eq!((p1.color.as_str(), p2.color.as_str()), ("#3b82f6", "#22c55e"));
    let tag = |name: &str| NewTag {
        name: name.into(),
        color: None,
        group: None,
        project_id: None,
    };
    let t1 = b.create_tag(&f.ws, tag("a")).await.unwrap();
    let t2 = b.create_tag(&f.ws, tag("b")).await.unwrap();
    assert_eq!((t1.color.as_str(), t2.color.as_str()), ("#3b82f6", "#22c55e"));
    // Past the palette it wraps by the item count, as `nextColor` does.
    let used: Vec<String> = [
        "#3b82f6", "#22c55e", "#f59e0b", "#ef4444", "#a855f7", "#06b6d4", "#ec4899", "#84cc16", "#f97316",
        "#64748b",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    assert_eq!(super::backend::next_color(&used), "#3b82f6");
    assert_eq!(super::backend::next_color(&used[..3]), "#ef4444");
    assert_eq!(super::backend::next_color(&[]), "#3b82f6");
}

#[tokio::test]
async fn a_changed_item_conflicts_and_nothing_is_written() {
    let f = fixture().await;
    let b = &f.backend;
    let p = b.create_project(&f.ws, new_project("P")).await.unwrap();
    let stale = p.updated_at + 1;
    let change = || ProjectChange {
        name: Some("X".into()),
        ..Default::default()
    };
    assert_eq!(
        kind(b.update_project(&f.ws, &p.id, change(), stale).await),
        ToolErrorKind::Conflict
    );
    assert_eq!(
        kind(b.delete_project(&f.ws, &p.id, stale, 0).await),
        ToolErrorKind::Conflict
    );
    assert_eq!(b.get_project(&f.ws, &p.id).await.unwrap().name, "P");
    let a = b.get_activity(&f.ws, &f.activity).await.unwrap();
    assert_eq!(
        kind(
            b.update_activity(
                &f.ws,
                &a.id,
                ActivityChange {
                    name: Some("N".into()),
                    ..Default::default()
                },
                a.updated_at + 1
            )
            .await
        ),
        ToolErrorKind::Conflict
    );
    assert_eq!(
        kind(b.delete_activity(&f.ws, &a.id, a.updated_at + 1).await),
        ToolErrorKind::Conflict
    );
    let t = b
        .create_tag(
            &f.ws,
            NewTag {
                name: "t".into(),
                color: None,
                group: None,
                project_id: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        kind(b.delete_tag(&f.ws, &t.id, t.updated_at + 1).await),
        ToolErrorKind::Conflict
    );
    let c = b
        .create_cost_center(
            &f.ws,
            NewCostCenter {
                code: "1".into(),
                name: "n".into(),
                parent_id: None,
                active: true,
                valid_from: None,
                valid_to: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        kind(b.delete_cost_center(&f.ws, &c.id, c.updated_at + 1).await),
        ToolErrorKind::Conflict
    );
    assert_eq!(
        kind(
            b.update_cost_center(
                &f.ws,
                &c.id,
                CostCenterChange {
                    name: Some("m".into()),
                    ..Default::default()
                },
                c.updated_at + 1
            )
            .await
        ),
        ToolErrorKind::Conflict
    );
    assert_eq!(b.get_cost_center(&f.ws, &c.id).await.unwrap().name, "n");
}

#[tokio::test]
async fn deleting_what_is_in_use_is_refused_and_usage_counts_it() {
    let f = fixture().await;
    let core = f.host.state.core.clone();
    let b = &f.backend;
    let p = b.create_project(&f.ws, new_project("Used")).await.unwrap();
    let child = {
        let mut c = new_project("Child");
        c.parent_id = Some(p.id.clone());
        b.create_project(&f.ws, c).await.unwrap()
    };
    let u = b
        .catalogue_usage(&f.ws, CatalogueRes::Project, &p.id)
        .await
        .unwrap();
    assert_eq!(u.children, 1);
    assert_eq!(
        kind(b.delete_project(&f.ws, &p.id, p.updated_at, 0).await),
        ToolErrorKind::Conflict
    );
    // An activity with entries cannot be deleted either.
    let now = chrono::Utc::now().timestamp_millis();
    core.create_entry(zeima_core::model::EntryInput {
        task_id: None,
        activity_id: Some(f.activity.clone()),
        project_id: Some(child.id.clone()),
        start_at: now - 7_200_000,
        end_at: Some(now - 3_600_000),
        tz: None,
        note: String::new(),
        billable: None,
        tag_ids: vec![],
        cost_center_id: None,
        addon_fields: None,
    })
    .await
    .unwrap();
    let a = b.get_activity(&f.ws, &f.activity).await.unwrap();
    assert_eq!(
        b.catalogue_usage(&f.ws, CatalogueRes::Activity, &a.id)
            .await
            .unwrap()
            .entries,
        1
    );
    assert_eq!(
        kind(b.delete_activity(&f.ws, &a.id, a.updated_at).await),
        ToolErrorKind::Conflict
    );
    let child = b.get_project(&f.ws, &child.id).await.unwrap();
    assert_eq!(
        kind(b.delete_project(&f.ws, &child.id, child.updated_at, 0).await),
        ToolErrorKind::Conflict
    );
    // A cost center in use by a project.
    let c = b
        .create_cost_center(
            &f.ws,
            NewCostCenter {
                code: "9".into(),
                name: "n".into(),
                parent_id: None,
                active: true,
                valid_from: None,
                valid_to: None,
            },
        )
        .await
        .unwrap();
    let mut with_cc = new_project("WithCc");
    with_cc.cost_center_id = Some(c.id.clone());
    b.create_project(&f.ws, with_cc).await.unwrap();
    assert_eq!(
        b.catalogue_usage(&f.ws, CatalogueRes::CostCenter, &c.id)
            .await
            .unwrap()
            .projects,
        1
    );
    assert_eq!(
        kind(b.delete_cost_center(&f.ws, &c.id, c.updated_at).await),
        ToolErrorKind::Conflict
    );
}

#[tokio::test]
async fn errors_after_the_gate_carry_no_names() {
    let f = fixture().await;
    let b = &f.backend;
    b.create_activity(
        &f.ws,
        NewActivity {
            name: "Secret client activity".into(),
            color: None,
        },
    )
    .await
    .unwrap();
    // A duplicate says what is wrong, never what the other one is called.
    let err = b
        .create_activity(
            &f.ws,
            NewActivity {
                name: "Secret client activity".into(),
                color: None,
            },
        )
        .await
        .unwrap_err();
    assert!(!err.message.contains("Secret"), "{}", err.message);
    let mut bad = new_project("X");
    bad.cost_center_id = Some("ghost".into());
    let err = b.create_project(&f.ws, bad).await.unwrap_err();
    assert!(!err.message.contains("ghost"), "{}", err.message);
    let err = b.get_tag(&f.ws, "ghost").await.unwrap_err();
    assert!(!err.message.contains("ghost"));
}

// ---------------------------------------------------------------- organization workspaces

#[tokio::test]
async fn a_personal_workspace_needs_no_role_check() {
    let f = fixture().await;
    f.host.grant(&[]);
    for need in [
        OrgNeed::Write {
            what: CatalogueRes::Project,
            id: None,
        },
        OrgNeed::Delete(CatalogueRes::Tag),
        OrgNeed::Read(CatalogueRes::CostCenter),
    ] {
        assert!(f.backend.org_allows(&f.ws, need).await.unwrap());
    }
    assert!(f.host.rights_asked.lock().unwrap().is_empty());
    assert!(!f.ws.shared);
}

#[tokio::test]
async fn the_org_core_acts_as_the_account_the_server_knows() {
    let f = fixture().await;
    let (ws, org) = org_workspace(&f).await;
    assert!(ws.shared);
    // The id the workspace acts as is the id stored as the account (the token's `sub`), which is the id `/v1/me`
    // answers with: the rights are asked for exactly that account.
    assert_eq!(org.ctx().user_id, ME);
    assert!(org.ctx().shared);
    f.host.grant(&[("project.write", "org")]);
    assert!(f
        .backend
        .org_allows(
            &ws,
            OrgNeed::Write {
                what: CatalogueRes::Project,
                id: None
            }
        )
        .await
        .unwrap());
    assert_eq!(
        f.host.rights_asked.lock().unwrap().as_slice(),
        [(ME.to_string(), ORG.to_string(), "project.write".to_string())]
    );
}

#[tokio::test]
async fn only_the_org_scope_may_change_the_shared_catalogue() {
    let f = fixture().await;
    let (ws, org) = org_workspace(&f).await;
    let b = &f.backend;
    // No right at all.
    f.host.grant(&[]);
    let err = b.create_project(&ws, new_project("Nope")).await.unwrap_err();
    assert_eq!(
        (err.kind, err.message.as_str()),
        (ToolErrorKind::Invalid, ORG_REFUSED)
    );
    assert!(
        org.list_projects(true).await.unwrap().is_empty(),
        "nothing written"
    );
    // `own` and `group` fail like the server's `can()` without an owner.
    for scope in ["own", "group"] {
        f.host.grant(&[
            ("project.write", scope),
            ("policy.write", scope),
            ("tag.write", scope),
        ]);
        assert!(
            b.create_project(&ws, new_project("Nope")).await.is_err(),
            "{scope}"
        );
    }
    assert!(org.list_projects(true).await.unwrap().is_empty());
    // `org` works, and every kind uses its own right (activities: policy).
    f.host.grant(&[("project.write", "org")]);
    let p = b.create_project(&ws, new_project("Yes")).await.unwrap();
    assert_eq!(last_changes(&f), [DataKind::Project]);
    assert!(b
        .create_activity(
            &ws,
            NewActivity {
                name: "A".into(),
                color: None
            }
        )
        .await
        .is_err());
    f.host.grant(&[("policy.write", "org")]);
    assert!(b
        .create_activity(
            &ws,
            NewActivity {
                name: "A".into(),
                color: None
            }
        )
        .await
        .is_ok());
    // The right to write is not the right to delete.
    f.host.grant(&[("project.write", "org")]);
    assert!(b.delete_project(&ws, &p.id, p.updated_at, 0).await.is_err());
    assert_eq!(org.list_projects(true).await.unwrap().len(), 1);
    f.host.grant(&[("project.delete", "org")]);
    b.delete_project(&ws, &p.id, p.updated_at, 0).await.unwrap();
    // Cost centers and tags have theirs.
    f.host.grant(&[("cost_center.write", "org")]);
    let c = b
        .create_cost_center(
            &ws,
            NewCostCenter {
                code: "1".into(),
                name: "n".into(),
                parent_id: None,
                active: true,
                valid_from: None,
                valid_to: None,
            },
        )
        .await
        .unwrap();
    assert!(b.delete_cost_center(&ws, &c.id, c.updated_at).await.is_err());
    f.host.grant(&[("cost_center.delete", "org")]);
    assert!(b.delete_cost_center(&ws, &c.id, c.updated_at).await.is_ok());
}

#[tokio::test]
async fn a_projects_manager_may_edit_it_but_not_delete_it() {
    let f = fixture().await;
    let (ws, org) = org_workspace(&f).await;
    let mut input = project_input("Managed");
    input.manager_id = Some(ME.into());
    let mine = org.create_project(input.clone()).await.unwrap();
    input.name = "Other".into();
    input.manager_id = Some("someone-else".into());
    let theirs = org.create_project(input).await.unwrap();
    f.host.grant(&[]);
    let b = &f.backend;
    let change = || ProjectChange {
        name: Some("Edited".into()),
        ..Default::default()
    };
    let edited = b
        .update_project(&ws, &mine.id, change(), mine.updated_at)
        .await
        .unwrap();
    assert_eq!(edited.name, "Edited");
    // The manager field is not touched by the edit.
    assert_eq!(
        org.get_project(&mine.id).await.unwrap().manager_id.as_deref(),
        Some(ME)
    );
    // Not a project somebody else runs, not a create, not a delete.
    assert!(b
        .update_project(&ws, &theirs.id, change(), theirs.updated_at)
        .await
        .is_err());
    assert!(b.create_project(&ws, new_project("New")).await.is_err());
    assert!(b
        .delete_project(&ws, &mine.id, edited.updated_at, 0)
        .await
        .is_err());
    assert_eq!(org.get_project(&mine.id).await.unwrap().name, "Edited");
}

#[tokio::test]
async fn deleting_a_project_with_tags_also_needs_the_tag_delete_right() {
    let f = fixture().await;
    let (ws, org) = org_workspace(&f).await;
    let p = org.create_project(project_input("WithTags")).await.unwrap();
    org.create_tag(TagInput {
        name: "only here".into(),
        color: "#64748b".into(),
        project_id: Some(p.id.clone()),
        group_name: None,
    })
    .await
    .unwrap();
    f.host.grant(&[("project.delete", "org")]);
    let err = f
        .backend
        .delete_project(&ws, &p.id, p.updated_at, 1)
        .await
        .unwrap_err();
    assert_eq!(err.message, ORG_REFUSED);
    assert_eq!(org.list_tags().await.unwrap().len(), 1, "nothing was deleted");
    assert!(org.get_project(&p.id).await.is_ok());
    f.host.grant(&[("project.delete", "org"), ("tag.delete", "org")]);
    f.backend
        .delete_project(&ws, &p.id, p.updated_at, 1)
        .await
        .unwrap();
    assert!(org.list_tags().await.unwrap().is_empty());
    // Without tags the tag right is not asked.
    let q = org.create_project(project_input("Plain")).await.unwrap();
    f.host.grant(&[("project.delete", "org")]);
    f.host.rights_asked.lock().unwrap().clear();
    f.backend
        .delete_project(&ws, &q.id, q.updated_at, 0)
        .await
        .unwrap();
    assert!(f
        .host
        .rights_asked
        .lock()
        .unwrap()
        .iter()
        .all(|(_, _, a)| a != "tag.delete"));
}

#[tokio::test]
async fn rights_that_cannot_be_confirmed_refuse_and_revoked_rights_refuse_at_the_write() {
    let f = fixture().await;
    let (ws, org) = org_workspace(&f).await;
    let b = &f.backend;
    // The server cannot be reached and nothing is cached: fail closed, with the fixed text.
    *f.host.rights.lock().unwrap() = None;
    let err = b.create_project(&ws, new_project("Offline")).await.unwrap_err();
    assert!(err.message.contains("could not confirm"), "{}", err.message);
    assert!(org.list_projects(true).await.unwrap().is_empty());
    // Allowed when prepared, revoked while the person decided: the write checks again.
    f.host.grant(&[("project.write", "org")]);
    let p = b.create_project(&ws, new_project("Before")).await.unwrap();
    assert!(b
        .org_allows(
            &ws,
            OrgNeed::Write {
                what: CatalogueRes::Project,
                id: Some(p.id.clone())
            }
        )
        .await
        .unwrap());
    f.host.grant(&[]);
    let err = b
        .update_project(
            &ws,
            &p.id,
            ProjectChange {
                name: Some("After".into()),
                ..Default::default()
            },
            p.updated_at,
        )
        .await
        .unwrap_err();
    assert_eq!(err.message, ORG_REFUSED);
    assert_eq!(org.get_project(&p.id).await.unwrap().name, "Before");
}

#[tokio::test]
async fn reading_projects_and_cost_centers_needs_the_read_right_in_any_scope() {
    let f = fixture().await;
    let (ws, _) = org_workspace(&f).await;
    f.host.grant(&[("project.read", "own")]);
    let b = &f.backend;
    assert!(b
        .org_allows(&ws, OrgNeed::Read(CatalogueRes::Project))
        .await
        .unwrap());
    assert!(!b
        .org_allows(&ws, OrgNeed::Read(CatalogueRes::CostCenter))
        .await
        .unwrap());
    // Activities and tags are everyone's.
    assert!(b.org_allows(&ws, OrgNeed::Read(CatalogueRes::Tag)).await.unwrap());
    assert!(b
        .org_allows(&ws, OrgNeed::Read(CatalogueRes::Activity))
        .await
        .unwrap());
}

#[tokio::test]
async fn an_org_item_keeps_its_workspace_apart_from_the_personal_one() {
    let f = fixture().await;
    let (ws, org) = org_workspace(&f).await;
    f.host.grant(&[("policy.write", "org")]);
    let a = f
        .backend
        .create_activity(
            &ws,
            NewActivity {
                name: "Org only".into(),
                color: None,
            },
        )
        .await
        .unwrap();
    assert!(org.get_activity(&a.id).await.is_ok());
    assert_eq!(
        kind(f.backend.get_activity(&f.ws, &a.id).await),
        ToolErrorKind::NotFound
    );
}

// ---------------------------------------------------------------- through the server

use async_trait::async_trait;
use serde_json::{json, Value};
use zeima_mcp::{AuditOutcome, ConnCtx, Gate, GateOutcome, PendingOp, ResourceSet, ZeimaServer};

/// Allows everything, and runs `before` between the approval and the execution (a person decides slowly).
struct OpenGate {
    /// A project that is edited elsewhere between the approval and the execution.
    edit: std::sync::Mutex<Option<(Arc<Core>, String)>>,
    checked: std::sync::Mutex<Vec<PendingOp>>,
}

#[async_trait]
impl Gate for OpenGate {
    async fn check(&self, op: &PendingOp) -> GateOutcome {
        self.checked.lock().unwrap().push(op.clone());
        let edit = self.edit.lock().unwrap().clone();
        if let Some((core, id)) = edit {
            // The clock has moved on (updated_at is in milliseconds).
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            let mut input = project_input("Changed elsewhere");
            input.manager_id = None;
            input.visibility = ProjectVisibility::Org;
            input.member_ids = vec![];
            core.update_project(&id, input).await.unwrap();
        }
        GateOutcome::Proceed {
            asked: true,
            visible: ResourceSet::ALL,
        }
    }
    async fn record(&self, _: &PendingOp, _: AuditOutcome, _: &[String]) {}
}

fn server(
    f: Fixture,
) -> (
    ZeimaServer<super::backend::CoreBackend<super::backend::tests::SharedHost>, OpenGate>,
    Fixture,
    Arc<OpenGate>,
) {
    let gate = Arc::new(OpenGate {
        edit: Default::default(),
        checked: Default::default(),
    });
    let backend = super::backend::CoreBackend::new(super::backend::tests::SharedHost(f.host.clone()));
    let s = ZeimaServer::new(
        Arc::new(backend),
        gate.clone(),
        ConnCtx {
            integration_id: "i".into(),
            integration_name: "Test".into(),
            client_kind: "custom".into(),
        },
    );
    (s, f, gate)
}

async fn run(
    s: &ZeimaServer<super::backend::CoreBackend<super::backend::tests::SharedHost>, OpenGate>,
    tool: &str,
    args: Value,
) -> (bool, Value) {
    let r = s.handle_call(tool, args.as_object().cloned()).await.unwrap();
    let err = r.is_error == Some(true);
    let v = r
        .structured_content
        .clone()
        .unwrap_or_else(|| serde_json::to_value(&r.content).unwrap());
    (err, v)
}

#[tokio::test]
async fn every_catalogue_tool_works_end_to_end_on_a_real_core() {
    let (s, f, gate) = server(fixture().await);
    let id = |v: &Value| v["id"].as_str().unwrap().to_string();

    let (err, p) = run(
        &s,
        "create_project",
        json!({"name":"Site","alias":"S-1","client":"ACME"}),
    )
    .await;
    assert!(!err, "{p}");
    assert_eq!(p["color"], "#3b82f6");
    let (err, c) = run(&s, "create_cost_center", json!({"code":"100","name":"Ops"})).await;
    assert!(!err, "{c}");
    let (err, p2) = run(
        &s,
        "update_project",
        json!({"id":id(&p),"costCenterId":id(&c),"status":"paused"}),
    )
    .await;
    assert!(!err, "{p2}");
    assert_eq!(p2["status"], "paused");
    assert_eq!(p2["costCenterId"], c["id"]);
    let (err, t) = run(&s, "create_tag", json!({"name":"only","projectId":id(&p)})).await;
    assert!(!err, "{t}");
    let (err, a) = run(&s, "create_activity", json!({"name":"Review"})).await;
    assert!(!err, "{a}");
    let (err, a2) = run(&s, "update_activity", json!({"id":id(&a),"archived":true})).await;
    assert!(!err && a2["archived"] == true);
    let (err, listed) = run(&s, "list_cost_centers", json!({})).await;
    assert!(!err);
    assert_eq!(listed["costCenters"].as_array().unwrap().len(), 1);
    // In use: the cost center cannot go while the project uses it (a fixed text, no counts).
    let (err, msg) = run(&s, "delete_cost_center", json!({"id":id(&c)})).await;
    assert!(err);
    assert!(msg.to_string().contains("Deactivate it instead"), "{msg}");
    // Deleting the project takes its tag along; the approval says so.
    let (err, d) = run(&s, "delete_project", json!({"id":id(&p)})).await;
    assert!(!err, "{d}");
    let op = gate.checked.lock().unwrap().last().cloned().unwrap();
    assert!(op
        .details
        .iter()
        .any(|d| d.label == "Also deletes" && d.value == "1 project tags"));
    assert!(f.host.state.core.list_tags().await.unwrap().is_empty());
    for (tool, item) in [
        ("delete_cost_center", &c),
        ("delete_activity", &a),
        ("delete_tag", &t),
    ] {
        let (err, v) = run(&s, tool, json!({"id":id(item)})).await;
        // The tag went with its project: unknown now, the others delete.
        assert_eq!(err, tool == "delete_tag", "{tool} {v}");
    }
    let kinds: Vec<Vec<DataKind>> = f.host.changes.lock().unwrap().clone();
    assert!(kinds.contains(&vec![DataKind::Project, DataKind::Tag]));
    assert!(kinds.contains(&vec![DataKind::CostCenter]));
}

#[tokio::test]
async fn an_item_changed_while_the_person_decided_conflicts_end_to_end() {
    let (s, f, gate) = server(fixture().await);
    let p = f.backend.create_project(&f.ws, new_project("P")).await.unwrap();
    // Someone edits the project (from the UI) after the prompt is shown.
    *gate.edit.lock().unwrap() = Some((f.host.state.core.clone(), p.id.clone()));
    let (err, msg) = run(&s, "update_project", json!({"id":p.id,"name":"Mine"})).await;
    assert!(err, "{msg}");
    assert!(msg.to_string().contains("changed in the meantime"), "{msg}");
    assert_eq!(
        f.host.state.core.get_project(&p.id).await.unwrap().name,
        "Changed elsewhere"
    );
}

#[tokio::test]
async fn an_org_role_that_does_not_allow_the_change_is_a_neutral_refusal_end_to_end() {
    let (s, f, gate) = server(fixture().await);
    let (ws, org) = org_workspace(&f).await;
    f.host.grant(&[("project.read", "org")]);
    let (err, msg) = run(&s, "create_project", json!({"name":"Nope","workspace":ws.id})).await;
    assert!(err);
    assert!(msg.to_string().contains(ORG_REFUSED), "{msg}");
    // Gated as a read probe: a client that may not change anything learns nothing from the answer.
    let op = gate.checked.lock().unwrap().last().cloned().unwrap();
    assert_eq!(op.primary.action, zeima_mcp::Category::Read);
    assert!(org.list_projects(true).await.unwrap().is_empty());
    // With the right the approval says the change is shared.
    f.host.grant(&[("project.write", "org")]);
    let (err, v) = run(&s, "create_project", json!({"name":"Yes","workspace":ws.id})).await;
    assert!(!err, "{v}");
    let op = gate.checked.lock().unwrap().last().cloned().unwrap();
    assert!(op
        .details
        .iter()
        .any(|d| d.label == "Shared" && d.value.contains("for everyone in Acme")));
    // Reading projects of the org needs project.read.
    f.host.grant(&[]);
    let (err, _) = run(&s, "list_projects", json!({"workspace":ws.id})).await;
    assert!(err);
    f.host.grant(&[("project.read", "own")]);
    let (err, _) = run(&s, "list_projects", json!({"workspace":ws.id})).await;
    assert!(!err);
}

#[tokio::test]
async fn a_project_tag_added_after_approval_is_not_deleted_with_the_project() {
    let f = fixture().await;
    let b = &f.backend;
    let p = b.create_project(&f.ws, new_project("P")).await.unwrap();
    let tag = |name: &str| NewTag {
        name: name.into(),
        color: None,
        group: None,
        project_id: Some(p.id.clone()),
    };
    b.create_tag(&f.ws, tag("one")).await.unwrap();
    // One tag was approved; a second one arrives before the write.
    b.create_tag(&f.ws, tag("two")).await.unwrap();
    assert_eq!(
        kind(b.delete_project(&f.ws, &p.id, p.updated_at, 1).await),
        ToolErrorKind::Conflict
    );
    assert_eq!(f.host.state.core.list_tags().await.unwrap().len(), 2);
    assert!(b.get_project(&f.ws, &p.id).await.is_ok());
    b.delete_project(&f.ws, &p.id, p.updated_at, 2).await.unwrap();
}
