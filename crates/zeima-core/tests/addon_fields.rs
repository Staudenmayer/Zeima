#![cfg(feature = "db")]

//! Add-ons' fields on time entries: storing, keeping them through edits, and syncing them as one string.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::{json, Value};
use zeima_core::clock::ManualClock;
use zeima_core::entry_fields::{EntryFieldValue, EntryFields};
use zeima_core::events::DomainEvent;
use zeima_core::model::{ActivityInput, EntryInput, EntryPatch, StartTimer, TimeEntry, TimerState};
use zeima_core::summary::Range;
use zeima_core::sync::{merge, Actor, Outcome, RowState, Versioned};
use zeima_core::{Core, RemoteRow, SYNC_BATCH};

const T0: i64 = 1_700_000_000_000;
const HOUR: i64 = 3_600_000;
const KEY: &str = "dev.zeima.jira/issue";
const ALL: Range = Range {
    from: 0,
    to: i64::MAX,
};

#[derive(Default)]
struct Server {
    rows: BTreeMap<(String, String), RowState>,
}

impl Server {
    async fn push(&mut self, device: &Core) -> Vec<zeima_core::sync::Change> {
        let outbox = device.sync_outbox(SYNC_BATCH).await.unwrap();
        let mut results = Vec::new();
        for change in &outbox.changes {
            let key = (change.table.clone(), change.row_id.clone());
            let (state, outcome) = merge(self.rows.get(&key), change, Actor { manager: true });
            if outcome == Outcome::Applied {
                self.rows.insert(key, state);
            }
            results.push(outcome);
        }
        device.sync_mark_pushed(&outbox, &results).await.unwrap();
        outbox.changes
    }

    fn rows(&self) -> Vec<RemoteRow> {
        self.rows
            .iter()
            .map(|((table, id), state)| RemoteRow {
                workspace_id: "server-workspace".into(),
                table: table.clone(),
                row_id: id.clone(),
                fields: state.fields.clone(),
                deleted: state.deleted.clone(),
            })
            .collect()
    }

    /// Sets a field as another client would, newer than everything.
    fn set(&mut self, entry: &str, name: &str, value: Value, wall: i64) {
        let row = self
            .rows
            .get_mut(&("time_entry".to_string(), entry.to_string()))
            .unwrap();
        let h = format!("{wall:015}-000000-other");
        row.fields.insert(name.into(), Versioned { v: value, h });
    }
}

async fn device() -> (Core, Arc<ManualClock>, String) {
    let clock = Arc::new(ManualClock::new(T0));
    let core = Core::open_in_memory(clock.clone()).await.unwrap();
    let activity = core
        .create_activity(ActivityInput {
            name: "Work".into(),
            color: "#3b82f6".into(),
            archived: false,
        })
        .await
        .unwrap();
    (core, clock, activity.id)
}

fn value(v: &str) -> EntryFieldValue {
    EntryFieldValue {
        value: v.into(),
        label: format!("Summary of {v}"),
        reference: None,
    }
}

fn fields(v: &str) -> EntryFields {
    [(KEY.to_string(), value(v))].into()
}

fn input(activity: &str, start: i64, addon_fields: Option<EntryFields>) -> EntryInput {
    EntryInput {
        task_id: None,
        activity_id: Some(activity.into()),
        project_id: None,
        start_at: start,
        end_at: Some(start + 2 * HOUR),
        tz: None,
        note: "n".into(),
        billable: None,
        tag_ids: vec![],
        cost_center_id: None,
        addon_fields,
    }
}

fn values(entry: &TimeEntry) -> Vec<&str> {
    entry.addon_fields.values().map(|v| v.value.as_str()).collect()
}

#[tokio::test]
async fn fields_round_trip_and_survive_edits_that_do_not_name_them() {
    let (core, _, activity) = device().await;
    let mut with_ref = fields("ABC-1");
    with_ref.get_mut(KEY).unwrap().reference = Some("10001".into());
    let entry = core
        .create_entry(input(&activity, T0, Some(with_ref.clone())))
        .await
        .unwrap();
    assert_eq!(core.get_entry(&entry.id).await.unwrap().addon_fields, with_ref);

    // An edit without the field keeps it, one with the same value keeps the reference.
    let kept = core
        .update_entry(&entry.id, input(&activity, T0, None))
        .await
        .unwrap();
    assert_eq!(kept.addon_fields, with_ref);
    let same = core
        .update_entry(&entry.id, input(&activity, T0, Some(fields("ABC-1"))))
        .await
        .unwrap();
    assert_eq!(same.addon_fields, with_ref);
    let patch = EntryPatch {
        billable: Some(true),
        ..Default::default()
    };
    core.bulk_update_entries(std::slice::from_ref(&entry.id), patch)
        .await
        .unwrap();

    let (first, second) = core.split_entry(&entry.id, T0 + HOUR).await.unwrap();
    assert_eq!(first.addon_fields, with_ref);
    // A copy names the same issue but takes no reference along.
    assert_eq!(second.addon_fields, fields("ABC-1"));
    assert_eq!(
        core.duplicate_entry(&first.id).await.unwrap().addon_fields,
        fields("ABC-1")
    );

    // Naming an empty set removes them; another value drops the reference.
    let changed = core
        .update_entry(&first.id, input(&activity, T0, Some(fields("ABC-2"))))
        .await
        .unwrap();
    assert_eq!(changed.addon_fields[KEY].reference, None);
    let cleared = core
        .update_entry(&first.id, input(&activity, T0, Some(EntryFields::new())))
        .await
        .unwrap();
    assert!(cleared.addon_fields.is_empty());

    // Combined: the earliest entry's value, plus what only later ones have.
    let mut other = fields("LATE-1");
    other.insert("com.example.other/x".into(), value("extra"));
    let a = core
        .create_entry(input(&activity, T0 + 10 * HOUR, Some(fields("EARLY-1"))))
        .await
        .unwrap();
    let b = core
        .create_entry(input(&activity, T0 + 20 * HOUR, Some(other)))
        .await
        .unwrap();
    let merged = core
        .merge_entries(&[a.id, b.id], input(&activity, T0 + 10 * HOUR, None))
        .await
        .unwrap();
    assert_eq!(values(&merged), ["extra", "EARLY-1"]);
}

#[tokio::test]
async fn the_timer_starts_and_resumes_with_the_fields() {
    let (core, clock, activity) = device().await;
    let state = core
        .start_timer(StartTimer {
            task_id: None,
            activity_id: Some(activity),
            project_id: None,
            tag_ids: vec![],
            note: String::new(),
            billable: None,
            addon_fields: Some(fields("ABC-1")),
        })
        .await
        .unwrap();
    let TimerState::Running { entry } = state else {
        panic!("not running")
    };
    assert_eq!(values(&entry), ["ABC-1"]);
    clock.advance(HOUR);
    core.pause_timer().await.unwrap();
    clock.advance(HOUR);
    core.resume_timer().await.unwrap();
    let entries = core.list_entries(ALL).await.unwrap();
    assert_eq!(entries.len(), 2);
    assert!(entries.iter().all(|e| values(e) == ["ABC-1"]));
}

#[tokio::test]
async fn bad_fields_are_refused() {
    let (core, _, activity) = device().await;
    for bad in [
        [("issue".to_string(), value("v"))].into(),
        fields(&"v".repeat(65)),
        (0..9).map(|i| (format!("a.b/f{i}"), value("v"))).collect(),
    ] {
        assert!(core.create_entry(input(&activity, T0, Some(bad))).await.is_err());
    }
}

#[tokio::test]
async fn fields_sync_as_one_string_and_locked_entries_keep_theirs() {
    let (a, clock_a, activity) = device().await;
    let (b, _, _) = device().await;
    let mut server = Server::default();
    let plain = a
        .create_entry(input(&activity, T0 + 30 * HOUR, None))
        .await
        .unwrap();
    let entry = a
        .create_entry(input(&activity, T0, Some(fields("ABC-1"))))
        .await
        .unwrap();
    let changes = server.push(&a).await;
    let sent = |id: &str| {
        changes
            .iter()
            .find(|c| c.row_id == id)
            .unwrap()
            .fields
            .get("addonFields")
    };
    let text = sent(&entry.id).unwrap().as_str().unwrap();
    assert_eq!(zeima_core::entry_fields::from_text(text), fields("ABC-1"));
    // An entry that never had fields says nothing about them.
    assert!(sent(&plain.id).is_none());

    b.sync_apply(&server.rows()).await.unwrap();
    assert_eq!(
        b.get_entry(&entry.id).await.unwrap().addon_fields,
        fields("ABC-1")
    );
    assert!(b
        .sync_outbox(SYNC_BATCH)
        .await
        .unwrap()
        .changes
        .iter()
        .all(|c| c.row_id != entry.id));

    // Removing them reaches the other device.
    clock_a.advance(10_000);
    a.update_entry(&entry.id, input(&activity, T0, Some(EntryFields::new())))
        .await
        .unwrap();
    let changes = server.push(&a).await;
    assert_eq!(changes[0].fields.get("addonFields"), Some(&Value::Null));
    b.sync_apply(&server.rows()).await.unwrap();
    assert!(b.get_entry(&entry.id).await.unwrap().addon_fields.is_empty());

    // What another client sends is brought within the limits.
    let dirty = json!({
        KEY: { "value": "AB\u{202E}C-3", "label": "l".repeat(500) },
        "nonsense": { "value": "x" },
    });
    server.set(
        &entry.id,
        "addonFields",
        Value::String(dirty.to_string()),
        T0 + 60_000,
    );
    b.sync_apply(&server.rows()).await.unwrap();
    let got = b.get_entry(&entry.id).await.unwrap();
    assert_eq!(values(&got), ["ABC-3"]);
    assert_eq!(got.addon_fields[KEY].label.len(), 200);

    // A locked entry takes no change of its fields.
    server.set(&entry.id, "locked", Value::Bool(true), T0 + 70_000);
    b.sync_apply(&server.rows()).await.unwrap();
    assert!(b.get_entry(&entry.id).await.unwrap().locked);
    assert!(b
        .update_entry(&entry.id, input(&activity, T0, Some(fields("NEW-1"))))
        .await
        .is_err());
    assert!(b
        .set_addon_field(&entry.id, "dev.zeima.jira", "issue", None)
        .await
        .is_err());
    assert_eq!(values(&b.get_entry(&entry.id).await.unwrap()), ["ABC-3"]);
}

#[tokio::test]
async fn an_add_on_sets_its_own_field_and_copies_take_no_reference() {
    let (core, clock, activity) = device().await;
    let state = core
        .start_timer(StartTimer {
            task_id: None,
            activity_id: Some(activity.clone()),
            project_id: None,
            tag_ids: vec![],
            note: String::new(),
            billable: None,
            addon_fields: Some(fields("ABC-1")),
        })
        .await
        .unwrap();
    let TimerState::Running { entry } = state else {
        panic!("not running")
    };
    let mut events = core.subscribe();
    let referenced = EntryFieldValue {
        reference: Some("7@https://a.example".into()),
        ..value("ABC-1")
    };
    let set = core
        .set_addon_field(&entry.id, "dev.zeima.jira", "issue", Some(referenced.clone()))
        .await
        .unwrap();
    assert_eq!(set.addon_fields[KEY], referenced);
    let DomainEvent::EntryUpdated { by_addon, .. } = events.try_recv().unwrap() else {
        panic!("no update")
    };
    assert_eq!(by_addon.as_deref(), Some("dev.zeima.jira"));
    // Continued after a pause: a new entry without the reference.
    clock.advance(HOUR);
    core.pause_timer().await.unwrap();
    clock.advance(HOUR);
    core.resume_timer().await.unwrap();
    let entries = core.list_entries(ALL).await.unwrap();
    assert_eq!(entries[0].addon_fields[KEY], referenced);
    assert_eq!(entries[1].addon_fields, fields("ABC-1"));
    clock.advance(HOUR);
    core.stop_timer().await.unwrap();
    // Combining keeps the reference of the entry that stays only.
    let a = core
        .create_entry(input(&activity, T0 + 100 * HOUR, None))
        .await
        .unwrap();
    let b = core
        .create_entry(input(&activity, T0 + 110 * HOUR, Some(fields("X-1"))))
        .await
        .unwrap();
    core.set_addon_field(&b.id, "dev.zeima.jira", "issue", Some(referenced))
        .await
        .unwrap();
    let merged = core
        .merge_entries(&[a.id.clone(), b.id], input(&activity, T0 + 100 * HOUR, None))
        .await
        .unwrap();
    assert_eq!(merged.addon_fields[KEY].reference, None);
    // Only add-on field keys, removal, and entries that exist.
    assert!(core
        .set_addon_field(&a.id, "dev.zeima.jira", "a/b", None)
        .await
        .is_err());
    let removed = core
        .set_addon_field(&a.id, "dev.zeima.jira", "issue", None)
        .await
        .unwrap();
    assert!(removed.addon_fields.is_empty());
    assert!(core
        .set_addon_field("nope", "dev.zeima.jira", "issue", None)
        .await
        .is_err());
}

#[tokio::test]
async fn only_tombstones_of_ones_own_entries_count_as_deleted() {
    let (core, _clock, activity) = device().await;
    let kept = core
        .create_entry(input(&activity, T0, Some(fields("A-1"))))
        .await
        .unwrap();
    let gone = core
        .create_entry(input(&activity, T0 + 2 * HOUR, Some(fields("A-2"))))
        .await
        .unwrap();
    core.delete_entry(&gone.id).await.unwrap();
    let ids = vec![kept.id.clone(), gone.id.clone(), "unknown".into()];
    let found = core.deleted_entries(&ids).await.unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(
        (found[0].id.as_str(), found[0].deleted_at),
        (gone.id.as_str(), T0)
    );
    assert_eq!(found[0].addon_fields, fields("A-2"));
    // Somebody else, and another workspace: nothing.
    let ws = core.ctx().workspace_id.clone();
    let user = core.ctx().user_id.clone();
    for other in [core.scoped(&ws, "someone"), core.scoped("elsewhere", &user)] {
        assert!(other.deleted_entries(&ids).await.unwrap().is_empty());
    }
}

#[tokio::test]
async fn switching_an_add_on_or_a_yes_no_setting_on_is_remembered() {
    let (core, clock, _) = device().await;
    let id = "dev.zeima.jira";
    core.save_addon(id, "1.0.0", &[]).await.unwrap();
    let on = core.set_addon_enabled(id, true).await.unwrap();
    assert_eq!(on.switched_on["enabled"], T0);
    let settings = |v: &str| BTreeMap::from([("worklogs".to_string(), v.to_string())]);
    for (at, value, expected) in [(1, "true", 1), (2, "true", 1), (3, "false", 1), (4, "true", 4)] {
        clock.set(T0 + at);
        let record = core.set_addon_settings(id, &settings(value)).await.unwrap();
        assert_eq!(record.switched_on["setting:worklogs"], T0 + expected, "{at}");
    }
    // An update leaves it enabled; off and on again counts.
    clock.set(T0 + 5);
    assert_eq!(
        core.set_addon_enabled(id, true).await.unwrap().switched_on["enabled"],
        T0
    );
    core.set_addon_enabled(id, false).await.unwrap();
    clock.set(T0 + 6);
    assert_eq!(
        core.set_addon_enabled(id, true).await.unwrap().switched_on["enabled"],
        T0 + 6
    );
}
