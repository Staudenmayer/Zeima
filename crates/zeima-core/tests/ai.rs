#![cfg(feature = "db")]

mod common;

use std::sync::Arc;

use zeima_core::clock::ManualClock;
use zeima_core::model::{EntryInput, StartTimer, TimerState};
use zeima_core::{AiAuditInput, Core, Error};

const MIN: i64 = 60_000;
const T0: i64 = 1_700_000_000_000;

async fn setup() -> (Core, Arc<ManualClock>) {
    let clock = Arc::new(ManualClock::new(T0));
    (
        common::with_activity(Core::open_in_memory(clock.clone()).await.unwrap()).await,
        clock,
    )
}

fn hash(n: u8) -> [u8; 32] {
    [n; 32]
}

fn audit(tool: &str, category: &str, outcome: &str) -> AiAuditInput {
    AiAuditInput {
        integration_id: "i1".into(),
        tool: tool.into(),
        category: category.into(),
        outcome: outcome.into(),
        summary: "s".into(),
        ws_id: None,
        ws_name: None,
        affected_ids: vec![],
    }
}

fn manual(start: i64, end: i64) -> EntryInput {
    EntryInput {
        activity_id: common::activity(),
        project_id: None,
        start_at: start,
        end_at: Some(end),
        tz: Some("Europe/Vienna".into()),
        note: String::new(),
        billable: None,
        tag_ids: vec![],
        cost_center_id: None,
        task_id: None,
        addon_fields: None,
    }
}

fn start() -> StartTimer {
    StartTimer {
        activity_id: common::activity(),
        project_id: None,
        tag_ids: vec![],
        note: String::new(),
        billable: None,
        task_id: None,
        addon_fields: None,
    }
}

#[tokio::test]
async fn integrations_are_created_found_by_hash_renamed_and_revoked() {
    let (core, clock) = setup().await;
    let a = core
        .ai_integration_create("claude_code", "Claude Code", &hash(1))
        .await
        .unwrap();
    assert_eq!(
        (
            a.policy_read.as_str(),
            a.policy_write.as_str(),
            a.policy_delete.as_str()
        ),
        ("allow", "ask", "ask")
    );
    assert!(core
        .ai_integration_create("claude_code", "dup", &hash(1))
        .await
        .is_err());
    assert_eq!(
        core.ai_integration_by_token_hash(&hash(1))
            .await
            .unwrap()
            .unwrap()
            .id,
        a.id
    );
    assert!(core
        .ai_integration_by_token_hash(&hash(2))
        .await
        .unwrap()
        .is_none());

    core.ai_integration_rename(&a.id, " Work laptop ").await.unwrap();
    assert!(core.ai_integration_rename(&a.id, "  ").await.is_err());
    core.ai_integration_set_policy(&a.id, "allow", "deny", "ask")
        .await
        .unwrap();
    assert!(core
        .ai_integration_set_policy(&a.id, "allow", "maybe", "ask")
        .await
        .is_err());
    core.ai_integration_always_allow_write(&a.id).await.unwrap();
    assert!(core.ai_integration(&a.id).await.unwrap().always_allow_write);
    core.ai_integration_set_policy(&a.id, "allow", "ask", "ask")
        .await
        .unwrap();
    assert!(!core.ai_integration(&a.id).await.unwrap().always_allow_write);

    clock.advance(5);
    core.ai_integration_touch(&a.id).await.unwrap();
    assert_eq!(core.ai_active_integrations().await.unwrap(), 1);
    core.ai_integration_revoke(&a.id).await.unwrap();
    assert_eq!(core.ai_active_integrations().await.unwrap(), 0);
    let got = core
        .ai_integration_by_token_hash(&hash(1))
        .await
        .unwrap()
        .unwrap();
    assert!(got.revoked_at.is_some());
    assert_eq!(got.name, "Work laptop");
}

#[tokio::test]
async fn reads_are_coalesced_per_tool_and_minute_but_other_outcomes_are_not() {
    let (core, clock) = setup().await;
    for _ in 0..3 {
        core.ai_audit_add(audit("list_entries", "read", "allowed"))
            .await
            .unwrap();
    }
    core.ai_audit_add(audit("get_context", "read", "allowed"))
        .await
        .unwrap();
    core.ai_audit_add(audit("delete_entries", "delete", "approved"))
        .await
        .unwrap();
    core.ai_audit_add(audit("delete_entries", "delete", "approved"))
        .await
        .unwrap();
    let rows = core.ai_audit_list(None, None, 50).await.unwrap();
    assert_eq!(rows.len(), 4);
    assert_eq!(rows.iter().find(|r| r.tool == "list_entries").unwrap().count, 3);
    // The next minute starts a new row.
    clock.advance(2 * MIN);
    core.ai_audit_add(audit("list_entries", "read", "allowed"))
        .await
        .unwrap();
    let rows = core.ai_audit_list(Some("i1"), None, 50).await.unwrap();
    assert_eq!(rows.iter().filter(|r| r.tool == "list_entries").count(), 2);
    assert_eq!(rows[0].count, 1);
    // Paging by `before`.
    let page = core.ai_audit_list(None, Some(rows[0].ts), 50).await.unwrap();
    assert_eq!(page.len(), rows.len() - 1);
}

#[tokio::test]
async fn reads_of_different_workspaces_and_repeated_automatic_denials_are_coalesced_correctly() {
    let (core, _) = setup().await;
    let in_ws = |ws: &str, mut a: AiAuditInput| {
        a.ws_id = Some(ws.into());
        a
    };
    // The same read tool in two workspaces: two rows (the workspace is part of what was done).
    for ws in ["w1", "w2", "w1"] {
        core.ai_audit_add(in_ws(ws, audit("list_entries", "read", "allowed")))
            .await
            .unwrap();
    }
    // A looping client that is denied by policy: one row, counted. A different request stays its own row.
    for _ in 0..50 {
        core.ai_audit_add(audit("delete_entries", "delete", "denied_policy"))
            .await
            .unwrap();
    }
    let mut other = audit("delete_entries", "delete", "denied_policy");
    other.summary = "another".into();
    core.ai_audit_add(other).await.unwrap();
    // Decisions of the person are never folded.
    for _ in 0..2 {
        core.ai_audit_add(audit("delete_entries", "delete", "denied_user"))
            .await
            .unwrap();
    }
    let rows = core.ai_audit_list(None, None, 100).await.unwrap();
    let reads: Vec<_> = rows.iter().filter(|r| r.tool == "list_entries").collect();
    assert_eq!(reads.len(), 2);
    assert_eq!(
        reads
            .iter()
            .find(|r| r.ws_id.as_deref() == Some("w1"))
            .unwrap()
            .count,
        2
    );
    let denied: Vec<_> = rows.iter().filter(|r| r.outcome == "denied_policy").collect();
    assert_eq!(denied.len(), 2);
    assert_eq!(denied.iter().map(|r| r.count).sum::<u32>(), 51);
    assert_eq!(rows.iter().filter(|r| r.outcome == "denied_user").count(), 2);
}

#[tokio::test]
async fn the_audit_log_is_pruned_while_the_app_runs() {
    let (core, clock) = setup().await;
    // Rows older than the retention go with the next insert, no restart needed.
    core.ai_audit_add(audit("old", "write", "approved"))
        .await
        .unwrap();
    clock.advance(181 * 24 * 60 * MIN);
    core.ai_audit_add(audit("new", "write", "approved"))
        .await
        .unwrap();
    let rows = core.ai_audit_list(None, None, 50).await.unwrap();
    assert_eq!(rows.iter().map(|r| r.tool.as_str()).collect::<Vec<_>>(), ["new"]);
    // And the row cap: far over it, the next insert cuts the log back to 10 000.
    sqlx::query(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 10300)
         INSERT INTO ai_audit (id, ts, integration_id, tool, category, outcome, summary)
         SELECT 'bulk' || i, ? + i, 'i1', 't', 'write', 'approved', 's' FROM n",
    )
    .bind(core.now_ms())
    .execute(core.pool())
    .await
    .unwrap();
    core.ai_audit_add(audit("last", "write", "approved"))
        .await
        .unwrap();
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM ai_audit")
        .fetch_one(core.pool())
        .await
        .unwrap();
    assert_eq!(count, 10_000);
}

#[tokio::test]
async fn old_audit_rows_are_pruned() {
    let (core, clock) = setup().await;
    core.ai_audit_add(audit("a", "write", "approved")).await.unwrap();
    clock.advance(181 * 24 * 60 * MIN);
    core.ai_audit_add(audit("b", "write", "approved")).await.unwrap();
    core.ai_audit_prune().await.unwrap();
    let rows = core.ai_audit_list(None, None, 50).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].tool, "b");
}

#[tokio::test]
async fn ai_tables_never_enter_the_sync_outbox() {
    let (core, _) = setup().await;
    // Everything the app logged so far (identity, activity) is synced; settle it.
    let before = core.pending_changes().await.unwrap();
    let a = core.ai_integration_create("custom", "x", &hash(9)).await.unwrap();
    core.ai_integration_set_policy(&a.id, "allow", "allow", "deny")
        .await
        .unwrap();
    core.ai_integration_touch(&a.id).await.unwrap();
    core.ai_audit_add(audit("create_entry", "write", "approved"))
        .await
        .unwrap();
    core.ai_integration_revoke(&a.id).await.unwrap();
    assert_eq!(core.pending_changes().await.unwrap(), before);
    let logged: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM change_log WHERE table_name IN ('ai_integration', 'ai_audit')",
    )
    .fetch_one(core.pool())
    .await
    .unwrap();
    assert_eq!(logged, 0);
    assert!(!zeima_core::SYNCED_TABLES.iter().any(|t| t.starts_with("ai_")));
    // Not even a table with a workspace_id column (the cleanup of a removed organization treats those as its own).
    let with_ws: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master m WHERE m.name IN ('ai_integration', 'ai_audit')
         AND EXISTS (SELECT 1 FROM pragma_table_info(m.name) WHERE name IN ('workspace_id', 'hlc'))",
    )
    .fetch_one(core.pool())
    .await
    .unwrap();
    assert_eq!(with_ws, 0);
}

#[tokio::test]
async fn timer_actions_check_the_expected_state_in_their_transaction() {
    let (core, clock) = setup().await;
    // Idle: expecting a running entry conflicts, expecting none works.
    assert!(matches!(
        core.start_timer_expecting(start(), Some(Some("nope"))).await,
        Err(Error::Conflict(_))
    ));
    assert!(matches!(core.timer_state().await.unwrap(), TimerState::Idle));
    let TimerState::Running { entry } = core.start_timer_expecting(start(), Some(None)).await.unwrap() else {
        panic!("not running");
    };
    clock.advance(1);
    // Now "must be idle" is wrong, and so is a different id; nothing changes.
    for wrong in [None, Some("other")] {
        assert!(matches!(
            core.start_timer_expecting(start(), Some(wrong)).await,
            Err(Error::Conflict(_))
        ));
        assert!(matches!(
            core.stop_timer_expecting(Some(wrong), true).await,
            Err(Error::Conflict(_))
        ));
        assert!(matches!(
            core.pause_timer_expecting(Some(wrong)).await,
            Err(Error::Conflict(_))
        ));
        assert!(matches!(
            core.resume_timer_expecting(Some(wrong)).await,
            Err(Error::Conflict(_))
        ));
    }
    assert!(
        matches!(core.timer_state().await.unwrap(), TimerState::Running { entry: e } if e.id == entry.id)
    );
    let TimerState::Paused { .. } = core.pause_timer_expecting(Some(Some(&entry.id))).await.unwrap() else {
        panic!("not paused");
    };
    // Paused: the subject is the entry that will be resumed.
    assert!(matches!(
        core.resume_timer_expecting(Some(None)).await,
        Err(Error::Conflict(_))
    ));
    let TimerState::Running { .. } = core.resume_timer_expecting(Some(Some(&entry.id))).await.unwrap() else {
        panic!("not resumed");
    };
    let TimerState::Running { entry: current } = core.timer_state().await.unwrap() else {
        panic!()
    };
    let (state, stopped) = core
        .stop_timer_expecting(Some(Some(&current.id)), true)
        .await
        .unwrap();
    assert!(matches!(state, TimerState::Idle));
    assert_eq!(stopped.as_deref(), Some(current.id.as_str()));
    let (_, none) = core.stop_timer_expecting(Some(None), true).await.unwrap();
    assert!(none.is_none());
}

#[tokio::test]
async fn update_checked_refuses_locked_and_changed_entries() {
    let (core, clock) = setup().await;
    let e = core.create_entry(manual(T0, T0 + 30 * MIN)).await.unwrap();
    clock.advance(10);
    let mut input = manual(T0, T0 + 40 * MIN);
    input.note = "x".into();
    assert!(matches!(
        core.update_entry_checked(&e.id, input.clone(), e.updated_at - 1)
            .await,
        Err(Error::Conflict(_))
    ));
    sqlx::query("UPDATE time_entry SET locked = 1 WHERE id = ?")
        .bind(&e.id)
        .execute(core.pool())
        .await
        .unwrap();
    let locked = core
        .update_entry_checked(&e.id, input.clone(), e.updated_at)
        .await;
    assert!(matches!(locked, Err(Error::Validation { ref field, .. }) if field == "locked"));
    sqlx::query("UPDATE time_entry SET locked = 0 WHERE id = ?")
        .bind(&e.id)
        .execute(core.pool())
        .await
        .unwrap();
    let updated = core
        .update_entry_checked(&e.id, input, e.updated_at)
        .await
        .unwrap();
    assert_eq!(updated.note, "x");
}

#[tokio::test]
async fn delete_checked_is_all_or_nothing_and_skips_locked() {
    let (core, clock) = setup().await;
    let a = core.create_entry(manual(T0, T0 + MIN)).await.unwrap();
    let b = core
        .create_entry(manual(T0 + 2 * MIN, T0 + 3 * MIN))
        .await
        .unwrap();
    let c = core
        .create_entry(manual(T0 + 4 * MIN, T0 + 5 * MIN))
        .await
        .unwrap();
    clock.advance(10);
    // One stale pair: nothing is deleted.
    assert!(matches!(
        core.delete_entries_checked(&[(a.id.clone(), a.updated_at), (b.id.clone(), b.updated_at - 1)])
            .await,
        Err(Error::Conflict(_))
    ));
    assert!(core.get_entry(&a.id).await.is_ok());
    // A missing entry is a conflict as well.
    assert!(matches!(
        core.delete_entries_checked(&[(a.id.clone(), a.updated_at), ("missing".into(), 0)])
            .await,
        Err(Error::Conflict(_))
    ));
    assert!(core.get_entry(&a.id).await.is_ok());
    // Locked is skipped, never deleted (even with a stale updated_at); the rest goes.
    sqlx::query("UPDATE time_entry SET locked = 1 WHERE id = ?")
        .bind(&c.id)
        .execute(core.pool())
        .await
        .unwrap();
    let r = core
        .delete_entries_checked(&[
            (a.id.clone(), a.updated_at),
            (b.id.clone(), b.updated_at),
            (c.id.clone(), 0),
        ])
        .await
        .unwrap();
    assert_eq!((r.changed, r.skipped_locked), (2, 1));
    assert!(core.get_entry(&a.id).await.is_err());
    assert!(core.get_entry(&c.id).await.is_ok());
}
