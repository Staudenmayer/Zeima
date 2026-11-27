#![cfg(feature = "db")]

//! Rows every device names itself (work settings, schedules, ...) in an organization's workspace: one id per
//! workspace and person, never mixed with the account's own, and cleaned up from the older shared ids.

use std::collections::BTreeMap;
use std::sync::Arc;

use chrono::NaiveDate;
use sqlx::AssertSqlSafe;
use zeima_core::clock::ManualClock;
use zeima_core::model::WorkSettings;
use zeima_core::sync::{merge, Actor, Op, Outcome, Reason, RowState};
use zeima_core::worktime::ScheduleModel;
use zeima_core::{Core, RemoteRow, WorkScheduleInput, SYNC_BATCH};

const T0: i64 = 1_791_187_200_000;
const WS: &str = "0192f000-0000-7000-8000-00000000a001";
const ORG: &str = "0192f000-0000-7000-8000-00000000b001";
const BOSS: &str = "0192f000-0000-7000-8000-00000000c001";
const ADA: &str = "0192f000-0000-7000-8000-00000000c002";
const BEN: &str = "0192f000-0000-7000-8000-00000000c003";

#[derive(Default)]
struct Server {
    rows: BTreeMap<(String, String), RowState>,
}

impl Server {
    async fn push(&mut self, workspace: &Core) {
        loop {
            let outbox = workspace.sync_outbox(SYNC_BATCH).await.unwrap();
            if outbox.is_empty() {
                return;
            }
            let results: Vec<Outcome> = outbox
                .changes
                .iter()
                .map(|change| {
                    let key = (change.table.clone(), change.row_id.clone());
                    let (state, outcome) = merge(self.rows.get(&key), change, Actor { manager: true });
                    self.rows.insert(key, state);
                    outcome
                })
                .collect();
            workspace.sync_mark_pushed(&outbox, &results).await.unwrap();
        }
    }

    async fn pull(&self, workspace: &Core) {
        let rows: Vec<RemoteRow> = self
            .rows
            .iter()
            .map(|((table, id), state)| RemoteRow {
                workspace_id: WS.into(),
                table: table.clone(),
                row_id: id.clone(),
                fields: state.fields.clone(),
                deleted: state.deleted.clone(),
            })
            .collect();
        let report = workspace.sync_apply(&rows).await.unwrap();
        assert_eq!(
            report.conflicts,
            0,
            "{:?}",
            workspace.sync_conflicts().await.unwrap()
        );
    }

    fn live(&self, table: &str) -> Vec<&RowState> {
        self.rows
            .iter()
            .filter(|((t, _), s)| t == table && s.is_live())
            .map(|(_, s)| s)
            .collect()
    }
}

/// A device: its personal core and its handle on the shared workspace.
async fn device(user: &str, at: i64) -> (Core, Core) {
    let personal = Core::open_in_memory(Arc::new(ManualClock::new(at)))
        .await
        .unwrap();
    // The colleagues are known here, as after a first pull; `user` is the account.
    for who in [BOSS, ADA, BEN, user] {
        personal
            .adopt_org_workspace(WS, ORG, "Acme", who, "Someone")
            .await
            .unwrap();
    }
    let org = personal.scoped(WS, user);
    (personal, org)
}

fn settings(vacation: u32) -> WorkSettings {
    WorkSettings {
        vacation_days_per_year: Some(vacation.into()),
        ..WorkSettings::default()
    }
}

fn schedule(from: &str) -> WorkScheduleInput {
    WorkScheduleInput {
        valid_from: from.parse::<NaiveDate>().unwrap(),
        model: ScheduleModel::Flextime,
        days: vec![
            zeima_core::worktime::DayPlan {
                target_minutes: 480,
                core_start: None,
                core_end: None
            };
            7
        ],
    }
}

#[tokio::test]
async fn managers_set_two_peoples_settings_and_keep_their_own_and_the_personal_ones() {
    let mut server = Server::default();
    let (personal, boss) = device(BOSS, T0).await;
    personal.set_work_settings(settings(11)).await.unwrap();
    boss.managing(BOSS).set_work_settings(settings(22)).await.unwrap();
    boss.managing(ADA).set_work_settings(settings(33)).await.unwrap();
    // The personal workspace is another one on the server.
    let mut own = Server::default();
    own.push(&personal).await;
    server.push(&boss).await;
    let (_, other_boss) = device(BEN, T0 + 1000).await;
    other_boss
        .managing(BEN)
        .set_work_settings(settings(44))
        .await
        .unwrap();
    server.push(&other_boss).await;
    assert_eq!(server.live("work_settings").len(), 3, "three people");
    assert!(own
        .rows
        .keys()
        .all(|(t, id)| !server.rows.contains_key(&(t.clone(), id.clone()))));

    server.pull(&boss).await;
    server.pull(&other_boss).await;
    for scope in [&boss, &other_boss] {
        for (who, days) in [(BOSS, 22), (ADA, 33), (BEN, 44)] {
            assert_eq!(
                scope.managing(who).work_settings().await.unwrap(),
                settings(days),
                "{who}"
            );
        }
    }
    assert_eq!(personal.work_settings().await.unwrap(), settings(11));

    // A later change of one person's settings, pulled by a manager, stays that person's.
    other_boss
        .managing(ADA)
        .set_work_settings(settings(35))
        .await
        .unwrap();
    server.push(&other_boss).await;
    server.pull(&boss).await;
    assert_eq!(boss.managing(ADA).work_settings().await.unwrap(), settings(35));
    assert_eq!(boss.work_settings().await.unwrap(), settings(22));
}

#[tokio::test]
async fn a_partial_change_does_not_hand_another_persons_row_to_the_viewer() {
    let mut server = Server::default();
    let (_, boss) = device(BOSS, T0).await;
    let made = boss
        .managing(ADA)
        .save_schedule(None, schedule("2026-01-01"))
        .await
        .unwrap();
    server.push(&boss).await;
    let (_, viewer) = device(BEN, T0 + 1000).await;
    server.pull(&viewer).await;
    let mut changed = schedule("2026-01-01");
    changed.model = ScheduleModel::Trust;
    boss.managing(ADA)
        .save_schedule(Some(&made.id), changed)
        .await
        .unwrap();
    server.push(&boss).await;
    server.pull(&viewer).await;
    assert_eq!(viewer.managing(ADA).list_schedules().await.unwrap().len(), 1);
    assert!(viewer.list_schedules().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_schedule_exists_once_and_moving_it_removes_the_old_one() {
    let mut server = Server::default();
    let (_, a) = device(BOSS, T0).await;
    let (_, b) = device(BEN, T0 + 1000).await;
    let first = a
        .managing(ADA)
        .save_schedule(None, schedule("2026-01-01"))
        .await
        .unwrap();
    b.managing(ADA)
        .save_schedule(None, schedule("2026-01-01"))
        .await
        .unwrap();
    server.push(&a).await;
    server.push(&b).await;
    assert_eq!(server.live("work_schedule").len(), 1);
    server.pull(&a).await;
    server.pull(&b).await;

    // Moved: the delete of the old id goes first, and a push that never got an answer sends both again.
    a.managing(ADA)
        .save_schedule(Some(&first.id), schedule("2026-03-01"))
        .await
        .unwrap();
    let unanswered = a.sync_outbox(SYNC_BATCH).await.unwrap();
    let again = a.sync_outbox(SYNC_BATCH).await.unwrap();
    for outbox in [&unanswered, &again] {
        let ops: Vec<Op> = outbox.changes.iter().map(|c| c.op).collect();
        assert_eq!(ops, [Op::Delete, Op::Upsert]);
    }
    // Both in one batch, whatever its size.
    assert_eq!(a.sync_outbox(1).await.unwrap().changes.len(), 2);
    server.push(&a).await;
    assert_eq!(server.live("work_schedule").len(), 1);
    for scope in [&a, &b] {
        server.pull(scope).await;
        let dates: Vec<String> = scope
            .managing(ADA)
            .list_schedules()
            .await
            .unwrap()
            .iter()
            .map(|s| s.valid_from.to_string())
            .collect();
        assert_eq!(dates, ["2026-03-01"]);
    }

    // And back to the first date: the deleted row comes back whole.
    a.managing(ADA)
        .save_schedule(Some(&first.id), schedule("2026-01-01"))
        .await
        .unwrap();
    server.push(&a).await;
    assert_eq!(server.live("work_schedule").len(), 1);
    server.pull(&b).await;
    assert_eq!(
        b.managing(ADA).list_schedules().await.unwrap()[0]
            .valid_from
            .to_string(),
        "2026-01-01"
    );

    // A new schedule on a date that one was moved away from is another row here, too.
    let current = a.managing(ADA).list_schedules().await.unwrap()[0].id.clone();
    a.managing(ADA)
        .save_schedule(Some(&current), schedule("2026-05-01"))
        .await
        .unwrap();
    server.push(&a).await;
    server.pull(&b).await;
    b.managing(ADA)
        .save_schedule(None, schedule("2026-01-01"))
        .await
        .unwrap();
    server.push(&b).await;
    server.pull(&a).await;
    assert_eq!(a.managing(ADA).list_schedules().await.unwrap().len(), 2);
}

#[tokio::test]
async fn a_personal_schedule_that_moves_leaves_no_second_one() {
    let mut server = Server::default();
    let (personal, _) = device(BOSS, T0).await;
    let made = personal
        .save_schedule(None, schedule("2026-01-01"))
        .await
        .unwrap();
    server.push(&personal).await;
    personal
        .save_schedule(Some(&made.id), schedule("2026-02-01"))
        .await
        .unwrap();
    server.push(&personal).await;
    assert_eq!(server.live("work_schedule").len(), 1);
}

#[tokio::test]
async fn a_change_refused_as_older_than_a_rejoin_is_recorded_and_not_sent_again() {
    let (_, org) = device(BOSS, T0).await;
    org.managing(ADA).set_work_settings(settings(30)).await.unwrap();
    let outbox = org.sync_outbox(SYNC_BATCH).await.unwrap();
    let refused: Outcome = serde_json::from_str(r#"{"status":"rejected","reason":"before_join"}"#).unwrap();
    assert_eq!(
        refused,
        Outcome::Rejected {
            reason: Reason::BeforeJoin
        }
    );
    org.sync_mark_pushed(&outbox, &[refused]).await.unwrap();
    assert!(org.sync_outbox(SYNC_BATCH).await.unwrap().is_empty());
    assert_eq!(org.sync_conflict_count().await.unwrap(), 1);
}

#[tokio::test]
async fn a_workspace_that_goes_takes_its_timer_and_what_was_known_of_it() {
    let mut server = Server::default();
    let (personal, org) = device(BOSS, T0).await;
    org.managing(BOSS).set_work_settings(settings(22)).await.unwrap();
    server.push(&org).await;
    personal.remove_org_workspace(WS).await.unwrap();
    // No ghost: nothing runs in the handle that is gone.
    assert!(matches!(
        org.timer_state().await.unwrap(),
        zeima_core::model::TimerState::Idle
    ));
    // Back again: the same rows are taken, not skipped as already known.
    personal
        .adopt_org_workspace(WS, ORG, "Acme", BOSS, "Me")
        .await
        .unwrap();
    server.pull(&org).await;
    assert_eq!(org.work_settings().await.unwrap(), settings(22));
}

/// A database file as the version before left it: the migrations up to 0028, and what `seed` puts in.
async fn old_database(name: &str, seed: String) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("zeima-rekey-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let old = dir.join("migrations");
    std::fs::create_dir_all(&old).unwrap();
    for file in
        std::fs::read_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations")).unwrap()
    {
        let file = file.unwrap();
        let name = file.file_name().into_string().unwrap();
        if name.as_str() < "0029" {
            std::fs::copy(file.path(), old.join(name)).unwrap();
        }
    }
    let path = dir.join("zeima.db");
    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(&path)
        .create_if_missing(true)
        // As apps leave it: pulled rows are applied with foreign keys off.
        .foreign_keys(false);
    let pool = sqlx::SqlitePool::connect_with(options).await.unwrap();
    sqlx::migrate::Migrator::new(old.as_path())
        .await
        .unwrap()
        .run(&pool)
        .await
        .unwrap();
    sqlx::raw_sql(AssertSqlSafe(seed)).execute(&pool).await.unwrap();
    pool.close().await;
    path
}

/// A server row (or what a device remembers of one) with every field stamped `h`.
fn state(fields: serde_json::Value, h: &str) -> RowState {
    RowState {
        fields: fields
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| {
                let versioned = serde_json::from_value(serde_json::json!({"v": v, "h": h})).unwrap();
                (k.clone(), versioned)
            })
            .collect(),
        deleted: None,
    }
}

/// The ids the version before gave: one for everybody's settings, one per built-in type, one per start date.
const OLD_SETTINGS: &str = "b229a678-d8a0-5fa3-957c-15e5d5b6d1d0";
const OLD_VACATION: &str = "30d21bb6-8f8d-55a7-b129-118ca2378b2d";
const OLD_SICK: &str = "8c7ea59e-8d7b-54c5-8c25-a239c8b1b18c";

/// The new id, spelled out here: `v5("{table}:ws=..:user=..[:field=..]")`.
fn org_id(table: &str, user: &str, part: &str) -> String {
    let namespace = uuid::Uuid::parse_str("5a65696d-612d-7379-6e63-2d6964730001").unwrap();
    uuid::Uuid::new_v5(
        &namespace,
        format!("{table}:ws={WS}:user={user}{part}").as_bytes(),
    )
    .to_string()
}

#[tokio::test]
async fn the_upgrade_moves_organization_rows_and_pending_changes_to_their_new_ids() {
    const H: &str = "001000000000000-000000-server";
    const MINE: &str = "001000000000001-000000-me";
    let days = serde_json::json!([]);
    let old_schedule = "0192f000-0000-5000-8000-000000000001";
    let schedule_state = state(
        serde_json::json!({"userId": ADA, "validFrom": "2026-01-01", "model": "trust", "days": days}),
        H,
    );
    let theirs = state(
        serde_json::json!({"userId": ADA, "validFrom": "2026-04-01", "model": "trust", "days": days}),
        H,
    );
    let absence = state(serde_json::json!({"userId": BOSS, "typeId": OLD_VACATION}), H);
    let stamps = "0, 0, NULL, 'h', 'd'";
    let json = |s: &RowState| serde_json::to_string(s).unwrap();
    // `s-ada`: pulled, then moved to March here and not sent. `s-clobbered`: the account's own schedule of April,
    // overwritten by Ada's. Settings: the account's own row holds Ada's values, with a change on top.
    let seed = format!(
        "INSERT INTO workspace (id, kind, name, created_at, updated_at, deleted_at, hlc, origin_device) VALUES ('p', 'personal', 'p', {stamps}), ('{WS}', 'org', 'o', {stamps});
         INSERT INTO app_user (id, display_name, created_at, updated_at, deleted_at, hlc, origin_device) VALUES ('me', 'm', {stamps}), ('{BOSS}', 'b', {stamps}), ('{ADA}', 'a', {stamps});
         INSERT INTO local_meta (key, value) VALUES ('account_user_id', '{BOSS}'), ('sync_cursor', '99'), ('sync_epoch', 'e');
         INSERT INTO work_settings (id, workspace_id, user_id, settings_json, created_at, updated_at, deleted_at, hlc, origin_device) VALUES
           ('mine', 'p', 'me', '{{}}', {stamps}),
           ('{OLD_SETTINGS}', '{WS}', '{BOSS}', '{{\"userId\":\"{ADA}\"}}', {stamps});
         INSERT INTO work_schedule (id, workspace_id, user_id, valid_from, model, days_json, created_at, updated_at, deleted_at, hlc, origin_device) VALUES
           ('s-mine', 'p', 'me', '2026-01-01', 'trust', '[]', {stamps}),
           ('s-ada', '{WS}', '{ADA}', '2026-03-01', 'trust', '[]', 0, 0, NULL, '{MINE}', 'me'),
           ('s-clobbered', '{WS}', '{BOSS}', '2026-04-01', 'trust', '[]', 0, 0, NULL, '{H}', 'server'),
           ('{old_schedule}', '{WS}', '{BOSS}', '2026-02-01', 'trust', '[]', {stamps});
         INSERT INTO absence_type (id, workspace_id, key, name, color, reduces_target, affects_vacation, created_at, updated_at, deleted_at, hlc, origin_device) VALUES
           ('{OLD_VACATION}', '{WS}', 'vacation', 'Vacation', '#22c55e', 1, 1, {stamps});
         INSERT INTO absence (id, workspace_id, user_id, type_id, start_date, end_date, half_day, status, note, created_at, updated_at, deleted_at, hlc, origin_device) VALUES
           ('ab-1', '{WS}', '{BOSS}', '{OLD_VACATION}', '2026-05-01', '2026-05-01', NULL, 'requested', '', {stamps}),
           ('ab-2', '{WS}', '{BOSS}', '{OLD_SICK}', '2026-05-02', '2026-05-02', NULL, 'requested', '', {stamps});
         INSERT INTO sync_alias VALUES ('work_schedule', 's-mine', 'c-mine'), ('work_schedule', 's-ada', 'c-jan'), ('work_schedule', 's-clobbered', 'c-april');
         INSERT INTO sync_state VALUES ('work_schedule', 'c-mine', '{{\"fields\":{{}},\"deleted\":null}}'),
           ('work_schedule', 'c-jan', '{jan}'), ('work_schedule', 'c-april', '{april}'), ('absence', 'ab-1', '{ab}');
         INSERT INTO change_log (table_name, row_id, op, hlc, payload, workspace_id) VALUES
           ('work_schedule', 's-ada', 'upsert', '{MINE}', '{{\"id\":\"s-ada\",\"userId\":\"{ADA}\",\"validFrom\":\"2026-03-01\",\"model\":\"trust\",\"days\":[]}}', '{WS}'),
           ('work_schedule', '{old_schedule}', 'upsert', '{MINE}', '{{\"id\":\"{old_schedule}\",\"userId\":\"{BOSS}\",\"validFrom\":\"2026-02-01\",\"model\":\"trust\",\"days\":[]}}', '{WS}'),
           ('work_settings', '{OLD_SETTINGS}', 'upsert', '{MINE}', '{{\"userId\":\"{ADA}\",\"deductBreaks\":false}}', '{WS}'),
           ('absence', 'ab-2', 'upsert', '{MINE}', '{{\"id\":\"ab-2\",\"userId\":\"{BOSS}\",\"typeId\":\"{OLD_SICK}\"}}', '{WS}');",
        jan = json(&schedule_state),
        april = json(&theirs),
        ab = json(&absence),
    );
    let path = old_database("upgrade", seed).await;
    let core = Core::open(&path, Arc::new(ManualClock::new(T0))).await.unwrap();
    let org = core.scoped(WS, BOSS);

    // Pending changes go out under the new ids; the moved schedule removes the old date; nothing of the overwritten
    // settings goes out.
    let outbox = org.sync_outbox(SYNC_BATCH).await.unwrap();
    let jan = org_id("work_schedule", ADA, ":validFrom=2026-01-01");
    let march = org_id("work_schedule", ADA, ":validFrom=2026-03-01");
    let february = org_id("work_schedule", BOSS, ":validFrom=2026-02-01");
    let sick = org_id("absence_type", "org", ":key=sick");
    let vacation = org_id("absence_type", "org", ":key=vacation");
    let sent: Vec<(&str, &str, Op)> = outbox
        .changes
        .iter()
        .map(|c| (c.table.as_str(), c.row_id.as_str(), c.op))
        .collect();
    assert_eq!(
        sent,
        [
            ("work_schedule", jan.as_str(), Op::Delete),
            ("work_schedule", march.as_str(), Op::Upsert),
            ("work_schedule", february.as_str(), Op::Upsert),
            ("absence", "ab-2", Op::Upsert),
        ]
    );
    assert_eq!(outbox.changes[3].fields["typeId"], sick.as_str());
    assert!(org
        .sync_conflicts()
        .await
        .unwrap()
        .iter()
        .any(|c| c.table == "work_settings"));

    // A new absence of the type that was here goes out with its new id.
    let types = org.list_absence_types().await.unwrap();
    assert_eq!(types.len(), 1);
    org.sync_mark_pushed(&outbox, &vec![Outcome::Applied; outbox.changes.len()])
        .await
        .unwrap();

    // The server's moved rows arrive, absences before types: nothing is doubled and every reference holds.
    let row = |table: &str, id: &str, s: RowState| RemoteRow {
        workspace_id: WS.into(),
        table: table.into(),
        row_id: id.into(),
        fields: s.fields,
        deleted: s.deleted,
    };
    let type_state = |key: &str| {
        state(
            serde_json::json!({"key": key, "name": key, "color": "#000000", "reducesTarget": true, "affectsVacation": false}),
            H,
        )
    };
    let april = org_id("work_schedule", ADA, ":validFrom=2026-04-01");
    let rows = [
        row(
            "absence",
            "ab-1",
            state(serde_json::json!({"userId": BOSS, "typeId": vacation}), H),
        ),
        row("absence_type", &vacation, type_state("vacation")),
        row("absence_type", &sick, type_state("sick")),
        row("work_schedule", &april, theirs.clone()),
    ];
    assert_eq!(org.sync_apply(&rows).await.unwrap().conflicts, 0);
    let types = org.list_absence_types().await.unwrap();
    assert_eq!(types.len(), 2);
    let absences = core.pool().clone();
    let dangling: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM absence a WHERE NOT EXISTS (SELECT 1 FROM absence_type t WHERE t.id = a.type_id AND t.workspace_id = a.workspace_id)",
    )
    .fetch_one(&absences)
    .await
    .unwrap();
    assert_eq!(dangling, 0);
    let mut ada: Vec<String> = org
        .managing(ADA)
        .list_schedules()
        .await
        .unwrap()
        .iter()
        .map(|s| s.valid_from.to_string())
        .collect();
    ada.sort();
    assert_eq!(ada, ["2026-03-01", "2026-04-01"]);
    // The copy labelled the account's own is gone; the unsent one of its own is still there.
    let own: Vec<String> = org
        .list_schedules()
        .await
        .unwrap()
        .iter()
        .map(|s| s.valid_from.to_string())
        .collect();
    assert_eq!(own, ["2026-02-01"]);
    // The personal workspace is as it was.
    let personal: Vec<String> = sqlx::query_scalar(
        "SELECT id FROM work_settings WHERE workspace_id = 'p' UNION ALL SELECT canonical_id FROM sync_alias WHERE local_id = 's-mine' \
         UNION ALL SELECT row_id FROM sync_state WHERE row_id = 'c-mine'",
    )
    .fetch_all(&absences)
    .await
    .unwrap();
    assert_eq!(personal, ["mine", "c-mine", "c-mine"]);
}

/// One old id behind rows of two organizations, the account unknown, and unreadable bookkeeping.
#[tokio::test]
async fn the_upgrade_copes_with_shared_state_unknown_accounts_and_unreadable_data() {
    const H: &str = "001000000000000-000000-server";
    const WS2: &str = "0192f000-0000-7000-8000-00000000a002";
    let stamps = "0, 0, NULL, 'h', 'd'";
    let ada = serde_json::to_string(&state(serde_json::json!({"userId": ADA}), H)).unwrap();
    let seed = format!(
        "INSERT INTO workspace (id, kind, name, created_at, updated_at, deleted_at, hlc, origin_device) VALUES ('{WS}', 'org', 'o', {stamps}), ('{WS2}', 'org', 'o2', {stamps});
         INSERT INTO app_user (id, display_name, created_at, updated_at, deleted_at, hlc, origin_device) VALUES ('{BOSS}', 'b', {stamps}), ('{ADA}', 'a', {stamps});
         INSERT INTO work_settings (id, workspace_id, user_id, settings_json, created_at, updated_at, deleted_at, hlc, origin_device) VALUES
           ('w1', '{WS}', '{ADA}', '{{}}', {stamps}), ('w2', '{WS2}', '{ADA}', '{{}}', {stamps});
         INSERT INTO work_schedule (id, workspace_id, user_id, valid_from, model, days_json, created_at, updated_at, deleted_at, hlc, origin_device) VALUES
           ('over', '{WS}', '{BOSS}', '2026-04-01', 'trust', '[]', 0, 0, NULL, '{H}', 'server'),
           ('broken', '{WS}', '{ADA}', '2026-05-01', 'trust', '[]', {stamps});
         INSERT INTO sync_alias VALUES ('work_settings', 'w1', '{OLD_SETTINGS}'), ('work_schedule', 'over', 'c-over'), ('work_schedule', 'broken', 'c-broken');
         INSERT INTO sync_state VALUES ('work_settings', '{OLD_SETTINGS}', '{ada}'), ('work_schedule', 'c-over', '{ada}'), ('work_schedule', 'c-broken', 'not json');
         INSERT INTO change_log (table_name, row_id, op, hlc, payload, workspace_id) VALUES
           ('work_schedule', 'over', 'upsert', '{H}', '{{}}', '{WS}'),
           ('absence', 'x', 'upsert', '{H}', 'not json', '{WS}');"
    );
    let path = old_database("shared", seed).await;
    let core = Core::open(&path, Arc::new(ManualClock::new(T0))).await.unwrap();
    let count = |sql: &'static str| {
        let pool = core.pool().clone();
        async move { sqlx::query_scalar::<_, i64>(sql).fetch_one(&pool).await.unwrap() }
    };
    assert_eq!(count("SELECT count(*) FROM sync_state").await, 0);
    // The overwritten copy and its change are gone, the others stay.
    assert_eq!(count("SELECT count(*) FROM work_schedule").await, 1);
    assert_eq!(
        count("SELECT count(*) FROM change_log WHERE row_id = 'over'").await,
        0
    );
    assert_eq!(count("SELECT count(*) FROM work_settings").await, 2);
    assert_eq!(
        count("SELECT count(*) FROM local_meta WHERE key = 'sync_rekey'").await,
        0
    );
}
