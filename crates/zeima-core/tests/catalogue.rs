#![cfg(feature = "db")]
//! `*_expecting` variants of the catalogue writes, the `get_*` lookups and `catalogue_usage`.

mod common;

use std::sync::Arc;

use zeima_core::clock::ManualClock;
use zeima_core::model::{
    ActivityInput, BudgetPeriod, CostCenterAssignmentInput, CostCenterInput, EntryInput, ProjectInput,
    ProjectStatus, TagInput,
};
use zeima_core::{CatalogueKind, Core, Error};

const T0: i64 = 1_791_187_200_000;
const HOUR: i64 = 3_600_000;

async fn setup() -> (Core, Arc<ManualClock>) {
    let clock = Arc::new(ManualClock::new(T0));
    let core = common::with_activity(Core::open_in_memory(clock.clone()).await.unwrap()).await;
    core.set_default_tz("UTC").unwrap();
    (core, clock)
}

fn project(name: &str) -> ProjectInput {
    ProjectInput {
        name: name.into(),
        alias: None,
        color: "#3b82f6".into(),
        parent_id: None,
        client: None,
        budget_minutes: Some(600),
        budget_period: BudgetPeriod::Total,
        budget_warn_pct: 80,
        billable_default: false,
        status: ProjectStatus::Active,
        cost_center_id: None,
        visibility: Default::default(),
        manager_id: Some("boss".into()),
        member_ids: vec!["a".into()],
    }
}

fn tag(name: &str, project_id: Option<&str>) -> TagInput {
    TagInput {
        name: name.into(),
        color: "#64748b".into(),
        project_id: project_id.map(Into::into),
        group_name: None,
    }
}

fn cc(code: &str) -> CostCenterInput {
    CostCenterInput {
        code: code.into(),
        name: format!("CC {code}"),
        parent_id: None,
        active: true,
        valid_from: None,
        valid_to: None,
    }
}

fn entry(project_id: Option<&str>, activity: Option<String>) -> EntryInput {
    EntryInput {
        task_id: None,
        activity_id: activity.or_else(common::activity),
        project_id: project_id.map(Into::into),
        start_at: T0,
        end_at: Some(T0 + HOUR),
        tz: None,
        note: String::new(),
        billable: None,
        tag_ids: vec![],
        cost_center_id: None,
        addon_fields: None,
    }
}

fn is_conflict<T: std::fmt::Debug>(r: Result<T, Error>) -> bool {
    matches!(r, Err(Error::Conflict(_)))
}

#[tokio::test]
async fn project_expecting_matches_or_conflicts() {
    let (core, clock) = setup().await;
    let p = core.create_project(project("A")).await.unwrap();
    clock.advance(1000);
    let mut input = project("B");
    input.alias = Some("b".into());
    // Mismatch: nothing written.
    assert!(is_conflict(
        core.update_project_expecting(&p.id, input.clone(), Some(p.updated_at + 1))
            .await
    ));
    assert_eq!(core.get_project(&p.id).await.unwrap().name, "A");
    // Match: written.
    let updated = core
        .update_project_expecting(&p.id, input, Some(p.updated_at))
        .await
        .unwrap();
    assert_eq!(updated.name, "B");
    assert!(updated.updated_at > p.updated_at);
    // The old stamp is stale now.
    assert!(is_conflict(
        core.delete_project_expecting(&p.id, Some(p.updated_at)).await
    ));
    core.delete_project_expecting(&p.id, Some(updated.updated_at))
        .await
        .unwrap();
    assert!(core.get_project(&p.id).await.is_err());
}

#[tokio::test]
async fn project_delete_conflict_keeps_its_tags() {
    let (core, clock) = setup().await;
    let p = core.create_project(project("A")).await.unwrap();
    core.create_tag(tag("scoped", Some(&p.id))).await.unwrap();
    clock.advance(1000);
    assert!(is_conflict(core.delete_project_expecting(&p.id, Some(1)).await));
    assert_eq!(core.list_tags().await.unwrap().len(), 1);
    core.delete_project_expecting(&p.id, Some(p.updated_at))
        .await
        .unwrap();
    assert!(core.list_tags().await.unwrap().is_empty());
}

#[tokio::test]
async fn activity_expecting_and_get() {
    let (core, clock) = setup().await;
    let a = core
        .create_activity(ActivityInput {
            name: "Review".into(),
            color: "#111111".into(),
            archived: false,
        })
        .await
        .unwrap();
    assert_eq!(core.get_activity(&a.id).await.unwrap().name, "Review");
    assert!(core.get_activity("nope").await.is_err());
    clock.advance(1000);
    let input = ActivityInput {
        name: "Review 2".into(),
        color: "#111111".into(),
        archived: true,
    };
    assert!(is_conflict(
        core.update_activity_expecting(&a.id, input.clone(), Some(5))
            .await
    ));
    assert_eq!(core.get_activity(&a.id).await.unwrap().name, "Review");
    let u = core
        .update_activity_expecting(&a.id, input, Some(a.updated_at))
        .await
        .unwrap();
    assert!(u.archived);
    assert!(is_conflict(
        core.delete_activity_expecting(&a.id, Some(a.updated_at)).await
    ));
    core.delete_activity_expecting(&a.id, Some(u.updated_at))
        .await
        .unwrap();
    assert!(core.get_activity(&a.id).await.is_err());
}

#[tokio::test]
async fn tag_expecting_and_get() {
    let (core, clock) = setup().await;
    let t = core.create_tag(tag("x", None)).await.unwrap();
    assert_eq!(core.get_tag(&t.id).await.unwrap().name, "x");
    clock.advance(1000);
    assert!(is_conflict(
        core.update_tag_expecting(&t.id, tag("y", None), Some(5)).await
    ));
    assert_eq!(core.get_tag(&t.id).await.unwrap().name, "x");
    let u = core
        .update_tag_expecting(&t.id, tag("y", None), Some(t.updated_at))
        .await
        .unwrap();
    assert_eq!(u.name, "y");
    assert!(is_conflict(
        core.delete_tag_expecting(&t.id, Some(t.updated_at)).await
    ));
    assert_eq!(core.list_tags().await.unwrap().len(), 1);
    core.delete_tag_expecting(&t.id, Some(u.updated_at))
        .await
        .unwrap();
    assert!(core.get_tag(&t.id).await.is_err());
}

#[tokio::test]
async fn cost_center_expecting_and_get() {
    let (core, clock) = setup().await;
    let c = core.save_cost_center(None, cc("100")).await.unwrap();
    assert_eq!(core.get_cost_center(&c.id).await.unwrap().code, "100");
    clock.advance(1000);
    let mut input = cc("101");
    input.active = false;
    assert!(is_conflict(
        core.save_cost_center_expecting(Some(&c.id), input.clone(), Some(5))
            .await
    ));
    assert_eq!(core.get_cost_center(&c.id).await.unwrap().code, "100");
    // A create ignores the expectation.
    core.save_cost_center_expecting(None, cc("200"), Some(5))
        .await
        .unwrap();
    let u = core
        .save_cost_center_expecting(Some(&c.id), input, Some(c.updated_at))
        .await
        .unwrap();
    assert!(!u.active);
    assert!(is_conflict(
        core.delete_cost_center_expecting(&c.id, Some(c.updated_at)).await
    ));
    core.delete_cost_center_expecting(&c.id, Some(u.updated_at))
        .await
        .unwrap();
    assert!(core.get_cost_center(&c.id).await.is_err());
}

#[tokio::test]
async fn catalogue_usage_counts_live_rows() {
    let (core, _) = setup().await;
    let parent = core.create_project(project("Parent")).await.unwrap();
    let mut child_in = project("Child");
    child_in.parent_id = Some(parent.id.clone());
    let child = core.create_project(child_in).await.unwrap();
    let t = core.create_tag(tag("scoped", Some(&parent.id))).await.unwrap();
    core.create_tag(tag("scoped2", Some(&parent.id))).await.unwrap();
    core.create_entry(entry(Some(&parent.id), None)).await.unwrap();

    let u = core
        .catalogue_usage(CatalogueKind::Project, &parent.id)
        .await
        .unwrap();
    assert_eq!((u.entries, u.children, u.project_tags, u.tasks), (1, 1, 2, 0));
    let u = core
        .catalogue_usage(CatalogueKind::Project, &child.id)
        .await
        .unwrap();
    assert_eq!((u.entries, u.children, u.project_tags), (0, 0, 0));

    let act = common::activity().unwrap();
    let u = core.catalogue_usage(CatalogueKind::Activity, &act).await.unwrap();
    assert_eq!(u.entries, 1);

    // A tag counts only live entries that carry it.
    let mut e = entry(Some(&parent.id), None);
    e.tag_ids = vec![t.id.clone()];
    let e = core.create_entry(e).await.unwrap();
    assert_eq!(
        core.catalogue_usage(CatalogueKind::Tag, &t.id)
            .await
            .unwrap()
            .entries,
        1
    );
    core.delete_entry(&e.id).await.unwrap();
    assert_eq!(
        core.catalogue_usage(CatalogueKind::Tag, &t.id)
            .await
            .unwrap()
            .entries,
        0
    );

    let parent_cc = core.save_cost_center(None, cc("1")).await.unwrap();
    let mut child_cc = cc("2");
    child_cc.parent_id = Some(parent_cc.id.clone());
    core.save_cost_center(None, child_cc).await.unwrap();
    let mut p = project("WithCc");
    p.cost_center_id = Some(parent_cc.id.clone());
    core.create_project(p).await.unwrap();
    core.save_cost_center_assignment(
        None,
        CostCenterAssignmentInput {
            cost_center_id: parent_cc.id.clone(),
            valid_from: "2026-01-01".parse().unwrap(),
            valid_to: None,
        },
    )
    .await
    .unwrap();
    let u = core
        .catalogue_usage(CatalogueKind::CostCenter, &parent_cc.id)
        .await
        .unwrap();
    assert_eq!((u.projects, u.assignments, u.children, u.entries), (1, 1, 1, 0));

    // Unknown ids are not found.
    assert!(core.catalogue_usage(CatalogueKind::Tag, "nope").await.is_err());
}

#[tokio::test]
async fn project_delete_checks_the_approved_tag_count_in_the_write() {
    let (core, _) = setup().await;
    let p = core.create_project(project("A")).await.unwrap();
    core.create_tag(tag("one", Some(&p.id))).await.unwrap();
    // A second tag appeared after the count of one was approved.
    core.create_tag(tag("two", Some(&p.id))).await.unwrap();
    assert!(is_conflict(
        core.delete_project_checked(&p.id, Some(p.updated_at), Some(1))
            .await
    ));
    assert_eq!(core.list_tags().await.unwrap().len(), 2);
    assert!(core.get_project(&p.id).await.is_ok());
    core.delete_project_checked(&p.id, Some(p.updated_at), Some(2))
        .await
        .unwrap();
    assert!(core.list_tags().await.unwrap().is_empty());
}
