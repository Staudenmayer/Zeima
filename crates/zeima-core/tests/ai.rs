#![cfg(feature = "db")]

mod common;

use std::sync::Arc;

use zeima_core::clock::ManualClock;
use zeima_core::model::{EntryInput, StartTimer, TimerState};
use zeima_core::{AiAuditInput, AiPolicyCell, Core, Error};

const MIN: i64 = 60_000;
const T0: i64 = 1_700_000_000_000;

async fn setup() -> (Core, Arc<ManualClock>) {
    let clock = Arc::new(ManualClock::new(T0));
    let core = common::with_activity(Core::open_in_memory(clock.clone()).await.unwrap()).await;
    // The integration "i1" that the `audit()` rows belong to .
    sqlx::query(
        "INSERT INTO ai_integration (id, name, client, token_hash, created_at) VALUES ('i1', 'I1', 'codex', ?, 0)",
    )
    .bind(vec![250u8; 32])
    .execute(core.pool())
    .await
    .unwrap();
    (core, clock)
}

fn hash(n: u8) -> [u8; 32] {
    [n; 32]
}

const RESOURCES: [&str; 9] = [
    "context",
    "time_entries",
    "timer",
    "tasks",
    "reports",
    "projects",
    "activities",
    "tags",
    "cost_centers",
];

fn cell(resource: &str, read: &str, write: &str, delete: &str) -> AiPolicyCell {
    AiPolicyCell {
        resource: resource.into(),
        read: read.into(),
        write: write.into(),
        delete: delete.into(),
        always_allow_write: false,
    }
}

/// The nine cells of "Full access with approval", the way the app sends them.
fn full_cells() -> Vec<AiPolicyCell> {
    RESOURCES
        .iter()
        .map(|r| match *r {
            "context" | "reports" => cell(r, "allow", "deny", "deny"),
            "timer" => cell(r, "allow", "ask", "deny"),
            _ => cell(r, "allow", "ask", "ask"),
        })
        .collect()
}

async fn create(core: &Core, client: &str, name: &str, hash: &[u8; 32]) -> zeima_core::AiIntegration {
    core.ai_integration_create(client, name, hash, &full_cells(), ["allow", "ask", "ask"])
        .await
        .unwrap()
}

fn cell_of<'a>(i: &'a zeima_core::AiIntegration, resource: &str) -> &'a AiPolicyCell {
    i.policy.iter().find(|c| c.resource == resource).unwrap()
}

fn audit(tool: &str, category: &str, outcome: &str) -> AiAuditInput {
    AiAuditInput {
        integration_id: "i1".into(),
        integration_name: "I1".into(),
        client_kind: "codex".into(),
        tool: tool.into(),
        category: category.into(),
        resource: None,
        action: None,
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
    // (The audit tests' own integration is not part of this one.)
    let (core, clock) = setup().await;
    core.ai_integration_delete("i1").await.unwrap();
    let a = create(&core, "claude_code", "Claude Code", &hash(1)).await;
    assert_eq!(a.policy.len(), 9);
    assert_eq!(a.policy_version, 2);
    let t = cell_of(&a, "time_entries");
    assert_eq!(
        (t.read.as_str(), t.write.as_str(), t.delete.as_str()),
        ("allow", "ask", "ask")
    );
    assert!(core
        .ai_integration_create(
            "claude_code",
            "dup",
            &hash(1),
            &full_cells(),
            ["allow", "ask", "ask"]
        )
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
async fn deleting_an_integration_removes_it_but_keeps_its_audit_rows_with_name_and_kind() {
    let (core, _) = setup().await;
    let a = create(&core, "claude_code", "A", &hash(1)).await;
    let b = create(&core, "codex", "B", &hash(2)).await;
    for (i, name, kind, tool) in [
        (&a.id, "A", "claude_code", "list_entries"),
        (&a.id, "A", "claude_code", "create_entry"),
        (&b.id, "B", "codex", "list_entries"),
    ] {
        let mut row = audit(
            tool,
            if tool == "list_entries" { "read" } else { "write" },
            "allowed",
        );
        row.integration_id = i.clone();
        row.integration_name = name.into();
        row.client_kind = kind.into();
        core.ai_audit_add(row).await.unwrap();
    }
    core.ai_integration_delete(&a.id).await.unwrap();
    assert!(core.ai_integration(&a.id).await.is_err());
    assert!(core
        .ai_integration_by_token_hash(&hash(1))
        .await
        .unwrap()
        .is_none());
    let kept = core.ai_audit_list(Some(&a.id), None, 50).await.unwrap();
    assert_eq!(kept.len(), 2);
    assert!(kept
        .iter()
        .all(|r| r.integration_name == "A" && r.client_kind == "claude_code" && !r.integration_exists));
    // The other integration and its log are untouched; the global list has all three rows.
    assert_eq!(core.ai_integration(&b.id).await.unwrap().name, "B");
    let all = core.ai_audit_list(None, None, 50).await.unwrap();
    assert_eq!(all.len(), 3);
    assert!(all
        .iter()
        .filter(|r| r.integration_id == b.id)
        .all(|r| r.integration_exists));
    // The filter lists the deleted client too, and the count follows the filter.
    let clients = core.ai_audit_clients().await.unwrap();
    assert_eq!(clients.len(), 2);
    assert!(clients
        .iter()
        .any(|c| c.integration_id == a.id && !c.integration_exists && c.integration_name == "A"));
    let filter = zeima_core::AiAuditFilter {
        integration_id: Some(&a.id),
        outcome: None,
    };
    assert_eq!(core.ai_audit_count(&filter).await.unwrap(), 2);
    let filter = zeima_core::AiAuditFilter {
        integration_id: None,
        outcome: Some("denied_policy"),
    };
    assert_eq!(core.ai_audit_count(&filter).await.unwrap(), 0);
    // A rename does not rewrite history; revoked (legacy) integrations can be deleted too; unknown ids are not found.
    core.ai_integration_rename(&b.id, "B renamed").await.unwrap();
    let theirs = core.ai_audit_list(Some(&b.id), None, 5).await.unwrap();
    assert_eq!(theirs[0].integration_name, "B");
    core.ai_integration_revoke(&b.id).await.unwrap();
    core.ai_integration_delete(&b.id).await.unwrap();
    for id in [a.id.as_str(), b.id.as_str(), "nope"] {
        assert!(matches!(
            core.ai_integration_delete(id).await,
            Err(zeima_core::Error::NotFound { .. })
        ));
    }
    assert_eq!(core.ai_audit_list(None, None, 50).await.unwrap().len(), 3);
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
async fn audit_count_counts_merged_rows_once_and_follows_the_filter() {
    let (core, _) = setup().await;
    let a = create(&core, "claude_code", "A", &hash(1)).await;
    let b = create(&core, "codex", "B", &hash(2)).await;
    let add = |id: &str, tool: &str, cat: &str, outcome: &str| {
        let mut row = audit(tool, cat, outcome);
        row.integration_id = id.to_string();
        row
    };
    for _ in 0..3 {
        core.ai_audit_add(add(&a.id, "list_entries", "read", "allowed"))
            .await
            .unwrap();
    }
    core.ai_audit_add(add(&a.id, "delete_entries", "delete", "approved"))
        .await
        .unwrap();
    core.ai_audit_add(add(&b.id, "list_entries", "read", "allowed"))
        .await
        .unwrap();
    let f = |i, o| zeima_core::AiAuditFilter {
        integration_id: i,
        outcome: o,
    };
    assert_eq!(core.ai_audit_count(&f(None, None)).await.unwrap(), 3);
    assert_eq!(core.ai_audit_count(&f(Some(&a.id), None)).await.unwrap(), 2);
    assert_eq!(core.ai_audit_count(&f(None, Some("approved"))).await.unwrap(), 1);
    assert_eq!(
        core.ai_audit_count(&f(Some(&b.id), Some("approved")))
            .await
            .unwrap(),
        0
    );
    let approved = core
        .ai_audit_filtered(&f(None, Some("approved")), None, 50)
        .await
        .unwrap();
    assert_eq!(approved.len(), 1);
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
    // A looping client that is denied by policy: one row, counted, whatever the summary says.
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
    assert_eq!(denied.len(), 1);
    assert_eq!(denied[0].count, 51);
    assert_eq!(denied[0].summary, "s", "the first summary stays");
    assert_eq!(rows.iter().filter(|r| r.outcome == "denied_user").count(), 2);
}

#[tokio::test]
async fn the_audit_log_is_never_pruned() {
    let (core, clock) = setup().await;
    core.ai_audit_add(audit("old", "write", "approved"))
        .await
        .unwrap();
    // Years later, and far over the former 10 000 row cap: nothing goes.
    clock.advance(5 * 365 * 24 * 60 * MIN);
    sqlx::query(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 10300)
         INSERT INTO ai_audit (id, ts, integration_id, tool, category, outcome, summary)
         SELECT 'bulk' || i, ? + i, 'i1', 't', 'write', 'approved', 's' FROM n",
    )
    .bind(core.now_ms())
    .execute(core.pool())
    .await
    .unwrap();
    core.ai_audit_add(audit("new", "write", "approved"))
        .await
        .unwrap();
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM ai_audit")
        .fetch_one(core.pool())
        .await
        .unwrap();
    assert_eq!(count, 10_302);
    let old: i64 = sqlx::query_scalar("SELECT count(*) FROM ai_audit WHERE tool = 'old'")
        .fetch_one(core.pool())
        .await
        .unwrap();
    assert_eq!(old, 1);
}

#[tokio::test]
async fn ai_tables_never_enter_the_sync_outbox() {
    let (core, _) = setup().await;
    // Everything the app logged so far (identity, activity) is synced; settle it.
    let before = core.pending_changes().await.unwrap();
    let a = create(&core, "custom", "x", &hash(9)).await;
    core.ai_policy_set(&a.id, &full_cells(), ["allow", "allow", "deny"])
        .await
        .unwrap();
    core.ai_policy_always_allow_write(&a.id, &["tasks"])
        .await
        .unwrap();
    core.ai_integration_touch(&a.id).await.unwrap();
    core.ai_audit_add(audit("create_entry", "write", "approved"))
        .await
        .unwrap();
    core.ai_integration_revoke(&a.id).await.unwrap();
    assert_eq!(core.pending_changes().await.unwrap(), before);
    let logged: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM change_log WHERE table_name IN ('ai_integration', 'ai_audit', 'ai_policy')",
    )
    .fetch_one(core.pool())
    .await
    .unwrap();
    assert_eq!(logged, 0);
    assert!(!zeima_core::SYNCED_TABLES.iter().any(|t| t.starts_with("ai_")));
    // Not even a table with a workspace_id column (the cleanup of a removed organization treats those as its own).
    let with_ws: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master m WHERE m.name IN ('ai_integration', 'ai_audit', 'ai_policy')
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

#[tokio::test]
async fn paging_the_audit_log_loses_no_rows_that_share_a_timestamp() {
    // The clock does not move: every row has the same `ts` (calls of one millisecond), as with concurrent calls.
    let (core, _) = setup().await;
    for n in 0..25 {
        let mut row = audit("update_entry", "write", "approved");
        row.summary = format!("row {n}");
        core.ai_audit_add(row).await.unwrap();
    }
    // The old ts-only cursor skips all of them: this was the bug.
    let first = core.ai_audit_list(Some("i1"), None, 10).await.unwrap();
    assert!(core
        .ai_audit_list(Some("i1"), Some(first[9].ts), 10)
        .await
        .unwrap()
        .is_empty());
    let mut seen = Vec::new();
    let mut before: Option<(i64, String)> = None;
    loop {
        let page = core
            .ai_audit_page(Some("i1"), before.as_ref().map(|(t, i)| (*t, i.as_str())), 10)
            .await
            .unwrap();
        let Some(last) = page.last() else { break };
        before = Some((last.ts, last.id.clone()));
        let full = page.len() == 10;
        seen.extend(page.into_iter().map(|r| r.summary));
        if !full {
            break;
        }
    }
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), 25, "every row appears exactly once across the pages");
}

#[tokio::test]
async fn a_call_in_flight_while_its_integration_is_deleted_is_still_recorded() {
    let (core, _) = setup().await;
    core.ai_audit_add(audit("list_entries", "read", "allowed"))
        .await
        .unwrap();
    core.ai_integration_delete("i1").await.unwrap();
    // The late rows of the deleted integration: a write (insert path) and a read (merge path). The call did
    // happen, so it is recorded with the name and kind captured when it started.
    core.ai_audit_add(audit("update_entry", "write", "approved"))
        .await
        .unwrap();
    core.ai_audit_add(audit("list_entries", "read", "allowed"))
        .await
        .unwrap();
    let rows = core.ai_audit_list(Some("i1"), None, 10).await.unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows.iter().map(|r| r.count).sum::<u32>(), 3);
    assert!(rows
        .iter()
        .all(|r| r.integration_name == "I1" && r.client_kind == "codex" && !r.integration_exists));
}

#[tokio::test]
async fn migration_0040_adds_name_and_kind_to_the_audit_log_and_backfills_them() {
    use sqlx::sqlite::SqliteConnectOptions;
    let opts = SqliteConnectOptions::new().in_memory(true).foreign_keys(true);
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(opts)
        .await
        .unwrap();
    let run = |sql: String| {
        let pool = pool.clone();
        async move {
            sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
                .execute(&pool)
                .await
                .unwrap();
        }
    };
    for m in zeima_core::db::MIGRATOR.iter().filter(|m| m.version <= 39) {
        run(m.sql.as_str().to_string()).await;
    }
    sqlx::query("INSERT INTO ai_integration (id, name, client, token_hash, created_at) VALUES ('live', 'Work', 'codex', x'00', 0)")
        .execute(&pool)
        .await
        .unwrap();
    for (id, integ) in [("a1", "live"), ("a2", "gone")] {
        sqlx::query(
            "INSERT INTO ai_audit (id, ts, integration_id, tool, category, outcome, summary)
             VALUES (?, 1, ?, 'list_entries', 'read', 'allowed', 's')",
        )
        .bind(id)
        .bind(integ)
        .execute(&pool)
        .await
        .unwrap();
    }
    let sql = zeima_core::db::MIGRATOR
        .iter()
        .find(|m| m.version == 40)
        .unwrap()
        .sql
        .as_str()
        .to_string();
    run(sql).await;
    let rows: Vec<(String, String, String)> =
        sqlx::query_as("SELECT id, integration_name, client_kind FROM ai_audit ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        rows,
        vec![
            ("a1".into(), "Work".into(), "codex".into()),
            ("a2".into(), String::new(), String::new())
        ]
    );
}

// ---------------------------------------------------------------- per-resource policy (migration 0039)

async fn rows_of(core: &Core, id: &str) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM ai_policy WHERE integration_id = ?")
        .bind(id)
        .fetch_one(core.pool())
        .await
        .unwrap()
}

#[tokio::test]
async fn create_writes_the_nine_cells_and_the_legacy_columns() {
    let (core, _) = setup().await;
    let a = create(&core, "codex", "A", &hash(1)).await;
    assert_eq!(a.policy.len(), 9);
    assert_eq!(rows_of(&core, &a.id).await, 9);
    let legacy: (String, String, String, i64) = sqlx::query_as(
        "SELECT policy_read, policy_write, policy_delete, always_allow_write FROM ai_integration WHERE id = ?",
    )
    .bind(&a.id)
    .fetch_one(core.pool())
    .await
    .unwrap();
    assert_eq!(legacy, ("allow".into(), "ask".into(), "ask".into(), 0));
    // Invalid input stores nothing, not even the integration.
    let mut bad = full_cells();
    bad[2].write = "maybe".into();
    assert!(core
        .ai_integration_create("codex", "B", &hash(2), &bad, ["allow", "ask", "ask"])
        .await
        .is_err());
    assert!(core
        .ai_integration_create("codex", "B", &hash(2), &full_cells(), ["allow", "nope", "ask"])
        .await
        .is_err());
    assert!(core
        .ai_integration_by_token_hash(&hash(2))
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn policy_set_validates_keeps_always_allow_only_where_write_is_unchanged_and_writes_legacy() {
    let (core, _) = setup().await;
    let a = create(&core, "codex", "A", &hash(1)).await;
    core.ai_policy_always_allow_write(&a.id, &["time_entries", "tasks", "projects"])
        .await
        .unwrap();
    // The flag is stored where write is `ask` (also on a catalogue cell: the app never asks for that).
    let got = core.ai_integration(&a.id).await.unwrap();
    assert!(cell_of(&got, "time_entries").always_allow_write && cell_of(&got, "tasks").always_allow_write);

    // Validation: decision, resource name, duplicates, legacy values. Nothing changes on failure.
    let mut bad = full_cells();
    bad[1].read = "maybe".into();
    assert!(core
        .ai_policy_set(&a.id, &bad, ["allow", "ask", "ask"])
        .await
        .is_err());
    bad = full_cells();
    bad[1].resource = "Bad Name".into();
    assert!(core
        .ai_policy_set(&a.id, &bad, ["allow", "ask", "ask"])
        .await
        .is_err());
    bad = full_cells();
    bad[1].resource = "tasks".into();
    assert!(core
        .ai_policy_set(&a.id, &bad, ["allow", "ask", "ask"])
        .await
        .is_err());
    assert!(core
        .ai_policy_set(&a.id, &full_cells(), ["allow", "ask", "x"])
        .await
        .is_err());
    assert!(matches!(
        core.ai_policy_set("nope", &full_cells(), ["allow", "ask", "ask"])
            .await,
        Err(Error::NotFound { .. })
    ));
    assert_eq!(core.ai_integration(&a.id).await.unwrap(), got);

    // time_entries: write unchanged (ask) and flag echoed -> kept; tasks: write changed -> cleared; timer: the flag
    // in the input never switches it on (only a prompt does); projects: not echoed -> cleared.
    let mut next = full_cells();
    next[3].write = "allow".into(); // tasks
    for c in &mut next {
        c.always_allow_write = c.resource != "projects";
    }
    core.ai_policy_set(&a.id, &next, ["allow", "ask", "deny"])
        .await
        .unwrap();
    let got = core.ai_integration(&a.id).await.unwrap();
    assert!(cell_of(&got, "time_entries").always_allow_write);
    assert!(!cell_of(&got, "tasks").always_allow_write);
    assert!(!cell_of(&got, "timer").always_allow_write);
    assert!(!cell_of(&got, "projects").always_allow_write);
    assert_eq!(cell_of(&got, "tasks").write, "allow");
    let legacy: (String, String, String, i64) = sqlx::query_as(
        "SELECT policy_read, policy_write, policy_delete, always_allow_write FROM ai_integration WHERE id = ?",
    )
    .bind(&a.id)
    .fetch_one(core.pool())
    .await
    .unwrap();
    assert_eq!(legacy, ("allow".into(), "ask".into(), "deny".into(), 0));
}

#[tokio::test]
async fn always_allow_applies_to_ask_cells_of_live_integrations_and_can_be_reset() {
    let (core, _) = setup().await;
    let a = create(&core, "codex", "A", &hash(1)).await;
    let mut cells = full_cells();
    cells[1].write = "deny".into(); // time_entries
    core.ai_policy_set(&a.id, &cells, ["allow", "deny", "ask"])
        .await
        .unwrap();
    core.ai_policy_always_allow_write(&a.id, &["time_entries", "timer", "unknown_thing"])
        .await
        .unwrap();
    let got = core.ai_integration(&a.id).await.unwrap();
    assert!(
        !cell_of(&got, "time_entries").always_allow_write,
        "a deny cell is never marked"
    );
    assert!(cell_of(&got, "timer").always_allow_write);
    assert_eq!(got.policy.len(), 9, "no row appears for an unknown resource");

    core.ai_policy_reset_always_allow(&a.id, "timer").await.unwrap();
    assert!(!cell_of(&core.ai_integration(&a.id).await.unwrap(), "timer").always_allow_write);

    // A revoked integration cannot be given the flag.
    core.ai_integration_revoke(&a.id).await.unwrap();
    core.ai_policy_always_allow_write(&a.id, &["timer"])
        .await
        .unwrap();
    assert!(!cell_of(&core.ai_integration(&a.id).await.unwrap(), "timer").always_allow_write);
}

#[tokio::test]
async fn deleting_an_integration_removes_its_cells() {
    let (core, _) = setup().await;
    let a = create(&core, "codex", "A", &hash(1)).await;
    let b = create(&core, "codex", "B", &hash(2)).await;
    core.ai_integration_delete(&a.id).await.unwrap();
    assert_eq!(rows_of(&core, &a.id).await, 0);
    assert_eq!(rows_of(&core, &b.id).await, 9);
    // The list groups the cells per integration.
    let all = core.ai_integrations().await.unwrap();
    assert!(all
        .iter()
        .all(|i| i.policy.len() == if i.id == b.id { 9 } else { 0 }));
}

#[tokio::test]
async fn audit_rows_keep_resource_and_action_and_merge_per_resource() {
    let (core, _) = setup().await;
    let mut row = audit("list_entries", "read", "allowed");
    row.resource = Some("time_entries".into());
    row.action = Some("read".into());
    core.ai_audit_add(row.clone()).await.unwrap();
    core.ai_audit_add(row.clone()).await.unwrap();
    // Same tool and category but another resource (a neutral probe of another resource): its own row.
    row.resource = Some("projects".into());
    core.ai_audit_add(row).await.unwrap();
    let rows = core.ai_audit_list(Some("i1"), None, 50).await.unwrap();
    assert_eq!(rows.len(), 2);
    let by = |r: &str| rows.iter().find(|x| x.resource.as_deref() == Some(r)).unwrap();
    assert_eq!(by("time_entries").count, 2);
    assert_eq!(by("time_entries").action.as_deref(), Some("read"));
    assert_eq!(by("projects").count, 1);
}

#[tokio::test]
async fn migration_0039_maps_every_old_policy_and_backfills_the_audit_log() {
    use sqlx::sqlite::SqliteConnectOptions;
    let opts = SqliteConnectOptions::new().in_memory(true).foreign_keys(true);
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(opts)
        .await
        .unwrap();
    let run = |sql: String| {
        let pool = pool.clone();
        async move {
            sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
                .execute(&pool)
                .await
                .unwrap();
        }
    };
    for m in zeima_core::db::MIGRATOR.iter().filter(|m| m.version <= 38) {
        run(m.sql.as_str().to_string()).await;
    }
    // Every combination of the three old decisions and the always-allow flag.
    let decisions = ["allow", "ask", "deny"];
    let mut n = 0u32;
    let mut combos = Vec::new();
    for r in decisions {
        for w in decisions {
            for d in decisions {
                for always in [0, 1] {
                    n += 1;
                    let id = format!("i{n}");
                    sqlx::query(
                        "INSERT INTO ai_integration (id, name, client, token_hash, policy_read, policy_write,
                             policy_delete, always_allow_write, created_at) VALUES (?, 'n', 'codex', ?, ?, ?, ?, ?, 0)",
                    )
                    .bind(&id)
                    .bind(n.to_le_bytes().repeat(8))
                    .bind(r)
                    .bind(w)
                    .bind(d)
                    .bind(always)
                    .execute(&pool)
                    .await
                    .unwrap();
                    combos.push((id, r, w, d, always));
                }
            }
        }
    }
    let tools = [
        ("get_context", "read", "context"),
        ("summarize_time", "read", "reports"),
        ("get_timer", "read", "timer"),
        ("start_timer", "write", "timer"),
        ("stop_timer", "write", "timer"),
        ("pause_timer", "write", "timer"),
        ("resume_timer", "write", "timer"),
        ("list_tasks", "read", "tasks"),
        ("get_task", "read", "tasks"),
        ("create_task", "write", "tasks"),
        ("update_task", "write", "tasks"),
        ("delete_task", "delete", "tasks"),
        ("list_projects", "read", "projects"),
        ("list_activities", "read", "activities"),
        ("list_tags", "read", "tags"),
        ("list_entries", "read", "time_entries"),
        ("get_entry", "read", "time_entries"),
        ("create_entry", "write", "time_entries"),
        ("update_entry", "write", "time_entries"),
        ("delete_entries", "delete", "time_entries"),
    ];
    for (i, (tool, category, _)) in tools.iter().enumerate() {
        sqlx::query(
            "INSERT INTO ai_audit (id, ts, integration_id, tool, category, outcome, summary)
             VALUES (?, ?, 'i1', ?, ?, 'allowed', 's')",
        )
        .bind(format!("a{i}"))
        .bind(i as i64)
        .bind(tool)
        .bind(category)
        .execute(&pool)
        .await
        .unwrap();
    }
    // `WITH ... INSERT` is part of the migration: this run proves the bundled SQLite accepts it.
    let sql = zeima_core::db::MIGRATOR
        .iter()
        .find(|m| m.version == 39)
        .unwrap()
        .sql
        .as_str()
        .to_string();
    assert!(sql.contains("WITH r(resource, kind)"));
    run(sql).await;

    fn cap(d: &str) -> &str {
        if d == "allow" {
            "ask"
        } else {
            d
        }
    }
    for (id, r, w, d, always) in combos {
        let cells: Vec<(String, String, String, String, i64)> = sqlx::query_as(
            "SELECT resource, can_read, can_write, can_delete, always_allow_write FROM ai_policy
             WHERE integration_id = ? ORDER BY resource",
        )
        .bind(&id)
        .fetch_all(&pool)
        .await
        .unwrap();
        let mut expected: Vec<(String, String, String, String, i64)> = RESOURCES
            .iter()
            .map(|res| {
                let (cw, cd, flag) = match *res {
                    "context" | "reports" => ("deny", "deny", 0),
                    "time_entries" | "tasks" => (w, d, always),
                    "timer" => (w, "deny", always),
                    _ => (cap(w), cap(d), 0),
                };
                (
                    res.to_string(),
                    r.to_string(),
                    cw.to_string(),
                    cd.to_string(),
                    flag,
                )
            })
            .collect();
        expected.sort();
        assert_eq!(cells, expected, "{r}/{w}/{d} always={always}");
        // The old columns are untouched, and the row is marked as written for the nine resources.
        let legacy: (String, String, String, i64, i64) = sqlx::query_as(
            "SELECT policy_read, policy_write, policy_delete, always_allow_write, policy_version
             FROM ai_integration WHERE id = ?",
        )
        .bind(&id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(legacy, (r.into(), w.into(), d.into(), always, 2));
    }
    // The old behaviour per tool survives: where write was `ask` with the flag, entries, timer and tasks count as
    // always-allowed and the catalogue does not (checked above through the flag column).

    for (tool, category, resource) in tools {
        let got: (Option<String>, Option<String>) =
            sqlx::query_as("SELECT resource, action FROM ai_audit WHERE tool = ?")
                .bind(tool)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(got, (Some(resource.into()), Some(category.into())), "{tool}");
    }
}

#[tokio::test]
async fn a_fresh_database_has_the_new_tables_and_columns() {
    let (core, _) = setup().await;
    let cols: Vec<String> =
        sqlx::query_scalar("SELECT name FROM pragma_table_info('ai_audit') ORDER BY name")
            .fetch_all(core.pool())
            .await
            .unwrap();
    assert!(cols.contains(&"resource".to_string()) && cols.contains(&"action".to_string()));
    assert!(cols.contains(&"integration_name".to_string()) && cols.contains(&"client_kind".to_string()));
    let version: i64 = sqlx::query_scalar("SELECT policy_version FROM ai_integration WHERE id = 'i1'")
        .fetch_one(core.pool())
        .await
        .unwrap();
    assert_eq!(version, 2);
}

#[tokio::test]
async fn the_legacy_always_allow_flag_is_zeroed_by_a_reset_and_by_a_matrix_change() {
    let (core, _) = setup().await;
    let a = create(&core, "codex", "A", &hash(1)).await;
    async fn legacy(core: &Core, id: &str) -> i64 {
        sqlx::query_scalar::<_, i64>("SELECT always_allow_write FROM ai_integration WHERE id = ?")
            .bind(id)
            .fetch_one(core.pool())
            .await
            .unwrap()
    }
    // An older app (or a bug) left the legacy flag on.
    sqlx::query("UPDATE ai_integration SET always_allow_write = 1 WHERE id = ?")
        .bind(&a.id)
        .execute(core.pool())
        .await
        .unwrap();
    core.ai_policy_reset_always_allow(&a.id, "tasks").await.unwrap();
    assert_eq!(legacy(&core, &a.id).await, 0);
    sqlx::query("UPDATE ai_integration SET always_allow_write = 1 WHERE id = ?")
        .bind(&a.id)
        .execute(core.pool())
        .await
        .unwrap();
    core.ai_policy_set(&a.id, &full_cells(), ["allow", "ask", "ask"])
        .await
        .unwrap();
    assert_eq!(legacy(&core, &a.id).await, 0);
}

#[tokio::test]
async fn a_looping_client_that_varies_titles_or_gets_errors_produces_bounded_rows() {
    let (core, _) = setup().await;
    // 300 distinct summaries each for denials, errors and cancellations: one row each (summary is ignored).
    for outcome in ["denied_policy", "error", "cancelled", "too_many"] {
        for n in 0..300 {
            let mut row = audit("create_entry", "write", outcome);
            row.summary = format!("Create entry \"title {n}\"");
            core.ai_audit_add(row).await.unwrap();
        }
    }
    let rows = core.ai_audit_list(None, None, 500).await.unwrap();
    assert_eq!(rows.len(), 4);
    assert!(rows.iter().all(|r| r.count == 300));
}

#[tokio::test]
async fn approved_writes_and_allowed_writes_stay_separate_and_a_minute_is_capped() {
    let (core, _) = setup().await;
    for n in 0..5 {
        let mut row = audit("create_entry", "write", "approved");
        row.summary = format!("w{n}");
        core.ai_audit_add(row).await.unwrap();
    }
    for _ in 0..3 {
        core.ai_audit_add(audit("update_entry", "write", "allowed"))
            .await
            .unwrap();
    }
    for _ in 0..2 {
        core.ai_audit_add(audit("delete_entries", "delete", "denied_user"))
            .await
            .unwrap();
    }
    assert_eq!(core.ai_audit_list(None, None, 100).await.unwrap().len(), 10);
    // Many different tools (each its own merge key) in one minute: capped, the rest fold into one row.
    for n in 0..200 {
        core.ai_audit_add(audit(&format!("tool_{n}"), "read", "allowed"))
            .await
            .unwrap();
    }
    let rows = core.ai_audit_list(None, None, 500).await.unwrap();
    let folded: Vec<_> = rows.iter().filter(|r| r.outcome == "folded").collect();
    assert_eq!(folded.len(), 1);
    assert!(rows.len() <= 10 + 60 + 1, "{}", rows.len());
    let total: u32 = rows.iter().map(|r| r.count).sum();
    assert_eq!(total, 10 + 200, "no call is lost");
}

#[tokio::test]
async fn names_in_the_log_have_bidi_and_control_characters_removed() {
    let (core, _) = setup().await;
    sqlx::query(
        "INSERT INTO ai_audit (id, ts, integration_id, integration_name, client_kind, tool, category, outcome, summary)
         VALUES ('x1', 1, 'gone', ?, 'codex', 't', 'read', 'allowed', 's')",
    )
    .bind("Evil\u{202E}gnp.exe\u{0007}  name")
    .execute(core.pool())
    .await
    .unwrap();
    let rows = core.ai_audit_list(Some("gone"), None, 5).await.unwrap();
    assert_eq!(rows[0].integration_name, "Evilgnp.exe name");
    let clients = core.ai_audit_clients().await.unwrap();
    assert_eq!(clients[0].integration_name, "Evilgnp.exe name");
}
