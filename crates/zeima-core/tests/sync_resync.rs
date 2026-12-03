#![cfg(feature = "db")]

//! Following the change feed: starting over when the server says the account
//! sees something else, tidying up afterwards, and the cases where nothing
//! may be passed by or removed.

mod common;

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use serde_json::{json, Value};
use zeima_core::clock::ManualClock;
use zeima_core::model::{BudgetPeriod, EntryInput, ProjectInput, ProjectStatus};
use zeima_core::sync::Versioned;
use zeima_core::sync::{Outcome, Reason};
use zeima_core::{
    Core, Feed, FeedWorkspaces, PullPage, RemoteRow, SyncAccount, SYNC_BATCH, SYNC_WORKSPACE_KEY,
};

const T0: i64 = 1_791_187_200_000;
const HOUR: i64 = 3_600_000;
const PERSONAL: &str = "0192f000-0000-7000-8000-00000000a000";
const WS: &str = "0192f000-0000-7000-8000-00000000a001";
const LATE: &str = "0192f000-0000-7000-8000-00000000a002";
const ORG: &str = "0192f000-0000-7000-8000-00000000b001";
const ADA: &str = "0192f000-0000-7000-8000-00000000c001";
const BEN: &str = "0192f000-0000-7000-8000-00000000c002";

fn row(workspace: &str, table: &str, id: &str, fields: Value) -> RemoteRow {
    let h = format!("{T0:015}-000000-server");
    RemoteRow {
        workspace_id: workspace.into(),
        table: table.into(),
        row_id: id.into(),
        fields: fields
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| {
                (
                    k.clone(),
                    Versioned {
                        v: v.clone(),
                        h: h.clone(),
                    },
                )
            })
            .collect::<BTreeMap<_, _>>(),
        deleted: None,
    }
}

fn project(n: u32) -> RemoteRow {
    row(
        WS,
        "project",
        &id(n),
        json!({"name": format!("P{n}"), "color": "#111111", "createdAt": T0, "updatedAt": T0}),
    )
}

fn entry(n: u32, user: &str, project: Option<&str>, note: &str) -> RemoteRow {
    row(
        WS,
        "time_entry",
        &id(n),
        json!({"userId": user, "projectId": project, "startAt": T0 + i64::from(n) * HOUR,
               "endAt": T0 + i64::from(n) * HOUR + 1000, "tz": "UTC", "note": note, "billable": false,
               "source": "manual", "locked": false, "tagIds": [], "createdAt": T0, "updatedAt": T0}),
    )
}

fn id(n: u32) -> String {
    format!("0192f000-0000-7000-8000-{n:012}")
}

fn page(epoch: &str, cursor: i64, more: bool, rows: Vec<RemoteRow>) -> PullPage {
    PullPage {
        rows,
        cursor,
        more,
        epoch: Some(epoch.into()),
        resync: false,
    }
}

fn resync(epoch: &str) -> PullPage {
    PullPage {
        resync: true,
        more: true,
        epoch: Some(epoch.into()),
        ..PullPage::default()
    }
}

fn asked(epoch: &str) -> Option<String> {
    Some(epoch.into())
}

#[derive(Debug)]
struct Offline;

impl From<zeima_core::Error> for Offline {
    fn from(err: zeima_core::Error) -> Self {
        panic!("{err}")
    }
}

/// Answers from a script; an empty script is a lost connection.
struct Script<'a> {
    core: &'a Core,
    pages: VecDeque<PullPage>,
    /// What each call asked for: (cursor, epoch).
    asked: Vec<(i64, Option<String>)>,
    /// Organization workspaces the server lists.
    listed: Vec<&'static str>,
    lists: usize,
    news: usize,
}

impl<'a> Script<'a> {
    fn new(core: &'a Core, pages: Vec<PullPage>) -> Self {
        Self {
            core,
            pages: pages.into(),
            asked: Vec::new(),
            listed: vec![WS],
            lists: 0,
            news: 0,
        }
    }

    async fn found(&self) -> FeedWorkspaces {
        let mut shared = Vec::new();
        for id in &self.listed {
            self.core
                .adopt_org_workspace(id, ORG, "Acme", ADA, "Ada")
                .await
                .unwrap();
            shared.push((id.to_string(), self.core.scoped(id, ADA)));
        }
        FeedWorkspaces {
            personal: PERSONAL.into(),
            shared,
            others: Vec::new(),
        }
    }

    async fn run(&mut self) -> Result<usize, Offline> {
        let core = self.core;
        let found = self.found().await;
        core.sync_pull(self, found).await
    }
}

impl Feed for Script<'_> {
    type Error = Offline;

    async fn page(&mut self, cursor: i64, epoch: Option<&str>) -> Result<PullPage, Offline> {
        self.asked.push((cursor, epoch.map(str::to_string)));
        self.pages.pop_front().ok_or(Offline)
    }

    async fn workspaces(&mut self) -> Result<FeedWorkspaces, Offline> {
        self.lists += 1;
        Ok(self.found().await)
    }

    fn news(&mut self, _workspace: &Core, rows: &[RemoteRow]) {
        self.news += rows.len();
    }
}

async fn device() -> Core {
    common::with_activity(
        Core::open_in_memory(Arc::new(ManualClock::new(T0)))
            .await
            .unwrap(),
    )
    .await
}

async fn ids(core: &Core, table: &str, filter: &str) -> Vec<String> {
    sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT id FROM {table} WHERE workspace_id = '{WS}' {filter} ORDER BY id"
    )))
    .fetch_all(core.pool())
    .await
    .unwrap()
}

/// A device that has pulled `rows` in one complete pass of epoch `e1`.
async fn synced(rows: Vec<RemoteRow>) -> Core {
    let core = device().await;
    let mut feed = Script::new(&core, vec![resync("e1"), page("e1", 10, false, rows)]);
    feed.run().await.unwrap();
    core
}

#[tokio::test]
async fn a_resync_starts_at_zero_lists_the_workspaces_again_and_keeps_the_epoch() {
    let core = device().await;
    core.adopt_org_workspace(WS, ORG, "Acme", ADA, "Ada")
        .await
        .unwrap();
    core.set_sync_cursor(77).await.unwrap();
    core.set_meta("sync_epoch", "e0").await.unwrap();
    let mut feed = Script::new(
        &core,
        vec![
            resync("e1"),
            page("e1", 5, true, vec![project(1)]),
            page("e1", 9, false, vec![project(2)]),
        ],
    );
    assert_eq!(feed.run().await.unwrap(), 2);
    // No epoch during the pass: every request brings rows.
    assert_eq!(feed.asked, [(77, asked("e0")), (0, None), (5, None)]);
    assert_eq!(feed.lists, 1);
    assert_eq!(core.sync_cursor().await.unwrap(), 9);
    assert_eq!(ids(&core, "project", "").await, [id(1), id(2)]);

    let mut next = Script::new(&core, vec![page("e1", 9, false, vec![])]);
    next.run().await.unwrap();
    assert_eq!(next.asked, [(9, asked("e1"))]);
}

#[tokio::test]
async fn a_complete_resync_removes_only_what_is_no_longer_delivered() {
    let core = synced(vec![
        project(1),
        project(2),
        project(3),
        entry(10, ADA, Some(&id(2)), "mine"),
        entry(11, BEN, Some(&id(3)), "theirs"),
        entry(12, BEN, None, "edited here"),
    ])
    .await;
    // A change not sent yet, a row the server has never seen, and something personal.
    let ada = core.scoped(WS, ADA);
    let local = ada
        .create_project(ProjectInput {
            name: "Local".into(),
            alias: None,
            color: "#222222".into(),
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
        })
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO change_log (table_name, row_id, op, hlc, payload, workspace_id) \
         VALUES ('time_entry', ?, 'upsert', ?, '{\"note\": \"edited here\"}', ?)",
    )
    .bind(id(12))
    .bind(format!("{:015}-000000-local", T0 + HOUR))
    .bind(WS)
    .execute(core.pool())
    .await
    .unwrap();
    let personal = core
        .create_entry(EntryInput {
            task_id: None,
            project_id: None,
            activity_id: common::activity(),
            cost_center_id: None,
            tag_ids: vec![],
            start_at: T0,
            end_at: Some(T0 + HOUR),
            tz: Some("UTC".into()),
            note: "personal".into(),
            billable: Some(false),
            addon_fields: None,
        })
        .await
        .unwrap();
    let pending = core.sync_pending().await.unwrap();

    // The new view: only project 1.
    let mut feed = Script::new(&core, vec![resync("e2"), page("e2", 20, false, vec![project(1)])]);
    feed.run().await.unwrap();

    // Ada's own entry stays, and the project it refers to stays whole but deleted; the others are gone.
    assert_eq!(ids(&core, "time_entry", "").await, [id(10), id(12)]);
    let mut expected = vec![id(1), local.id.clone()];
    expected.sort();
    assert_eq!(ids(&core, "project", "AND deleted_at IS NULL").await, expected);
    assert_eq!(ids(&core, "project", "AND deleted_at IS NOT NULL").await, [id(2)]);
    assert!(sqlx::query("PRAGMA foreign_key_check")
        .fetch_all(core.pool())
        .await
        .unwrap()
        .is_empty());
    // Nothing to send came of it.
    assert_eq!(core.sync_pending().await.unwrap(), pending);
    let kept: i64 = sqlx::query_scalar("SELECT count(*) FROM time_entry WHERE id = ?")
        .bind(&personal.id)
        .fetch_one(core.pool())
        .await
        .unwrap();
    assert_eq!(kept, 1);

    // Visible again: it comes back, also the project that was only hidden.
    let mut feed = Script::new(
        &core,
        vec![
            resync("e3"),
            page(
                "e3",
                30,
                false,
                vec![
                    project(1),
                    project(2),
                    project(3),
                    entry(11, BEN, Some(&id(3)), "theirs"),
                ],
            ),
        ],
    );
    feed.run().await.unwrap();
    assert!(ids(&core, "project", "AND deleted_at IS NOT NULL")
        .await
        .is_empty());
    assert!(ids(&core, "time_entry", "").await.contains(&id(11)));
    assert_eq!(core.sync_pending().await.unwrap(), pending);
}

#[tokio::test]
async fn an_interrupted_pass_removes_nothing_until_it_is_complete() {
    let core = synced(vec![project(1), project(2), project(3)]).await;
    // The connection is lost after the first page.
    let mut feed = Script::new(&core, vec![resync("e2"), page("e2", 5, true, vec![project(1)])]);
    assert!(feed.run().await.is_err());
    assert_eq!(ids(&core, "project", "").await.len(), 3);
    // The next run (after a restart, say) goes on where it was; what the first page delivered counts.
    let mut feed = Script::new(&core, vec![page("e2", 9, false, vec![project(2)])]);
    feed.run().await.unwrap();
    assert_eq!(feed.asked, [(5, None)]);
    assert_eq!(ids(&core, "project", "").await, [id(1), id(2)]);
}

#[tokio::test]
async fn a_pass_overtaken_by_changes_ends_removes_nothing_and_is_followed_by_another() {
    let core = synced(vec![project(1), project(2), project(3)]).await;
    // The epoch changes under every page.
    let mut feed = Script::new(
        &core,
        vec![
            resync("e2"),
            page("e3", 5, true, vec![project(1)]),
            page("e4", 7, true, vec![]),
            page("e5", 9, false, vec![project(2)]),
        ],
    );
    feed.run().await.unwrap();
    assert_eq!(feed.asked, [(10, asked("e1")), (0, None), (5, None), (7, None)]);
    assert_eq!(ids(&core, "project", "").await.len(), 3);
    // The next pass starts from the beginning; undisturbed, it tidies up.
    let mut feed = Script::new(&core, vec![page("e5", 9, false, vec![project(2)])]);
    feed.run().await.unwrap();
    assert_eq!(feed.asked, [(0, None)]);
    assert_eq!(ids(&core, "project", "").await, [id(2)]);
    let mut next = Script::new(&core, vec![page("e5", 9, false, vec![])]);
    next.run().await.unwrap();
    assert_eq!(next.asked, [(9, asked("e5"))]);
}

#[tokio::test]
async fn an_answer_without_an_epoch_abandons_the_pass() {
    for last_is_old in [true, false] {
        let core = synced(vec![project(1), project(2), project(3)]).await;
        let old = |cursor, more, rows| PullPage {
            epoch: None,
            ..page("", cursor, more, rows)
        };
        let pages = if last_is_old {
            vec![
                resync("e2"),
                page("e2", 5, true, vec![project(1)]),
                old(9, false, vec![project(2)]),
            ]
        } else {
            // An old replica answers in the middle, a new one finishes.
            vec![resync("e2"), old(5, true, vec![project(1)]), resync("e2")]
        };
        let mut feed = Script::new(&core, pages);
        if last_is_old {
            feed.run().await.unwrap();
        } else {
            assert!(feed.run().await.is_ok() || feed.pages.is_empty());
            assert_eq!(feed.asked[2], (5, asked("")));
        }
        assert_eq!(ids(&core, "project", "").await.len(), 3);
        // A later, whole pass converges.
        let mut feed = Script::new(
            &core,
            vec![resync("e2"), page("e2", 9, false, vec![project(1), project(2)])],
        );
        let _ = feed.run().await;
        assert_eq!(ids(&core, "project", "").await, [id(1), id(2)]);
    }
}

#[tokio::test]
async fn a_just_updated_device_asks_for_its_first_pass_after_a_random_while() {
    let clock = Arc::new(ManualClock::new(T0));
    let core = common::with_activity(Core::open_in_memory(clock.clone()).await.unwrap()).await;
    core.adopt_org_workspace(WS, ORG, "Acme", ADA, "Ada")
        .await
        .unwrap();
    // A position from before epochs, and the workspace already known.
    sqlx::query("DELETE FROM local_meta WHERE key = 'sync_epoch'")
        .execute(core.pool())
        .await
        .unwrap();
    core.set_sync_cursor(77).await.unwrap();
    let mut feed = Script::new(&core, vec![page("e1", 80, false, vec![])]);
    feed.run().await.unwrap();
    assert_eq!(feed.asked, [(77, None)]);
    assert_eq!(core.sync_cursor().await.unwrap(), 80);
    clock.advance(10 * 60_000);
    let mut feed = Script::new(&core, vec![resync("e1"), page("e1", 80, false, vec![])]);
    feed.run().await.unwrap();
    assert_eq!(feed.asked, [(80, asked("")), (0, None)]);
}

#[tokio::test]
async fn a_server_that_keeps_saying_resync_does_not_keep_the_run_going() {
    let core = synced(vec![project(1)]).await;
    let pages = (0..50).map(|n| resync(&format!("x{n}"))).collect();
    let mut feed = Script::new(&core, pages);
    feed.run().await.unwrap();
    assert!(feed.asked.len() < 10);
    assert_eq!(ids(&core, "project", "").await, [id(1)]);
}

#[tokio::test]
async fn a_row_of_an_unknown_workspace_holds_the_cursor_until_the_workspace_is_known() {
    let core = synced(vec![project(1)]).await;
    let mut late = project(2);
    late.workspace_id = LATE.into();
    let stuck = page("e1", 40, false, vec![late.clone()]);
    let mut feed = Script::new(&core, vec![stuck.clone(), stuck.clone(), stuck]);
    feed.run().await.unwrap();
    // Listed once more, asked once more, then left to the next run.
    assert_eq!((feed.asked.len(), feed.lists), (2, 1));
    assert_eq!(core.sync_cursor().await.unwrap(), 10);

    // The workspace appears: it is new to the device, so the pull starts over and gets all of it.
    let mut feed = Script::new(
        &core,
        vec![resync("e1"), page("e1", 40, false, vec![project(1), late])],
    );
    feed.listed = vec![WS, LATE];
    feed.run().await.unwrap();
    assert_eq!(feed.asked[0], (10, asked("")));
    assert_eq!(core.sync_cursor().await.unwrap(), 40);
}

#[tokio::test]
async fn another_account_or_server_starts_the_feed_over() {
    let core = synced(vec![project(1)]).await;
    core.set_meta(SYNC_WORKSPACE_KEY, "https://a|w").await.unwrap();
    assert!(!core
        .sync_use_account(at("https://a", ADA), Some(ADA))
        .await
        .unwrap());
    assert!(!core.sync_use_account(at("https://a", ADA), None).await.unwrap());
    assert_eq!(core.sync_cursor().await.unwrap(), 10);
    assert!(core
        .sync_use_account(at("https://a", BEN), Some(ADA))
        .await
        .unwrap());
    assert_eq!(core.sync_cursor().await.unwrap(), 0);
    assert_eq!(
        core.get_meta(SYNC_WORKSPACE_KEY).await.unwrap().as_deref(),
        Some("")
    );
    let mut feed = Script::new(&core, vec![resync("b1"), page("b1", 3, false, vec![])]);
    feed.run().await.unwrap();
    assert_eq!(feed.asked[0], (0, asked("")));

    // A device from before accounts were noted: the last account used decides.
    let old = synced(vec![project(1)]).await;
    assert!(old
        .sync_use_account(at("https://a", BEN), Some(ADA))
        .await
        .unwrap());
}

#[tokio::test]
async fn a_view_that_widens_or_narrows_replaces_values_of_the_same_write() {
    let core = synced(vec![entry(11, BEN, None, "")]).await;
    let pending = core.sync_pending().await.unwrap();
    let note = |core: &Core| {
        let pool = core.pool().clone();
        async move {
            sqlx::query_scalar::<_, String>("SELECT note FROM time_entry WHERE id = ?")
                .bind(id(11))
                .fetch_one(&pool)
                .await
                .unwrap()
        }
    };
    for (epoch, text) in [("e2", "shown now"), ("e3", "")] {
        let mut feed = Script::new(
            &core,
            vec![
                resync(epoch),
                page(epoch, 20, false, vec![entry(11, BEN, None, text)]),
            ],
        );
        feed.run().await.unwrap();
        assert_eq!(note(&core).await, text);
    }
    assert_eq!(core.sync_pending().await.unwrap(), pending);
}

#[tokio::test]
async fn pulling_everything_again_keeps_unsent_edits_and_sends_nothing_new() {
    let core = synced(vec![entry(10, ADA, None, "server")]).await;
    let ada = core.scoped(WS, ADA);
    sqlx::query("UPDATE time_entry SET note = 'mine, not sent' WHERE id = ?")
        .bind(id(10))
        .execute(core.pool())
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO change_log (table_name, row_id, op, hlc, payload, workspace_id) \
         VALUES ('time_entry', ?, 'upsert', ?, '{\"note\": \"mine, not sent\"}', ?)",
    )
    .bind(id(10))
    .bind(format!("{:015}-000000-local", T0 + HOUR))
    .bind(WS)
    .execute(core.pool())
    .await
    .unwrap();
    let mut feed = Script::new(
        &core,
        vec![
            resync("e2"),
            page("e2", 20, false, vec![entry(10, ADA, None, "server")]),
        ],
    );
    feed.run().await.unwrap();
    assert_eq!(feed.news, 0);
    let outbox = ada.sync_outbox(SYNC_BATCH).await.unwrap();
    assert_eq!(outbox.changes.len(), 1);
    assert_eq!(outbox.changes[0].fields["note"], json!("mine, not sent"));
}

#[tokio::test]
async fn dropping_a_workspace_counts_the_changes_that_were_not_sent() {
    let core = synced(vec![entry(10, ADA, None, "server")]).await;
    for n in 0..2 {
        sqlx::query(
            "INSERT INTO change_log (table_name, row_id, op, hlc, payload, workspace_id) \
             VALUES ('time_entry', ?, 'upsert', ?, '{}', ?)",
        )
        .bind(id(10))
        .bind(format!("{:015}-00000{n}-local", T0 + HOUR))
        .bind(WS)
        .execute(core.pool())
        .await
        .unwrap();
    }
    // The personal workspace's own unsent changes do not count.
    assert!(core.sync_pending().await.unwrap() > 2);
    assert_eq!(core.drop_org_workspace(WS).await.unwrap(), Some(2));
    assert_eq!(core.drop_org_workspace(WS).await.unwrap(), None);
    // Coming back starts the feed over.
    let mut feed = Script::new(&core, vec![resync("e1"), page("e1", 10, false, vec![])]);
    feed.run().await.unwrap();
    assert_eq!(feed.asked[0].1, asked(""));
}

const API: &str = "https://a.example/api";

/// An account at a server whose sign-in server goes with it.
fn at<'a>(api: &'a str, user: &'a str) -> SyncAccount<'a> {
    let issuer = if api.starts_with("https://b") {
        "https://id.b.example/realms/zeima"
    } else {
        "https://id.a.example/realms/zeima"
    };
    SyncAccount { api, user, issuer }
}

async fn log(core: &Core, workspace: &str, table: &str, row: &str, op: &str, n: i64, payload: Value) {
    sqlx::query(
        "INSERT INTO change_log (table_name, row_id, op, hlc, payload, workspace_id) VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(table)
    .bind(row)
    .bind(op)
    .bind(format!("{:015}-000000-local", T0 + n))
    .bind(payload.to_string())
    .bind(workspace)
    .execute(core.pool())
    .await
    .unwrap();
}

/// What `workspace` would send now, as (row, changed fields).
async fn sends(core: &Core, user: &str, workspace: &str) -> Vec<(String, Vec<String>)> {
    let handle = core.scoped(workspace, user);
    let outbox = handle.sync_outbox(SYNC_BATCH).await.unwrap();
    outbox
        .changes
        .iter()
        .map(|c| (c.row_id.clone(), c.fields.keys().cloned().collect()))
        .collect()
}

/// The whole row as the log holds it, with some values changed.
fn logged(row: &RemoteRow, changes: Value) -> Value {
    let mut out: serde_json::Map<String, Value> =
        row.fields.iter().map(|(k, f)| (k.clone(), f.v.clone())).collect();
    out.extend(changes.as_object().unwrap().clone());
    Value::Object(out)
}

#[tokio::test]
async fn unsent_shared_changes_wait_for_their_account_and_never_go_out_as_another() {
    let row = entry(10, ADA, None, "server");
    let core = synced(vec![row.clone()]).await;
    core.sync_use_account(at(API, ADA), None).await.unwrap();
    log(
        &core,
        WS,
        "time_entry",
        &id(10),
        "upsert",
        1,
        logged(&row, json!({"note": "ada's"})),
    )
    .await;
    let pending = core.sync_pending().await.unwrap();

    // Ben takes over: nothing of Ada's is sent or counted.
    core.sync_use_account(at(API, BEN), Some(ADA)).await.unwrap();
    assert!(sends(&core, BEN, WS).await.is_empty());
    assert!(core.sync_pending().await.unwrap() < pending);
    // Ben changes the same row: only his own change goes, not Ada's values in the row.
    log(
        &core,
        WS,
        "time_entry",
        &id(10),
        "upsert",
        2,
        logged(&row, json!({"note": "ada's", "billable": true})),
    )
    .await;
    assert_eq!(
        sends(&core, BEN, WS).await,
        [(id(10), vec!["billable".to_string()])]
    );
    // Ben's pull and pass leave Ada's change alone.
    let mut feed = Script::new(&core, vec![resync("b1"), page("b1", 20, false, vec![])]);
    feed.run().await.unwrap();
    assert_eq!(ids(&core, "time_entry", "").await, [id(10)]);
    // He is not even a member: the workspace goes, her change stays, and is not reported as discarded.
    assert_eq!(core.drop_org_workspace(WS).await.unwrap(), Some(1));
    assert_eq!(core.sync_discard_orphans(&[]).await.unwrap(), 0);

    // Ada returns.
    core.sync_use_account(at(API, ADA), Some(BEN)).await.unwrap();
    core.adopt_org_workspace(WS, ORG, "Acme", ADA, "Ada")
        .await
        .unwrap();
    assert_eq!(core.sync_discard_orphans(&[WS]).await.unwrap(), 0);
    // Another run before anything was sent changes nothing about that.
    core.sync_use_account(at(API, ADA), Some(ADA)).await.unwrap();
    let out = sends(&core, ADA, WS).await;
    assert_eq!(out.len(), 1);
    assert!(out[0].1.contains(&"note".to_string()));
}

#[tokio::test]
async fn a_workspace_recorded_for_another_account_is_held_before_it_is_taken_over() {
    let row = entry(10, ADA, None, "server");
    let core = synced(vec![row.clone()]).await;
    core.set_meta(&format!("org_owner:{WS}"), &format!("{API}|{ADA}"))
        .await
        .unwrap();
    log(
        &core,
        WS,
        "time_entry",
        &id(10),
        "upsert",
        1,
        logged(&row, json!({"note": "ada's"})),
    )
    .await;
    // No account noted yet, and the last account used already says Ben: the record decides.
    core.sync_use_account(at(API, BEN), Some(BEN)).await.unwrap();
    assert!(sends(&core, BEN, WS).await.is_empty());
    // The same user id on another server is somebody else too.
    core.sync_use_account(at("https://b.example/api", ADA), Some(BEN))
        .await
        .unwrap();
    assert!(sends(&core, ADA, WS).await.is_empty());
    core.sync_use_account(at(API, ADA), Some(ADA)).await.unwrap();
    assert_eq!(sends(&core, ADA, WS).await.len(), 1);
}

#[tokio::test]
async fn unsent_personal_changes_wait_too_even_through_a_replacing_join() {
    let core = device().await;
    let mine = core.ctx().workspace_id.clone();
    let user = core.ctx().user_id.clone();
    core.sync_use_account(at(API, ADA), None).await.unwrap();
    let theirs = core
        .create_entry(EntryInput {
            task_id: None,
            project_id: None,
            activity_id: common::activity(),
            cost_center_id: None,
            tag_ids: vec![],
            start_at: T0,
            end_at: Some(T0 + HOUR),
            tz: Some("UTC".into()),
            note: "ada's".into(),
            billable: Some(false),
            addon_fields: None,
        })
        .await
        .unwrap();
    assert!(!sends(&core, &user, &mine).await.is_empty() || core.sync_pending().await.unwrap() > 0);
    core.sync_use_account(at(API, BEN), Some(ADA)).await.unwrap();
    assert_eq!(core.sync_pending().await.unwrap(), 0);
    assert!(core.sync_outbox(SYNC_BATCH).await.unwrap().is_empty());
    // Ben edits her entry, which the server has never had: no half a row is sent.
    log(
        &core,
        &mine,
        "time_entry",
        &theirs.id,
        "upsert",
        5 * HOUR,
        json!({"note": "ben was here"}),
    )
    .await;
    assert!(core.sync_outbox(SYNC_BATCH).await.unwrap().is_empty());
    assert_eq!(core.sync_pending().await.unwrap(), 0);
    core.sync_wipe_local().await.unwrap();
    core.sync_use_account(at(API, ADA), Some(BEN)).await.unwrap();
    let outbox = core.sync_outbox(SYNC_BATCH).await.unwrap();
    let sent = outbox
        .changes
        .iter()
        .find(|c| c.row_id == theirs.id)
        .expect("her entry goes out");
    assert_eq!(sent.fields["note"], json!("ada's"));
}

#[tokio::test]
async fn released_changes_of_a_lost_organization_are_discarded_and_counted() {
    let core = synced(vec![entry(10, ADA, None, "server")]).await;
    core.sync_use_account(at(API, ADA), None).await.unwrap();
    log(
        &core,
        WS,
        "time_entry",
        &id(10),
        "upsert",
        1,
        json!({"note": "x"}),
    )
    .await;
    core.sync_use_account(at(API, BEN), Some(ADA)).await.unwrap();
    core.drop_org_workspace(WS).await.unwrap();
    core.sync_use_account(at(API, ADA), Some(BEN)).await.unwrap();
    assert_eq!(core.sync_discard_orphans(&[]).await.unwrap(), 1);
    assert_eq!(core.sync_discard_orphans(&[]).await.unwrap(), 0);
}

#[tokio::test]
async fn nothing_done_to_a_removed_or_hidden_row_is_sent_until_it_comes_back() {
    // Project 2 is referred to by Ada's own entry (kept, hidden); project 3 by nothing (removed).
    let core = synced(vec![
        project(1),
        project(2),
        project(3),
        entry(10, ADA, Some(&id(2)), "mine"),
    ])
    .await;
    let mut feed = Script::new(&core, vec![resync("e2"), page("e2", 20, false, vec![project(1)])]);
    feed.run().await.unwrap();
    for (n, row) in [(1, id(2)), (2, id(3))] {
        log(&core, WS, "project", &row, "upsert", n, json!({"name": "again"})).await;
        log(&core, WS, "project", &row, "delete", n + 10, Value::Null).await;
    }
    assert!(sends(&core, ADA, WS).await.is_empty());
    // Handled for good, not kept for later.
    let handle = core.scoped(WS, ADA);
    let outbox = handle.sync_outbox(SYNC_BATCH).await.unwrap();
    handle.sync_mark_pushed(&outbox, &[]).await.unwrap();
    assert!(handle.sync_outbox(SYNC_BATCH).await.unwrap().is_empty());

    let mut feed = Script::new(
        &core,
        vec![resync("e3"), page("e3", 30, false, vec![project(1), project(2)])],
    );
    feed.run().await.unwrap();
    log(
        &core,
        WS,
        "project",
        &id(2),
        "upsert",
        HOUR,
        logged(&project(2), json!({"name": "renamed"})),
    )
    .await;
    assert_eq!(sends(&core, ADA, WS).await, [(id(2), vec!["name".to_string()])]);
}

#[tokio::test]
async fn the_same_account_is_never_held_when_a_server_address_changes() {
    let id_old = "http://id.a.example/realms/zeima";
    let id_new = "https://login.new.example/realms/zeima";
    for (api, issuer) in [
        // http to https, both; the API moves; the sign-in server moves.
        ("https://a.example/api", "https://id.a.example/realms/zeima"),
        ("https://api.new.example", id_old),
        ("http://a.example/api", id_new),
    ] {
        let row = entry(10, ADA, None, "server");
        let core = synced(vec![row.clone()]).await;
        let before = SyncAccount {
            api: "http://a.example/api",
            user: ADA,
            issuer: id_old,
        };
        core.sync_use_account(before, None).await.unwrap();
        core.set_meta(&format!("org_owner:{WS}"), &format!("{}|{ADA}", before.api))
            .await
            .unwrap();
        log(
            &core,
            WS,
            "time_entry",
            &id(10),
            "upsert",
            1,
            logged(&row, json!({"note": "unsent"})),
        )
        .await;
        let pending = core.sync_pending().await.unwrap();
        let now = SyncAccount {
            api,
            user: ADA,
            issuer,
        };
        core.sync_use_account(now, Some(ADA)).await.unwrap();
        assert_eq!(core.sync_pending().await.unwrap(), pending, "{api} {issuer}");
        let out = sends(&core, ADA, WS).await;
        assert!(
            out.len() == 1 && out[0].1.contains(&"note".to_string()),
            "{out:?}"
        );
        // Another person at that same place gets none of it.
        core.sync_use_account(SyncAccount { user: BEN, ..now }, Some(ADA))
            .await
            .unwrap();
        assert!(sends(&core, BEN, WS).await.is_empty());
        // And she gets it back wherever one of the two is still known.
        core.sync_use_account(now, Some(BEN)).await.unwrap();
        assert_eq!(sends(&core, ADA, WS).await.len(), 1);
    }
}

#[tokio::test]
async fn a_held_change_keeps_its_fields_through_a_later_edit_by_someone_else() {
    let row = entry(10, ADA, None, "server");
    let core = synced(vec![row.clone()]).await;
    core.sync_use_account(at(API, ADA), None).await.unwrap();
    log(
        &core,
        WS,
        "time_entry",
        &id(10),
        "upsert",
        1,
        logged(&row, json!({"note": "ada's"})),
    )
    .await;
    core.sync_use_account(at(API, BEN), Some(ADA)).await.unwrap();
    log(
        &core,
        WS,
        "time_entry",
        &id(10),
        "upsert",
        2,
        logged(&row, json!({"note": "ada's", "billable": true})),
    )
    .await;
    let ben = core.scoped(WS, BEN);
    let outbox = ben.sync_outbox(SYNC_BATCH).await.unwrap();
    ben.sync_mark_pushed(&outbox, &[Outcome::Applied]).await.unwrap();
    core.sync_use_account(at(API, ADA), Some(BEN)).await.unwrap();
    let outbox = core.scoped(WS, ADA).sync_outbox(SYNC_BATCH).await.unwrap();
    assert_eq!(outbox.changes[0].fields["note"], json!("ada's"));
}

#[tokio::test]
async fn a_rate_limited_change_waits_without_holding_up_others() {
    let clock = Arc::new(ManualClock::new(T0));
    let core = common::with_activity(Core::open_in_memory(clock.clone()).await.unwrap()).await;
    let mut feed = Script::new(
        &core,
        vec![resync("e1"), page("e1", 10, false, vec![project(1), project(2)])],
    );
    feed.run().await.unwrap();
    let ada = core.scoped(WS, ADA);
    log(
        &core,
        WS,
        "project",
        &id(1),
        "upsert",
        1,
        logged(&project(1), json!({"visibility": "members"})),
    )
    .await;
    log(
        &core,
        WS,
        "project",
        &id(2),
        "upsert",
        2,
        logged(&project(2), json!({"name": "other"})),
    )
    .await;
    let outbox = ada.sync_outbox(SYNC_BATCH).await.unwrap();
    let limited = Outcome::Rejected {
        reason: Reason::RateLimited,
    };
    ada.sync_mark_pushed(&outbox, &[limited, Outcome::Applied])
        .await
        .unwrap();
    assert_eq!(core.sync_conflict_count().await.unwrap(), 0);
    // A later change of the waiting row waits behind it; other rows go on.
    log(
        &core,
        WS,
        "project",
        &id(1),
        "upsert",
        3,
        logged(&project(1), json!({"visibility": "members", "name": "renamed"})),
    )
    .await;
    log(
        &core,
        WS,
        "project",
        &id(2),
        "upsert",
        4,
        logged(&project(2), json!({"name": "third"})),
    )
    .await;
    assert_eq!(sends(&core, ADA, WS).await, [(id(2), vec!["name".to_string()])]);
    let outbox = ada.sync_outbox(SYNC_BATCH).await.unwrap();
    ada.sync_mark_pushed(&outbox, &[Outcome::Applied]).await.unwrap();
    assert!(ada.sync_outbox(SYNC_BATCH).await.unwrap().is_empty());

    clock.advance(10 * 60_000);
    let out = sends(&core, ADA, WS).await;
    assert_eq!(out[0], (id(1), vec!["visibility".to_string()]));
    assert_eq!(out[1], (id(1), vec!["name".to_string()]));
}

#[test]
fn the_server_word_for_a_rate_limit_is_understood() {
    let outcome: Outcome =
        serde_json::from_value(json!({"status": "rejected", "reason": "rate_limited"})).unwrap();
    assert_eq!(
        outcome,
        Outcome::Rejected {
            reason: Reason::RateLimited
        }
    );
}

#[tokio::test]
async fn a_row_a_resync_hid_is_not_reported_as_a_deleted_entry() {
    // Ben's entry stays, marked deleted, because a pause that is still delivered names it.
    let pause = row(
        WS,
        "pause",
        &id(2),
        json!({"userId": ADA, "startAt": T0, "endAt": T0 + 1000, "kind": "idle", "resumeEntryId": id(1),
               "createdAt": T0, "updatedAt": T0}),
    );
    let core = synced(vec![entry(1, BEN, None, ""), pause.clone()]).await;
    let mut feed = Script::new(&core, vec![resync("e2"), page("e2", 20, false, vec![pause])]);
    feed.run().await.unwrap();
    assert_eq!(
        ids(&core, "time_entry", "AND deleted_at IS NOT NULL").await,
        [id(1)]
    );
    // Add-ons act on deleted entries (they remove worklogs): hidden is not deleted.
    let ben = core.scoped(WS, BEN);
    assert!(ben.deleted_entries(&[id(1)]).await.unwrap().is_empty());

    // Delivered again, as really deleted this time.
    let mut gone = entry(1, BEN, None, "");
    gone.deleted = Some(format!("{:015}-000000-server", T0 + 1));
    let mut feed = Script::new(&core, vec![page("e2", 30, false, vec![gone])]);
    feed.run().await.unwrap();
    let deleted = ben.deleted_entries(&[id(1)]).await.unwrap();
    assert_eq!(deleted.iter().map(|d| d.id.clone()).collect::<Vec<_>>(), [id(1)]);
}
